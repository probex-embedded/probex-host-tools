// SPDX-License-Identifier: BSD-3-Clause

mod codec;

use super::super::*;
use codec::*;
use probex_targets::xpi;

pub(super) fn format_size(bytes: u32) -> String {
    if bytes >= 1024 * 1024 && bytes.is_multiple_of(1024 * 1024) {
        format!("{} MiB", bytes / (1024 * 1024))
    } else if bytes >= 1024 && bytes.is_multiple_of(1024) {
        format!("{} KiB", bytes / 1024)
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f32 / 1024.)
    } else {
        format!("{bytes} B")
    }
}

fn format_hex_addr(addr: u32) -> String {
    format!("0x{:04X}_{:04X}", addr >> 16, addr & 0xFFFF)
}

fn format_hex_word(word: u32) -> String {
    format!("0x{word:08X}")
}

fn combo_u8(
    ui: &mut egui::Ui,
    id: &str,
    width: f32,
    value: &mut u8,
    range: std::ops::RangeInclusive<u8>,
    label: impl Fn(u8) -> String,
) -> bool {
    let mut changed = false;
    ComboBox::from_id_salt(id)
        .width(width)
        .selected_text(label(*value))
        .show_ui(ui, |ui| {
            for opt in range {
                if ui.selectable_value(value, opt, label(opt)).changed() {
                    changed = true;
                }
            }
        });
    changed
}

