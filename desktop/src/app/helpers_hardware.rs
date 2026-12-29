// SPDX-License-Identifier: BSD-3-Clause

use super::*;

pub(crate) fn inspect(
    runtime: &probex_runtime::RuntimeClient,
    id: &str,
) -> Result<Hardware, String> {
    let inspection = runtime
        .inspect_probe(id)
        .map_err(|error| error.to_string())?;
    let probe = inspection.status;
    let capabilities = probe.capabilities;
    let support = JtagFrequencySupport {
        maximum_hz: capabilities.maximum_hz,
        frequency_bitmap: None,
        supports_sub_1mhz: capabilities.supports_sub_1mhz,
        frequencies_hz: capabilities.frequencies_hz,
        cjtag_frequencies_hz: capabilities.cjtag_frequencies_hz,
        arm_swd: capabilities.arm_swd,
        arm_jtag: capabilities.arm_jtag,
        wch_sdi: capabilities.wch_sdi,
        wch_rvswd: capabilities.wch_rvswd,
        arm_memap_dmi: capabilities.arm_memap_dmi,
        available_transports: capabilities
            .available_transports
            .into_iter()
            .map(probex_runtime::kind_byte_of)
            .collect(),
    };
    let native_debug = capabilities.native_debug;
    let tunnels = inspection.tunnels;
    let spi = inspection
        .spi
        .into_iter()
        .find_map(probex_devices::spi::Capabilities::from_probe);
    let build = probe.firmware.clone();
    let version = build
        .as_ref()
        .map(|build| build.version.clone())
        .filter(|version| !version.is_empty())
        .unwrap_or(capabilities.firmware_version);
    let electrical = probe.electrical_capabilities;
    let voltage = electrical
        .as_ref()
        .filter(|cap| cap.supports_status_read)
        .and(probe.electrical);
    let led_brightness = inspection.brightness.map(|percent| LedBrightness {
        current: percent,
        requested: percent,
    });
    let led_state = inspection.led;
    Ok(Hardware {
        version,
        build,
        support,
        native_debug,
        electrical,
        voltage,
        led_brightness,
        led_state,
        status: probe.transport,
        tunnels,
        spi,
    })
}

pub(crate) fn target_voltage(
    ui: &mut egui::Ui,
    l: Language,
    info: &Hardware,
    preset: &mut VoltagePreset,
    can_apply: bool,
) -> bool {
    let Some(cap) = &info.electrical else {
        ui.label(l.t("Voltage capabilities unavailable", "无法读取电压能力"));
        return false;
    };
    ui.spacing_mut().item_spacing.y = 4.;
    let volts = |mv| format!("{:.2} V", f32::from(mv) / 1000.);
    let voltage = info.voltage;
    let read_only = match cap.supported_presets.as_slice() {
        [preset] if !cap.supports_preset_config && *preset as u8 == cap.default_preset => {
            Some(*preset)
        }
        _ => None,
    };
    let follows_vref = read_only == Some(VoltagePreset::Auto);
    let io_text = if follows_vref {
        l.t("Follows VTref", "跟随 VTref").to_owned()
    } else if let Some(mv) = read_only.and_then(VoltagePreset::nominal_mv) {
        format!("{} · {}", volts(mv), l.t("Fixed", "固定"))
    } else if let Some(status) = voltage.filter(|status| status.io_mv != 0) {
        volts(status.io_mv)
    } else {
        "—".to_owned()
    };
    let vref = match voltage.filter(|_| cap.supports_measurement) {
        Some(status) if status.vref_valid => format!(
            "{} · {}",
            volts(status.vref_mv),
            if status.voltage_matched {
                l.t("Matched", "电平匹配")
            } else {
                l.t("Mismatch", "电平不匹配")
            },
        ),
        Some(_) => l.t("No valid reading", "无有效读数").to_owned(),
        None if !cap.supports_measurement => l.t("Unavailable", "不支持").to_owned(),
        None => l.t("Unavailable", "不可用").to_owned(),
    };
    let range_text = if cap.min_vref_mv > 0 && cap.min_vref_mv <= cap.max_vref_mv {
        format!("{}–{}", volts(cap.min_vref_mv), volts(cap.max_vref_mv))
    } else {
        "—".to_owned()
    };
    let guard_text = if cap.supports_loss_detection {
        l.t("Supported", "支持")
    } else {
        l.t("Unavailable", "不支持")
    };
    kit::columns(ui, 0.45, 380., |col, ui| {
        if col == 0 {
            let label = if follows_vref {
                l.t("Target I/O", "目标侧 I/O")
            } else {
                l.t("Debug I/O", "调试 I/O")
            };
            kit::kv_pair(ui, label, &io_text);
            kit::kv_pair(ui, l.t("Range", "兼容范围"), &range_text);
        } else {
            kit::kv_pair(ui, l.t("Target VTref", "目标 VTref"), &vref);
            kit::kv_pair(ui, l.t("Loss guard", "掉压保护"), guard_text);
        }
    });
    if !cap.supports_preset_config || cap.supported_presets.is_empty() {
        kit::kv_pair(
            ui,
            l.t("Level setting", "电平配置"),
            if follows_vref {
                l.t("Automatic · Read only", "自动跟随 · 只读")
            } else {
                l.t("Unavailable", "不可配置")
            },
        );
        return false;
    }

    let preset_label = |preset: VoltagePreset| match preset {
        VoltagePreset::Auto => l.t("Follow VTref", "自动跟随 VTref"),
        _ => preset.label(),
    };
    ui.horizontal_wrapped(|ui| {
        ComboBox::from_id_salt("voltage")
            .selected_text(preset_label(*preset))
            .show_ui(ui, |ui| {
                for choice in &cap.supported_presets {
                    ui.selectable_value(preset, *choice, preset_label(*choice));
                }
            });
        kit::primary_enabled(ui, can_apply, l.t("Apply level", "应用电平")).clicked()
    })
    .inner
}

