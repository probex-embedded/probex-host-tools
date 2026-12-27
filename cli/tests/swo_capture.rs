// SPDX-License-Identifier: BSD-3-Clause
//! Exercise the CLI, runtime, frame transport and decoder against a TCP probe.
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::time::Duration;

#[test]
fn timed_capture_exceeds_three_seconds_and_one_megabyte() {
    capture(false);
}

#[cfg(unix)]
#[test]
fn continuous_capture_stops_on_interrupt_and_drains_the_tail() {
    capture(true);
}

fn capture(interrupt: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut sent = 0u32;
        let mut stopped = false;
        let mut drained = false;
        loop {
            let mut h = [0; 8];
            stream.read_exact(&mut h).unwrap();
            let mut request = vec![0; u16::from_le_bytes([h[4], h[5]]) as usize];
            stream.read_exact(&mut request).unwrap();
            let mut body = Vec::new();
            let mut released = false;
            if h[0] == 0 {
                assert_eq!(h[6], 1);
                body.extend([2, 0, 0, 0xf4, 0x1f, 1, 0, 0, 0]);
            } else {
                assert_eq!((h[0], h[6], request.len()), (3, 0x11, 5));
                let op = request[0];
                let arg = u32::from_le_bytes(request[1..].try_into().unwrap());
                assert_eq!(
                    arg,
                    match op {
                        0 => 0,
                        1 => 2_000_000,
                        _ => 42,
                    }
                );
                let offset = sent + if drained { 2 } else { 0 };
                let mut data = vec![];
                match op {
                    0 | 1 => (),
                    2 if stopped => {
                        assert!(!drained);
                        data.extend([1, b'K']);
                        drained = true;
                    }
                    2 if sent < 1_048_576 => {
                        data.resize(4096, 0);
                        if sent == 0 {
                            data[..2].copy_from_slice(&[1, b'O']);
                        }
                        sent += 4096;
                    }
                    2 => (),
                    4 => {
                        assert_eq!(sent, 1_048_576);
                        stopped = true;
                    }
                    5 => {
                        assert!(drained);
                        released = true;
                    }
                    _ => panic!("unexpected SWO op {op}"),
                }
                let state = if op == 0 || released {
                    0
                } else if stopped {
                    2
                } else {
                    1
                };
                body.extend([1, op, 0, state]);
                for word in [42u32, 2_000_000, offset, if op == 4 { 2 } else { 0 }, 8192] {
                    body.extend(word.to_le_bytes());
                }
                body.extend(data);
            }
            h[1] = 1;
            h[4..6].copy_from_slice(&(body.len() as u16).to_le_bytes());
            let mut response = h.to_vec();
            response.extend(body);
            stream.write_all(&response).unwrap();
            if released {
                break;
            }
        }
    });
    let path = std::env::temp_dir().join(format!(
        "probex-swo-{}-{}.bin",
        std::process::id(),
        addr.port()
    ));
    let mut command = Command::new(env!("CARGO_BIN_EXE_probex-cli"));
    command
        .args([
            "--daemon",
            "off",
            "--probe",
            &format!("tcp://{addr}"),
            "swo",
            "capture",
            "--itm-port",
            "0",
            "--output",
        ])
        .arg(&path);
    if !interrupt {
        command.args(["--duration-ms", "3100"]);
    }
    let mut child = command
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    if interrupt {
        let start = std::time::Instant::now();
        while std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) < 1_048_576 {
            if start.elapsed() > Duration::from_secs(10) || child.try_wait().unwrap().is_some() {
                let _ = child.kill();
                panic!("expected live SWO output before Ctrl-C");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(Command::new("kill")
            .arg("-INT")
            .arg(child.id().to_string())
            .status()
            .unwrap()
            .success());
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{:?}", output);
    server.join().unwrap();
    let data = std::fs::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(data.len(), 1_048_578);
    assert_eq!(&data[..2], &[1, b'O']);
    assert_eq!(&data[1_048_576..], &[1, b'K']);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["itm"], "OK");
}
