// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;
use crate::{app::async_ops::Operation, task_manager::TaskKind};

const UF2_BOOTLOADER: u8 = 2;

impl App {
    pub(crate) fn poll_vtref_if_due(&mut self) {
        if self.page != Page::Debugger
            || self.next_vtref > Instant::now()
            || self.selected.is_empty()
            || self.busy()
            || self.pending
            || self.async_ops.in_flight(Operation::VoltageRead)
            || !self
                .hardware
                .as_ref()
                .and_then(|hardware| hardware.electrical.as_ref())
                .is_some_and(|capabilities| capabilities.supports_status_read)
        {
            return;
        }
        self.next_vtref = Instant::now() + Duration::from_secs(2);
        let runtime = self.runtime.clone();
        let probe = self.selected.clone();
        let revision = self.probe_selection_revision;
        let read_led = self
            .hardware
            .as_ref()
            .is_some_and(|hardware| hardware.led_state.is_some());
        self.run_async(
            Operation::VoltageRead,
            move || {
                let voltage = runtime.electrical_status(&probe).map_err(format_error)?;
                let led = if read_led {
                    runtime.status_led_state(&probe).ok().flatten()
                } else {
                    None
                };
                Ok((voltage, led))
            },
            move |app, result| {
                if app.probe_selection_revision == revision && !app.busy() && !app.pending {
                    if let (Some(hardware), Ok((voltage, led))) = (app.hardware.as_mut(), result) {
                        hardware.voltage = Some(voltage);
                        if led.is_some() {
                            hardware.led_state = led;
                        }
                    }
                }
            },
        );
    }

    pub(crate) fn probe_maintenance(
        &mut self,
        ui: &mut egui::Ui,
        target_bottom: Option<f32>,
    ) -> f32 {
        let l = self.prefs.language;
        let idle = !self.busy() && !self.pending;
        kit::card_to_bottom(ui, l.t("Probe maintenance", "探针运维"), target_bottom, |ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            ui.spacing_mut().button_padding.x = 7.;
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(idle, egui::Button::new(l.t("USB Diagnostics", "USB 诊断")))
                    .clicked()
                {
                    self.read_usb_diagnostics();
                }
                if ui
                    .add_enabled(
                        !self.async_ops.in_flight(Operation::DiagnosticExport),
                        egui::Button::new(l.t("Export diagnostics…", "导出诊断包…")),
                    )
                    .on_hover_text(l.t(
                        "Save sanitized probe firmware, capabilities, USB counters and recent history as JSON.",
                        "将脱敏后的探针固件、能力、USB 计数器和最近操作记录导出为 JSON。",
                    ))
                    .clicked()
                {
                    self.export_diagnostics();
                }
                if ui
                    .add_enabled(
                        idle && !self.selected.starts_with("tcp://"),
                        kit::soft_warning_button(
                            ui,
                            l.t("Enter UF2 Bootloader…", "进入 UF2 Bootloader…"),
                        ),
                    )
                    .on_disabled_hover_text(l.t(
                        "UF2 requires an idle USB probe.",
                        "请通过 USB 连接空闲探针后进入 UF2。",
                    ))
                    .clicked()
                {
                    self.bootloader_confirmation = Some(self.selected.clone());
                }
            });
            self.swo_panel(ui, idle);
            if let Some((_, diagnostics)) = self
                .usb_diagnostics
                .as_ref()
                .filter(|(probe, _)| probe == &self.selected)
            {
                egui::Grid::new("usb-diagnostics")
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong(l.t("USB counter", "USB 计数器"));
                        ui.strong(l.t("Probe protocol", "探针协议"));
                        ui.strong("CDC");
                        ui.end_row();
                        for (label, vendor, cdc) in [
                            (
                                l.t("OUT transfer retries", "OUT 传输重试"),
                                diagnostics.vendor_out_retries,
                                diagnostics.cdc_out_retries,
                            ),
                            (
                                l.t("Zero-length packet retries", "零长度包重试"),
                                diagnostics.vendor_zlp_retries,
                                diagnostics.cdc_zlp_retries,
                            ),
                            (
                                l.t("Transmit watchdogs", "发送看门狗"),
                                diagnostics.vendor_tx_watchdogs,
                                diagnostics.cdc_tx_watchdogs,
                            ),
                        ] {
                            ui.label(label);
                            ui.monospace(vendor.to_string());
                            ui.monospace(cdc.to_string());
                            ui.end_row();
                        }
                    });
                if let Some(uptime) = diagnostics.uptime_ms {
                    ui.label(format!(
                        "{} {:.1} s",
                        l.t("Uptime", "运行时间"),
                        f64::from(uptime) / 1000.
                    ));
                }
            }
        })
        .1
    }

    fn read_usb_diagnostics(&mut self) {
        let Some(task) = self.begin_task(TaskKind::ProbeMaintenance, "USB diagnostics", false)
        else {
            return;
        };
        let runtime = self.runtime.clone();
        let probe = self.selected.clone();
        let requested = probe.clone();
        self.run_async(
            Operation::ProbeMaintenance,
            move || runtime.usb_diagnostics(&probe).map_err(format_error),
            move |app, result| {
                app.finish_task(
                    Some(task),
                    result.as_ref().map(|_| ()).map_err(Clone::clone),
                );
                match result {
                    Ok(diagnostics) => app.usb_diagnostics = Some((requested, diagnostics)),
                    Err(error) => app.error = Some(error),
                }
            },
        );
    }

    pub(crate) fn bootloader_modal(&mut self, ctx: &egui::Context) {
        let Some(probe) = self.bootloader_confirmation.clone() else {
            return;
        };
        let l = self.prefs.language;
        let mut confirm = false;
        let mut cancel = false;
        kit::window_modal(ctx, "uf2-bootloader").show(ctx, |ui| {
            ui.set_max_width(435.);
            ui.heading(l.t("Reboot probe into UF2?", "将探针重启到 UF2 模式？"));
            ui.strong(&probe);
            ui.label(l.t(
                "The probe will disconnect from the debugger and reappear in its UF2 firmware-update mode if supported.",
                "探针将断开当前调试连接。支持 UF2 的探针随后会进入固件更新模式。",
            ));
            ui.horizontal(|ui| {
                confirm = ui.add(kit::warning_button(ui, l.t("Enter UF2 Bootloader", "进入 UF2 Bootloader"))).clicked();
                cancel = ui.button(l.t("Cancel", "取消")).clicked();
            });
        });
        if cancel || confirm || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.bootloader_confirmation = None;
        }
        if !confirm || self.selected != probe {
            return;
        }
        let Some(task) = self.begin_task(TaskKind::ProbeMaintenance, "Enter UF2 Bootloader", false)
        else {
            return;
        };
        let runtime = self.runtime.clone();
        let requested = probe.clone();
        self.run_async(
            Operation::ProbeMaintenance,
            move || {
                runtime
                    .enter_bootloader(&probe, UF2_BOOTLOADER)
                    .map_err(format_error)
            },
            move |app, result| {
                app.finish_task(Some(task), result.clone());
                match result {
                    Ok(()) => {
                        app.probe_disappeared(&requested);
                        app.refresh();
                        app.note = l
                            .t(
                                "Probe is entering its UF2 bootloader.",
                                "探针正在进入 UF2 Bootloader。",
                            )
                            .into();
                    }
                    Err(error) => app.error = Some(error),
                }
            },
        );
    }
}

