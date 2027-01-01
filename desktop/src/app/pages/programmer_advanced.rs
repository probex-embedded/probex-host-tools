// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;
use super::programmer_map::{format_bytes, FlashBankGeometry};

impl App {
    pub(crate) fn programmer_telemetry_strip(
        &mut self,
        ui: &mut egui::Ui,
        bank: Option<&FlashBankGeometry>,
    ) {
        let l = self.prefs.language;
        let colors = kit::SemanticPalette::from_visuals(ui.visuals());
        let muted = ui.visuals().weak_text_color();
        let (target_label, core_or_backend, link_summary) = self.programmer_strip_metrics();

        egui::Frame::new()
            .fill(ui.visuals().faint_bg_color)
            .stroke(ui.visuals().window_stroke)
            .corner_radius(egui::CornerRadius::same(kit::RADIUS_SM))
            .inner_margin(egui::Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    ui.spacing_mut().item_spacing.y = 4.;
                    if !target_label.is_empty() {
                        ui.label(egui::RichText::new(target_label).strong());
                    }
                    if !core_or_backend.is_empty() {
                        kit::badge(ui, &core_or_backend, colors.primary);
                    }
                    if let Some(b) = bank {
                        kit::badge(
                            ui,
                            &format!("{} · {}", b.label, format_bytes(u64::from(b.size))),
                            muted,
                        );
                    }
                    if !link_summary.is_empty() {
                        kit::badge(ui, &link_summary, muted);
                    }
                    if let Some(mv) = self
                        .hardware
                        .as_ref()
                        .and_then(|hw| hw.voltage.as_ref())
                        .map(|v| v.vref_mv)
                        .filter(|&mv| mv > 0)
                    {
                        kit::badge(
                            ui,
                            &format!("VTref {:.2} V", f32::from(mv) / 1000.),
                            if mv >= 1650 {
                                colors.success
                            } else {
                                colors.warning
                            },
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        self.target_quick_buttons(ui);
                    });
                });

