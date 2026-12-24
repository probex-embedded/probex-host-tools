// SPDX-License-Identifier: BSD-3-Clause

use ipnet::Ipv4Net;
use socket2::{Domain, Socket, Type};
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

#[derive(Clone, Debug, PartialEq, Eq, Ord, PartialOrd)]
pub(crate) struct Interface {
    name: String,
    pub(in crate::app) local: Ipv4Net,
}

impl Interface {
    pub(in crate::app) fn label(&self) -> String {
        format!(
            "{} · {} · {}",
            self.name,
            self.local.addr(),
            self.local.trunc()
        )
    }

    fn socket(&self) -> io::Result<Socket> {
        let sock = Socket::new(Domain::IPV4, Type::STREAM, None)?;
        #[cfg(target_os = "linux")]
        sock.bind_device(Some(self.name.as_bytes()))?;
        #[cfg(target_os = "macos")]
        sock.bind_device_by_index_v4(std::num::NonZeroU32::new(nix::net::if_::if_nametoindex(
            self.name.as_str(),
        )?))?;
        sock.bind(&SocketAddrV4::new(self.local.addr(), 0).into())?;
        Ok(sock)
    }
}

#[cfg(unix)]
fn enumerate() -> io::Result<Vec<Interface>> {
    use nix::{ifaddrs::getifaddrs, net::if_::InterfaceFlags as Flags};
    Ok(getifaddrs()?
        .filter_map(|item| {
            if !item.flags.contains(Flags::IFF_UP | Flags::IFF_RUNNING)
                || item
                    .flags
                    .intersects(Flags::IFF_LOOPBACK | Flags::IFF_POINTOPOINT)
            {
                return None;
            }
            let ip = item.address?.as_sockaddr_in()?.ip();
            let mask = item.netmask?.as_sockaddr_in()?.ip();
            Some(Interface {
                name: item.interface_name,
                local: Ipv4Net::with_netmask(ip, mask).ok()?,
            })
        })
        .collect())
}

#[cfg(windows)]
fn enumerate() -> io::Result<Vec<Interface>> {
    use std::os::windows::process::CommandExt;
    let output=std::process::Command::new("powershell.exe")
        .creation_flags(0x08000000)
        .args(["-NoProfile","-NonInteractive","-Command",r#"
        $ErrorActionPreference='Stop'
        [Console]::OutputEncoding=[Text.UTF8Encoding]::new()
        Get-NetIPInterface -AddressFamily IPv4 -ConnectionState Connected | ForEach-Object {
            Get-NetIPAddress -InterfaceIndex $_.InterfaceIndex -AddressFamily IPv4 -AddressState Preferred -ErrorAction SilentlyContinue
        } | ForEach-Object { '{0}/{1} {2}' -f $_.IPAddress,$_.PrefixLength,$_.InterfaceAlias }
        "#]).output()?;
    if !output.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (net, name) = line.split_once(' ')?;
            Some(Interface {
                name: name.into(),
                local: net.parse().ok()?,
            })
        })
        .collect())
}

pub(super) fn interfaces() -> Result<Vec<Interface>, String> {
    let mut list = enumerate().map_err(|e| e.to_string())?;
    list.retain(|i| {
        !i.local.addr().is_loopback()
            && !i.local.addr().is_unspecified()
            && (1..32).contains(&i.local.prefix_len())
    });
    list.sort();
    list.dedup();
    Ok(list)
}

#[derive(Default)]
pub(crate) struct Lan {
    pub(in crate::app) interfaces: Vec<Interface>,
    pub(in crate::app) selected: Option<Interface>,
    pub(super) error: Option<String>,
    pub(in crate::app) scan: Option<Arc<Scan>>,
}

impl Lan {
    pub(super) fn install(&mut self, result: Result<Vec<Interface>, String>) {
        self.scan = None;
        self.error = None;
        self.interfaces = match result {
            Ok(list) => list,
            Err(e) => {
                self.error = Some(e);
                Vec::new()
            }
        };
        if !self
            .selected
            .as_ref()
            .is_some_and(|i| self.interfaces.contains(i))
        {
            self.selected = if self.interfaces.len() == 1 {
                self.interfaces.first().cloned()
            } else {
                None
            };
        }
    }

