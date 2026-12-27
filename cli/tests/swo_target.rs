// SPDX-License-Identifier: BSD-3-Clause
//! CLI through the runtime and TCP framing. No probe or target required.
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    process::Command,
    time::Duration,
};

const DEMCR: u32 = 0xe000_edfc;
const DBG: u32 = 0xe004_2004;
const ACPR: u32 = 0xe004_0010;
const SPPR: u32 = 0xe004_00f0;
const FFCR: u32 = 0xe004_0304;
const TER: u32 = 0xe000_0e00;
const TCR: u32 = 0xe000_0e80;

#[derive(Default)]
struct Probe {
    regs: HashMap<u32, u32>,
    writes: Vec<u32>,
    ops: Vec<u8>,
    sent: u32,
    stopped: bool,
    restore_reads: usize,
    connections: u32,
}

fn word(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}

impl Probe {
    fn serve(&mut self, mut socket: TcpStream, case: &str) {
        self.connections += 1;
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        loop {
            let mut h = [0; 8];
            if let Err(e) = socket.read_exact(&mut h) {
                assert_eq!(e.kind(), std::io::ErrorKind::UnexpectedEof);
                return;
            }
            let mut req = vec![0; u16::from_le_bytes([h[4], h[5]]) as usize];
            socket.read_exact(&mut req).unwrap();
            let mut body = Vec::new();
            h[1] = 1;
            match (h[0], h[6]) {
                (0, 1) => body.extend([2, 0, 0, 0xf4, 0x1f, 1, 0, 0, 0]),
                (0, 0x23) => (),
                (0, 7) => body.extend(1u32.to_le_bytes()),
                (3, 1) => body.extend([1, 0, 0, 0, 0x77, 0x14, 0xa0, 0x2b]),
                (3, 2) => {
                    body.extend([1, 0, 0, 0]);
                    if req[4] & 2 != 0 {
                        body.extend([0, 0, 0, 0xa0])
                    }
                }
                (3, 3 | 4) => {
                    let addr = word(&req[4..]);
                    assert_eq!(&req[8..10], &[1, 0]);
                    assert_eq!(req[10], 0);
                    if matches!(
                        addr,
                        ACPR | SPPR | FFCR | TER | TCR | 0xe004_0fc8 | 0xe000_0fb4
                    ) {
                        assert_ne!(self.regs[&DEMCR] & (1 << 24), 0)
                    }
                    if h[6] == 4 {
                        assert!(self.ops.contains(&1));
                        assert!(matches!(addr, DEMCR | DBG | ACPR | SPPR | FFCR | TER | TCR));
                        self.writes.push(addr);
                        self.regs.insert(addr, word(&req[12..]));
                        if case == "ack" && self.writes.len() == 4 {
                            h[1] = 5;
                            h[7] = 3
                        }
                    } else {
                        let value = match addr {
                            0xe004_2000 => {
                                if case == "wrong" {
                                    0x410
                                } else {
                                    0x414
                                }
                            }
                            0x1fff_f7e0 => 512,
                            0x1fff_f7e8 if case == "swap" => self.connections,
                            0x1fff_f7e8 => 1,
                            0xe000_ed00 => 0x411f_c231,
                            0xe004_0fc8 => 1 << 11,
                            0xe000_0fb4 if case == "locked" => 2,
                            0xe000_1000 if case == "shared" => 1,
                            0x4002_1004 if case == "drift" && self.sent > 0 => 1,
                            ACPR if case == "race" && self.sent > 0 => {
                                self.restore_reads += 1;
                                if self.restore_reads == 1 {
                                    8
                                } else {
                                    0x2008
                                }
                            }
                            ACPR if matches!(case, "conflict" | "multiple") && self.sent > 0 => 777,
                            0xe000_edf0 if case == "lost_reset" && self.sent > 0 => {
                                h[1] = 5;
                                h[7] = 7;
                                0
                            }
                            0xe000_edf0
                                if case == "reset_after_preview" && self.connections == 2 =>
                            {
                                1 << 25
                            }
                            0xe000_edf0 if case == "reset" && self.sent > 0 => 1 << 25,
                            _ => *self.regs.get(&addr).unwrap_or(&0),
                        };
                        body.extend(value.to_le_bytes())
                    }
                }
                (3, 0x11) => {
                    let op = req[0];
                    self.ops.push(op);
                    if (op == 1 && case == "reject") || (op == 5 && case == "multiple") {
                        h[1] = 5;
                        h[7] = 7;
                    } else if op == 6 {
                        assert_eq!(req, [6, 0, 0, 0, 0]);
                        body.extend([1, 6, 1, 1]);
                        for v in [
                            10000u32,
                            50000000,
                            8000000,
                            if case == "malformed" {
                                9000000
                            } else {
                                50000000
                            },
                        ] {
                            body.extend(v.to_le_bytes())
                        }
                    } else {
                        let rate = if case == "fast" { 50000000 } else { 8000000 };
                        if op == 1 {
                            assert_eq!(word(&req[1..]), rate)
                        }
                        let offset = self.sent;
                        let mut data = Vec::new();
                        match op {
                            0 | 1 | 5 => (),
                            2 if self.stopped => data.extend([1, b'K']),
                            2 if self.sent == 0 => {
                                if case != "fast" {
                                    assert_eq!(self.regs[&ACPR], 8);
                                    assert_eq!(self.regs[&TCR], 0x10001);
                                    assert_eq!(self.regs[&TER], 1);
                                    *self.regs.get_mut(&DBG).unwrap() |= 4;
                                }
                                data.extend([1, b'O'])
                            }
                            2 => (),
                            4 => self.stopped = true,
                            _ => panic!("unexpected op {op}"),
                        }
                        self.sent += data.len() as u32;
                        let state = if op == 0 && case == "busy" {
                            1
                        } else if op == 0 || op == 5 {
                            0
                        } else if self.stopped {
                            2
                        } else {
                            1
                        };
                        body.extend([
                            1,
                            op,
                            if op == 2 && case == "multiple" {
                                1
                            } else if op == 0 && case != "legacy" {
                                128
                            } else {
                                0
                            },
                            state,
                        ]);
                        let actual = if op == 0 {
                            50000000
                        } else if case == "badbaud" {
                            7000000
                        } else {
                            rate
                        };
                        for v in [42u32, actual, offset, if op == 4 { 2 } else { 0 }, 8192] {
                            body.extend(v.to_le_bytes())
                        }
                        body.extend(data)
                    }
                }
                other => panic!("unexpected {other:?}"),
            }
            h[4..6].copy_from_slice(&(body.len() as u16).to_le_bytes());
            let mut packet = h.to_vec();
            packet.extend(body);
            socket.write_all(&packet).unwrap();
        }
    }
}