pub(super) fn draw_xpi_parameters_card(
    ui: &mut egui::Ui,
    l: Language,
    board: &str,
    hpm_address: &mut String,
    hpm_params: &mut Option<[String; 5]>,
    error: &mut Option<String>,
) {
    let banks = xpi::banks(board).unwrap_or_default();
    let active_bank = number(hpm_address)
        .ok()
        .and_then(|address| xpi::bank_for_range(board, u64::from(address), 1).ok())
        .or_else(|| xpi::default_bank(board).ok())
        .or_else(|| banks.first().cloned());

    let Some(bank) = active_bank else {
        ui.weak(l.t(
            "No XPI NOR flash bank is declared for this board.",
            "当前板卡未声明 XPI NOR Flash 分区。",
        ));
        return;
    };

    let colors = kit::SemanticPalette::from_visuals(ui.visuals());
    let custom_mode = hpm_params.is_some();
    let (flash_len, board_declared) = super::hpm::hpm_flash_size(board, &bank);

    // 1. Identity strip + Preset/Custom segmented switch
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.;
        ui.label(egui::RichText::new("HPM XPI NOR").strong());
        kit::badge(
            ui,
            &format!(
                "{} · {}",
                bank.name.to_ascii_uppercase(),
                format_size(flash_len)
            ),
            if custom_mode {
                colors.warning
            } else {
                colors.primary
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut mode = custom_mode;
            if kit::segmented(
                ui,
                &mut mode,
                &[
                    (false, l.t("Default", "默认")),
                    (true, l.t("Custom", "自定义")),
                ],
            ) {
                if mode {
                    *hpm_params = Some(
                        bank.config
                            .script_arguments()
                            .map(|word| format!("{word:#010x}")),
                    );
                } else {
                    *hpm_params = None;
                }
            }
        });
    });

    // Multi-bank selector when a board declares multiple XPI windows (e.g. XPI0 + XPI0_HYBRID).
    if banks.len() > 1 {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            kit::caption(ui, l.t("Bank", "分区"));
            for candidate in &banks {
                let selected = candidate.name == bank.name;
                let text = format!(
                    "{} · {}",
                    candidate.name.to_ascii_uppercase(),
                    format_hex_addr(candidate.config.flash_base)
                );
                if ui.selectable_label(selected, text).clicked() && !selected {
                    *hpm_address = format!("{:#010x}", candidate.config.flash_base);
                    if let Some(params) = hpm_params.as_mut() {
                        params[0] = format!("{:#010x}", candidate.config.flash_base);
                        params[1] = format!("{:#010x}", candidate.config.controller_base);
                    }
                }
            }
        });
    }

    // Keep hardware-fixed base addresses synced with the active bank when overriding options.
    if let Some(params) = hpm_params.as_mut() {
        let base_hex = format!("{:#010x}", bank.config.flash_base);
        let ctrl_hex = format!("{:#010x}", bank.config.controller_base);
        if number(&params[0]).ok() != Some(bank.config.flash_base) {
            params[0] = base_hex;
        }
        if number(&params[1]).ok() != Some(bank.config.controller_base) {
            params[1] = ctrl_hex;
        }
    }

    // 2. Read-only hardware memory window strip
    let end_addr = bank.config.flash_base.saturating_add(bank.length);
    let ilm_ram = format_size(xpi::loader_ram_bytes());
    egui::Frame::new()
        .fill(ui.visuals().window_fill)
        .stroke(ui.visuals().window_stroke)
        .corner_radius(egui::CornerRadius::same(kit::RADIUS_SM))
        .inner_margin(egui::Margin::symmetric(9, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            kit::columns(ui, 0.54, 340., |col, ui| {
                if col == 0 {
                    kit::caption(
                        ui,
                        if board_declared && flash_len != bank.length {
                            l.t("AHB window (max)", "AHB 映射窗口（上限）")
                        } else {
                            l.t("AHB mapped window", "AHB 映射窗口")
                        },
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "{} .. {}",
                                format_hex_addr(bank.config.flash_base),
                                format_hex_addr(end_addr),
                            ))
                            .monospace()
                            .strong(),
                        )
                        .truncate(),
                    )
                    .on_hover_text(l.t(
                        "Hardware-fixed AHB address window of the selected XPI NOR flash bank.",
                        "当前所选 XPI NOR Flash 分区在芯片内的固定 AHB 映射地址窗口。",
                    ));
                } else {
                    kit::caption(ui, l.t("XPI controller · Loader RAM", "XPI 控制器 · 载入 RAM"));
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "{} · ILM {ilm_ram}",
                                format_hex_addr(bank.config.controller_base),
                            ))
                            .monospace()
                            .strong(),
                        )
                        .truncate(),
                    )
                    .on_hover_text(l.t(
                        "Peripheral register base of the XPI controller and borrowed ILM workspace.",
                        "供 HPM BootROM 使用的 XPI 控制器寄存器基址与统一 Flashloader 借用的 ILM 空间。",
                    ));
                }
            });
        });

    let raw_words: Result<(u32, u32, u32), String> = if let Some(params) = hpm_params.as_ref() {
        (|| {
            Ok((
                number(&params[2]).map_err(|e| format!("Header: {e}"))?,
                number(&params[3]).map_err(|e| format!("Option 0: {e}"))?,
                number(&params[4]).map_err(|e| format!("Option 1: {e}"))?,
            ))
        })()
    } else {
        Ok((
            bank.config.configuration_header,
            bank.config.option0,
            bank.config.option1,
        ))
    };

    // 3. Three-word BootROM Option Hex Ribbon + Copy snippet action
    ui.horizontal(|ui| {
        kit::caption(ui, l.t("BootROM option words", "BootROM 配置字"));
        if let Ok((hdr, opt0, opt1)) = raw_words {
            let snippet = format!(
                "PROBEX_ConfigureFlash({:#010x}, {:#010x}, {:#010x}, {:#010x}, {:#010x})",
                bank.config.flash_base, bank.config.controller_base, hdr, opt0, opt1
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.scope(|ui| {
                    kit::copy_button(
                        ui,
                        "copy-hpm-xpi",
                        l.t("Copy", "复制"),
                        l.t("Copied", "已复制"),
                        &snippet,
                    );
                })
                .response
                .on_hover_text(l.t(
                    "Copy PROBEX_ConfigureFlash(...) arguments for .hpscript / GDB",
                    "复制用于 .hpscript / GDB 的 PROBEX_ConfigureFlash(...) 配置语句",
                ));
            });
        }
    });

    match raw_words {
        Ok((hdr, opt0, opt1)) => {
            let decoded = DecodedXpiOptions::from_words(hdr, opt0, opt1);
            draw_word_ribbon(ui, l, decoded, hdr, opt0, opt1, colors);
            if !decoded.header_valid() {
                ui.colored_label(
                    colors.danger,
                    l.t(
                        "Configuration header must be 0xFCF90001 (1 option word) or 0xFCF90002 (2 option words).",
                        "配置头必须是 0xFCF90001（1 个配置字）或 0xFCF90002（2 个配置字）。",
                    ),
                );
            }
            if let Some(params) = hpm_params.as_mut() {
                let mut edited = decoded;
                if draw_option_editor(ui, l, &mut edited) {
                    let (new_hdr, new_opt0, new_opt1) = edited.to_words();
                    params[2] = format!("{new_hdr:#010x}");
                    params[3] = format!("{new_opt0:#010x}");
                    params[4] = format!("{new_opt1:#010x}");
                }
            } else {
                draw_decoded_summary(ui, l, decoded, colors);
            }
        }
        Err(parse_err) => {
            ui.colored_label(colors.danger, parse_err);
        }
    }

    // 4. Raw hex drawer + quick reset in Custom mode
    if let Some(params) = hpm_params.as_mut() {
        let mut reset = false;
        ui.collapsing(l.t("Raw hex words", "原始十六进制字"), |ui| {
            let items = [("Header", 2usize), ("Option 0", 3), ("Option 1", 4)];
            let gap = 8.;
            let cols = if ui.available_width() >= 340. { 3 } else { 1 };
            let cell_w = ((ui.available_width() - gap * (cols - 1) as f32) / cols as f32)
                .floor()
                .max(96.);
            for chunk in items.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for &(title, idx) in chunk {
                        ui.allocate_ui_with_layout(
                            egui::vec2(cell_w, 0.),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                kit::caption(ui, title);
                                ui.add(
                                    kit::input(&mut params[idx], (cell_w - 4.).max(80.))
                                        .font(egui::TextStyle::Monospace)
                                        .hint_text("0x00000000"),
                                );
                            },
                        );
                    }
                });
            }
        });
        if ui
            .button(l.t("Reload board defaults", "恢复板卡默认参数"))
            .clicked()
        {
            match xpi::default_bank(board) {
                Ok(default_bank) => {
                    *hpm_address = format!("{:#010x}", default_bank.config.flash_base);
                    reset = true;
                }
                Err(err) => *error = Some(err),
            }
        }
        if reset {
            *hpm_params = None;
        }
    }
}