                if self
                    .workbench
                    .last_identify
                    .as_ref()
                    .is_some_and(|id| id.key != self.identify_key())
                {
                    self.workbench.last_identify = None;
                }
                // Optional compact diagnostic sub-row for last Read ID or last transfer metrics
                let has_diag = self.workbench.last_identify.is_some()
                    || self.workbench.last_transfer.is_some();
                if has_diag {
                    ui.add_space(4.);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.;
                        if let Some(id) = &self.workbench.last_identify {
                            match &id.result {
                                Ok(id) => {
                                    kit::badge(ui, "ID", colors.success);
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(id).monospace().small(),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                }
                                Err(reason) => {
                                    let failed = if self.program_mode == ProgrammerMode::Zynq {
                                        l.t("Detect failed", "探测失败")
                                    } else {
                                        l.t("Read ID failed", "读取 ID 失败")
                                    };
                                    kit::badge(ui, failed, colors.danger);
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(reason)
                                                .color(ui.visuals().error_fg_color),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                }
                            }
                        }
                        if let Some(summary) = &self.workbench.last_transfer {
                            let badge_color = if summary.ok {
                                colors.success
                            } else {
                                colors.danger
                            };
                            let badge_text = summary.badge_text(l);
                            if summary.detail.is_empty() {
                                kit::badge(ui, &badge_text, badge_color);
                            } else {
                                ui.scope(|ui| {
                                    kit::badge(ui, &badge_text, badge_color);
                                })
                                .response
                                .on_hover_text(&summary.detail);
                            }
                        }
                    });
                    if let Some(failure) = self
                        .workbench
                        .last_transfer
                        .as_ref()
                        .filter(|s| !s.ok && !s.detail.is_empty())
                    {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&failure.detail)
                                    .color(ui.visuals().error_fg_color),
                            )
                            .wrap()
                            .selectable(true),
                        );
                    }
                }
            });
        ui.add_space(4.);
    }

    fn programmer_strip_metrics(&self) -> (String, String, String) {
        let l = self.prefs.language;
        let target_label = self
            .program_target
            .selection()
            .map(|sel| sel.label().to_owned())
            .unwrap_or_default();
        if self.program_mode == ProgrammerMode::Zynq {
            let tck = self
                .zynq_connection()
                .map(|c| clock_label(c.tck))
                .unwrap_or_else(|| "—".into());
            return (
                target_label,
                "Cortex-A9 · PS QSPI".into(),
                format!("JTAG · {tck}"),
            );
        }
        if self.program_mode == ProgrammerMode::Hpm {
            let link = Link::Riscv(TransportType::Jtag4Wire);
            let clocks = self
                .hardware
                .as_ref()
                .map_or(&[][..], |info| link.clocks(&info.support));
            let clk = super::hpm::flash_clock(&self.hpm_board, self.hpm_clock, clocks)
                .map(clock_label)
                .unwrap_or_else(|| l.t("Auto", "自动").to_owned());
            return (
                target_label,
                format!("HPM XPI NOR · Hart {}", self.hpm_hart),
                format!("JTAG · {clk}"),
            );
        }
        if let Some(profile) = self.cortex.code_flash() {
            let link = Link::Riscv(self.code_flash_transport);
            let clocks = self
                .hardware
                .as_ref()
                .map_or(&[][..], |info| link.clocks(&info.support));
            let clk = link
                .selected_clock(self.code_flash_clock, clocks)
                .filter(|&hz| hz != 0)
                .map(clock_label)
                .unwrap_or_else(|| l.t("Auto", "自动").to_owned());
            return (
                target_label,
                format!("RISC-V · {}", profile.name()),
                format!("{} · {clk}", transport_name(self.code_flash_transport)),
            );
        }
        let core = self
            .cortex
            .catalog
            .as_ref()
            .and_then(|c| c.devices.get(self.cortex.device))
            .map(|d| d.core.clone())
            .unwrap_or_default();
        let method = if self.cortex.sequence_flash().is_some() {
            "DFP Seq"
        } else if self.cortex.loader.is_some() {
            "FLM"
        } else {
            ""
        };
        let backend = match (core.is_empty(), method.is_empty()) {
            (false, false) => format!("{core} · {method}"),
            (false, true) => core,
            (true, false) => method.to_owned(),
            (true, true) => String::new(),
        };
        let link = if self.cortex.jtag {
            Link::ArmJtag
        } else {
            Link::ArmSwd
        };
        let clocks = self
            .hardware
            .as_ref()
            .map_or(&[][..], |info| link.clocks(&info.support));
        let clk = kit::selected_clock(self.cortex.clock_hz, clocks)
            .map(clock_label)
            .unwrap_or_else(|| l.t("Auto", "自动").to_owned());
        let proto = if self.cortex.jtag { "JTAG" } else { "SWD" };
        (
            target_label,
            backend,
            format!("{proto} · AP{} · {clk}", self.cortex.ap),
        )
    }

    pub(crate) fn cortex_advanced_loader_card(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let colors = kit::SemanticPalette::from_visuals(ui.visuals());
        let has_custom_bus = if self.cortex.jtag {
            let default_bits = self
                .cortex
                .catalog
                .as_ref()
                .and_then(|c| c.devices.get(self.cortex.device))
                .map_or(0, |d| d.default_bypass_ir_bits());
            self.cortex.bypass_ir_bits != default_bits || !self.cortex.jtag_ir.trim().is_empty()
        } else {
            !self.cortex.swd_targets.trim().is_empty()
        };
        let has_cpu_hz = !matches!(self.cortex.cpu_hz.trim(), "" | "0");
        let default_open = has_custom_bus || has_cpu_hz;

        ui.separator();
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(0, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::CollapsingHeader::new(
                    egui::RichText::new(l.t("Advanced loader & bus", "高级算法与总线参数")).strong(),
                )
                .id_salt("programmer-advanced-loader")
                .default_open(default_open)
                .show(ui, |ui| {
                    ui.add_space(4.);
                    if has_custom_bus {
                        kit::badge(
                            ui,
                            l.t("Custom bus topology", "已配置自定义总线拓扑"),
                            colors.warning,
                        );
                        ui.add_space(2.);
                    }
                    ui.spacing_mut().item_spacing.y = 4.;
                    let inner_w = ui.available_width();
                    let spacing_x = 10.;
                    let label_max_w = ((inner_w - spacing_x) * 0.44).clamp(92., 172.);
                    let field_w = (inner_w - label_max_w - spacing_x).clamp(108., 208.);
                    let height = ui.spacing().interact_size.y;
                    let ram_gap = ui.spacing().item_spacing.x;
                    let ram_start_w = ((field_w - ram_gap) * 0.56).floor().max(64.);
                    let ram_size_w = (field_w - ram_gap - ram_start_w).max(44.);
                    let param_label = |ui: &mut egui::Ui, text: &str, tip: &str| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(label_max_w, 0.),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_max_width(label_max_w);
                                let response = ui.add(egui::Label::new(text).wrap());
                                if !tip.is_empty() {
                                    response.on_hover_text(tip);
                                }
                            },
                        );
                    };
                    egui::Grid::new("cortex_advanced_params")
                        .spacing([spacing_x, 4.])
                        .show(ui, |ui| {
                            let ram_tip = l.t(
                                "Target SRAM region (start address and byte size) used to stage the RAM flashloader, e.g. 0x20000000 / 0x4000.",
                                "用于载入 RAM Flashloader 的目标 SRAM 区域（起始地址与字节大小），例如 0x20000000 / 0x4000。",
                            );
                            param_label(ui, l.t("Work RAM", "工作 RAM"), ram_tip);
                            ui.allocate_ui_with_layout(
                                egui::vec2(field_w, height),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add_sized(
                                        [ram_start_w, height],
                                        kit::input(&mut self.cortex.ram_start, f32::INFINITY)
                                            .font(egui::TextStyle::Monospace)
                                            .hint_text("0x20000000"),
                                    )
                                    .on_hover_text(ram_tip);
                                    ui.add_sized(
                                        [ram_size_w, height],
                                        kit::input(&mut self.cortex.ram_size, f32::INFINITY)
                                            .font(egui::TextStyle::Monospace)
                                            .hint_text("0x4000"),
                                    )
                                    .on_hover_text(ram_tip);
                                },
                            );
                            ui.end_row();
                            if self.cortex.jtag {
                                let bypass_tip = l.t(
                                    "IR length of the additional TAP between TDI and the target DAP (0 for a single TAP).",
                                    "TDI 与目标 DAP 之间额外 TAP 的 IR 位宽（单 TAP 链填 0）。",
                                );
                                param_label(
                                    ui,
                                    l.t("BYPASS IR bits", "BYPASS IR 位数"),
                                    bypass_tip,
                                );
                                ui.add(
                                    egui::DragValue::new(&mut self.cortex.bypass_ir_bits)
                                        .range(0..=28),
                                )
                                .on_hover_text(bypass_tip);
                                ui.end_row();
                                let chain_tip = l.t(
                                    "Comma-separated IR lengths in TDO → TDI order for multi-TAP JTAG chains, e.g. 4, 5, 6. Leave blank for single TAP.",
                                    "多 TAP JTAG 链按 TDO → TDI 顺序排列的 IR 位宽（逗号分隔），例如 4, 5, 6；单 TAP 留空。",
                                );
                                param_label(
                                    ui,
                                    l.t("Chain IR bits (TDO → TDI)", "链 IR 位数（TDO → TDI）"),
                                    chain_tip,
                                );
                                ui.add_sized(
                                    [field_w.min(150.), height],
                                    kit::input(&mut self.cortex.jtag_ir, f32::INFINITY)
                                        .font(egui::TextStyle::Monospace)
                                        .hint_text("4, 5, 6"),
                                )
                                .on_hover_text(chain_tip);
                                ui.end_row();
                            } else {
                                let targetsel_tip = l.t(
                                    "Multi-drop SWDv2 TARGETSEL entries as DP=0xVALUE (comma-separated), e.g. 0=0x01002927. Leave blank for standard point-to-point SWD.",
                                    "SWDv2 多点总线 TARGETSEL 映射，格式 DP=0xVALUE（逗号分隔），如 0=0x01002927；常规点对点 SWD 留空。",
                                );
                                param_label(
                                    ui,
                                    l.t("SWD TARGETSEL map", "SWD TARGETSEL 映射"),
                                    targetsel_tip,
                                );
                                ui.add_sized(
                                    [field_w.min(168.), height],
                                    kit::input(&mut self.cortex.swd_targets, f32::INFINITY)
                                        .font(egui::TextStyle::Monospace)
                                        .hint_text("0=0x01002927"),
                                )
                                .on_hover_text(targetsel_tip);
                                ui.end_row();
                            }
                            let cpu_tip = l.t(
                                "Core clock frequency (Hz) passed to FLM Init(); leave blank or 0 to use the algorithm default.",
                                "传给 FLM Init() 的内核时钟频率（Hz）；留空或 0 表示使用算法默认值。",
                            );
                            param_label(ui, l.t("Algorithm clock", "算法时钟"), cpu_tip);
                            ui.add_sized(
                                [field_w.min(132.), height],
                                kit::input(&mut self.cortex.cpu_hz, f32::INFINITY)
                                    .font(egui::TextStyle::Monospace)
                                    .hint_text("Hz"),
                            )
                            .on_hover_text(cpu_tip);
                            ui.end_row();
                            let stack_tip = l.t(
                                "Stack size (bytes) reserved for the RAM flashloader inside Work RAM. Disabled when the algorithm pins its own layout.",
                                "在工作 RAM 中为 Flashloader 预留的栈大小（字节）；算法锁定布局时自动禁用。",
                            );
                            param_label(ui, l.t("Stack", "堆栈"), stack_tip);
                            ui.add_enabled(
                                self.cortex.loader.as_ref().is_none_or(|loader| {
                                    loader.pinned.is_none() && loader.fixed.is_none()
                                }),
                                egui::DragValue::new(&mut self.cortex.stack)
                                    .range(64..=1_048_576)
                                    .suffix(" B"),
                            )
                            .on_hover_text(stack_tip);
                            ui.end_row();
                        });
                });
            });
    }

    pub(crate) fn cortex_init_and_dfp_card(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let colors = kit::SemanticPalette::from_visuals(ui.visuals());
        let has_override = self.cortex.dfp_override.is_some()
            || !self.cortex.script_path.trim().is_empty()
            || self.cortex.script_alternate.is_some();

        ui.separator();
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(0, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::CollapsingHeader::new(
                    egui::RichText::new(l.t(
                        "Initialization scripts & DFP",
                        "目标初始化脚本与 DFP",
                    ))
                    .strong(),
                )
                .id_salt("programmer-init-dfp")
                .default_open(has_override)
                .show(ui, |ui| {
                    ui.add_space(4.);
                    ui.spacing_mut().item_spacing.y = 4.;
                    if has_override {
                        kit::badge(
                            ui,
                            l.t("Active script override", "已启用脚本覆盖"),
                            colors.primary,
                        );
                    }
                    let catalog = self.cortex.catalog.clone();
                    let device = catalog
                        .as_ref()
                        .and_then(|catalog| catalog.devices.get(self.cortex.device));
                    let importing = self
                        .async_ops
                        .in_flight(crate::app::async_ops::Operation::DfpImport);
                    if importing {
                        ui.spinner();
                    }
                    if let Some(device) = device {
                        if ui
                            .add_enabled(
                                !importing,
                                egui::Button::new(l.t(
                                    "Load sequences from a local DFP",
                                    "载入本地 DFP 序列",
                                )),
                            )
                            .clicked()
                        {
                            let Some(path) = rfd::FileDialog::new()
                                .add_filter("CMSIS DFP", &["pack", "pdsc", "zip"])
                                .pick_file()
                            else {
                                return;
                            };
                            let name = device.name.clone();
                            let processor = device.processor.clone();
                            let selected = self.program_target.selection();
                            self.run_async(
                                crate::app::async_ops::Operation::DfpImport,
                                move || {
                                    probex_cortex::catalog::export_dfp(
                                        &path,
                                        &name,
                                        processor.as_deref(),
                                    )
                                },
                                move |app, result| {
                                    if app.program_target.selection() == selected {
                                        match result {
                                            Ok(source) => {
                                                app.cortex.script_path.clear();
                                                app.file_watch.pause_automatic();
                                                app.cortex.dfp_override = Some(source);
                                                app.cortex.prepared = None;
                                            }
                                            Err(error) => app.error = Some(error),
                                        }
                                    }
                                },
                            );
                        }
                    }
                    if !self.cortex.script_alternates.is_empty() {
                        let previous = self.cortex.script_alternate;
                        kit::caption(ui, l.t("Bundled script", "内置脚本"));
                        let active = previous
                            .and_then(|index| self.cortex.script_alternates.get(index));
                        ComboBox::from_id_salt("dfp-script-alternate")
                            .width(ui.available_width())
                            .truncate()
                            .selected_text(
                                active
                                    .and_then(|profile| profile.script_file.as_deref())
                                    .unwrap_or(l.t("Device default", "型号默认")),
                            )
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.cortex.script_alternate,
                                    None,
                                    l.t("Device default", "型号默认"),
                                );
                                for (index, profile) in
                                    self.cortex.script_alternates.iter().enumerate()
                                {
                                    if let Some(path) = &profile.script_file {
                                        ui.selectable_value(
                                            &mut self.cortex.script_alternate,
                                            Some(index),
                                            path,
                                        );
                                    }
                                }
                            });
                        if previous != self.cortex.script_alternate {
                            self.cortex.script_path.clear();
                            self.cortex.dfp_override = None;
                            if let Some(profile) = self
                                .cortex
                                .script_alternate
                                .and_then(|index| self.cortex.script_alternates.get(index).copied())
                                .or(device)
                            {
                                self.cortex.ap = profile.ap;
                            }
                            self.cortex.prepared = None;
                        }
                    }
                    let device = self
                        .cortex
                        .script_alternate
                        .and_then(|index| self.cortex.script_alternates.get(index).copied())
                        .or(device);
                    let generated = self.cortex.dfp_override.as_deref().map(Ok).or_else(|| {
                        device
                            .and_then(|device| device.script.as_ref())
                            .map(|result| result.as_deref().map_err(AsRef::as_ref))
                    });
                    file_field(
                        ui,
                        l,
                        l.t("Target script", "目标脚本"),
                        &mut self.cortex.script_path,
                        if self.cortex.dfp_override.is_some() {
                            l.t("Converted from local DFP", "从本地 DFP 转换")
                        } else if generated.is_some_and(|script| script.is_ok()) {
                            l.t("Device profile .hpscript", "型号档案 .hpscript")
                        } else {
                            l.t("Optional .hpscript", "可选 .hpscript")
                        },
                        &["hpscript"],
                    );
                    kit::caption(ui, l.t("DFP support folder", "DFP 支持文件目录"));
                    ui.horizontal(|ui| {
                        let button_width = 88.;
                        let height = ui.spacing().interact_size.y;
                        let input_w = (ui.available_width()
                            - button_width
                            - ui.spacing().item_spacing.x)
                            .max(0.);
                        ui.add_sized(
                            [input_w, height],
                            kit::input(&mut self.cortex.dfp_support, f32::INFINITY)
                                .hint_text(l.t("Optional", "可选")),
                        );
                        if ui
                            .add_sized(
                                [button_width, height],
                                egui::Button::new(l.t("Browse…", "浏览…")),
                            )
                            .clicked()
                        {
                            if let Some(path) = rfd::FileDialog::new().pick_folder() {
                                self.cortex.dfp_support = path.display().to_string();
                            }
                        }
                    });
                    if let (Some(generated), Some(device)) = (generated, device) {
                        if self.cortex.dfp_override.is_none()
                            && self.cortex.script_path.trim().is_empty()
                        {
                            if let Some(path) = &device.script_file {
                                ui.label(l.t("Bundled script path", "内置脚本路径"));
                                kit::code(ui, path);
                            }
                        }
                        if generated.is_ok_and(|source| source.contains("PROBEX_DFP_Unsupported("))
                        {
                            ui.label(
                                egui::RichText::new(l.t(
                                    "This script reports any required sequence the selected backend cannot run.",
                                    "此脚本会报告当前后端无法执行的所需序列。",
                                ))
                                .small()
                                .weak(),
                            );
                        }
                        if generated.is_ok_and(|source| {
                            source.contains("PROBEX_DFP_BatchBegin(")
                                || source.contains("PROBEX_DFP_SwjSequence(")
                        }) {
                            ui.label(
                                egui::RichText::new(l.t(
                                    "Some script branches require ARM DFP batch support in the debugger firmware.",
                                    "部分脚本分支需要调试器固件支持 ARM DFP 批执行。",
                                ))
                                .small()
                                .weak(),
                            );
                        }
                        match generated {
                            Ok(source)
                                if ui
                                    .add_enabled(
                                        !self.async_ops.in_flight(
                                            crate::app::async_ops::Operation::ScriptExport,
                                        ),
                                        egui::Button::new(l.t(
                                            "Export profile .hpscript",
                                            "导出档案 .hpscript",
                                        )),
                                    )
                                    .clicked() =>
                            {
                                let source = source.to_owned();
                                let name = match &device.processor {
                                    Some(core) => format!("{}-{core}.hpscript", device.name),
                                    None => format!("{}.hpscript", device.name),
                                };
                                let Some(path) = rfd::FileDialog::new()
                                    .add_filter("hpscript", &["hpscript"])
                                    .set_file_name(name)
                                    .save_file()
                                else {
                                    return;
                                };
                                self.run_async(
                                    crate::app::async_ops::Operation::ScriptExport,
                                    move || {
                                        Script::parse(&source)?;
                                        std::fs::write(path, source.as_bytes())
                                            .map_err(format_error)
                                    },
                                    |app, result| {
                                        if let Err(error) = result {
                                            app.error = Some(error);
                                        }
                                    },
                                );
                            }
                            Err(error) => {
                                ui.label(error);
                            }
                            _ => {}
                        }
                    }

                    ui.separator();
                    let picked = file_field(
                        ui,
                        l,
                        l.t("Import device pack / FLM", "导入设备包 / FLM"),
                        &mut self.cortex.source,
                        ".pack / pack.json / .pdsc / .zip / .xml / .flm",
                        &["pack", "json", "zip", "pdsc", "xml", "flm", "elf"],
                    );
                    if picked
                        || ui
                            .add_enabled(
                                !self.cortex.source.trim().is_empty(),
                                egui::Button::new(l.t("Load definition", "载入设备定义")),
                            )
                            .clicked()
                    {
                        let path = self.cortex.source.trim().to_owned();
                        self.load_cortex_pack(Path::new(&path), None);
                    }
                });
            });
    }
}
