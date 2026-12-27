// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use crate::task_manager::CancelToken;
use probex_core::{ArmPeriodicDumpResult, ArmPeriodicRegion};
use probex_core::{RegionDumpRequest, RegionFrame, SampleRegion};
use probex_runtime::RuntimeClient;

use super::recording::{Recording, Update};
use probex_runtime::watch::{WatchBatch, WatchRequest};

#[derive(Clone)]
pub(super) struct CapturePlan {
    regions: Vec<ArmPeriodicRegion>,
    pub(super) decoders: Vec<(Location, usize)>,
}

impl CapturePlan {
    pub(super) fn new(variables: &[Variable]) -> Result<Self, String> {
        let mut spans = Vec::new();
        for v in variables {
            let (a, b) = v.location.words();
            if b <= a || b > u64::from(u32::MAX) + 1 {
                return Err(format!("{} lies outside the 32-bit address space", v.name));
            }
            spans.push((a, b));
        }
        if spans.is_empty() {
            return Err("Select a variable".into());
        }
        spans.sort_unstable();
        let mut merged: Vec<(u64, u64)> = Vec::new();
        for (a, b) in spans {
            if let Some(last) = merged.last_mut().filter(|last| a <= last.1) {
                last.1 = last.1.max(b);
            } else {
                merged.push((a, b));
            }
        }
        let regions = merged
            .iter()
            .map(|&(a, b)| ArmPeriodicRegion {
                address: a as u32,
                bytes: (b - a) as u16,
            })
            .collect();
        let decoders = variables
            .iter()
            .map(|v| {
                let mut offset = 0;
                for &(a, b) in &merged {
                    if v.location.address < b {
                        return (v.location, (offset + v.location.address - a) as usize);
                    }
                    offset += b - a;
                }
                unreachable!("location was included in the span list")
            })
            .collect();
        Ok(Self { regions, decoders })
    }

    pub(super) fn sample(&self, time_ms: f64, data: &[u8]) -> ViewSample {
        let values = self
            .decoders
            .iter()
            .map(|(location, offset)| {
                location
                    .decode(data.get(*offset..)?)
                    .filter(|value| value.is_finite())
            })
            .collect();
        ViewSample { time_ms, values }
    }

    pub(super) fn supports_rate(&self, hz: u32, pico: bool) -> bool {
        hz <= 5000
            || probex_runtime::watch::period_us(hz).is_some()
            || (pico
                && self.stride() == 16
                && (200_000..=300_000).contains(&hz)
                && hz.is_multiple_of(1000))
    }

    pub(super) fn stride(&self) -> usize {
        12 + self
            .regions
            .iter()
            .map(|r| usize::from(r.bytes))
            .sum::<usize>()
    }

    pub(super) fn timed<'a>(
        &self,
        mark: f64,
        hz: u32,
        bytes: &'a [u8],
    ) -> impl Iterator<Item = (f64, &'a [u8])> {
        let mut previous = None;
        let mut elapsed = 0u64;
        bytes.chunks_exact(self.stride()).map(move |row| {
            let cycles = u64::from_le_bytes(row[4..12].try_into().unwrap());
            if let Some(last) = previous.replace(cycles) {
                elapsed = elapsed.saturating_add(tick_delta(last, cycles));
            }
            (mark + elapsed as f64 * 1000. / f64::from(hz), row)
        })
    }

    fn batch(&self, dump: ArmPeriodicDumpResult) -> Result<WatchBatch, String> {
        let mut batch = WatchBatch {
            timer_hz: dump.timer_hz,
            ..Default::default()
        };
        for (i, row) in dump.samples.iter().enumerate() {
            if row.data.len() + 12 != self.stride() {
                return Err("Invalid ARM row width".into());
            }
            batch.push(i as u32, row.cycles, &row.data);
        }
        Ok(batch)
    }

    fn riscv_batch(&self, frames: &[RegionFrame]) -> Result<WatchBatch, String> {
        let mut batch = WatchBatch {
            timer_hz: frames.first().map_or(0, |frame| frame.probe_cpu_hz),
            ..Default::default()
        };
        for frame in frames {
            if frame.probe_cpu_hz != batch.timer_hz {
                return Err("RISC-V timer frequency changed during capture".into());
            }
            for (i, row) in frame.sets.iter().enumerate() {
                if row.bytes.len() + 12 != self.stride() {
                    return Err("Invalid RISC-V row width".into());
                }
                batch.push(frame.next_sample + i as u32, row.cycles, &row.bytes);
            }
        }
        Ok(batch)
    }
}

