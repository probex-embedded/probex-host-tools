// SPDX-License-Identifier: BSD-3-Clause
use super::*;

fn replay(
    pico2: bool,
    frames: Vec<Vec<u8>>,
    hz: u32,
    bytes: u16,
) -> Result<Option<WatchBatch>, String> {
    let (mut client, id, clock_hz) = crate::watch_test_runtime::pico_session(pico2, frames);
    let result = client
        .watch_burst(&WatchRequest {
            session: id,
            clock_hz,
            ap: 2,
            regions: vec![ArmPeriodicRegion {
                address: 0x20000000,
                bytes,
            }],
            hz,
        })
        .map_err(format_error);
    client.detach(id, false).unwrap();
    result
}

fn terminal(n: u32, lanes: u32, interval: u32) -> Vec<u8> {
    let mut frame = vec![16, 0];
    for value in [n, 0, 0, 0, lanes, 0, interval] {
        frame.extend(value.to_le_bytes());
    }
    frame
}

fn grid(first: u32, interval: u32) -> Vec<u8> {
    let mut frame = vec![16, 0];
    frame.extend(first.to_le_bytes());
    let mut raw = first.to_le_bytes().to_vec();
    let tick = |i: u32| (0xfffffe + i * interval) & 0xffffff;
    frame.extend(tick(first).to_le_bytes());
    frame.extend((interval as u16).to_le_bytes());
    frame.extend([0, 4, 0]);
    frame.extend(first.to_le_bytes());
    for index in first..first + 256 {
        raw.extend(tick(index).to_le_bytes());
        raw.extend(first.to_le_bytes());
    }
    frame.extend(crc32fast::hash(&raw).to_le_bytes());
    frame
}

#[test]
fn pico_profiles_replay_full_grid_with_wrapping_ticks() {
    for (pico2, interval) in [(false, 417), (true, 500)] {
        let n = 300_000 / 4 / 256 * 256;
        let mut frames = (0..n)
            .step_by(256)
            .map(|i| grid(i, interval))
            .collect::<Vec<_>>();
        frames.push(terminal(n, 1, interval));
        let batch = replay(pico2, frames, 300_000, 4).unwrap().unwrap();
        assert_eq!(batch.error, None);
        assert_eq!(batch.rows.len(), n as usize * 16);
        for (i, row) in batch.rows.as_chunks::<16>().0.iter().enumerate() {
            assert_eq!(row[..4], (i as u32).to_le_bytes());
            assert_eq!(
                row[4..12],
                (0xfffffe + i as u64 * u64::from(interval)).to_le_bytes()
            );
            assert_eq!(row[12..], ((i as u32 / 256) * 256).to_le_bytes());
        }
    }
}

#[test]
fn old_firmware_refuses_before_output_but_partial_capture_is_never_retried() {
    let refusal = vec![16, probex_core::FirmwareStatus::UnsupportedOpcode as u8];
    assert!(replay(false, vec![refusal.clone()], 300_000, 4)
        .unwrap()
        .is_none());
    let batch = replay(false, vec![grid(0, 417), refusal], 300_000, 4)
        .unwrap()
        .unwrap();
    assert!(batch.error.is_some());
    assert_eq!(batch.rows.len(), 256 * 16);
    let mut bad = grid(0, 417);
    bad[15] ^= 1;
    assert!(replay(false, vec![bad], 300_000, 4).is_err());
}

#[test]
fn four_lane_region_uses_whole_64_row_blocks() {
    let n = 25_000u32 / 4 / 64 * 64;
    let mut frames = Vec::new();
    for first in (0..n).step_by(64) {
        let mut body = first.to_le_bytes().to_vec();
        for i in first..first + 64 {
            body.extend(((i * 5000) & 0xffffff).to_le_bytes());
        }
        for i in first * 4..(first + 64) * 4 {
            body.extend(i.to_le_bytes());
        }
        let mut frame = vec![16, 0];
        frame.extend_from_slice(&body);
        frame.extend(crc32fast::hash(&body).to_le_bytes());
        frames.push(frame);
    }
    frames.push(terminal(n, 4, 5000));
    let batch = replay(false, frames, 25000, 16).unwrap().unwrap();
    assert_eq!(batch.error, None);
    assert_eq!(batch.rows.len(), n as usize * 28);
    for (i, row) in batch.rows.as_chunks::<28>().0.iter().enumerate() {
        assert_eq!(row[4..12], (i as u64 * 5000).to_le_bytes());
        for j in 0..4 {
            assert_eq!(
                row[12 + 4 * j..16 + 4 * j],
                ((4 * i + j) as u32).to_le_bytes()
            );
        }
    }
}

