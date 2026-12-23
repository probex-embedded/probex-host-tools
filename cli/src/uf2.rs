// SPDX-License-Identifier: BSD-3-Clause
//! ProbeX Ethernet, HPM5E00EVK, 64 KiB loader. USB firmware update.
use crate::commands::Target;
use crate::exit::{Exit, Failure};
use probex_runtime::ProbeStatus;
use std::fs::File;
use std::io::Read;
use std::path::Path;
#[cfg(target_os = "macos")]
mod macos;
mod msc;
#[cfg(windows)]
mod windows;
use std::time::{Duration, Instant};

const BASE: u32 = 0x8001_0000;
const MAX_BYTES: usize = 960 * 1024 * 2;
const FAMILY: u32 = 0x0a4d_5048;

fn unavailable(message: impl Into<String>) -> Failure {
    Failure {
        exit: Exit::Unavailable,
        message: message.into(),
    }
}

fn payload(image: &[u8]) -> Result<Vec<u8>, Failure> {
    if image.is_empty() || image.len() > MAX_BYTES || image.len() % 512 != 0 {
        return Err(Failure::usage(
            "invalid UF2 length for the 960 KiB application partition",
        ));
    }
    let mut data = Vec::with_capacity(image.len() / 2);
    for (i, block) in image.chunks_exact(512).enumerate() {
        let expected = [
            0x0a32_4655,
            0x9e5d_5157,
            0x2000,
            BASE + i as u32 * 256,
            256,
            i as u32,
            (image.len() / 512) as u32,
            FAMILY,
        ];
        if !block[..32]
            .chunks_exact(4)
            .zip(expected)
            .all(|(bytes, word)| bytes == word.to_le_bytes())
            || block[508..] != 0x0ab1_6f30u32.to_le_bytes()
        {
            return Err(Failure::usage(format!(
                "invalid UF2 block {i}, expected contiguous HPM application at {BASE:#x}"
            )));
        }
        data.extend_from_slice(&block[32..288]);
    }
    if !data.starts_with(b"HPM\n")
        || !contains(&data, "ProbeX Ethernet")
        || !contains(&data, "hpm5e00evk")
    {
        return Err(Failure::usage(
            "expected ProbeX Ethernet firmware for hpm5e00evk",
        ));
    }
    Ok(data)
}

// The firmware's GET_FIRMWARE_INFO strings are NUL-terminated in the load image.
fn contains(data: &[u8], field: &str) -> bool {
    !field.is_empty()
        && data
            .windows(field.len() + 1)
            .any(|w| w.ends_with(&[0]) && w.starts_with(field.as_bytes()))
}

fn build_time(data: &[u8]) -> Result<&str, Failure> {
    let mut timestamps = data.windows(21).filter(|s| {
        s.iter()
            .zip(b"0000-00-00T00:00:00Z\0")
            .all(|(&c, &pattern)| {
                if pattern == b'0' {
                    c.is_ascii_digit()
                } else {
                    c == pattern
                }
            })
    });
    let first = timestamps
        .next()
        .ok_or_else(|| Failure::usage("missing UF2 build timestamp"))?;
    if timestamps.any(|s| s != first) {
        return Err(Failure::usage("ambiguous UF2 build timestamp"));
    }
    std::str::from_utf8(&first[..20]).map_err(|_| Failure::usage("invalid build timestamp"))
}

fn port(status: &ProbeStatus, serial: &str) -> Result<String, Failure> {
    let probe = status
        .probe
        .as_ref()
        .filter(|p| {
            p.serial.as_deref() == Some(serial)
                && p.product.as_deref() == Some("ProbeX Ethernet")
                && !p.usb.port_path.is_empty()
        })
        .ok_or_else(|| unavailable("expected a ProbeX Ethernet USB serial and physical port"))?;
    Ok(location(&probe.usb.bus, &probe.usb.port_path))
}

fn location(bus: &str, chain: &[u8]) -> String {
    // Linux sysfs drops leading zeroes. Other systems use opaque controller IDs.
    #[cfg(target_os = "linux")]
    let bus = bus.trim_start_matches('0');
    let chain = chain
        .iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(".");
    format!("{bus}-{chain}")
}

fn wait<T>(what: &str, mut poll: impl FnMut() -> Option<T>) -> Result<T, Failure> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        if let Some(value) = poll() {
            return Ok(value);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    Err(unavailable(format!("timeout waiting for {what}")))
}

pub fn update(target: &Target, path: &Path) -> Result<(), Failure> {
    let serial = &target.probe;
    if !serial.starts_with("PXETH-")
        || serial.len() <= 6
        || !serial[6..].bytes().all(|c| c.is_ascii_alphanumeric())
    {
        return Err(Failure::usage(
            "uf2-update requires --probe PXETH-... with the exact USB serial",
        ));
    }
    let mut image = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_BYTES as u64 + 1).read_to_end(&mut image))
        .map_err(|e| Failure::usage(format!("reading {}: {e}", path.display())))?;
    let data = payload(&image)?;
    let expected = build_time(&data)?;
    let client = target.make_client()?;
    let before = client.probe_status(serial)?;
    let usb = port(&before, serial)?;
    if before.firmware.as_ref().map(|f| f.profile_id) != Some(7) {
        return Err(unavailable(
            "unexpected firmware profile, expected hpm5e00evk",
        ));
    }
    if !crate::output::capturing() {
        crate::outln!("Entering UF2 on {serial} (USB {usb})");
    }
    client.enter_bootloader(serial, 2)?;
    // Retain exclusive USB ownership until the loader disconnects.
    let _transport = msc::write(&usb, &image)?;
    let after = wait("ProbeX Ethernet restart", || {
        client.probe_status(serial).ok()
    })?;
    let fw = after
        .firmware
        .as_ref()
        .ok_or_else(|| unavailable("no build information after restart"))?;
    if port(&after, serial)? != usb
        || fw.profile_id != 7
        || !after.query_errors.is_empty()
        || fw.build_utc != expected
        || !contains(&data, &fw.version)
        || !contains(&data, &fw.git_sha)
    {
        return Err(unavailable(format!(
            "UF2 verification failed: expected {expected}, got {fw:?}, errors {:?}",
            after.query_errors
        )));
    }
    if !crate::output::capturing() {
        crate::outln!(
            "Verified {serial}  {}  {}  {}",
            fw.version,
            fw.git_sha,
            fw.build_utc
        );
        return Ok(());
    }
    crate::outln!(
        "{}",
        serde_json::json!({"serial":serial,"port":usb,"bytes":image.len(),
        "previous":before.firmware,"firmware":fw,"verified":true})
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn image() -> Vec<u8> {
        let mut b = vec![0; 512];
        for (i, v) in [0x0a32_4655, 0x9e5d_5157, 0x2000, BASE, 256, 0, 1, FAMILY]
            .iter()
            .enumerate()
        {
            b[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
        let body = b"HPM\nProbeX Ethernet\0hpm5e00evk\x002026-12-22T04:06:48Z\0";
        b[32..32 + body.len()].copy_from_slice(body);
        b[508..].copy_from_slice(&0x0ab1_6f30u32.to_le_bytes());
        b
    }
    #[test]
    fn validates_before_reboot() {
        assert_eq!(
            build_time(&payload(&image()).unwrap()).unwrap(),
            "2026-12-22T04:06:48Z"
        );
        for offset in [0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 508] {
            let mut bad = image();
            bad[offset] ^= 1;
            assert!(payload(&bad).is_err());
        }
        assert!(payload(&image()[..511]).is_err());
        assert!(payload(&[]).is_err());
        assert!(build_time(b"no timestamp").is_err());
    }
}
