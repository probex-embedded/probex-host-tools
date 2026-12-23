// SPDX-License-Identifier: BSD-3-Clause

use ipnet::Ipv4Net;
use socket2::{Domain, Socket, Type};
use std::{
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

// The ProbeX V2 control reply has a fixed tag, opcode, status and length.
// This query works before HELLO and leaves debug state untouched.
fn is_probex(stream: &mut (impl Read + Write)) -> io::Result<bool> {
    stream.write_all(&[0, 0, 1, 0, 0, 0, 7, 0])?;
    let mut reply = [0; 12];
    stream.read_exact(&mut reply)?;
    Ok(reply[..8] == [0, 1, 1, 0, 4, 0, 7, 0])
}

fn responds(socket: Socket, ip: Ipv4Addr) -> bool {
    let timeout = Duration::from_millis(350);
    let addr = SocketAddrV4::new(ip, 7799);
    if socket.connect_timeout(&addr.into(), timeout).is_err() {
        return false;
    }
    let mut stream = TcpStream::from(socket);
    stream.set_read_timeout(Some(timeout)).is_ok()
        && stream.set_write_timeout(Some(timeout)).is_ok()
        && is_probex(&mut stream).unwrap_or(false)
}

#[derive(Default)]
pub(crate) struct Scan {
    stop: AtomicBool,
    done: AtomicUsize,
    pub(in crate::app) found: Mutex<Vec<Ipv4Addr>>,
}

impl Scan {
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
                        if responds(interface.socket()?, ip) {
                            self.found.lock().unwrap().push(ip);
                        }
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
                is_probex(&mut TcpStream::connect(addr).unwrap()).unwrap(),
                valid
            );
            device.join().unwrap();
        }
    }
}