fn exercise(case: &str) -> Probe {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let path =
        std::env::temp_dir().join(format!("swo-{}-{}-{case}", std::process::id(), addr.port()));
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_probex-cli"));
    cmd.args([
        "--daemon",
        "off",
        "--probe",
        &format!("tcp://{addr}"),
        "swo",
    ]);
    if case == "preview" {
        cmd.args([
            "preview",
            "--baud",
            "8000000",
            "--trace-clock-hz",
            "72000000",
        ]);
    } else if case == "caps" {
        cmd.arg("capabilities");
    } else {
        cmd.args([
            "capture",
            "--baud",
            match case {
                "fast" => "50000000",
                "hole" => "10000000",
                _ => "8000000",
            },
            "--duration-ms",
            "2",
            "--output",
        ])
        .arg(&path);
        if case != "fast" {
            cmd.args([
                "--configure-stm32f103ze",
                "--trace-clock-hz",
                "72000000",
                "--confirm-pb3",
            ]);
        }
    }
    let mut probe = Probe::default();
    probe.regs.extend([(DEMCR, 0), (FFCR, 2), (SPPR, 1)]);
    if case == "open" {
        probe.regs.insert(DEMCR, 1 << 24);
    }
    let output = std::thread::spawn(move || {
        let out = cmd.output().unwrap();
        TcpStream::connect(addr).unwrap();
        out
    });
    for socket in listener.incoming() {
        let socket = socket.unwrap();
        if socket.peek(&mut [0; 1]).unwrap() == 0 {
            break;
        }
        probe.serve(socket, case);
    }
    let output = output.join().unwrap();
    let ok = matches!(
        case,
        "normal" | "shared" | "fast" | "caps" | "preview" | "open" | "legacy"
    );
    assert_eq!(
        output.status.success(),
        ok,
        "{case} {:?} {}",
        probe.ops,
        String::from_utf8_lossy(&output.stderr)
    );
    if case == "multiple" {
        let stderr = String::from_utf8_lossy(&output.stderr);
        for message in ["data loss", "TPIU_ACPR", "release failed"] {
            assert!(stderr.contains(message), "{stderr}");
        }
    }
    if case == "preview" {
        let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(json["deferred"], true);
        assert_eq!(json["baud"]["divisor"], 9);
        assert_eq!(json["edits"][0]["name"], "DEMCR");
        assert!(json.get("identity").is_none());
    } else if case == "caps" {
        let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(json["rates"]["discrete_bauds"][0], 50000000);
    } else if ok {
        assert_eq!(std::fs::read(&path).unwrap(), b"\x01O\x01K");
        let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        if case != "fast" {
            assert_eq!(json["trace_retained"], case == "shared");
        }
    }
    if path.exists() {
        std::fs::remove_file(path).unwrap()
    }
    assert!(probe.ops.iter().filter(|&&op| op == 1).count() <= 1);
    if probe.ops.contains(&1) && case != "reject" {
        assert_eq!(
            probe.ops.last(),
            Some(&5),
            "{case} {:?} {}",
            probe.writes,
            String::from_utf8_lossy(&output.stderr)
        )
    }
    probe
}