#[derive(Clone, Copy)]
pub(crate) struct LedPalette {
    pub(crate) blue: Color32,
    pub(crate) green: Color32,
    pub(crate) amber: Color32,
    pub(crate) red: Color32,
}

pub(crate) fn status_led_palette(dark_mode: bool) -> LedPalette {
    // Physical status-LED diode colors rather than WCAG button fills, so Amber stays
    // unmistakably amber (not brown) on light surfaces while still standing out cleanly.
    if dark_mode {
        LedPalette {
            blue: Color32::from_rgb(64, 169, 255),
            green: Color32::from_rgb(46, 213, 115),
            amber: Color32::from_rgb(255, 179, 44),
            red: Color32::from_rgb(255, 92, 92),
        }
    } else {
        LedPalette {
            blue: Color32::from_rgb(37, 115, 245),
            green: Color32::from_rgb(22, 185, 90),
            amber: Color32::from_rgb(245, 158, 11),
            red: Color32::from_rgb(239, 68, 68),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LedKind {
    Color,
    Off,
}

#[derive(Clone, Copy)]
struct LedIndicator<'a> {
    label: &'a str,
    color: Color32,
    kind: LedKind,
    active: bool,
    tooltip: &'a str,
}

fn blend_led_surface(base: Color32, tint: Color32, weight: f32) -> Color32 {
    let mix = |a: u8, b: u8| ((f32::from(a) * (1. - weight) + f32::from(b) * weight).round()) as u8;
    Color32::from_rgb(
        mix(base.r(), tint.r()),
        mix(base.g(), tint.g()),
        mix(base.b(), tint.b()),
    )
}

fn paint_led_dot(ui: &mut egui::Ui, color: Color32, kind: LedKind, active: bool, row_h: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12., row_h), egui::Sense::hover());
    let center = rect.center();
    let painter = ui.painter();
    let dark = ui.visuals().dark_mode;
    let rim = Color32::from_black_alpha(if dark { 110 } else { 48 });
    match (kind, active) {
        (LedKind::Color, true) => {
            let halo_alpha = if dark { 64 } else { 52 };
            painter.circle_filled(
                center,
                5.8,
                Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), halo_alpha),
            );
            painter.circle_filled(center, 3.7, color);
            painter.circle_stroke(center, 3.7, egui::Stroke::new(0.8_f32, rim));
        }
        (LedKind::Color, false) => {
            painter.circle_filled(center, 3.0, color);
            painter.circle_stroke(center, 3.0, egui::Stroke::new(0.75_f32, rim));
        }
        (LedKind::Off, true) => {
            painter.circle_filled(center, 3.5, ui.visuals().extreme_bg_color);
            painter.circle_stroke(center, 3.5, egui::Stroke::new(1.3_f32, color));
        }
        (LedKind::Off, false) => {
            painter.circle_filled(center, 3.1, ui.visuals().faint_bg_color);
            painter.circle_stroke(center, 3.1, egui::Stroke::new(1.1_f32, color));
        }
    }
}

