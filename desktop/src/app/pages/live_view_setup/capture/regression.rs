// SPDX-License-Identifier: BSD-3-Clause
use super::*;
use crate::task_manager::{ProbeTaskManager, TaskKind};

fn var(address: u64, scalar: Scalar) -> Variable {
    Variable {
        name: format!("v{address:x}"),
        expression: false,
        location: Location {
            address,
            scalar,
            bit_offset: None,
            bit_width: None,
        },
    }
}

fn token() -> CancelToken {
    ProbeTaskManager::default()
        .begin_probe("watch", TaskKind::DirectWatch, "watch", true)
        .unwrap()
        .1
}

#[test]
fn coalesces_words_without_reordering_channels_or_wrapping() {
    let plan = CapturePlan::new(&[
        var(6, Scalar::U8),
        var(1, Scalar::I8),
        var(3, Scalar::U8),
        var(0, Scalar::U8),
    ])
    .unwrap();
    assert_eq!(
        plan.regions,
        [ArmPeriodicRegion {
            address: 0,
            bytes: 8
        }]
    );
    assert_eq!(
        plan.sample(0., &[9, 255, 0, 2, 0, 0, 4, 0]).values,
        vec![Some(4.), Some(-1.), Some(2.), Some(9.)]
    );
    assert!(CapturePlan::new(&[var(u32::MAX.into(), Scalar::U32)]).is_err());
    assert!(CapturePlan::new(&[var(u32::MAX.into(), Scalar::U8)]).is_ok());
}

#[test]
fn spikes_trigger_and_export_survive_decimation_and_a_later_append() {
    let vars = [var(0, Scalar::U64)];
    let mut rec = Recording::new(CapturePlan::new(&vars).unwrap()).unwrap();
    let mut batch = WatchBatch {
        timer_hz: 100_000,
        ..Default::default()
    };
    for i in 0..25_000 {
        batch.push(
            i,
            i.into(),
            &if i == 11_111 { u64::MAX } else { 0 }.to_le_bytes(),
        );
    }
    rec.append(0., &batch).unwrap();
    let update = rec.preview(0., &batch, 100_000, 10000.);
    assert!(update.preview.len() < SAMPLE_LIMIT);
    assert!(update
        .preview
        .iter()
        .any(|s| s.values == [Some(u64::MAX as f64)]));
    assert_eq!(update.preview.last().unwrap().time_ms, 249.99);
    let mut seen = 0;
    update
        .snapshot
        .trigger_rows(|_| {
            seen += 1;
            false
        })
        .unwrap();
    assert_eq!(seen, 25000);
    rec.append(250., &batch).unwrap();
    let mut csv = Vec::new();
    update.snapshot.csv(&vars, &mut csv).unwrap();
    let csv = String::from_utf8(csv).unwrap();
    assert_eq!(csv.lines().count(), 25_001);
    assert!(csv
        .lines()
        .nth(11112)
        .unwrap()
        .ends_with(",0,11111,11111,100000,0xffffffffffffffff"));
    assert_eq!(rec.count, 50_000);
}

