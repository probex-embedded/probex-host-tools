// SPDX-License-Identifier: BSD-3-Clause

//! HPM5E00EVK registers probex-<last three MAC bytes> with DHCP.
use std::{
    collections::BTreeSet,
    net::{Ipv4Addr, ToSocketAddrs},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
fn neighbors() -> std::io::Result<String> {
    std::fs::read_to_string("/proc/net/arp")
}

#[cfg(not(target_os = "linux"))]
fn neighbors() -> std::io::Result<String> {
    let mut cmd = std::process::Command::new("arp");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000).arg("-a");
    }
    #[cfg(not(windows))]
    cmd.arg("-an");
    let output = cmd.output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn candidates(table: &str) -> BTreeSet<(Ipv4Addr, String)> {
    table
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let ip = fields.find_map(|s| s.trim_matches(['(', ')']).parse::<Ipv4Addr>().ok())?;
            let mac = fields.find_map(|s| {
                let mut bytes = s.split([':', '-']);
                let mut mac = [0; 6];
                for b in &mut mac {
                    *b = u8::from_str_radix(bytes.next()?, 16).ok()?;
                }
                bytes.next().is_none().then_some(mac)
            })?;
            if mac == [0; 6] || mac[0] & 1 != 0 || ip.is_loopback() || ip.is_multicast() {
                return None;
            }
            Some((
                ip,
                format!("probex-{:02x}{:02x}{:02x}", mac[3], mac[4], mac[5]),
            ))
        })
        .collect()
}

pub(super) fn discover() -> Result<Vec<(Ipv4Addr, String)>, String> {
    let mut pending = candidates(&neighbors().map_err(|e| e.to_string())?);
    let (tx, rx) = mpsc::channel();
    let deadline = Instant::now() + Duration::from_secs(6);
    // Keep slow system name lookups off the UI thread and bound concurrency.
    let mut found = Vec::new();
    let mut running = 0;
    loop {
        while running < 6 && Instant::now() < deadline {
            let Some((ip, name)) = pending.pop_first() else {
                break;
            };
            let tx = tx.clone();
            thread::spawn(move || {
                let matches = (name.as_str(), 7799)
                    .to_socket_addrs()
                    .is_ok_and(|mut addresses| addresses.any(|addr| addr.ip() == ip));
                let _ = tx.send(matches.then_some((ip, name)));
            });
            running += 1;
        }
        if running == 0 {
            break;
        }
        let Ok(result) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) else {
            break;
        };
        running -= 1;
        if let Some(device) = result {
            found.push(device);
        }
    }
    found.sort();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognizes_neighbor_formats_and_deduplicates() {
        let table = "192.168.1.9 0x1 0x2 02:11:22:0a:bb:0c * eth0
                     ? (192.168.1.9) at 2:11:22:a:bb:c on en0
                     192.168.1.9 02-11-22-0A-BB-0C dynamic
                     192.168.1.10 0x1 0x0 00:00:00:00:00:00 * eth0
                     224.0.0.1 01-00-5e-00-00-01 static";
        assert_eq!(
            candidates(table),
            BTreeSet::from([(Ipv4Addr::new(192, 168, 1, 9), "probex-0abb0c".to_owned())])
        );
    }
}