fn draw_word_ribbon(
    ui: &mut egui::Ui,
    l: Language,
    decoded: DecodedXpiOptions,
    hdr: u32,
    opt0: u32,
    opt1: u32,
    colors: kit::SemanticPalette,
) {
    let hdr_sub = if decoded.header_valid() {
        if decoded.option1_active() {
            l.t("Tag · 2 words", "魔数 · 2 字")
        } else {
            l.t("Tag · 1 word", "魔数 · 1 字")
        }
    } else {
        l.t("Invalid tag", "魔数无效")
    };
    let tiles = [
        (
            "HEADER",
            format_hex_word(hdr),
            hdr_sub,
            if decoded.header_valid() {
                colors.primary
            } else {
                colors.danger
            },
            true,
        ),
        (
            "OPTION 0",
            format_hex_word(opt0),
            l.t("Protocol · Clock", "协议 · 时钟"),
            colors.primary,
            true,
        ),
        (
            "OPTION 1",
            format_hex_word(opt1),
            if decoded.option1_active() {
                l.t("Pinout · I/O", "引脚 · 电平")
            } else {
                l.t("Inactive", "未启用")
            },
            if decoded.option1_active() {
                colors.success
            } else {
                ui.visuals().weak_text_color()
            },
            decoded.option1_active(),
        ),
    ];
    let visuals = ui.visuals().clone();
    let cols = if ui.available_width() >= 360. { 3 } else { 1 };
    if cols == 3 {
        let frame = egui::Frame::new()
            .fill(visuals.window_fill)
            .stroke(visuals.window_stroke)
            .corner_radius(egui::CornerRadius::same(kit::RADIUS_SM))
            .inner_margin(egui::Margin::ZERO)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let total_w = ui.available_width();
                let cell_w = (total_w / 3.).floor().max(80.);
                let top_left = ui.cursor().min;
                let max_bottom = ui.max_rect().bottom().max(top_left.y);
                let mut row_h = 0_f32;
                for (i, &(name, ref hex, sub, accent, active)) in tiles.iter().enumerate() {
                    let x0 = top_left.x + i as f32 * cell_w;
                    let w = if i == 2 {
                        (total_w - cell_w * 2.).max(80.)
                    } else {
                        cell_w
                    };
                    let rect = egui::Rect::from_min_max(
                        egui::pos2(x0, top_left.y),
                        egui::pos2(x0 + w, max_bottom),
                    );
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(rect)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    egui::Frame::NONE
                        .inner_margin(egui::Margin::symmetric(9, 6))
                        .show(&mut child, |ui| {
                            ui.set_width((w - 18.).max(64.));
                            ui.spacing_mut().item_spacing.y = 2.;
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(name)
                                            .size(9.5)
                                            .strong()
                                            .monospace()
                                            .color(visuals.weak_text_color()),
                                    )
                                    .truncate(),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(sub).size(10.).color(
                                                    if active {
                                                        accent
                                                    } else {
                                                        visuals.weak_text_color()
                                                    },
                                                ),
                                            )
                                            .truncate(),
                                        );
                                    },
                                );
                            });
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(hex)
                                        .size(12.5)
                                        .monospace()
                                        .strong()
                                        .color(if active {
                                            visuals.strong_text_color()
                                        } else {
                                            visuals.weak_text_color()
                                        }),
                                )
                                .truncate(),
                            );
                        });
                    row_h = row_h.max(child.min_rect().height());
                }
                let strip = egui::Rect::from_min_size(top_left, egui::vec2(total_w, row_h));
                ui.advance_cursor_after_rect(strip);
                for i in 1..3 {
                    let x = top_left.x + i as f32 * cell_w;
                    ui.painter()
                        .vline(x, strip.y_range(), visuals.window_stroke);
                }
            });
        let _ = frame;
    } else {
        for &(name, ref hex, sub, accent, active) in &tiles {
            egui::Frame::new()
                .fill(visuals.window_fill)
                .stroke(visuals.window_stroke)
                .corner_radius(egui::CornerRadius::same(kit::RADIUS_SM))
                .inner_margin(egui::Margin::symmetric(9, 5))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(name)
                                .size(10.)
                                .strong()
                                .monospace()
                                .color(visuals.weak_text_color()),
                        );
                        ui.label(
                            egui::RichText::new(hex)
                                .monospace()
                                .strong()
                                .color(if active {
                                    visuals.strong_text_color()
                                } else {
                                    visuals.weak_text_color()
                                }),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(egui::RichText::new(sub).size(10.).color(if active {
                                accent
                            } else {
                                visuals.weak_text_color()
                            }));
                        });
                    });
                });
        }
    }
}

