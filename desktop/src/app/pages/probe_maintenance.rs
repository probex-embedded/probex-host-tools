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