fn led_kv_row(ui: &mut egui::Ui, label: &str, indicator: LedIndicator<'_>) {
    let text_color = if indicator.active {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let row_h = ui.text_style_height(&egui::TextStyle::Small).max(14.);
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 0.;
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), row_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(
                    egui::RichText::new(label)
                        .small()
                        .color(ui.visuals().weak_text_color()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.;
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(indicator.label)
                                .small()
                                .color(text_color),
                        )
                        .truncate(),
                    )
                    .on_hover_text(indicator.tooltip);
                    paint_led_dot(ui, indicator.color, indicator.kind, indicator.active, row_h);
                });
            },
        );
    });
}

fn led_indicator_grid(
    ui: &mut egui::Ui,
    cols: usize,
    gap: f32,
    has_live_state: bool,
    items: &[LedIndicator<'_>],
) {
    let weak_border = ui.visuals().widgets.noninteractive.bg_stroke.color;
    let strong = ui.visuals().strong_text_color();
    let muted = ui.visuals().weak_text_color();
    let surface = ui.visuals().window_fill;
    let neutral_fill = ui.visuals().faint_bg_color;
    let dark = ui.visuals().dark_mode;
    let row_h = ui.text_style_height(&egui::TextStyle::Small).max(14.);
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 0.;
        kit::tile_grid(ui, cols, gap, items.len(), |i, ui| {
            let item = items[i];
            let (fill, border, text_color) = if item.active {
                let fill_w = if dark { 0.16 } else { 0.10 };
                let edge_w = if dark { 0.65 } else { 0.72 };
                (
                    blend_led_surface(surface, item.color, fill_w),
                    blend_led_surface(weak_border, item.color, edge_w),
                    strong,
                )
            } else {
                (
                    neutral_fill,
                    weak_border,
                    if has_live_state { muted } else { strong },
                )
            };
            let resp = egui::Frame::new()
                .fill(fill)
                .stroke(egui::Stroke::new(1.0_f32, border))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(7, 3))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), row_h),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 6.;
                            paint_led_dot(ui, item.color, item.kind, item.active, row_h);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(item.label).small().color(text_color),
                                )
                                .truncate(),
                            );
                        },
                    );
                })
                .response;
            resp.on_hover_text(item.tooltip);
        });
    });
}