fn draw_decoded_summary(
    ui: &mut egui::Ui,
    l: Language,
    d: DecodedXpiOptions,
    colors: kit::SemanticPalette,
) {
    let dummy = if d.dummy_cycles == 0 {
        l.t("Auto", "自动").to_owned()
    } else {
        format!("{} cyc", d.dummy_cycles)
    };
    let drive = if d.drive_strength == 0 {
        l.t("Default", "默认").to_owned()
    } else {
        format!("{}", d.drive_strength)
    };
    let pads = format!(
        "{} → {}",
        pads_label(d.cmd_pads_after_por),
        pads_label(d.cmd_pads_after_init)
    );
    kit::columns(ui, 0.52, 380., |col, ui| {
        ui.spacing_mut().item_spacing.y = 4.;
        if col == 0 {
            kit::caption(
                ui,
                l.t("Protocol & timing (Option 0)", "协议与时序（Option 0）"),
            );
            kit::kv_pair(ui, l.t("Probe mode", "探测模式"), probe_label(d.probe_type));
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(l.t("XPI clock", "XPI 时钟"))
                        .small()
                        .color(ui.visuals().weak_text_color()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(freq_label(l, d.freq_opt))
                            .small()
                            .strong()
                            .monospace()
                            .color(colors.primary),
                    );
                });
            });
            kit::kv_pair(
                ui,
                l.t("Quad Enable", "Quad 使能"),
                quad_enable_label(l, d.quad_enable_seq),
            );
            kit::kv_pair(ui, l.t("Dummy cycles", "空周期"), &dummy);
            kit::kv_pair(ui, l.t("Cmd pads", "命令线宽"), &pads);
            if d.misc != 0 {
                kit::kv_pair(ui, l.t("Misc mode", "附加模式"), misc_label(l, d.misc));
            }
        } else {
            ui.horizontal(|ui| {
                kit::caption(ui, l.t("Pinout & I/O (Option 1)", "引脚与电气（Option 1）"));
                if !d.option1_active() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(l.t("Defaulted", "使用默认"))
                                .size(10.5)
                                .color(ui.visuals().weak_text_color()),
                        );
                    });
                }
            });
            ui.add_enabled_ui(d.option1_active(), |ui| {
                kit::kv_pair(
                    ui,
                    l.t("Connection", "连接通道"),
                    connection_label(d.connection_sel),
                );
                kit::kv_pair(
                    ui,
                    l.t("Pin group", "引脚组"),
                    pin_group_label(l, d.pin_group_sel),
                );
                kit::kv_pair(
                    ui,
                    l.t("I/O voltage", "I/O 电平"),
                    io_voltage_label(d.io_voltage),
                );
                kit::kv_pair(ui, l.t("Drive strength", "驱动强度"), &drive);
            });
        }
    });
}