#[test]
fn rates_and_passive_capture() {
    assert_eq!(exercise("caps").ops, [0, 6]);
    assert!(exercise("fast").writes.is_empty());
    for case in ["hole", "busy", "malformed", "wrong", "swap", "preview"] {
        let p = exercise(case);
        assert!(!p.ops.contains(&1));
        assert!(p.writes.is_empty())
    }
}
#[test]
fn configure_drain_and_restore() {
    let legacy = exercise("legacy");
    assert!(!legacy.ops.contains(&6));
    let open = exercise("open");
    assert!(!open.writes.contains(&DEMCR));
    for case in ["normal", "shared"] {
        let p = exercise(case);
        assert_eq!(p.regs[&DEMCR], if case == "shared" { 1 << 24 } else { 0 });
        assert_eq!(p.regs[&DBG], 4);
        for a in [TER, TCR, ACPR] {
            assert_eq!(p.regs[&a], 0)
        }
        assert_eq!(p.regs[&SPPR], 1);
        assert_eq!(p.regs[&FFCR], 2);
    }
}
#[test]
fn configuration_faults() {
    assert_eq!(exercise("multiple").ops.last(), Some(&5));
    let reset = exercise("reset_after_preview");
    assert!(reset.writes.is_empty() && !reset.ops.contains(&1));
    let rejected = exercise("reject");
    assert!(rejected.writes.is_empty());
    assert_eq!(rejected.ops.last(), Some(&1));
    let drift = exercise("drift");
    assert_eq!(drift.writes.len(), 14);
    assert_eq!(drift.regs[&DEMCR], 0);
    assert_eq!(exercise("lost_reset").writes.len(), 7);
    let race = exercise("race");
    assert_eq!(race.writes.iter().filter(|&&a| a == ACPR).count(), 1);
    assert_eq!(race.regs[&DBG], 4);
    assert_ne!(race.regs[&DEMCR], 0);
    let conflict = exercise("conflict");
    assert_eq!(conflict.writes.iter().filter(|&&a| a == ACPR).count(), 1);
    assert_ne!(conflict.regs[&DEMCR], 0);
    assert_eq!(conflict.regs[&DBG], 4);
    assert_eq!(conflict.sent, 4);
    assert!(exercise("badbaud").writes.is_empty());
    assert_eq!(exercise("locked").writes, [DEMCR, DEMCR]);
    assert_eq!(
        exercise("ack").writes,
        [DEMCR, DBG, ACPR, SPPR, SPPR, ACPR, DBG, DEMCR]
    );
    assert_eq!(
        exercise("reset").writes,
        [DEMCR, DBG, ACPR, SPPR, FFCR, TER, TCR]
    );
}
