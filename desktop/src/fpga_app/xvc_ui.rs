// SPDX-License-Identifier: BSD-3-Clause

use std::{sync::atomic::Ordering, thread};

use eframe::egui::{self, ComboBox};

use super::*;
use crate::shared::form::clock_label;
use crate::ui_kit::programmer::{balanced_columns, section_to_bottom};

impl FpgaApp {
    pub(super) fn render_xvc_workspace(&mut self, ui: &mut egui::Ui, l: Language) {
        let clocks = self.fpga_clocks(25_000_000);
        let busy = self.host.pending || self.host.tasks.is_any_probe_busy();
        let before = self.prefs.clone();

        balanced_columns(ui, "fpga-xvc-cols", 0.57, 720., |col, target_bottom, ui| {
            if col == 0 {
                section_to_bottom(ui, "Vivado XVC", target_bottom, |ui| {
                    ui.label(l.t(
                        "Vivado Hardware Manager → Add Xilinx Virtual Cable",
                        "Vivado Hardware Manager → Add Xilinx Virtual Cable",
                    ));
                    ui.add_space(4.);
                    ui.add_enabled_ui(self.xvc_worker.is_none(), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label("127.0.0.1 :");
                            ui.add(
                                egui::DragValue::new(&mut self.prefs.xvc_port).range(1..=u16::MAX),
                            );
                            ui.label(l.t("Maximum TCK", "最高 TCK"));
                            if !clocks.contains(&self.prefs.xvc_hz) {
                                if let Some(hz) = clocks
                                    .iter()
                                    .copied()
                                    .filter(|&hz| hz <= 1_000_000)
                                    .max()
                                    .or_else(|| clocks.first().copied())
                                {
                                    self.prefs.xvc_hz = hz;
                                }
                            }
                            ComboBox::from_id_salt("xvc-tck")
                                .selected_text(if clocks.is_empty() {
                                    "—".into()
                                } else {
                                    clock_label(self.prefs.xvc_hz)
                                })
                                .show_ui(ui, |ui| {
                                    for &hz in &clocks {
                                        ui.selectable_value(
                                            &mut self.prefs.xvc_hz,
                                            hz,
                                            clock_label(hz),
                                        );
                                    }
                                });
                        });
                    });
                    ui.add_space(6.);
                    if let Some((stop, _)) = &self.xvc_worker {
                        if ui
                            .add_enabled(
                                !stop.load(Ordering::Relaxed),
                                egui::Button::new(l.t("Stop listener", "停止监听")),
                            )
                            .clicked()
                        {
                            stop.store(true, Ordering::Relaxed);
                            self.xvc_status = l.t("Stopping…", "正在停止…").into();
                        }
                    } else if kit::primary_enabled(
                        ui,
                        !clocks.is_empty() && !busy,
                        l.t("Start listener", "启动监听"),
                    )
                    .clicked()
                    {
                        let Some(debugger) = self.host.selected_probe().cloned() else {
                            return;
                        };
                        let Ok((task_id, cancel)) = self.host.tasks.begin_probe(
                            &debugger.id,
                            TaskKind::XvcBridge,
                            format!("XVC 127.0.0.1:{}", self.prefs.xvc_port),
                            true,
                        ) else {
                            return;
                        };
                        let stop = cancel.flag();
                        let runtime = self.host.runtime.clone();
                        self.xvc_status = l.t("Connecting to debugger…", "正在连接调试器…").into();
                        let (tx, port, hz) =
                            (self.tx.clone(), self.prefs.xvc_port, self.prefs.xvc_hz);
                        let thread_stop = stop.clone();
                        let worker = thread::spawn(move || {
                            let result = run_worker(|| {
                                fpga::listen(
                                    &runtime,
                                    &debugger,
                                    port,
                                    hz,
                                    &thread_stop,
                                    |status| {
                                        let _ = tx.send(FpgaMessage::XvcStatus(status));
                                    },
                                )
                            });
                            let _ = tx.send(FpgaMessage::XvcDone(result));
                        });
                        self.xvc_worker = Some((stop, worker));
                        self.xvc_task = Some(task_id);
                    }
                    ui.add_space(4.);
                    if !self.xvc_status.is_empty() {
                        ui.label(&self.xvc_status);
                    } else if clocks.is_empty() {
                        ui.weak(l.t(
                            "Select a debugger that advertises Raw JTAG.",
                            "请选择支持原始 JTAG 的调试器。",
                        ));
                    }
                })
                .1
            } else {
                section_to_bottom(
                    ui,
                    l.t("XVC bridge status & setup", "XVC 桥接状态与接线"),
                    target_bottom,
                    |ui| {
                        let palette = kit::SemanticPalette::from_visuals(ui.visuals());
                        let (state_text, color) = if self.xvc_worker.is_some() {
                            (l.t("Listening", "监听中"), palette.success)
                        } else if clocks.is_empty() {
                            (l.t("No Raw JTAG probe", "无原始 JTAG 探针"), palette.warning)
                        } else {
                            (l.t("Ready", "就绪"), palette.primary)
                        };
                        kit::badge(ui, state_text, color);
                        ui.add_space(4.);
                        kit::detail(
                            ui,
                            l.t("Endpoint", "监听地址"),
                            format!("127.0.0.1:{}", self.prefs.xvc_port),
                        );
                        kit::detail(
                            ui,
                            l.t("Transport", "传输通道"),
                            "ProbeX Raw JTAG Tunnel",
                        );
                        ui.label(l.t(
                            "Connect TCK, TMS, TDI, TDO, GND and VTref to the FPGA JTAG header, then add 127.0.0.1 and the configured port in Vivado Hardware Manager.",
                            "将 TCK、TMS、TDI、TDO、GND 与 VTref 接入目标板 JTAG 接口，随后在 Vivado Hardware Manager 中添加 127.0.0.1 与此端口。",
                        ));
                    },
                )
                .1
            }
        });

        if self.prefs.xvc_port != before.xvc_port || self.prefs.xvc_hz != before.xvc_hz {
            self.save_prefs();
        }
    }
}