#[test]
#[ignore = "run desktop/tools/replay_watch.py with a ProbeX firmware checkout"]
fn firmware_corpus() {
    for (name, pico2, mhz) in [("rp2040", false, 125), ("rp2350", true, 150)] {
        for mode in 0..10 {
            let (hz, interval, lanes, block) = match mode {
                0..=4 => (300000, (mhz * 1000 + 150) / 300, 1, 256),
                5 => (125000, mhz * 8, 1, 256),
                6 => (25000, mhz * 40, 4, 64),
                _ => (100000, mhz * 10, 4, 256),
            };
            let n = hz / 4 / block * block;
            let raw = std::fs::read(format!(
                "{}/{name}-watch-{mode}.bin",
                std::env::var("PROBEX_WATCH_CORPUS").unwrap()
            ))
            .unwrap();
            let mut s = &raw[..];
            let mut frames = vec![];
            while !s.is_empty() {
                let len = u32::from_le_bytes(s[..4].try_into().unwrap()) as usize;
                frames.push(s[4..4 + len].to_vec());
                s = &s[4 + len..];
            }
            frames.push(terminal(n, lanes, interval));
            let start = Instant::now();
            let batch = replay(pico2, frames, hz, (4 * lanes) as u16)
                .unwrap()
                .unwrap();
            assert_eq!(batch.error, None);
            let vars = (0..lanes)
                .map(|j| Variable {
                    name: j.to_string(),
                    expression: false,
                    location: Location {
                        address: 0x20000000 + 4 * j as u64,
                        scalar: Scalar::U32,
                        bit_offset: None,
                        bit_width: None,
                    },
                })
                .collect::<Vec<_>>();
            let mut rec = Recording::new(CapturePlan::new(&vars).unwrap()).unwrap();
            rec.append(0., &batch).unwrap();
            let update = rec.preview(0., &batch, hz, 10000.);
            assert_eq!(update.snapshot.count, n as u64);
            let elapsed = start.elapsed();
            let mut csv = Vec::new();
            rec.csv(&vars, &mut csv).unwrap();
            let mut read = 0;
            for (k, line) in std::str::from_utf8(&csv)
                .unwrap()
                .lines()
                .skip(1)
                .enumerate()
            {
                let i = k as u32 % block;
                let mut words = String::from("0x");
                for j in 0..lanes {
                    let value = match mode {
                        0 => 0xfedcba98,
                        1 => i * 10 + if i == 20 { 40000 } else { 0 },
                        2 => {
                            if i == 128 {
                                127
                            } else {
                                i
                            }
                        }
                        3 => {
                            if i % 2 == 1 {
                                0x7fffffff
                            } else {
                                0x80000000
                            }
                        }
                        4 | 5 => i.wrapping_mul(0x83de19bd),
                        _ => k as u32 * 4 + j,
                    };
                    words.push_str(&format!("{:08x}", value.swap_bytes()));
                }
                let tick = 0xfffffe
                    + k as u32 * interval
                    + match mode {
                        0..=6 if i >= 40 => 33,
                        8 if i % 2 == 1 => 24,
                        9 if i % 2 == 1 => 222,
                        _ => 0,
                    };
                assert!(
                    line.ends_with(&format!(",{k},{tick},{},{words}", mhz * 1000000)),
                    "{name} {mode} {k} {line} expected {tick} {words}"
                );
                read += 1;
            }
            assert_eq!(read, n);
            eprintln!("{name} mode={mode} {lanes}x{hz} {n} rows elapsed={elapsed:?}");
        }
    }
}