pub(crate) fn status_led(
    ui: &mut egui::Ui,
    l: Language,
    build: Option<&FirmwareBuildInfo>,
    brightness: Option<&mut LedBrightness>,
    can_adjust: bool,
    live_state: Option<probex_core::StatusLedState>,
) {
    use probex_core::StatusLedState;
    ui.spacing_mut().item_spacing.y = 4.;
    let configurable = brightness.is_some();
    if let Some(brightness) = brightness {
        kit::row_content(ui, l.t("Brightness", "亮度"), |ui| {
            let total_w = ui.available_width().clamp(88., 190.);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(total_w, 22.),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().slider_width = (total_w - 64.).max(32.);
                        ui.add_enabled(
                            can_adjust,
                            egui::Slider::new(&mut brightness.requested, 0..=100).suffix("%"),
                        )
                        .on_hover_text(l.t("0% turns the status LED off", "0% 熄灭状态灯"));
                    },
                );
            });
        });
    }
    let palette = status_led_palette(ui.visuals().dark_mode);
    let off_color = ui.visuals().weak_text_color();
    match build.map(|info| info.profile_name) {
        Some("hpm5301evklite") => led_kv_row(
            ui,
            l.t("User LED (PA10)", "用户 LED（PA10）"),
            LedIndicator {
                label: l.t("GPIO only", "仅用户 GPIO"),
                color: off_color,
                kind: LedKind::Off,
                active: false,
                tooltip: l.t(
                    "PA10 is not driven as a firmware status LED",
                    "PA10 仅作用户 LED，未用于固件状态指示",
                ),
            },
        ),
        Some("hpm5300evk" | "probex_ob") => led_kv_row(
            ui,
            l.t("Status indication", "状态指示"),
            LedIndicator {
                label: l.t("Unavailable", "不支持"),
                color: off_color,
                kind: LedKind::Off,
                active: false,
                tooltip: l.t("No onboard firmware status LED", "板载无固件状态指示灯"),
            },
        ),
        Some("probex_plus") => {
            ui.label(
                egui::RichText::new(l.t("Status RGB", "RGB 状态灯"))
                    .small()
                    .color(off_color),
            );
            let cols = if ui.available_width() >= 255. { 3 } else { 1 };
            let items = [
                LedIndicator {
                    label: l.t("Waiting", "等待目标"),
                    color: palette.blue,
                    kind: LedKind::Color,
                    active: false,
                    tooltip: l.t("Blue LED · Waiting for target", "蓝色 LED · 等待目标接入"),
                },
                LedIndicator {
                    label: l.t("Ready", "就绪"),
                    color: palette.green,
                    kind: LedKind::Color,
                    active: false,
                    tooltip: l.t("Green LED · Ready", "绿色 LED · 就绪"),
                },
                LedIndicator {
                    label: l.t("Fault", "故障"),
                    color: palette.red,
                    kind: LedKind::Color,
                    active: false,
                    tooltip: l.t(
                        "Red LED · Probe or target fault",
                        "红色 LED · 探针或目标故障",
                    ),
                },
            ];
            led_indicator_grid(ui, cols, 6., false, &items);
        }
        Some("akalink_lite") => {
            let state = match live_state {
                Some(StatusLedState::Off) => {
                    l.t("Both off · USB not configured", "双灯灭 · USB 未配置")
                }
                Some(StatusLedState::WaitingForTarget) => l.t(
                    "Blue blinking · Waiting for VTref",
                    "蓝灯慢闪 · 等待参考电压",
                ),
                Some(StatusLedState::Ready) => l.t("Blue on · Ready", "蓝灯常亮 · 调试就绪"),
                Some(StatusLedState::Error) => {
                    l.t("Yellow on · Check VTref", "黄灯常亮 · 检查参考电压")
                }
                None => l.t("LED state unavailable", "无法读取灯状态"),
            };
            ui.label(state);
            ui.weak(l.t("Yellow flashes during scans.", "扫描时黄灯闪烁。"));
        }
        Some("hslink_pro_v121") => {
            let cols = if ui.available_width() >= 280. { 2 } else { 1 };
            let error_supported = live_state.is_some();
            let is = |state| live_state == Some(state);
            let items = [
                LedIndicator {
                    label: l.t("USB unconfigured", "USB 未配置"),
                    color: if is(StatusLedState::Off) {
                        ui.visuals().strong_text_color()
                    } else {
                        off_color
                    },
                    kind: LedKind::Off,
                    active: is(StatusLedState::Off),
                    tooltip: l.t("LED off · USB not configured", "状态灯熄灭 · USB 未配置"),
                },
                LedIndicator {
                    label: l.t("Waiting target", "等待目标"),
                    color: palette.amber,
                    kind: LedKind::Color,
                    active: is(StatusLedState::WaitingForTarget),
                    tooltip: l.t(
                        "Amber LED · Waiting for target",
                        "琥珀色 LED · 等待目标接入",
                    ),
                },
                LedIndicator {
                    label: l.t("Voltage matched", "电压匹配"),
                    color: palette.green,
                    kind: LedKind::Color,
                    active: is(StatusLedState::Ready),
                    tooltip: l.t("Green LED · VTref & I/O matched", "绿色 LED · 目标电压匹配"),
                },
                if error_supported {
                    LedIndicator {
                        label: l.t("Fault", "故障指示"),
                        color: palette.red,
                        kind: LedKind::Color,
                        active: is(StatusLedState::Error),
                        tooltip: l.t(
                            "Red LED · Probe or target fault",
                            "红色 LED · 探针或目标故障",
                        ),
                    }
                } else {
                    LedIndicator {
                        label: l.t("Fault N/A", "无故障灯"),
                        color: off_color,
                        kind: LedKind::Off,
                        active: false,
                        tooltip: l.t("No dedicated red error LED", "无独立红色故障指示灯"),
                    }
                },
            ];
            led_indicator_grid(ui, cols, 6., error_supported, &items);
            if !configurable {
                led_kv_row(
                    ui,
                    l.t("Brightness", "亮度"),
                    LedIndicator {
                        label: l.t("Unavailable", "不可调"),
                        color: off_color,
                        kind: LedKind::Off,
                        active: false,
                        tooltip: l.t(
                            "Brightness control not supported on this probe",
                            "当前探针不支持亮度调节",
                        ),
                    },
                );
            }
        }
        _ => {
            ui.label(l.t("LED capabilities unknown", "状态灯能力未知"));
        }
    }
}

