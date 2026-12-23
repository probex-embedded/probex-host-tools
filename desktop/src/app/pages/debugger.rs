// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;

impl App {
    pub(crate) fn debugger(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        self.tcp_controls(ui);
        let can_apply = !self.busy() && !self.pending;
        let can_adjust_led = !self.pending && (can_apply || self.led_write_pending);
        let Some(info) = self.hardware.as_ref() else {
            let discovered = self.discovered_probes();
            let devices: Vec<_> = self
                .devices
                .iter()
                .chain(&discovered)
                .filter(|d| d.id.starts_with("tcp://") == self.tcp_mode)
                .collect();
            let hint = if self.tcp_mode {
                l.t(
                    "Enter an address or scan the LAN, then choose a probe.",
                    "输入地址，或扫描局域网后选择探针。",
                )
            } else {
                l.t(
                    "Connect a USB probe or switch to TCP for network probes.",
                    "接入 USB 探针，或切换到 TCP 连接网络探针。",
                )
            };
            let mut refresh = false;
            let mut choice = None;
            kit::balanced_columns(
                ui,
                "debugger-disconnected",
                0.64,
                670.,
                |index, target_bottom, ui| {
                    if index == 0 {
                        kit::card_to_bottom(
                            ui,
                            l.t("Probes", "探针"),
                            target_bottom,
                            |ui| {
                        if devices.is_empty() {
                            let accent = ui.visuals().hyperlink_color;
                            ui.horizontal(|ui| {
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(40., 40.),
                                    egui::Sense::hover(),
                                );
                                ui.painter().rect_filled(
                                    rect,
                                    9.,
                                    accent.linear_multiply(if ui.visuals().dark_mode {
                                        0.18
                                    } else {
                                        0.10
                                    }),
                                );
                                ui.painter().rect_stroke(
                                    rect,
                                    9.,
                                    egui::Stroke::new(1_f32, accent.linear_multiply(0.32)),
                                    egui::StrokeKind::Inside,
                                );
                                kit::draw_chip(ui, rect.center(), accent);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.;
                                    ui.label(
                                        egui::RichText::new(l.t(
                                            "Ready for ProbeX",
                                            "等待接入 ProbeX 调试器",
                                        ))
                                        .size(15.)
                                        .strong(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(hint)
                                            .small()
                                            .color(ui.visuals().weak_text_color()),
                                        )
                                        .wrap(),
                                    );
                                });
                            });
                            ui.add_space(4.);
                            for (idx, step) in [
                                if self.tcp_mode {
                                    l.t("Use the probe IP or DHCP name, for example probex-abcdef.", "填写探针 IP 或 DHCP 主机名，例如 probex-abcdef。")
                                } else {
                                    l.t("Plug in your ProbeX probe and verify that target VTref is powered.", "接入 ProbeX 探针，并确认目标板 VTref 供电正常。")
                                },
                                l.t(
                                    "Inspect debug protocols, clock limits and pinout on this page.",
                                    "在本页查看调试接口、时钟上限与开发板引脚分布。",
                                ),
                                l.t(
                                    "Switch to Programmer, GDB Server, Console or Inspector (Ctrl+K).",
                                    "前往烧录器、GDB Server、控制台或在线检视（Ctrl+K 快速跳转）。",
                                ),
                            ]
                            .into_iter()
                            .enumerate()
                            {
                                ui.scope(|ui| {
                                    ui.spacing_mut().interact_size.y = 18.;
                                    ui.horizontal(|ui| {
                                        let (badge, _) = ui.allocate_exact_size(
                                            egui::vec2(18., 18.),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().circle_filled(
                                            badge.center(),
                                            9.,
                                            accent.linear_multiply(if ui.visuals().dark_mode {
                                                0.22
                                            } else {
                                                0.12
                                            }),
                                        );
                                        ui.painter().text(
                                            badge.center(),
                                            egui::Align2::CENTER_CENTER,
                                            (idx + 1).to_string(),
                                            egui::FontId::proportional(11.),
                                            accent,
                                        );
                                        ui.add(egui::Label::new(step).wrap());
                                    });
                                });
                            }
                            ui.add_space(4.);
                            ui.horizontal_wrapped(|ui| {
                                if !self.tcp_mode && kit::primary_enabled(
                                    ui,
                                    !self.pending,
                                    l.t("Refresh probes", "刷新探针"),
                                )
                                .clicked()
                                {
                                    refresh = true;
                                }
                                if ui.button(l.t("Open Help", "查看帮助")).clicked() {
                                    self.page = Page::Help;
                                }
                            });
                        } else {
                            let height = ui.text_style_height(&egui::TextStyle::Body)
                                + ui.spacing().item_spacing.y
                                + ui.text_style_height(&egui::TextStyle::Small);
                            for &device in &devices {
                                ui.allocate_ui_with_layout(
                                    egui::vec2(ui.available_width(), height.max(38.)),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        let (rect, _) = ui.allocate_exact_size(
                                            egui::vec2(38., 38.),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().rect_filled(
                                            rect,
                                            9.,
                                            ui.visuals().faint_bg_color,
                                        );
                                        kit::draw_chip(
                                            ui,
                                            rect.center(),
                                            ui.visuals().hyperlink_color,
                                        );
                                        ui.vertical(|ui| {
                                            ui.strong(&device.label);
                                            ui.label(
                                                egui::RichText::new(if device.id.starts_with("tcp://") {
                                                    device.id.clone()
                                                } else {
                                                    format!("{:04X}:{:04X}  ·  {}",device.vendor_id,device.product_id,device.id)
                                                })
                                                .monospace()
                                                .small()
                                                .weak(),
                                            );
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .add_enabled(
                                                        can_apply,
                                                        egui::Button::new(if self.tcp_mode {l.t("Connect", "连接")} else {l.t("Select", "选择")}),
                                                    )
                                                    .clicked()
                                                {
                                                    choice = Some(device.id.clone());
                                                }
                                            },
                                        );
                                    },
                                );
                                if devices.last().copied() != Some(device) {
                                    ui.separator();
                                }
                            }
                            ui.add_space(2.);
                            ui.weak(l.t(
                                "Select a device to inspect firmware, interfaces and electrical status.",
                                "点击“选择”即可读取固件信息、接口能力与目标电平。",
                            ));
                        }
                    })
                    .1
                    } else {
                        kit::card(ui, l.t("Connection", "连接状态"), |ui| {
                            let colors = kit::SemanticPalette::from_visuals(ui.visuals());
                            let (state, color) = if self.pending {
                                (l.t("Reading device", "正在读取设备"), colors.warning)
                            } else if devices.is_empty() {
                                (
                                    l.t("Waiting for a probe", "等待连接探针"),
                                    ui.visuals().weak_text_color(),
                                )
                            } else {
                                (
                                    l.t("Waiting for selection", "等待选择调试器"),
                                    colors.primary,
                                )
                            };
                            ui.horizontal_wrapped(|ui| {
                                kit::badge(ui, state, color);
                            });
                            let note = if devices.is_empty() {
                                hint
                            } else {
                                l.t(
                                "Select a debugger to read its firmware, available interfaces and electrical capabilities.",
                                "选择调试器后，即可读取固件、调试接口及电气能力。",
                            )
                            };
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(note)
                                        .small()
                                        .color(ui.visuals().weak_text_color()),
                                )
                                .wrap(),
                            );
                        });
                        kit::card_to_bottom(
                            ui,
                            l.t("Supported hardware", "支持的硬件矩阵"),
                            target_bottom,
                            |ui| {
                                ui.spacing_mut().item_spacing.y = 4.;
                                kit::kv_pair(
                                    ui,
                                    l.t("Probe families", "探针系列"),
                                    "Lite / PLUS / OB / Ethernet",
                                );
                                kit::kv_pair(ui, "RISC-V", "JTAG · cJTAG · RTT · XPI");
                                kit::kv_pair(ui, "Arm CoreSight", "SWD · JTAG · FLM · DFP");
                                kit::kv_pair(ui, "WCH / Serial", "SDI · RVSWD · CDC-UART · SPI");
                            },
                        )
                        .1
                    }
                },
            );
            if refresh {
                self.refresh();
            }
            if let Some(choice) = choice {
                if choice == self.selected {
                    self.inspect();
                } else {
                    self.select_probe(choice);
                }
            }
            return;
        };

        let mut apply = false;
        let board = info.build.as_ref().and_then(pinout::Board::from_firmware);
        let mut led = info.led_brightness;
        {
            let colors = kit::SemanticPalette::from_visuals(ui.visuals());
            let probe_name = board
                .map(pinout::Board::name)
                .or_else(|| {
                    self.devices
                        .iter()
                        .find(|dev| dev.id == self.selected)
                        .map(|dev| dev.label.as_str())
                })
                .unwrap_or("ProbeX");
            let fw_tag = info
                .build
                .as_ref()
                .map(|build| build.version.as_str())
                .filter(|v| !v.is_empty())
                .unwrap_or(info.version.as_str());
            let (vtref_val, vtref_detail, vtref_color, vtref_bar) = match info.voltage {
                Some(status) if status.vref_valid => (
                    format!("{:.2} V", f32::from(status.vref_mv) / 1000.),
                    if status.voltage_matched {
                        l.t("Matched", "已匹配")
                    } else {
                        l.t("Mismatch", "不匹配")
                    },
                    if status.voltage_matched {
                        colors.success
                    } else {
                        colors.warning
                    },
                    Some(f32::from(status.vref_mv) / 5000.),
                ),
                _ => (
                    "—".to_owned(),
                    l.t("No signal", "无信号"),
                    ui.visuals().weak_text_color(),
                    Some(0.),
                ),
            };
            let max_clk = if info.support.maximum_hz > 0 {
                target_picker::clock_label(info.support.maximum_hz)
            } else {
                "—".to_owned()
            };
            let port_detail = match info.status {
                Some(status) if status.configured => format!(
                    "{} · {}",
                    l.t("Active", "活动"),
                    target_picker::clock_label(status.clock_hz)
                ),
                _ => l.t("Idle", "空闲").to_owned(),
            };
            let active_links = (1u8..=6)
                .filter(|&kind| !info.support.transport_clocks(kind).is_empty())
                .count();
            let proto_val = if l == Language::Chinese {
                format!("{active_links} 接口")
            } else {
                format!("{active_links} links")
            };
            let tunnel_detail = if l == Language::Chinese {
                format!("{} 隧道", info.tunnels.len())
            } else {
                format!("{} tunnels", info.tunnels.len())
            };
            let tiles = [
                (
                    l.t("PROBE", "探针型号"),
                    probe_name.to_owned(),
                    fw_tag.to_owned(),
                    colors.primary,
                    false,
                    None,
                ),
                (
                    l.t("TARGET VTREF", "目标电平"),
                    vtref_val,
                    vtref_detail.to_owned(),
                    vtref_color,
                    true,
                    vtref_bar,
                ),
                (
                    l.t("MAX CLOCK", "最高时钟"),
                    max_clk,
                    port_detail,
                    colors.primary,
                    true,
                    None,
                ),
                (
                    l.t("CAPABILITIES", "协议能力"),
                    proto_val,
                    tunnel_detail,
                    colors.success,
                    false,
                    None,
                ),
            ];
            let cols = if ui.available_width() >= 680. { 4 } else { 2 };
            kit::tile_grid(ui, cols, 8., tiles.len(), |index, ui| {
                let (label, value, detail, accent, mono, bar) = &tiles[index];
                kit::metric_tile(ui, label, value, detail, *accent, *mono, *bar);
            });
            ui.add_space(2.);
        }
        let mut open_pinout = None;
        kit::balanced_columns(
            ui,
            "debugger-connected",
            0.56,
            860.,
            |index, target_bottom, ui| {
                let Some(info) = self.hardware.as_ref() else {
                    return 0.;
                };
                if index == 0 {
                    kit::card(ui, l.t("Debug interfaces", "调试接口"), |ui| {
                        let riscv = riscv_interface_features(l, &info.tunnels, false);
                        let wch = riscv_interface_features(l, &info.tunnels, true);
                        let mut sdi = wch.clone();
                        if info
                            .support
                            .wch_sdi
                            .as_ref()
                            .is_some_and(|cap| cap.interface_register_access)
                        {
                            sdi.push(l.t("Interface registers", "接口寄存器"));
                        }
                        let rvswd_link = match info.support.wch_rvswd.as_ref() {
                            Some(cap) if cap.short_frame && cap.long_frame => {
                                l.t("Short / long frame", "短帧 / 长帧")
                            }
                            Some(cap) if cap.short_frame => l.t("Short frame", "短帧"),
                            Some(cap) if cap.long_frame => l.t("Long frame", "长帧"),
                            _ => l.t("2-wire", "两线"),
                        };
                        let arm_swd = info
                            .support
                            .arm_swd
                            .as_ref()
                            .map_or_else(Vec::new, arm_interface_features);
                        let arm_jtag = info
                            .support
                            .arm_jtag
                            .as_ref()
                            .map_or_else(Vec::new, arm_interface_features);
                        let rows = [
                            (1, "RISC-V JTAG", riscv.as_slice(), l.t("4-wire", "四线")),
                            (2, "RISC-V cJTAG", riscv.as_slice(), "OScan1"),
                            (3, "Arm SWD", arm_swd.as_slice(), l.t("2-wire", "两线")),
                            (4, "Arm JTAG", arm_jtag.as_slice(), l.t("4-wire", "四线")),
                            (5, "WCH SDI", sdi.as_slice(), l.t("Single-wire", "单线")),
                            (6, "WCH RVSWD", wch.as_slice(), rvswd_link),
                        ]
                        .map(|(kind, name, features, link)| InterfaceRow {
                            name,
                            clocks: info.support.transport_clocks(kind),
                            features,
                            native: info
                                .native_debug
                                .as_ref()
                                .is_some_and(|caps| !caps.operations_on(kind).is_empty()),
                            link,
                        });
                        interface_table(ui, l, &rows);
                        for (kind, name) in [(5, "WCH SDI"), (6, "WCH RVSWD")] {
                            let clocks = info.support.transport_clocks(kind);
                            if let Some(hz) = probex_core::wch_recommended_hz(kind, clocks) {
                                let title = format!(
                                    "{name} · {} {} · {} {}",
                                    clocks.len(),
                                    l.t("rates", "档"),
                                    l.t("Auto", "自动"),
                                    target_picker::clock_label(hz)
                                );
                                ui.collapsing(title, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for &clock in clocks {
                                            ui.label(target_picker::clock_label(clock));
                                        }
                                    });
                                    if kind == 5 {
                                        ui.weak(l.t(
                                            "CH32X315 on PLUS was verified at 5–10 MHz.",
                                            "PLUS 上 CH32X315 已验证 5–10 MHz。",
                                        ));
                                    }
                                });
                            }
                        }
                        if let Some(caps) = &info.native_debug {
                            let profiles = [
                                ("Cortex-M", caps.cortex_m.as_ref()),
                                ("RV32", caps.rv32.as_ref()),
                            ];
                            let has_operations = |profile: &probex_proto::NativeDebugProfile| {
                                !profile.operations.is_empty()
                            };
                            if profiles
                                .iter()
                                .any(|(_, profile)| profile.is_some_and(has_operations))
                            {
                                ui.collapsing(l.t("Native debug primitives", "原生调试原语"), |ui| {
                                    for (architecture, profile) in profiles {
                                        let Some(profile) = profile.filter(|profile| has_operations(profile)) else {
                                            continue;
                                        };
                                        ui.label(egui::RichText::new(architecture).strong());
                                        native_operation_groups(ui,l,profile);
                                    }
                                    ui.weak(l.t(
                                        "Available operations and hardware slots depend on the attached core.",
                                        "实际可用的操作与硬件槽位取决于所选目标核心。",
                                    ));
                                });
                            }
                        }
                    });
                    kit::card_to_bottom(
                        ui,
                        l.t("Tunnel instances", "隧道实例"),
                        target_bottom,
                        |ui| {
                            if info.tunnels.is_empty() {
                                ui.label(
                                    l.t("No tunnel catalog returned.", "固件未返回隧道清单。"),
                                );
                            } else {
                                let cols = if ui.available_width() >= 460. {
                                    3
                                } else if ui.available_width() >= 256. {
                                    2
                                } else {
                                    1
                                };
                                kit::tile_grid(ui, cols, 6., info.tunnels.len(), |idx, ui| {
                                    let (id, major, minor) = info.tunnels[idx];
                                    let name = match id {
                                        0x00 => "Control",
                                        0x01 => "RISC-V Debug",
                                        0x02 => "Raw JTAG",
                                        0x03 => "Arm CoreSight",
                                        0x04 => "WCH Direct",
                                        0x05 => "Raw cJTAG",
                                        0x11 => "SPI",
                                        0x12 => "GPIO",
                                        _ => l.t("Custom", "扩展"),
                                    };
                                    let inner_w = (ui.available_width() - 18.).max(60.);
                                    egui::Frame::new()
                                        .fill(ui.visuals().faint_bg_color)
                                        .stroke(ui.visuals().window_stroke)
                                        .corner_radius(egui::CornerRadius::same(kit::RADIUS_SM + 1))
                                        .inner_margin(egui::Margin::symmetric(8, 5))
                                        .show(ui, |ui| {
                                            ui.vertical(|ui| {
                                                ui.set_width(inner_w);
                                                ui.set_max_width(inner_w);
                                                ui.spacing_mut().interact_size.y = 0.;
                                                ui.horizontal(|ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(name)
                                                                .small()
                                                                .strong(),
                                                        )
                                                        .truncate(),
                                                    );
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            ui.label(
                                                        egui::RichText::new(format!(
                                                            "v{major}.{minor}"
                                                        ))
                                                        .small()
                                                        .monospace()
                                                        .color(ui.visuals().hyperlink_color),
                                                    );
                                                        },
                                                    );
                                                });
                                            });
                                        });
                                });
                            }
                        },
                    )
                    .1
                } else {
                    kit::card(ui, l.t("Connection & firmware", "连接与固件"), |ui| {
                        ui.spacing_mut().item_spacing.y = 4.;
                        let device = self.devices.iter().find(|dev| dev.id == self.selected);
                        if let Some(device) = device {
                            let serial = device
                                .serial_number
                                .as_deref()
                                .filter(|s| !s.is_empty())
                                .unwrap_or(l.t("Unreported", "未上报"));
                            ui.scope(|ui| {
                                ui.spacing_mut().interact_size.y = 0.;
                                kit::row_content(
                                    ui,
                                    if device.id.starts_with("tcp://") {
                                        l.t("Endpoint", "网络地址")
                                    } else {
                                        l.t("Serial number", "序列号")
                                    },
                                    |ui| {
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let value = egui::RichText::new(serial).small();
                                                let value = if device
                                                    .serial_number
                                                    .as_deref()
                                                    .is_some_and(|s| !s.is_empty())
                                                {
                                                    value.monospace()
                                                } else {
                                                    value
                                                };
                                                ui.add(
                                                    egui::Label::new(value)
                                                        .selectable(true)
                                                        .truncate(),
                                                );
                                            },
                                        );
                                    },
                                );
                            });
                        }
                        if let Some(board) = board {
                            ui.scope(|ui| {
                                ui.spacing_mut().interact_size.y = 0.;
                                ui.spacing_mut().button_padding = egui::vec2(6., 2.);
                                kit::row_content(ui, l.t("Board", "开发板"), |ui| {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .small_button(
                                                    egui::RichText::new(
                                                        l.t("Pinout…", "引脚分布…"),
                                                    )
                                                    .small()
                                                    .color(ui.visuals().hyperlink_color),
                                                )
                                                .clicked()
                                            {
                                                open_pinout = board.modes(info.pinout()).next();
                                            }
                                            ui.label(egui::RichText::new(board.name()).small());
                                        },
                                    );
                                });
                            });
                        } else {
                            let profile = info
                                .build
                                .as_ref()
                                .map(|fw| fw.profile_name)
                                .filter(|name| !name.is_empty())
                                .unwrap_or(l.t("Unknown", "未识别"));
                            kit::kv_pair(ui, l.t("Board", "开发板"), profile);
                        }
                        ui.add_space(2.);
                        let device_name = device.map(|dev| dev.label.as_str()).unwrap_or("—");
                        let vid_pid = device
                            .map(|dev| format!("{:04X}:{:04X}", dev.vendor_id, dev.product_id))
                            .unwrap_or_else(|| "—".to_owned());
                        let fw = info
                            .build
                            .as_ref()
                            .map(|build| build.version.as_str())
                            .unwrap_or("—");
                        let hw = info
                            .build
                            .as_ref()
                            .and_then(|build| build.hardware_version.as_deref())
                            .unwrap_or(l.t("Unreported", "未上报"));
                        let port_state = info.status.map(|status| {
                            if status.configured {
                                format!("{} Hz", status.clock_hz)
                            } else {
                                l.t("Idle", "空闲").to_owned()
                            }
                        });
                        kit::columns(ui, 0.5, 360., |col, ui| {
                            if col == 0 {
                                kit::kv_pair(ui, l.t("Device", "设备"), device_name);
                                if self.selected.starts_with("tcp://") {
                                    kit::kv_pair(ui, l.t("Connection", "连接方式"), "TCP");
                                } else {
                                    kit::kv_pair(ui, "VID:PID", &vid_pid);
                                }
                                kit::kv_pair(ui, l.t("Firmware", "固件版本"), fw);
                            } else {
                                kit::kv_pair(
                                    ui,
                                    l.t("Debug port", "调试端口"),
                                    port_state.as_deref().unwrap_or("—"),
                                );
                                if !self.selected.starts_with("tcp://") {
                                    kit::kv_pair(
                                        ui,
                                        l.t("USB protocol", "USB 协议"),
                                        &info.version,
                                    );
                                }
                                kit::kv_pair(ui, l.t("Hardware", "硬件版本"), hw);
                            }
                        });
                    });
                    apply = kit::card(ui, l.t("Target voltage", "目标电压"), |ui| {
                        target_voltage(ui, l, info, &mut self.preset, can_apply)
                    });
                    kit::card(ui, l.t("Status LED", "状态灯"), |ui| {
                        status_led(
                            ui,
                            l,
                            info.build.as_ref(),
                            led.as_mut(),
                            can_adjust_led,
                            info.led_state,
                        );
                    });
                    self.probe_maintenance(ui, target_bottom)
                }
            },
        );
        if let Some(hw) = self.hardware.as_mut() {
            hw.led_brightness = led;
        }
        if open_pinout.is_some() {
            self.pinout = open_pinout;
        }
        if let Some((mut mode, board)) = self.pinout.zip(board) {
            if let Some(info) = self.hardware.as_ref() {
                self.pinout =
                    (!pinout::show(ui.ctx(), l, board, info.pinout(), &mut mode)).then_some(mode);
            }
        }
        if apply {
            if self.preset == VoltagePreset::Auto {
                self.apply_electrical_preset(self.selected.clone(), self.preset);
            } else {
                self.voltage_confirmation = Some((self.selected.clone(), self.preset));
            }
        }
    }

    pub(crate) fn voltage_modal(&mut self, ctx: &egui::Context) {
        let Some((probe, preset)) = self.voltage_confirmation.clone() else {
            return;
        };
        let l = self.prefs.language;
        let mut confirm = false;
        let mut cancel = false;
        kit::window_modal(ctx, "confirm-fixed-voltage").show(ctx, |ui| {
            ui.set_max_width(440.);
            ui.heading(l.t("Confirm fixed signal level", "确认固定信号电平"));
            ui.strong(format!("{probe} · {}", preset.label()));
            ui.label(l.t(
                "Confirm that this level matches the target I/O voltage. A mismatch may damage the target.",
                "请确认所选电平与目标板 I/O 电压一致。电平失配可能损坏目标板。",
            ));
            ui.horizontal(|ui| {
                confirm = ui.button(l.t("Apply fixed level", "应用固定电平")).clicked();
                cancel = ui.button(l.t("Cancel", "取消")).clicked();
            });
        });
        if confirm || cancel || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.voltage_confirmation = None;
        }
        if confirm && self.selected == probe {
            self.apply_electrical_preset(probe, preset);
        }
    }

    fn apply_electrical_preset(&mut self, probe: String, preset: VoltagePreset) {
        let Some(task_id) = self.begin_task(
            crate::task_manager::TaskKind::VoltageWrite,
            "Set probe signal level",
            false,
        ) else {
            return;
        };
        let runtime = self.runtime.clone();
        let target = probe.clone();
        self.run_async(
            crate::app::async_ops::Operation::VoltageWrite,
            move || {
                runtime
                    .set_electrical_preset(&target, preset)
                    .map_err(format_error)
            },
            move |app, result| {
                app.finish_task(
                    Some(task_id),
                    result.as_ref().map(|_| ()).map_err(Clone::clone),
                );
                if app.selected != probe {
                    return;
                }
                match result {
                    Ok(result) => {
                        app.inspect();
                        app.note =
                            electrical_preset_note(app.prefs.language, result.reconnect_required);
                    }
                    Err(error) => app.error = Some(error),
                }
            },
        );
    }
}

fn electrical_preset_note(l: Language, reconnect: bool) -> String {
    if reconnect {
        l.t(
            "Level applied. Reconnect the target.",
            "电平已应用（需重新连接目标）。",
        )
    } else {
        l.t("Level applied.", "电平已应用。")
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn electrical_preset_note_explains_when_to_reconnect() {
        assert_eq!(
            electrical_preset_note(Language::Chinese, true),
            "电平已应用（需重新连接目标）。"
        );
        assert_eq!(
            electrical_preset_note(Language::English, false),
            "Level applied."
        );
    }
}