#[test]
#[ignore = "requires PROBEX_WATCH_PROBE, PROBEX_WATCH_CLOCK and PROBEX_WATCH_RAM on a running RISC-V target"]
fn direct_watch_hil() {
    let env = |name| std::env::var(name).unwrap();
    let probe = env("PROBEX_WATCH_PROBE");
    let clock = env("PROBEX_WATCH_CLOCK").parse().unwrap();
    let base = u64::from_str_radix(&env("PROBEX_WATCH_RAM"), 16).unwrap();
    let runtime = crate::watch_test_runtime::hil_runtime();
    for (hz, words, mut bursts) in [(100, 1, 3), (1000, 1, 6), (25_000, 4, 5), (200_000, 1, 8)] {
        if hz > 5000 {
            bursts = std::env::var("PROBEX_WATCH_BATCHES")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(bursts);
        }
        let vars = (0..words)
            .map(|i| var(base + i * 4, Scalar::U32))
            .collect::<Vec<_>>();
        let config = CaptureConfig {
            runtime: runtime.clone(),
            probe: probe.clone(),
            wch_target: None,
            clock,
            core: 0,
            bypass_ir_bits: 0,
            link: Link::Riscv(TransportType::Jtag4Wire),
            method: Method::Firmware,
            hz,
            pico: false,
            window_ms: 10000.,
            plan: CapturePlan::new(&vars).unwrap(),
        };
        let cancel = token();
        let mut snapshot = None;
        let mut received = 0;
        let mut start = Instant::now();
        let mut baseline = 0;
        let mut last = 0.;
        let mut visible = VecDeque::new();
        let result = config.capture(cancel.clone(), |update| {
            let t0 = update.preview.first().unwrap().time_ms;
            let t1 = update.preview.last().unwrap().time_ms;
            if received > 0 {
                assert!(t0 > last);
            }
            last = t1;
            visible.extend(update.preview.iter().map(|row| row.time_ms));
            if visible.len() > SAMPLE_LIMIT {
                visible.drain(..visible.len() - SAMPLE_LIMIT);
            }
            if last >= 10000. {
                assert!(last - visible[0] >= 9999., "short display history");
            }
            received += 1;
            if received == 1 {
                start = Instant::now();
                baseline = update.snapshot.count;
            }
            if received >= bursts {
                cancel.request_cancel();
            }
            snapshot = Some(update.snapshot);
            Ok(())
        });
        let wall = start.elapsed().as_secs_f64();
        let rec = snapshot.unwrap_or_else(|| panic!("{probe} {hz} Hz: {result:?}"));
        let mut count = 0;
        let mut prev = None;
        let mut first_value = None;
        let mut min = f64::INFINITY;
        let mut max = 0f64;
        let mut intervals = 0;
        let mut duration = 0.;
        rec.visit(0, |_, time, _, row| {
            let index = u32::from_le_bytes(row[0..4].try_into().unwrap());
            if hz > 5000 {
                assert_eq!(index as u64, count);
            }
            if index > 0 {
                let step: f64 = time - prev.unwrap();
                min = min.min(step);
                max = max.max(step);
                intervals += 1;
                duration += step;
            }
            if count == 0 {
                first_value = Some(row[12..].to_vec());
            }
            prev = Some(time);
            count += 1;
            Ok(())
        })
        .unwrap();
        eprintln!("{probe} {clock} Hz {words}x{hz} bursts={received} rows={count} measured={:.2} Hz wall={:.1} Hz min/max us {:.3}/{:.3} first={first_value:?} {result:?}",intervals as f64*1000./duration,(count-baseline) as f64/wall,min*1000.,max*1000.);
        result.unwrap();
        assert_eq!(count, rec.count);
        assert!(received >= bursts);
        assert!((intervals as f64 * 1000. / duration / f64::from(hz) - 1.).abs() < 0.02);
        let mut csv = Vec::new();
        rec.csv(&vars, &mut csv).unwrap();
        assert_eq!(
            csv.iter().filter(|&&byte| byte == b'\n').count() as u64,
            1 + count
        );
    }
}

#[test]
fn legacy_arm_keeps_rate_and_delivers_the_inflight_stop_batch() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    for pico in [false, true] {
        let attempts = Arc::new(AtomicUsize::new(0));
        let count = attempts.clone();
        let cancel = token();
        let stop = cancel.clone();
        let runtime = RuntimeClient::with_responder(move |req, _| match req {
            IpcRequest::AttachArmSwd { .. } => IpcResponse::Json {
                value: serde_json::json!({"session":1,"clock_hz":25_000_000,"ack":1,"dpidr":1}),
            },
            IpcRequest::DaemonRpc { operation, .. } if operation == "watch_burst" => {
                count.fetch_add(1, Ordering::Relaxed);
                IpcResponse::Ok
            }
            IpcRequest::DaemonRpc { operation, payload } if operation == "arm_periodic_dump" => {
                assert_eq!(payload["period_us"], 10);
                stop.request_cancel();
                IpcResponse::Json {
                    value: serde_json::to_value(ArmPeriodicDumpResult {
                        timer_hz: 1_000_000,
                        sample_bytes: 4,
                        completed: 64,
                        frame_count: 1,
                        deadline_origin_cycles: None,
                        samples: (0..64)
                            .map(|i| probex_core::ArmPeriodicSample {
                                cycles: i * 10,
                                data: (i as u32).to_le_bytes().to_vec(),
                            })
                            .collect(),
                    })
                    .unwrap(),
                }
            }
            IpcRequest::Detach { .. } => IpcResponse::Ok,
            IpcRequest::DaemonRpc { operation, .. } if operation == "arm_dfp_capabilities" => {
                IpcResponse::Json {
                    value: serde_json::Value::Null,
                }
            }
            other => panic!("{other:?}"),
        });
        let config = CaptureConfig {
            runtime,
            probe: "old".into(),
            wch_target: None,
            clock: 25_000_000,
            core: 0,
            bypass_ir_bits: 0,
            link: Link::ArmSwd,
            method: Method::Firmware,
            hz: 100_000,
            pico,
            window_ms: 10000.,
            plan: CapturePlan::new(&[var(0, Scalar::U32)]).unwrap(),
        };
        let mut received = 0;
        config
            .capture(cancel, |update| {
                received = update.snapshot.count;
                Ok(())
            })
            .unwrap();
        assert_eq!(received, 64);
        assert_eq!(attempts.load(Ordering::Relaxed), usize::from(pico));
    }
}
