// SPDX-License-Identifier: BSD-3-Clause

use super::capture::{CaptureConfig, CapturePlan};
use super::*;
use crate::task_manager::TaskKind;

pub(crate) enum WatchEvent {
    Samples(u64, Option<Vec<Variable>>, recording::Update),
    Done(u64, Result<(), String>),
}

impl App {
    pub(super) fn start_watch(&mut self) {
        let method = self.direct_watch.method;
        let pico = self
            .hardware
            .as_ref()
            .and_then(|h| h.build.as_ref())
            .is_some_and(|build| matches!(build.profile_name, "pico1" | "pico2"));
        let riscv = self.watch_riscv();
        let (link, rate, core, bypass_ir_bits) = if riscv {
            let link = self
                .gdb_link
                .filter(|link| matches!(link, Link::Riscv(_)))
                .unwrap_or(Link::Riscv(TransportType::Jtag4Wire));
            let clock = if self.gdb_link == Some(link) {
                self.gdb_hz
            } else {
                self.hpm_clock
            };
            (
                link,
                clock,
                self.direct_watch
                    .hart
                    .or(self.gdb_hart)
                    .unwrap_or(self.hpm_hart),
                0,
            )
        } else {
            let configured = self.gdb_link.filter(|link| link.is_arm());
            let link = configured.unwrap_or(if self.cortex.jtag {
                Link::ArmJtag
            } else {
                Link::ArmSwd
            });
            if method == Method::Firmware && link == Link::ArmJtag && !pico {
                self.direct_watch.firmware_error = true;
                self.error = Some(
                    self.prefs
                        .language
                        .t(
                            "Choose host polling to sample over Arm JTAG.",
                            "请切换到主机轮询以使用 Arm JTAG 采样。",
                        )
                        .into(),
                );
                return;
            }
            let arm = if configured.is_some() {
                &self.gdb_arm
            } else {
                &self.cortex
            };
            if (link == Link::ArmSwd && !arm.swd_targets.trim().is_empty())
                || (link == Link::ArmJtag && !arm.jtag_ir.trim().is_empty())
            {
                self.error = Some(self.prefs.language.t(
                    "Direct Watch does not support an explicit SWD TARGETSEL map or JTAG TAP chain.",
                    "本地实时采样暂不支持指定 SWD TARGETSEL 映射或完整 JTAG TAP 链。").into());
                return;
            }
            (
                link,
                if configured.is_some() {
                    self.gdb_hz
                } else {
                    arm.clock_hz
                },
                u32::from(self.direct_watch.ap.unwrap_or(arm.ap)),
                arm.bypass_ir_bits,
            )
        };
        let Some(clock) = self
            .hardware
            .as_ref()
            .and_then(|hardware| link.selected_clock(rate, link.clocks(&hardware.support)))
        else {
            self.error = Some(
                self.prefs
                    .language
                    .t(
                        "Select a probe with a supported debug interface.",
                        "请选择支持该调试接口的探针。",
                    )
                    .into(),
            );
            return;
        };
        let variables = self.direct_watch.variables.clone();
        let plan = match CapturePlan::new(&variables) {
            Ok(plan) => plan,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        if !plan.supports_rate(self.direct_watch.effective_hz(), pico && !riscv) {
            self.error=Some(self.prefs.language.t(
                "Select a whole-microsecond period, e.g. 25,000 or 100,000 Hz. Above 200 kHz a Pico probe needs a single aligned word and a whole kHz rate.",
                "请选用周期为整数微秒的频率，例如 25,000 或 100,000 Hz。超过 200 kHz 需使用 Pico 探针，仅读取一个对齐字，频率为整 kHz。"
            ).into());
            return;
        }
        let Some((task, cancel)) =
            self.begin_probe_task(TaskKind::DirectWatch, "Direct Watch", true)
        else {
            return;
        };
        let config = CaptureConfig {
            runtime: self.jtag_runtime(&self.gdb_target, &cancel),
            probe: self.selected.clone(),
            wch_target: self
                .gdb_board()
                .as_deref()
                .and_then(probex_proto::WchTarget::from_board),
            clock,
            core,
            bypass_ir_bits,
            link,
            method,
            hz: self.direct_watch.effective_hz(),
            pico,
            window_ms: self.direct_watch.window_ms,
            plan,
        };
        self.direct_watch.task = Some(task);
        self.direct_watch.firmware_error = false;

        self.direct_watch.trigger.reset();
        self.direct_watch.trigger.channel = self
            .direct_watch
            .trigger
            .channel
            .min(variables.len().saturating_sub(1));
        self.direct_watch.paused_at = None;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = crate::task_manager::run_worker(|| {
                let mut first = Some(variables);
                config.capture(cancel, |samples| {
                    tx.send(Message::Watch(WatchEvent::Samples(
                        task,
                        first.take(),
                        samples,
                    )))
                    .map_err(format_error)
                })
            });
            let _ = tx.send(Message::Watch(WatchEvent::Done(task, result)));
        });
    }

    pub(crate) fn handle_watch_event(&mut self, event: WatchEvent) {
        match event {
            WatchEvent::Samples(task, variables, samples)
                if self.direct_watch.task == Some(task) =>
            {
                let watch = &mut self.direct_watch;
                // Keep the previous export available if a new start fails.
                if let Some(variables) = variables {
                    watch.recorded = variables;
                    watch.samples.clear();
                }
                watch.recording = Some(samples.snapshot.clone());
                if watch.trigger.armed() {
                    if let Err(error) = samples
                        .snapshot
                        .trigger_rows(|sample| watch.trigger.push(&mut watch.samples, sample))
                    {
                        self.error = Some(format_error(error));
                        self.cancel_probe_task(task);
                        return;
                    }
                    if watch.trigger.frozen {
                        watch.paused_at = watch.samples.back().map(|sample| sample.time_ms);
                        self.cancel_probe_task(task);
                    }
                } else if !watch.trigger.frozen {
                    for sample in samples.preview {
                        watch.trigger.push(&mut watch.samples, sample);
                    }
                }
            }
            WatchEvent::Done(task, result) => {
                self.finish_task(
                    Some(task),
                    result.as_ref().map(|_| ()).map_err(Clone::clone),
                );
                if self.direct_watch.task == Some(task) {
                    self.direct_watch.task = None;
                    if let Err(error) = result {
                        if error != "Operation cancelled"
                            || !self.mission.tasks.history().last().is_some_and(|task| {
                                task.state == crate::task_manager::TaskState::Cancelled
                            })
                        {
                            self.direct_watch.firmware_error =
                                self.direct_watch.method == Method::Firmware;
                            self.error = Some(error);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
pub(crate) fn test_riscv_capture(
    app: &mut App,
    runtime: impl FnOnce(crate::task_manager::CancelToken) -> probex_runtime::RuntimeClient,
) {
    let variables = [Variable {
        name: "sample".into(),
        expression: false,
        location: Location {
            address: 0x8000_0000,
            scalar: Scalar::U32,
            bit_offset: None,
            bit_width: None,
        },
    }];
    app.direct_watch.recorded = variables.to_vec();
    let (id, cancel) = app
        .mission
        .tasks
        .begin_probe("test", TaskKind::DirectWatch, "Direct Watch", true)
        .unwrap();
    app.direct_watch.task = Some(id);
    let config = CaptureConfig {
        runtime: runtime(cancel.clone()),
        probe: "test".into(),
        wch_target: None,
        clock: 1_000_000,
        core: 1,
        bypass_ir_bits: 0,
        link: Link::Riscv(TransportType::Cjtag2WireOscan1),
        method: Method::Firmware,
        hz: 1000,
        pico: false,
        window_ms: 1000.,
        plan: CapturePlan::new(&variables).unwrap(),
    };
    let result = config.capture(cancel, |samples| {
        app.handle_watch_event(WatchEvent::Samples(id, None, samples));
        Ok(())
    });
    app.handle_watch_event(WatchEvent::Done(id, result));
}