#[derive(Clone, Default)]
struct SwoForm {
    auto: bool,
    clock: u32,
    approval: Option<probex_runtime::SwoPreview>,
    confirmed: bool,
    baud: u32,
    duration_ms: u64,
    report: String,
    stop: Option<crate::task_manager::CancelToken>,
}

impl SwoForm {
    // Persist consumption before the file dialog, path validation or task
    // reservation can return early. A failed attempt needs a fresh preview.
    fn consume_approval(
        &mut self,
        ctx: &egui::Context,
        key: egui::Id,
    ) -> Option<probex_runtime::SwoPreview> {
        let confirmed = std::mem::take(&mut self.confirmed);
        let approval = self.approval.take();
        self.report.clear();
        ctx.data_mut(|data| data.insert_temp(key, self.clone()));
        approval.filter(|_| self.auto && confirmed)
    }
}

#[test]
fn cancelling_the_file_dialog_cannot_reuse_pb3_consent() {
    let ctx = egui::Context::default();
    let key = egui::Id::new("test SWO");
    let mut form = SwoForm {
        auto: true,
        confirmed: true,
        report: "old preview".into(),
        ..Default::default()
    };
    ctx.data_mut(|data| data.insert_temp(key, form.clone()));
    form.consume_approval(&ctx, key);
    let cached = ctx.data(|data| data.get_temp::<SwoForm>(key)).unwrap();
    assert!(!cached.confirmed && cached.approval.is_none() && cached.report.is_empty());
}