fn tick_delta(last: u64, next: u64) -> u64 {
    match (u32::try_from(last), u32::try_from(next)) {
        (Ok(a), Ok(b)) => u64::from(b.wrapping_sub(a)),
        _ => next.wrapping_sub(last),
    }
}

pub(super) struct CaptureConfig {
    pub(super) runtime: RuntimeClient,
    pub(super) probe: String,
    pub(super) wch_target: Option<probex_proto::WchTarget>,
    pub(super) clock: u32,
    pub(super) core: u32,
    pub(super) bypass_ir_bits: u8,
    pub(super) link: Link,
    pub(super) method: Method,
    pub(super) hz: u32,
    pub(super) pico: bool,
    pub(super) window_ms: f64,
    pub(super) plan: CapturePlan,
}

impl CaptureConfig {
    pub(super) fn capture(
        self,
        cancel: CancelToken,
        mut send: impl FnMut(Update) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut recording = Recording::new(self.plan.clone()).map_err(format_error)?;
        // Do not wait for painting, decoding or disk IO between commands.
        // Back pressure is bounded and never discards a completed burst.
        thread::scope(|scope| {
            let (tx, rx) = std::sync::mpsc::sync_channel(2);
            let worker = scope.spawn(|| self.acquire(cancel, tx));
            for (mark, batch) in rx {
                recording.append(mark, &batch).map_err(format_error)?;
                send(recording.preview(
                    mark,
                    &batch,
                    self.hz,
                    recording.window_ms(self.window_ms),
                ))?;
            }
            worker.join().map_err(|_| "Watch worker failed")?
        })
    }

