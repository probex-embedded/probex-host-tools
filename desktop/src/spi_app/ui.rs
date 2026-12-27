// SPDX-License-Identifier: BSD-3-Clause

use eframe::egui::{self, ComboBox};

use super::*;
use crate::shared::form::{
    file_field, flash_size, manufacturer_label, manufacturer_select, path_field,
};
use crate::ui_kit::programmer::{balanced_columns, section, section_to_bottom};

impl SpiApp {
    pub(super) fn render_workspace(&mut self, ui: &mut egui::Ui, l: Language) {
        let available = self.spi_available();
        let before = self.prefs.clone();
        if !available {
            let palette = kit::SemanticPalette::from_visuals(ui.visuals());
            ui.horizontal_wrapped(|ui| {
                kit::badge(
                    ui,
                    l.t("SPI NOR unavailable", "SPI NOR 不可用"),
                    palette.warning,
                );
                ui.weak(l.t(
                    "Requires SPI tunnel 0x11 v1.3 and a compatible instance 0.",
                    "需要 SPI 隧道 0x11 v1.3，并且实例 0 支持 SPI NOR。",
                ));
            });
            ui.add_space(6.);
        }

        let busy = self.transfer_busy() || self.host.pending;
        ui.add_enabled_ui(!busy, |ui| {
            balanced_columns(
                ui,
                "spi-nor-cols",
                0.55,
                680.,
                |index, target_bottom, ui| {
                    if index == 0 {
                        section_to_bottom(
                            ui,
                            l.t("SPI programming", "SPI 烧录"),
                            target_bottom,
                            |ui| {
                                self.render_device_selector(ui, l);
                                ui.add_space(4.);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(l.t("SPI clock", "SPI 时钟"));
                                    let clocks = self.spi_clocks();
                                    kit::clock_selector(
                                        ui,
                                        "spi-clock",
                                        &mut self.prefs.clock_hz,
                                        &clocks,
                                        l.t("Automatic", "自动"),
                                    );
                                    if ui
                                        .add_enabled(
                                            available,
                                            egui::Button::new(l.t("Detect Flash", "识别 Flash")),
                                        )
                                        .clicked()
                                    {
                                        self.start_action(SpiAction::Identify);
                                    }
                                });
                                ui.add_space(4.);
                                file_field(
                                    ui,
                                    l,
                                    l.t("Image (.bin)", "镜像（.bin）"),
                                    &mut self.prefs.image_path,
                                    ".bin",
                                    &["bin"],
                                );
                                ui.weak(l.t(
                                    "Tip: drag and drop a .bin file anywhere into this window.",
                                    "提示：支持将 .bin 文件直接拖放进窗口载入。",
                                ));
                                path_field(
                                    ui,
                                    l.t("Start address", "起始地址"),
                                    &mut self.prefs.address,
                                    "0x0",
                                );
                                ui.add_space(6.);
                                if kit::primary_enabled(
                                    ui,
                                    available && !self.prefs.image_path.trim().is_empty(),
                                    l.t("Program & Verify", "烧录并校验"),
                                )
                                .clicked()
                                {
                                    self.start_action(SpiAction::Program);
                                }
                            },
                        )
                        .1
                    } else {
                        self.render_chip_specs_card(ui, l);
                        if let Some(last) = self.last_transfer.take() {
                            self.render_status_controls_card(ui, l, available, None);
                            let bottom = section_to_bottom(
                                ui,
                                l.t("Last operation", "最近操作"),
                                target_bottom,
                                |ui| {
                                    self.render_last_summary(ui, l, &last);
                                },
                            )
                            .1;
                            self.last_transfer = Some(last);
                            bottom
                        } else {
                            self.render_status_controls_card(ui, l, available, target_bottom)
                        }
                    }
                },
            );
        });

        if self.prefs.vendor != before.vendor
            || self.prefs.image_path != before.image_path
            || self.prefs.address != before.address
            || self.prefs.length != before.length
            || self.prefs.clock_hz != before.clock_hz
        {
            self.save_prefs();
        }
    }

    fn render_device_selector(&mut self, ui: &mut egui::Ui, l: Language) {
        use spi::{chips, search_models, FlashChip};

        let auto = l.t("All manufacturers · auto", "全部厂商 · 自动匹配");
        let vendors = chips().iter().map(|chip| chip.vendor.as_str()).collect();
        let vendor_changed =
            manufacturer_select(ui, "spi_vendor", l, vendors, &mut self.prefs.vendor, auto);
        if vendor_changed {
            self.chip = None;
            self.save_prefs();
        }

        kit::caption(ui, l.t("Model", "型号"));
        let id_text = |[m, t, d]: [u8; 3]| format!("{m:02X} {t:02X} {d:02X}");
        let vendor = self.prefs.vendor.as_deref();
        let model_label = |chip: &FlashChip| {
            let mut label = chip.model.clone();
            if vendor.is_none() {
                label.push_str(" · ");
                label.push_str(manufacturer_label(l, &chip.vendor));
            }
            if let Some(id) = chip.id {
                label.push_str(" · ");
                label.push_str(&id_text(id));
            }
            label
        };
        let auto_model = l.t("Auto detect", "自动识别");
        let selected_model = self.chip.map_or_else(
            || {
                if vendor.is_none() {
                    auto_model.to_owned()
                } else {
                    l.t("Select model", "选择型号").to_owned()
                }
            },
            |index| model_label(&chips()[index]),
        );

        let previous = self.chip;
        let mut selection_dirty = false;
        let query_changed = ui.columns(2, |columns| {
            let search = &mut columns[0];
            let changed = search
                .add(
                    kit::input(&mut self.model_query, search.available_width())
                        .hint_text(l.t("Search model or JEDEC ID", "搜索型号或 JEDEC ID")),
                )
                .changed();
            let model = &mut columns[1];
            ComboBox::from_id_salt("spi_chip")
                .width(model.available_width())
                .height(235.)
                .truncate()
                .selected_text(selected_model)
                .show_ui(model, |ui| {
                    if vendor.is_none() {
                        ui.selectable_value(&mut self.chip, None, auto_model);
                    }
                    for (index, chip) in search_models(vendor, &self.model_query) {
                        ui.selectable_value(&mut self.chip, Some(index), model_label(chip));
                    }
                });
            changed
        });
        if previous != self.chip {
            self.model_query.clear();
            selection_dirty = true;
        }

        if !self.model_query.trim().is_empty() {
            let matches: Vec<_> = search_models(vendor, &self.model_query).collect();
            if matches.is_empty() {
                ui.label(l.t("No matching models", "没有匹配的型号"));
            } else {
                let show_models = |ui: &mut egui::Ui, rows: std::ops::Range<usize>| {
                    matches[rows].iter().find_map(|&(index, chip)| {
                        ui.selectable_label(self.chip == Some(index), model_label(chip))
                            .clicked()
                            .then_some(index)
                    })
                };
                let hit = if matches.len() <= 4 {
                    show_models(ui, 0..matches.len())
                } else {
                    let row_height = ui.spacing().interact_size.y;
                    let mut results = egui::ScrollArea::vertical()
                        .id_salt("spi-model-results")
                        .min_scrolled_height(140.)
                        .max_height(140.);
                    if query_changed || vendor_changed {
                        results = results.vertical_scroll_offset(0.);
                    }
                    results
                        .show_rows(ui, row_height, matches.len(), show_models)
                        .inner
                };
                if let Some(index) = hit {
                    self.chip = Some(index);
                    self.model_query.clear();
                    selection_dirty = true;
                }
            }
        }
        if selection_dirty {
            self.save_prefs();
        }
    }

    fn render_chip_specs_card(&mut self, ui: &mut egui::Ui, l: Language) {
        use spi::{chips, matching};
        let id_text = |[m, t, d]: [u8; 3]| format!("{m:02X} {t:02X} {d:02X}");

        let mut candidate_picked: Option<(usize, String)> = None;
        section(
            ui,
            l.t("Flash identification & specs", "实测识别与目录规格"),
            |ui| {
                if let Some(discovery) = &self.detected {
                    let id = discovery.id;
                    kit::row(ui, l.t("Detected JEDEC", "实测 JEDEC"), id_text(id));
                    if self.chip.is_some_and(|index| {
                        chips()[index].id.is_some_and(|expected| expected != id)
                    }) {
                        ui.colored_label(
                            ui.visuals().error_fg_color,
                            l.t(
                                "Selected model differs from the detected JEDEC ID.",
                                "所选型号与实测 JEDEC ID 不匹配。",
                            ),
                        );
                    }
                    let candidates: Vec<_> = chips()
                        .iter()
                        .enumerate()
                        .filter(|(_, chip)| chip.id == Some(id))
                        .collect();
                    match candidates.as_slice() {
                        [] => {
                            ui.label(
                                l.t("No catalog model for this ID", "目录中暂无此 ID 对应型号"),
                            );
                        }
                        [(_, chip)] => kit::row(
                            ui,
                            l.t("Matching model", "匹配型号"),
                            format!("{} {}", chip.vendor, chip.model),
                        ),
                        _ => {
                            ComboBox::from_id_salt("spi-candidates")
                                .width(ui.available_width())
                                .height(235.)
                                .selected_text(format!(
                                    "{} · {}",
                                    l.t("JEDEC candidates", "JEDEC 候选"),
                                    candidates.len()
                                ))
                                .show_ui(ui, |ui| {
                                    for &(i, chip) in &candidates {
                                        if ui
                                            .selectable_label(
                                                self.chip == Some(i),
                                                format!("{} {}", chip.vendor, chip.model),
                                            )
                                            .clicked()
                                        {
                                            candidate_picked = Some((i, chip.vendor.clone()));
                                        }
                                    }
                                });
                        }
                    }
                    match &discovery.sfdp {
                        Ok(Some(sfdp)) => {
                            kit::row(
                                ui,
                                l.t("SFDP capacity", "SFDP 容量"),
                                flash_size(sfdp.capacity),
                            );
                            if let Some(page) = sfdp.page {
                                kit::row(ui, l.t("Page size", "编程页大小"), format!("{page} B"));
                            }
                            let sizes: Vec<_> = sfdp
                                .erase_types
                                .iter()
                                .map(|erase| flash_size(erase.size))
                                .collect();
                            if !sizes.is_empty() {
                                kit::row(ui, l.t("Erase sizes", "擦除单位"), sizes.join(" / "));
                            }
                            kit::row(
                                ui,
                                l.t("Address width", "地址宽度"),
                                format!("{} B", sfdp.address_bytes),
                            );
                        }
                        Ok(None) => {
                            ui.label(l.t("No SFDP table returned", "芯片未返回 SFDP 表"));
                        }
                        Err(error) => {
                            ui.label(l.t("SFDP read failed", "SFDP 读取失败"))
                                .on_hover_text(error);
                        }
                    }
                } else {
                    ui.weak(l.t(
                        "Click Detect Flash to probe JEDEC ID and read SFDP parameters, or choose a model manually.",
                        "点击“识别 Flash”读取 JEDEC ID 与 SFDP 参数，或手动选择芯片型号。",
                    ));
                }

                let profile = self.chip.map(|index| &chips()[index]).or_else(|| {
                    let mut candidates = matching(self.detected.as_ref()?.id);
                    let first = candidates.next()?;
                    candidates.next().is_none().then_some(first)
                });
                if let Some(chip) = profile {
                    ui.separator();
                    kit::row(
                        ui,
                        l.t("Catalog capacity", "目录容量"),
                        flash_size(chip.capacity),
                    );
                    if let Some(id) = chip.id {
                        kit::row(ui, l.t("Catalog JEDEC", "目录 JEDEC"), id_text(id));
                    } else {
                        kit::row(
                            ui,
                            l.t("Catalog JEDEC", "目录 JEDEC"),
                            l.t("Undocumented", "资料未公布"),
                        );
                    }
                    if chip.sector != 0 {
                        kit::row(
                            ui,
                            l.t("Catalog erase size", "目录擦除单位"),
                            flash_size(chip.sector),
                        );
                    }
                    let nominal = |mv| {
                        format!(
                            "{:.2} V · {}",
                            f32::from(mv) / 1000.,
                            l.t("nominal", "标称")
                        )
                    };
                    let voltage = chip.voltage.map_or_else(
                        || {
                            chip.nominal_voltage_mv.map_or_else(
                                || l.t("See the datasheet", "以数据手册为准").to_owned(),
                                nominal,
                            )
                        },
                        |(min, max)| {
                            format!(
                                "{:.2}–{:.2} V",
                                f32::from(min) / 1000.,
                                f32::from(max) / 1000.
                            )
                        },
                    );
                    kit::row(ui, "VCC", voltage);
                    if let Some(mv) = chip.nominal_io_mv {
                        kit::row(ui, "VIO", nominal(mv));
                    }
                    ui.horizontal_wrapped(|ui| {
                        if let Some(source) = &chip.source {
                            ui.hyperlink_to(l.t("Voltage source", "电压资料"), source);
                        }
                        if let Some(source) = &chip.catalog_source {
                            ui.hyperlink_to(l.t("Model source", "型号资料"), source);
                        }
                        if let Some(source) = &chip.jedec_source {
                            ui.hyperlink_to(l.t("JEDEC source", "JEDEC 资料"), source);
                        }
                    });
                }
            },
        );
        if let Some((index, vendor)) = candidate_picked {
            self.chip = Some(index);
            self.prefs.vendor = Some(vendor);
            self.save_prefs();
        }
    }

    fn render_status_controls_card(
        &mut self,
        ui: &mut egui::Ui,
        l: Language,
        available: bool,
        target_bottom: Option<f32>,
    ) -> f32 {
        let exact = self
            .chip
            .is_some_and(|index| spi::chips()[index].has_status_controls());
        section_to_bottom(
            ui,
            l.t("Quad enable & region protection", "四线使能与区域保护"),
            target_bottom,
            |ui| {
                if !exact {
                    ui.weak(l.t(
                        "Select the exact W25Q128JV model to configure QE or block protection.",
                        "要配置 QE 或区块保护，请明确选择 W25Q128JV。",
                    ));
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(l.t("Quad enable (QE)", "四线使能 (QE)"));
                    if ui
                        .add_enabled(
                            available && exact,
                            egui::Button::new(l.t("Enable QE", "开启 QE")),
                        )
                        .clicked()
                    {
                        self.start_action(SpiAction::Qe(true));
                    }
                    if ui
                        .add_enabled(
                            available && exact,
                            egui::Button::new(l.t("Disable QE", "关闭 QE")),
                        )
                        .clicked()
                    {
                        self.start_action(SpiAction::Qe(false));
                    }
                });
                ui.separator();
                kit::row(ui, l.t("Start address", "起始地址"), &self.prefs.address);
                path_field(
                    ui,
                    l.t("Protection length", "保护长度"),
                    &mut self.prefs.length,
                    "0x1000",
                );
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            available && exact,
                            egui::Button::new(l.t("Lock range", "锁定区域")),
                        )
                        .clicked()
                    {
                        self.start_action(SpiAction::Protect(true));
                    }
                    if ui
                        .add_enabled(
                            available && exact,
                            egui::Button::new(l.t("Unlock range", "解锁区域")),
                        )
                        .clicked()
                    {
                        self.start_action(SpiAction::Protect(false));
                    }
                });
            },
        )
        .1
    }

    fn render_last_summary(&self, ui: &mut egui::Ui, l: Language, last: &Transfer) {
        let palette = kit::SemanticPalette::from_visuals(ui.visuals());
        if let Some(outcome) = &last.outcome {
            let (label, color) = match outcome {
                Ok(()) => (l.t("Completed", "已完成"), palette.success),
                Err(_) => (l.t("Failed", "失败"), palette.danger),
            };
            ui.horizontal_wrapped(|ui| {
                kit::badge(ui, label, color);
                ui.label(last.step_label(l));
                if let Some(elapsed) = last.elapsed {
                    ui.weak(format!("{:.1} s", elapsed.as_secs_f64()));
                }
            });
            if let Err(err) = outcome {
                ui.colored_label(ui.visuals().error_fg_color, err);
            }
            kit::copy_button(
                ui,
                "spi-last-report",
                l.t("Copy log", "复制日志"),
                crate::shared::prefs::copied(l),
                &last.report(l, outcome),
            );
        }
    }

    pub(super) fn render_spi_help(&self, ui: &mut egui::Ui, l: Language) {
        section(ui, l.t("Hardware & Wiring", "硬件连接与引脚"), |ui| {
            ui.label(l.t(
                "Check SPI tunnel 0x11 and instance 0 on the connected probe. Availability depends on the board and firmware.",
                "请确认当前探针已枚举 SPI 隧道 0x11 和实例 0。可用功能取决于板型和固件。",
            ));
            ui.label(l.t(
                "Click Pinout… in the hardware bar to view SCK, CS#, MISO, and MOSI pin mappings on your debugger.",
                "点击顶部硬件栏的“引脚…”可查看对应探针的 SCK、CS#、MISO 与 MOSI 接线定义。",
            ));
        });
        section(ui, l.t("Programming workflow", "烧录流程"), |ui| {
            ui.label(l.t(
                "1. Optionally click Detect Flash to read the chip JEDEC ID and SFDP table.",
                "1. 可先点击“识别 Flash”读取 JEDEC ID 与 SFDP 表。",
            ));
            ui.label(l.t(
                "2. Select or drop a .bin image, verify the start address, and click Program & Verify.",
                "2. 选择或拖放 .bin 镜像，确认起始地址后点击“烧录并校验”。",
            ));
            ui.label(l.t(
                "3. For W25Q128JV, use the right panel to toggle Quad Enable (QE) or lock/unlock block protection.",
                "3. 对于 W25Q128JV，可在右侧面板切换四线使能 (QE) 或锁定/解锁区块保护。",
            ));
        });
    }

    pub(super) fn render_spi_notices(&self, ui: &mut egui::Ui, l: Language) {
        section(ui, l.t("Open-source components", "开源组件"), |ui| {
            let max_col = ((ui.available_width() - 28.) * 0.5).max(120.);
            egui::Grid::new("spi-about-licenses")
                .striped(true)
                .spacing([18., 8.])
                .max_col_width(max_col)
                .show(ui, |ui| {
                    kit::caption(ui, l.t("Project", "项目"));
                    kit::caption(ui, l.t("License", "许可证"));
                    ui.end_row();
                    for (project, license, source) in [
                        (
                            "egui / eframe",
                            "MIT OR Apache-2.0",
                            "https://github.com/emilk/egui",
                        ),
                        (
                            "crc32fast",
                            "MIT OR Apache-2.0",
                            "https://github.com/srijs/rust-crc32fast",
                        ),
                        (
                            "nusb",
                            "Apache-2.0 OR MIT",
                            "https://github.com/kevinmehall/nusb",
                        ),
                        ("SFUD", "MIT", "https://github.com/armink/SFUD"),
                        (
                            "Zephyr SPI NOR data",
                            "Apache-2.0",
                            "https://github.com/zephyrproject-rtos/zephyr",
                        ),
                        (
                            "openFPGALoader SPI NOR data",
                            "Apache-2.0",
                            "https://github.com/trabucayre/openFPGALoader",
                        ),
                        ("rfd", "MIT", "https://github.com/PolyMeilex/rfd"),
                        (
                            "tempfile",
                            "MIT OR Apache-2.0",
                            "https://github.com/Stebalien/tempfile",
                        ),
                    ] {
                        ui.hyperlink_to(project, source);
                        ui.add(egui::Label::new(license).wrap());
                        ui.end_row();
                    }
                });
            ui.collapsing(
                l.t("SPI NOR catalog notices", "SPI NOR 目录许可证"),
                |ui| {
                    kit::code(ui, include_str!("../../assets/sfud-LICENSE.txt"));
                    kit::code(ui, include_str!("../../assets/spi-nor-NOTICE.txt"));
                },
            );
        });
    }
}