impl App {
    fn swo_panel(&mut self, ui: &mut egui::Ui, idle: bool) {
        let l = self.prefs.language;
        let key = egui::Id::new(("swo", &self.selected));
        ui.collapsing("SWO / ITM", |ui| {
            let mut form = ui.data(|d| d.get_temp::<SwoForm>(key)).unwrap_or_else(|| SwoForm {
                baud: 2_000_000,
                ..Default::default()
            });
            ui.small(l.t(
                "0 ms runs until stopped. Close CDC. Passive mode requires unformatted NRZ.",
                "0 ms 持续至手动停止。请关闭 CDC，默认被动接收未格式化 NRZ。",
            ));
            let mut request = None;
            let ready = idle && !self.selected.is_empty() && !self.async_ops.in_flight(Operation::ProbeMaintenance);
            let settings = (form.auto, form.clock, form.baud);
            ui.add_enabled_ui(ready, |ui| {
                ui.checkbox(
                    &mut form.auto,
                    l.t("Temporarily configure STM32F103ZE · SWD AP0 · ITM 0", "临时配置 STM32F103ZE · SWD AP0 · ITM 0"),
                );
                if form.auto {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(l.t("Trace clock", "跟踪时钟"));
                        ui.add(egui::DragValue::new(&mut form.clock).range(0..=72_000_000).suffix(" Hz"));
                    });
                    ui.small(l.t(
                        "Preview first. Restore owned fields on stop. Verify the device and PB3 before allowing writes.",
                        "先预检，停止时恢复本次修改的字段。允许写入前请核实芯片和 PB3。",
                    ));
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled(ready, egui::DragValue::new(&mut form.baud).range(10_000..=u32::MAX).suffix(" baud"));
                ui.add_enabled(ready, egui::DragValue::new(&mut form.duration_ms).range(0..=u64::MAX).suffix(" ms"));
                if settings != (form.auto, form.clock, form.baud) {
                    form.approval = None;
                    form.confirmed = false;
                    form.report.clear();
                }
                if form.auto && form.approval.is_some() {
                    ui.add_enabled(
                        ready,
                        egui::Checkbox::new(&mut form.confirmed, l.t("PB3 available, allow writes", "确认 PB3 可用，允许写入")),
                    );
                }
                if ui
                    .add_enabled(
                        ready && (!form.auto || form.clock != 0),
                        egui::Button::new(if form.auto { l.t("Preview", "预检") } else { l.t("Check support", "检测支持") }),
                    )
                    .clicked()
                {
                    request = Some(false);
                }
                if ui
                    .add_enabled(
                        ready && (!form.auto || (form.approval.is_some() && form.confirmed)),
                        egui::Button::new(l.t("Capture", "采集")),
                    )
                    .clicked()
                {
                    request = Some(true);
                }
                if let Some(stop) = &form.stop {
                    if ui.add_enabled(!stop.is_cancelled(), egui::Button::new(l.t("Stop", "停止采集"))).clicked() {
                        stop.request_cancel();
                    }
                }
            });
            let preview_key = key.with("preview");
            if let Some(capture) = request {
                let approval = form.consume_approval(ui.ctx(), key);
                if capture && form.auto && approval.is_none() {
                    return;
                }
                let path = if capture {
                    let Some(path) = rfd::FileDialog::new().set_file_name("trace.swo").save_file() else {
                        return;
                    };
                    if path.exists() {
                        self.error = Some(l.t("Choose a new SWO file", "请选择新文件，避免覆盖已有数据").into());
                        return;
                    }
                    Some(path)
                } else {
                    None
                };
                let Some((task, token)) = self.begin_probe_task(TaskKind::ProbeMaintenance, "SWO", capture) else {
                    return;
                };
                let probe = self.selected.clone();
                let runtime = self.runtime.clone();
                let ctx = ui.ctx().clone();
                let updates = ctx.clone();
                let mut completed = form.clone();
                let (auto, clock) = (form.auto, form.clock);
                form.stop = capture.then(|| token.clone());
                form.report = l.t("Reading SWO…", "正在读取 SWO…").into();
                ui.data_mut(|d| d.remove::<String>(preview_key));
                let (baud, duration) = (form.baud, form.duration_ms);
                self.run_async(
                    Operation::ProbeMaintenance,
                    move || {
                        let Some(path) = path else {
                            if auto {
                                let plan = runtime.preview_swo_target(&probe, baud, clock).map_err(format_error)?;
                                let fields = if plan.deferred {
                                    l.t("DEMCR first, then inspect DBGMCU, TPIU and ITM", "先开启 DEMCR，随后核对 DBGMCU、TPIU 和 ITM")
                                        .to_string()
                                } else {
                                    plan.edits.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ")
                                };
                                let info = format!(
                                    "{} baud · D{} · {}\n{}",
                                    plan.baud.target_baud.unwrap_or_default(),
                                    plan.baud.divisor.unwrap_or_default(),
                                    rate_label(plan.request.max_baud, plan.rates.as_ref()),
                                    fields
                                );
                                return Ok((Some(info), Some(plan)));
                            }
                            return Ok((
                                runtime
                                    .swo_discovery(&probe)
                                    .map_err(format_error)?
                                    .map(|(c, r)| format!("{} · DMA {} bytes", rate_label(c.baud, r.as_ref()), c.capacity)),
                                None,
                            ));
                        };
                        let mut decoder = probex_core::ItmDecoder::default();
                        let mut text = Vec::new();
                        let mut bytes = 0u64;
                        let mut refreshed = std::time::Instant::now();
                        let observe = |chunk: &[u8]| {
                            bytes += chunk.len() as u64;
                            decoder.push(0, chunk, &mut text);
                            if text.len() > 4096 {
                                text.drain(..text.len() - 4096);
                            }
                            if refreshed.elapsed() >= std::time::Duration::from_millis(100) {
                                let preview = format!("{} bytes\nITM 0 · {}", bytes, String::from_utf8_lossy(&text));
                                updates.data_mut(|d| d.insert_temp(preview_key, preview));
                                updates.request_repaint();
                                refreshed = std::time::Instant::now();
                            }
                            !token.is_cancelled()
                        };
                        let mut recovery = "";
                        let trace = if auto {
                            let plan = approval.ok_or_else(|| "Missing SWO preview".to_string())?;
                            runtime.record_swo_target_report(&probe, &plan, duration, &path, || token.is_cancelled(), observe).map(|report| {
                                recovery = if report.trace_retained {
                                    l.t(" · Restored, shared TRCENA retained", " · 已恢复，保留共享 TRCENA")
                                } else {
                                    l.t(" · Target restored", " · 目标已恢复")
                                };
                                Some(report.trace)
                            })
                        } else {
                            runtime.record_swo(&probe, baud, duration, &path, observe)
                        }
                        .map_err(|e| format!("{} · {} · {}", format_error(e), path.display(), l.t("File may be incomplete", "文件可能不完整")))?;
                        Ok((
                            trace.map(|t| format!("{} baud · {} bytes · {}{recovery}\nITM 0 · {}", t.baud, t.bytes, path.display(), String::from_utf8_lossy(&text))),
                            None,
                        ))
                    },
                    move |app, result| {
                        app.finish_task(Some(task), result.as_ref().map(|_| ()).map_err(Clone::clone));
                        let report = match result {
                            Ok((Some(info), plan)) => {
                                completed.approval = plan;
                                info
                            }
                            Ok((None, _)) => l.t("SWO unavailable on this firmware", "当前固件不支持 SWO").into(),
                            Err(e) => e,
                        };
                        ctx.data_mut(|d| {
                            d.remove::<String>(preview_key);
                            completed.report = report;
                            d.insert_temp(key, completed)
                        });
                    },
                );
            }
            if let Some(preview) = ui.data(|d| d.get_temp::<String>(preview_key)) {
                ui.monospace(preview);
            } else if !form.report.is_empty() {
                ui.monospace(&form.report);
            }
            ui.data_mut(|d| d.insert_temp(key, form));
        });
    }
}

fn rate_label(max: u32, rates: Option<&probex_core::swo_baud::Rates>) -> String {
    let Some(r) = rates else {
        return format!("CAPS ≤ {max} baud");
    };
    let mut parts = Vec::new();
    if r.continuous_max_baud != 0 {
        parts.push(format!("{}–{}", r.min_baud, r.continuous_max_baud))
    }
    parts.extend(r.discrete_bauds.iter().map(u32::to_string));
    format!("RATES {} baud", parts.join(", "))
}

#[test]
fn swo_rate_label_preserves_holes() {
    let mut rates = probex_core::swo_baud::Rates {
        min_baud: 10000,
        continuous_max_baud: 8000000,
        max_baud: 50000000,
        discrete_bauds: vec![50000000],
    };
    assert_eq!(
        rate_label(50000000, Some(&rates)),
        "RATES 10000–8000000, 50000000 baud"
    );
    rates.continuous_max_baud = 0;
    rates.min_baud = 50000000;
    assert_eq!(rate_label(50000000, Some(&rates)), "RATES 50000000 baud");
    assert_eq!(rate_label(8000000, None), "CAPS ≤ 8000000 baud");
}