    fn acquire(
        &self,
        cancel: CancelToken,
        tx: std::sync::mpsc::SyncSender<(f64, WatchBatch)>,
    ) -> Result<(), String> {
        cancel.check()?;
        let ap = if self.link.is_arm() {
            u8::try_from(self.core).map_err(|_| "Invalid MEM-AP")?
        } else {
            0
        };
        let link = self.link.target_link(ap, self.bypass_ir_bits, self.core);
        let target = self
            .runtime
            .open_target_checked(&self.probe, link, self.clock, self.wch_target)
            .map_err(format_error)?;
        let session = target.id();
        let clock = target.clock_hz();
        let riscv = matches!(self.link, Link::Riscv(_));
        let request = WatchRequest {
            session,
            clock_hz: clock,
            ap,
            regions: self.plan.regions.clone(),
            hz: self.hz,
        };
        let mut fast = self.method == Method::Firmware
            && if riscv {
                self.hz > 5000
            } else {
                self.pico && self.hz >= 2000
            };
        let started = Instant::now();
        let period = Duration::from_secs_f64(1. / f64::from(self.hz));
        let period_us = probex_runtime::watch::period_us(self.hz).unwrap_or(1_000_000 / self.hz);
        let result = (|| {
            if fast && riscv && !self.runtime.is_daemon() {
                let mut previous = None;
                let mut elapsed = 0u64;
                return self
                    .runtime
                    .stream_watch(request, move |batch| {
                        let first = u64::from_le_bytes(batch.rows[4..12].try_into().unwrap());
                        if let Some(last) = previous.replace(first) {
                            elapsed = elapsed.saturating_add(tick_delta(last, first));
                        }
                        let mark = elapsed as f64 * 1000. / f64::from(batch.timer_hz);
                        tx.send((mark, batch)).map_err(|_| {
                            probex_core::ProberError::Protocol("Recording stopped".into())
                        })?;
                        Ok(!cancel.is_cancelled())
                    })
                    .map_err(format_error);
            }

            let mut next = Duration::ZERO;
            let mut next_timestamp = 0f64;
            while !cancel.is_cancelled() {
                let elapsed = started.elapsed();
                if elapsed < next {
                    thread::park_timeout((next - elapsed).min(Duration::from_millis(10)));
                    continue;
                }
                let mark = (elapsed.as_secs_f64() * 1000.).max(next_timestamp);
                let mut batch = if fast {
                    if let Some(batch) = self.runtime.watch_burst(&request).map_err(format_error)? {
                        batch
                    } else {
                        fast = false;
                        continue;
                    }
                } else if self.method == Method::Firmware {
                    if !self.plan.supports_rate(self.hz, false) {
                        return Err("Unsupported sampling rate for this probe, clock or channel layout. Lower the rate.".into());
                    }
                    let count = (150_000 / period_us).clamp(1, 64) as u16;
                    if riscv {
                        let regions = self
                            .plan
                            .regions
                            .iter()
                            .map(|r| SampleRegion {
                                address: r.address.into(),
                                length: r.bytes.into(),
                                access_size: 4,
                            })
                            .collect();
                        let frames = self
                            .runtime
                            .sample_regions(
                                session,
                                RegionDumpRequest {
                                    regions,
                                    period_us,
                                    sample_count: count.into(),
                                    samples_per_frame: 0,
                                },
                            )
                            .map_err(format_error)?;
                        self.plan.riscv_batch(&frames)?
                    } else {
                        let dump = self
                            .runtime
                            .arm_periodic_dump(
                                session,
                                clock,
                                ap,
                                self.plan.regions.clone(),
                                count,
                                period_us,
                            )
                            .map_err(format_error)?;
                        self.plan.batch(dump)?
                    }
                } else {
                    let mut data = Vec::new();
                    for region in &self.plan.regions {
                        cancel.check()?;
                        data.extend(
                            target
                                .read_memory(region.address, region.bytes.into())
                                .map_err(format_error)?,
                        );
                    }
                    let mut batch = WatchBatch {
                        timer_hz: 1_000_000,
                        ..Default::default()
                    };
                    batch.push(0, elapsed.as_micros() as u64, &data);
                    batch
                };
                if batch.timer_hz == 0
                    || batch.rows.is_empty()
                    || batch.rows.len() % self.plan.stride() != 0
                {
                    return Err("Invalid or empty watch burst".into());
                }
                let count = batch.rows.len() / self.plan.stride();
                // Hardware already paces a finite stream. Avoid a second host
                // delay when the probe's actual grid differs from nominal.
                if !fast {
                    next = elapsed + period * count as u32;
                }
                // Finite bursts span well under one 32-bit clock wrap.
                let mut rows = batch.rows.chunks_exact(self.plan.stride());
                let tick = |row: &[u8]| u64::from_le_bytes(row[4..12].try_into().unwrap());
                let first = tick(rows.next().unwrap());
                let last = rows.next_back().map_or(first, tick);
                next_timestamp = mark
                    + tick_delta(first, last) as f64 * 1000. / f64::from(batch.timer_hz)
                    + period.as_secs_f64() * 1000.;
                let error = batch.error.take();
                tx.send((mark, batch)).map_err(format_error)?;
                if let Some(error) = error {
                    return Err(error);
                }
            }
            Ok(())
        })();
        let release = target.finish().map_err(format_error);
        result.and(release)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task_manager::TaskKind;
    use probex_core::ArmPeriodicSample;

    #[test]
    fn riscv_region_dump_samples_decode_and_handle_cycle_wraparound() {
        use probex_core::RegionSet;
        let plan = CapturePlan::new(&[Variable {
            name: "test".into(),
            expression: false,
            location: Location {
                address: 0x80000000,
                scalar: Scalar::U32,
                bit_offset: None,
                bit_width: None,
            },
        }])
        .unwrap();
        let frames = [RegionFrame {
            sequence: 1,
            next_sample: 2,
            probe_cpu_hz: 1000,
            region_count: 1,
            late: false,
            sample_bytes: 4,
            sets: vec![
                RegionSet {
                    cycles: u64::from(u32::MAX),
                    bytes: 3u32.to_le_bytes().to_vec(),
                },
                RegionSet {
                    cycles: 1,
                    bytes: 9u32.to_le_bytes().to_vec(),
                },
            ],
        }];
        let batch = plan.riscv_batch(&frames).unwrap();
        let samples = Recording::new(plan)
            .unwrap()
            .preview(5., &batch, 100, 1000.)
            .preview;
        assert_eq!(
            samples[1],
            ViewSample {
                time_ms: 7.,
                values: vec![Some(9.)]
            }
        );
    }

    #[test]
    fn immediately_returned_firmware_batches_still_observe_the_selected_rate() {
        let variable = Variable {
            name: "value".into(),
            expression: false,
            location: Location {
                address: 0,
                scalar: Scalar::U32,
                bit_offset: None,
                bit_width: None,
            },
        };
        let runtime = RuntimeClient::with_responder(|req, _| match req {
            IpcRequest::Attach { config, .. } => IpcResponse::Opened {
                opened: probex_proto::SessionOpened {
                    wch: None,
                    session: probex_proto::SessionId(1),
                    transport: config.transport.0,
                    clock_hz: config.clock_hz,
                },
            },
            IpcRequest::DaemonRpc { operation, .. } if operation == "sample_regions" => {
                IpcResponse::Json {
                    value: serde_json::to_value(vec![RegionFrame {
                        sequence: 0,
                        next_sample: 1,
                        probe_cpu_hz: 1000,
                        region_count: 1,
                        late: false,
                        sample_bytes: 4,
                        sets: vec![probex_core::RegionSet {
                            cycles: 0,
                            bytes: vec![0; 4],
                        }],
                    }])
                    .unwrap(),
                }
            }
            IpcRequest::Detach { .. } => IpcResponse::Ok,
            req => panic!("Unexpected request {req:?}"),
        });
        let config = CaptureConfig {
            bypass_ir_bits: 0,
            runtime,
            probe: "test".into(),
            wch_target: None,
            clock: 1_000_000,
            core: 0,
            link: Link::Riscv(TransportType::Jtag4Wire),
            method: Method::Firmware,
            hz: 4,
            pico: false,
            window_ms: 1000.,
            plan: CapturePlan::new(&[variable]).unwrap(),
        };
        let (_, cancel) = crate::task_manager::ProbeTaskManager::default()
            .begin_probe("test", TaskKind::DirectWatch, "test", true)
            .unwrap();
        let start = Instant::now();
        let mut marks = Vec::new();
        config
            .capture(cancel.clone(), |samples| {
                marks.push(samples.preview[0].time_ms);
                if marks.len() == 2 {
                    cancel.request_cancel();
                }
                Ok(())
            })
            .unwrap();
        assert!(marks[1] - marks[0] >= 250.);
        assert!(start.elapsed() >= Duration::from_millis(250));
    }

    #[test]
    fn converts_timestamped_periodic_samples_and_exports_csv() {
        let variables = [Variable {
            name: "a,\"b".into(),
            expression: false,
            location: Location {
                address: 0x2000_0001,
                scalar: Scalar::U8,
                bit_offset: None,
                bit_width: None,
            },
        }];
        let plan = CapturePlan::new(&variables).unwrap();
        let batch = plan
            .batch(ArmPeriodicDumpResult {
                timer_hz: 1000,
                sample_bytes: 4,
                completed: 2,
                frame_count: 1,
                deadline_origin_cycles: None,
                samples: vec![
                    ArmPeriodicSample {
                        cycles: 4,
                        data: vec![0, 7, 0, 0],
                    },
                    ArmPeriodicSample {
                        cycles: 6,
                        data: vec![0, 9, 0, 0],
                    },
                ],
            })
            .unwrap();
        let mut recording = Recording::new(plan).unwrap();
        recording.append(3., &batch).unwrap();
        let samples = recording.preview(3., &batch, 100, 1000.).preview;
        assert_eq!(
            samples[1],
            ViewSample {
                time_ms: 5.,
                values: vec![Some(9.)]
            }
        );
        let mut csv = Vec::new();
        recording.csv(&variables, &mut csv).unwrap();
        assert_eq!(String::from_utf8(csv).unwrap(),
            "time_ms,\"a,\"\"b\",burst,index,cycles,timer_hz,raw_le_hex\n3.000000,7,0,0,4,1000,0x00070000\n5.000000,9,0,1,6,1000,0x00090000\n");
    }
}

#[cfg(test)]
mod regression;

#[cfg(test)]
mod replay;