    pub(super) fn cancel(&mut self) {
        if let Some(scan) = self.scan.take() {
            scan.stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for Lan {
    fn drop(&mut self) {
        self.cancel();
    }
}

const GET_NONCE: &[u8] = &[0, 0, 1, 0, 0, 0, 7, 0];
// V2 only, no options, 1024-byte receive window.
const HELLO: &[u8] = &[0, 0, 2, 0, 5, 0, 1, 0, 2, 2, 0, 0, 4];
const GET_FIRMWARE_INFO: &[u8] = &[0, 0, 3, 0, 0, 0, 0x0b, 0];

// Keep discovery on the socket bound to the selected interface. Check the
// complete V2 frame before trusting any fields in its body.
fn control<'a>(
    stream: &mut (impl Read + Write),
    request: &[u8],
    buf: &'a mut [u8],
) -> io::Result<&'a [u8]> {
    stream.write_all(request)?;
    let mut header = [0; 8];
    stream.read_exact(&mut header)?;
    let len = usize::from(u16::from_le_bytes([header[4], header[5]]));
    if header[..4] != [0, 1, request[2], request[3]]
        || header[6..] != [request[6], 0]
        || len > buf.len()
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    stream.read_exact(&mut buf[..len])?;
    Ok(&buf[..len])
}

fn idle_profile(stream: &mut (impl Read + Write)) -> Option<u8> {
    let mut buf = [0; 1024];
    let hello = control(stream, HELLO, &mut buf).ok()?;
    if !matches!(hello.len(), 9 | 13) || hello[0] != 2 {
        return None;
    }
    // GET_FIRMWARE_INFO v1 has three length-prefixed build strings and
    // optionally a three-byte hardware revision.
    let info = control(stream, GET_FIRMWARE_INFO, &mut buf).ok()?;
    let &[1, profile, version, sha, utc, ref strings @ ..] = info else {
        return None;
    };
    let n = usize::from(version) + usize::from(sha) + usize::from(utc);
    (strings.len() == n || strings.len() == n + 3).then_some(profile)
}

fn discover_profile(stream: &mut (impl Read + Write)) -> io::Result<Option<u8>> {
    // GET_SESSION_NONCE is allowed before HELLO. A nonzero nonce means a
    // session already exists. Never take it over to obtain a display name.
    let mut nonce = [0; 4];
    match control(stream, GET_NONCE, &mut nonce)? {
        [0, 0, 0, 0] => Ok(idle_profile(stream)),
        [_, _, _, _] => Ok(None),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

fn discover(socket: Socket, ip: Ipv4Addr) -> io::Result<Option<u8>> {
    let timeout = Duration::from_millis(350);
    let addr = SocketAddrV4::new(ip, 7799);
    socket.connect_timeout(&addr.into(), timeout)?;
    let mut stream = TcpStream::from(socket);
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    discover_profile(&mut stream)
}

#[derive(Default)]
pub(crate) struct Scan {
    stop: AtomicBool,
    done: AtomicUsize,
    pub(super) found: Mutex<BTreeMap<Ipv4Addr, super::ProbeInfo>>,
}

impl Scan {
    pub(in crate::app) fn record(&self, ip: Ipv4Addr, profile: Option<u8>) {
        if let Some(mut probe) = super::endpoint(&ip.to_string()) {
            super::identify(&mut probe, profile);
            self.found.lock().unwrap().insert(ip, probe);
        }
    }

    pub(in crate::app) fn check_one(&self, socket: Socket, ip: Ipv4Addr) {
        if let Ok(profile) = discover(socket, ip) {
            self.record(ip, profile);
        }
    }

    // Previously selected endpoints are shown from the inventory instead of
    // the scan list. A new probe may now occupy the same address.
    pub(super) fn refresh_known(&self, devices: &mut [super::ProbeInfo]) {
        let found = self.found.lock().unwrap();
        for device in devices {
            if let Some(probe) = found.values().find(|p| p.id == device.id) {
                device.label.clone_from(&probe.label);
                device.product.clone_from(&probe.product);
            }
        }
    }

    pub(super) fn progress(&self) -> usize {
        self.done.load(Ordering::Relaxed)
    }

    pub(super) fn run(&self, interface: Interface) -> Result<(), String> {
        let live = interfaces()?;
        if !live.contains(&interface) {
            return Err(format!("{} unavailable", interface.label()));
        }
        let hosts = Mutex::new(
            interface
                .local
                .hosts()
                .filter(|ip| !live.iter().any(|i| i.local.addr() == *ip)),
        );
        std::thread::scope(|scope| {
            let mut jobs = Vec::new();
            for _ in 0..24 {
                jobs.push(scope.spawn(|| -> io::Result<()> {
                    while !self.stop.load(Ordering::Relaxed) {
                        let Some(ip) = hosts.lock().unwrap().next() else {
                            break;
                        };
                        self.check_one(interface.socket()?, ip);
                        self.done.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(())
                }));
            }
            for job in jobs {
                job.join().unwrap().map_err(|e| e.to_string())?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn adapter(name: &str, addr: &str) -> Interface {
        Interface {
            name: name.into(),
            local: addr.parse().unwrap(),
        }
    }
    #[test]
    fn selection_tracks_interface_and_prefix_not_list_position() {
        let a = adapter("eth0", "192.168.3.17/23");
        let b = adapter("wlan0", "192.168.3.19/25");
        assert_eq!(a.label(), "eth0 · 192.168.3.17 · 192.168.2.0/23");
        assert_eq!(b.local.trunc().to_string(), "192.168.3.0/25");
        let mut lan = Lan::default();
        lan.install(Ok(vec![a.clone(), b.clone()]));
        assert!(lan.selected.is_none());
        lan.selected = Some(a.clone());
        lan.install(Ok(vec![b.clone(), a.clone()]));
        assert_eq!(lan.selected, Some(a));
        lan.install(Ok(vec![b.clone()]));
        assert_eq!(lan.selected, Some(b));
    }
    #[test]
    #[ignore = "requires a live IPv4 interface"]
    fn source_binding_matches_the_selected_interface() {
        let live = interfaces().unwrap();
        assert!(!live.is_empty());
        for adapter in live {
            let sock = adapter.socket().unwrap();
            assert_eq!(
                sock.local_addr().unwrap().as_socket_ipv4().unwrap().ip(),
                &adapter.local.addr()
            );
            #[cfg(target_os = "linux")]
            assert_eq!(sock.device().unwrap().unwrap(), adapter.name.as_bytes());
        }
    }

    #[test]
    fn rescan_updates_known_addresses_without_selecting_new_devices() {
        let mut devices = [super::super::endpoint("192.0.2.7").unwrap()];
        for (profile, name) in [
            (16, "ProbeX WiFi"),
            (7, "ProbeX Ethernet"),
            (255, "ProbeX TCP"),
        ] {
            let scan = Scan::default();
            scan.record("192.0.2.7".parse().unwrap(), Some(profile));
            scan.record("192.0.2.8".parse().unwrap(), Some(16));
            scan.refresh_known(&mut devices);
            assert_eq!(devices[0].label, name);
            assert_eq!(devices[0].product.as_deref(), Some(name));
            assert_eq!(devices[0].id, "tcp://192.0.2.7:7799");
        }
    }

    #[test]
    fn discovery_reads_idle_profiles_and_leaves_active_sessions_alone() {
        use std::net::TcpListener;
        for (busy, info, expected) in [
            (false, vec![1, 16, 1, 0, 0, b'1'], Some(16)),
            (false, vec![1, 7, 0, 0, 0, 1, 2, 3], Some(7)),
            (false, vec![1, 16, 3, 0, 0, b'1'], None),
            (false, vec![2, 16, 0, 0, 0], None),
            (true, vec![], None),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let device = std::thread::spawn(move || {
                let (mut conn, _) = listener.accept().unwrap();
                conn.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut request = [0; 8];
                conn.read_exact(&mut request).unwrap();
                assert_eq!(request, GET_NONCE);
                conn.write_all(&[0, 1, 1, 0, 4, 0, 7, 0, 0, 0, 0, busy as u8])
                    .unwrap();
                if !busy {
                    let mut hello = [0; 13];
                    conn.read_exact(&mut hello).unwrap();
                    assert_eq!(hello, [0, 0, 2, 0, 5, 0, 1, 0, 2, 2, 0, 0, 4]);
                    conn.write_all(&[
                        0, 1, 2, 0, 13, 0, 1, 0, 2, 0, 0, 252, 15, 1, 0, 0, 0, 0, 0, 0, 0,
                    ])
                    .unwrap();
                    conn.read_exact(&mut request).unwrap();
                    assert_eq!(request, [0, 0, 3, 0, 0, 0, 0x0b, 0]);
                    conn.write_all(&[0, 1, 3, 0, info.len() as u8, 0, 0x0b, 0])
                        .unwrap();
                    conn.write_all(&info).unwrap();
                }
                assert_eq!(conn.read(&mut request).unwrap(), 0);
            });
            let mut stream = TcpStream::connect(addr).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            assert_eq!(discover_profile(&mut stream).unwrap(), expected);
            drop(stream);
            device.join().unwrap();
        }
    }

    #[test]
    fn protocol_check_requires_a_complete_probex_reply() {
        use std::net::TcpListener;
        for valid in [true, false] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let device = std::thread::spawn(move || {
                let (mut conn, _) = listener.accept().unwrap();
                let mut request = [0; 8];
                conn.read_exact(&mut request).unwrap();
                assert_eq!(request, [0, 0, 1, 0, 0, 0, 7, 0]);
                conn.write_all(&[0, 1, 1, 0, 4, 0, 7, if valid { 0 } else { 1 }, 0, 0, 0, 0])
                    .unwrap();
            });
            assert_eq!(
                discover_profile(&mut TcpStream::connect(addr).unwrap()).is_ok(),
                valid
            );
            device.join().unwrap();
        }
    }
}