fn draw_option_editor(ui: &mut egui::Ui, l: Language, d: &mut DecodedXpiOptions) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.;
        kit::caption(ui, l.t("Option words", "配置字数"));
        let mut two_words = d.words >= 2;
        if kit::segmented(
            ui,
            &mut two_words,
            &[
                (false, l.t("1 word (Opt0)", "1 字（仅 Opt0）")),
                (true, l.t("2 words (Opt0+1)", "2 字（Opt0+1）")),
            ],
        ) {
            d.tag = XPI_NOR_OPTION_TAG;
            d.header_reserved = 0;
            d.words = if two_words { 2 } else { 1 };
            changed = true;
        }
    });

    kit::columns(ui, 0.5, 420., |col, ui| {
        let ctrl_w = (ui.available_width() - 4.).clamp(96., 210.);
        ui.spacing_mut().item_spacing.y = 5.;
        if col == 0 {
            kit::caption(
                ui,
                l.t("Protocol & timing (Option 0)", "协议与时序（Option 0）"),
            );
            kit::caption(ui, l.t("XPI clock", "XPI 时钟"));
            changed |= combo_u8(ui, "hpm-xpi-freq", ctrl_w, &mut d.freq_opt, 1..=9, |o| {
                freq_label(l, o)
            });
            kit::caption(ui, l.t("Probe mode", "探测模式"));
            changed |= combo_u8(
                ui,
                "hpm-xpi-probe",
                ctrl_w,
                &mut d.probe_type,
                0..=11,
                probe_label,
            );
            kit::caption(ui, l.t("Quad Enable sequence", "Quad 使能序列"));
            changed |= combo_u8(
                ui,
                "hpm-xpi-qe",
                ctrl_w,
                &mut d.quad_enable_seq,
                0..=4,
                |o| quad_enable_label(l, o),
            );
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(l.t("Dummy (0=Auto)", "空周期（0=自动）"))
                        .small()
                        .color(ui.visuals().weak_text_color()),
                );
                changed |= ui
                    .add(egui::DragValue::new(&mut d.dummy_cycles).range(0..=255))
                    .changed();
            });
            let pad_w = ((ctrl_w - 8.) / 2.).clamp(54., 96.);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                ui.vertical(|ui| {
                    kit::caption(ui, l.t("POR pads", "上电线宽"));
                    changed |= combo_u8(
                        ui,
                        "hpm-xpi-por-pads",
                        pad_w,
                        &mut d.cmd_pads_after_por,
                        0..=3,
                        |o| pads_label(o).to_owned(),
                    );
                });
                ui.vertical(|ui| {
                    kit::caption(ui, l.t("Init pads", "初始化线宽"));
                    changed |= combo_u8(
                        ui,
                        "hpm-xpi-init-pads",
                        pad_w,
                        &mut d.cmd_pads_after_init,
                        0..=3,
                        |o| pads_label(o).to_owned(),
                    );
                });
            });
        } else {
            kit::caption(ui, l.t("Pinout & I/O (Option 1)", "引脚与电气（Option 1）"));
            ui.add_enabled_ui(d.option1_active(), |ui| {
                kit::caption(ui, l.t("Connection", "连接通道"));
                changed |= combo_u8(
                    ui,
                    "hpm-xpi-conn",
                    ctrl_w,
                    &mut d.connection_sel,
                    0..=4,
                    connection_label,
                );
                kit::caption(ui, l.t("Pin group", "引脚组"));
                changed |= combo_u8(
                    ui,
                    "hpm-xpi-pins",
                    ctrl_w,
                    &mut d.pin_group_sel,
                    0..=1,
                    |o| pin_group_label(l, o),
                );
                kit::caption(ui, l.t("I/O voltage", "I/O 电平"));
                let mut v18 = d.io_voltage == 1;
                if kit::segmented(ui, &mut v18, &[(false, "3.0 V"), (true, "1.8 V")]) {
                    d.io_voltage = u8::from(v18);
                    changed = true;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(l.t("Drive (0=Default)", "驱动（0=默认）"))
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                    changed |= ui
                        .add(egui::DragValue::new(&mut d.drive_strength).range(0..=255))
                        .changed();
                });
            });
            kit::caption(ui, l.t("Misc mode (Opt0)", "附加模式（Opt0）"));
            changed |= combo_u8(ui, "hpm-xpi-misc", ctrl_w, &mut d.misc, 0..=3, |o| {
                misc_label(l, o)
            });
        }
    });

    changed
}