pub(crate) struct InterfaceRow<'a> {
    pub name: &'a str,
    pub clocks: &'a [u32],
    pub features: &'a [&'a str],
    pub native: bool,
    pub link: &'a str,
}

pub(crate) fn interface_table(ui: &mut egui::Ui, l: Language, rows: &[InterfaceRow<'_>]) {
    let available = ui.available_width();
    let pad_x = 8_f32;
    let gap = 8_f32;
    let inner_w = (available - pad_x * 2.).max(180.);
    let w_name = (inner_w * 0.20).clamp(84., 104.);
    let w_clock = (inner_w * 0.12).clamp(50., 60.);
    let w_link = (inner_w * 0.18).clamp(62., 94.);
    let w_caps = (inner_w - w_name - w_clock - w_link - gap * 3.).max(72.);
    let widths = [w_name, w_clock, w_caps, w_link];

    let layout_cols = |ui: &mut egui::Ui, draw: &mut dyn FnMut(usize, &mut egui::Ui)| {
        let top_left = ui.cursor().min;
        let max_bottom = ui.max_rect().bottom().max(top_left.y);
        let mut offset = 0_f32;
        let mut row_h = 0_f32;
        for (col, &w) in widths.iter().enumerate() {
            let rect = egui::Rect::from_min_max(
                top_left + egui::vec2(offset, 0.),
                egui::pos2(top_left.x + offset + w, max_bottom),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            child.set_width(w);
            child.set_max_width(w);
            draw(col, &mut child);
            row_h = row_h.max(child.min_rect().height());
            offset += w + gap;
        }
        ui.advance_cursor_after_rect(egui::Rect::from_min_size(
            top_left,
            egui::vec2(inner_w, row_h),
        ));
    };

    let prev_y = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 2.;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(pad_x as i8, 3))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            layout_cols(ui, &mut |col, ui| {
                let heading = match col {
                    0 => l.t("Interface", "接口"),
                    1 => l.t("Max clock", "最高时钟"),
                    2 => l.t("Capabilities", "调试能力"),
                    _ => l.t("Link", "链路特性"),
                };
                kit::caption(ui, heading);
            });
        });

    let stripe_fill = ui.visuals().faint_bg_color;
    let accent = ui.visuals().hyperlink_color;
    for (idx, row) in rows.iter().enumerate() {
        let fill = if idx % 2 == 0 {
            stripe_fill
        } else {
            Color32::TRANSPARENT
        };
        egui::Frame::new()
            .fill(fill)
            .corner_radius(egui::CornerRadius::same(kit::RADIUS_SM))
            .inner_margin(egui::Margin::symmetric(pad_x as i8, 4))
            .show(ui, |ui| {
                ui.set_width(inner_w);
                let max_clock = row.clocks.iter().max().copied();
                let capabilities = if row.features.is_empty() && !row.native {
                    l.t("Unreported", "未上报").to_owned()
                } else {
                    let mut labels = row.features.to_vec();
                    if row.native {
                        labels.push(l.t("Native debug", "原生调试"));
                    }
                    labels.join(" · ")
                };
                layout_cols(ui, &mut |col, ui| match col {
                    0 => {
                        if max_clock.is_some() {
                            ui.add(
                                egui::Label::new(egui::RichText::new(row.name).strong()).truncate(),
                            );
                        } else {
                            ui.add(
                                egui::Label::new(egui::RichText::new(row.name).weak()).truncate(),
                            );
                        }
                    }
                    1 => {
                        if let Some(maximum) = max_clock {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(target_picker::clock_label(maximum))
                                        .monospace()
                                        .color(accent),
                                )
                                .truncate(),
                            );
                        } else {
                            ui.weak("—");
                        }
                    }
                    2 => {
                        let text = if max_clock.is_some() {
                            egui::RichText::new(&capabilities)
                        } else {
                            egui::RichText::new(l.t("Unavailable", "不可用")).weak()
                        };
                        ui.add(egui::Label::new(text).wrap());
                    }
                    _ => {
                        if max_clock.is_some() {
                            ui.add(
                                egui::Label::new(egui::RichText::new(row.link).weak()).truncate(),
                            );
                        } else {
                            ui.weak("—");
                        }
                    }
                });
            });
    }
    ui.spacing_mut().item_spacing.y = prev_y;
}

pub(crate) fn native_operation_label(
    l: Language,
    operation: probex_proto::NativeDebugOperation,
) -> &'static str {
    use probex_proto::NativeDebugOperation::*;
    match operation {
        CoreStatus => l.t("Core status", "核心状态"),
        StopSnapshot => l.t("Stop snapshot", "停机快照"),
        Halt => l.t("Halt", "暂停"),
        Resume => l.t("Resume", "继续运行"),
        Step => l.t("Step", "单步"),
        StepWithRegisters => l.t("Step with register snapshot", "单步并读取寄存器快照"),
        Apv2RegisterBatch => l.t("APv2 register batches", "APv2 寄存器批处理"),
        Apv2HardwarePoints => l.t("APv2 breakpoints and watchpoints", "APv2 断点和观察点"),
        FpbExhaustion => l.t("FPB exhaustion reporting", "FPB 资源耗尽报告"),
        WaitResetOrLockup => l.t("Detect reset or lockup during wait", "等待时检测复位或锁死"),
        InstallBreakpointGroup => l.t("Grouped hardware breakpoints", "批量设置硬件断点"),
        Apv2Core => l.t("APv2 core debug", "APv2 核调试"),
        WaitForStop => l.t("Wait for stop", "等待停机"),
        HardwarePointInventory => l.t("Hardware point inventory", "硬件槽位查询"),
        InstallHardwarePoint => l.t(
            "Install breakpoints and watchpoints",
            "设置硬件断点和观察点",
        ),
        RemoveHardwarePoint => l.t("Remove breakpoints and watchpoints", "移除硬件断点和观察点"),
        OperationResult => l.t("Operation result lookup", "操作结果查询"),
        WaitStopSnapshot => l.t("Wait and capture", "等待并采集快照"),
        DmReadv => l.t("DM vector read", "DM 向量读取"),
        DmWalk => l.t("DM stack walk", "DM 栈回溯"),
        GuardedInstructionPatch => l.t("Instruction patch with readback", "指令写入与回读校验"),
        TriggerCandidates => l.t("Trigger-hit candidates", "命中的候选触发器"),
        StepPastOwnedBreakpoint => l.t(
            "Step past a session-owned breakpoint",
            "单步越过当前会话设置的断点",
        ),
    }
}

pub(crate) fn riscv_interface_features(
    l: Language,
    tunnels: &[(u8, u8, u8)],
    wch: bool,
) -> Vec<&'static str> {
    // RISC-V Debug 1.31 routes both WCH transports through direct DMI and DM.
    // Its firmware RTT commands are advertised for the JTAG and cJTAG paths.
    if !tunnels
        .iter()
        .any(|&(id, major, _)| id == 0x01 && major == 1)
    {
        return Vec::new();
    }
    let mut features = vec!["DMI"];
    if tunnels
        .iter()
        .any(|&(id, major, minor)| id == 0x01 && major == 1 && minor >= 31)
    {
        features.extend(["DM", l.t("Registers", "寄存器"), l.t("Memory", "内存")]);
        if !wch {
            features.push("SEGGER RTT");
        }
    }
    features
}

pub(crate) fn arm_interface_features(
    cap: &probex_proto::ArmTransportCapabilities,
) -> Vec<&'static str> {
    use probex_proto::ArmDebugFeature::*;
    let mut names = Vec::new();
    for (feature, text) in [
        (DapRegisters, "DAP"),
        (MemAp, "MEM-AP"),
        (SeggerRtt, "RTT"),
        (TargetReset, "nRESET"),
    ] {
        if cap.features.contains(&feature) {
            names.push(text);
        }
    }
    names
}

pub(crate) fn native_operation_groups(
    ui: &mut egui::Ui,
    l: Language,
    profile: &probex_proto::NativeDebugProfile,
) {
    for (name, ops) in [
        (l.t("Common", "公共原语"), profile.common_operations()),
        (
            l.t("Extensions", "架构扩展"),
            profile.extension_operations(),
        ),
    ] {
        let labels = ops
            .into_iter()
            .map(|op| native_operation_label(l, op))
            .collect::<Vec<_>>()
            .join(" · ");
        let text = if labels.is_empty() {
            l.t("None", "无")
        } else {
            &labels
        };
        ui.horizontal_wrapped(|ui| {
            ui.weak(name);
            ui.label(text);
        });
    }
}
