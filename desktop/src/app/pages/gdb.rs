// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;

impl App {
    pub(crate) fn gdb_device(
        &self,
    ) -> Option<(&Catalog, &probex_cortex::catalog::Device, Option<usize>)> {
        let Target::Catalog { device, bank } = self.gdb_target.target()? else {
            return None;
        };
        let catalog = self.cortex.catalog.as_ref()?;
        let device = catalog.devices.get(*device)?;
        probex_cortex::catalog::is_cortex_m(&device.core).then_some((catalog, device, *bank))
    }

    pub(crate) fn gdb_flash_choices(&self, link: Link) -> Vec<GdbFlashChoice> {
        let Some((catalog, device, preferred)) = self.gdb_device() else {
            return Vec::new();
        };
        let board = self.gdb_target.development_board();
        let pack_board = self
            .gdb_target
            .pack_board()
            .map(|i| &catalog.pack_boards[i]);
        // The built-in PSoC 6 loader always runs on CM0+, even when GDB targets CM4.
        let programming_core = board.is_none_or(|board| board.programs_on(device));
        let mut banks: Vec<_> = device
            .banks
            .iter()
            .enumerate()
            .filter(|(_, bank)| programming_core || bank.is_psoc6())
            .filter(|(_, bank)| {
                link != Link::ArmJtag || bank.supports_jtag_flash(self.gdb_arm.bypass_ir_bits)
            })
            .filter(|(i, bank)| match pack_board {
                Some(spec) => device.board_allows_bank(spec, *i),
                None => board.map_or(bank.board_profile.is_none(), |board| board.allows(bank)),
            })
            .collect();
        banks.sort_by_key(|(index, bank)| (Some(*index) != preferred, !bank.default));
        let sequences = device.dfp_flash.iter().enumerate().filter(|(_, sequence)| {
            programming_core
                && pack_board.is_none()
                && (board.is_none()
                    || banks.iter().any(|(_, bank)| {
                        u64::from(sequence.region.start) <= u64::from(bank.start)
                            && u64::from(bank.start) < sequence.region.end()
                    }))
        });
        banks
            .iter()
            .map(|(index, _)| GdbFlashChoice::Flm(*index))
            .chain(sequences.map(|(index, _)| GdbFlashChoice::Sequence(index)))
            .collect()
    }

    pub(crate) fn gdb_flash_controls(&mut self, ui: &mut egui::Ui, l: Language, link: Link) {
        let choices = self.gdb_flash_choices(link);
        let Some((_, device, _)) = self.gdb_device() else {
            return;
        };
        if choices.is_empty() {
            ui.label(l.t(
                "No Flash algorithm for this board and interface",
                "当前开发板和接口暂无匹配的 Flash 烧录算法",
            ));
            return;
        }
        let labels: Vec<_> = choices
            .iter()
            .map(|&choice| (choice, choice.label(device, l)))
            .collect();
        let clock = device.clock_hz.unwrap_or(0);
        if self
            .gdb_flash_choice
            .is_some_and(|choice| !choices.contains(&choice))
        {
            self.gdb_flash_choice = None;
        }
        ui.checkbox(&mut self.gdb_flash, l.t("Allow GDB load", "允许 GDB load"));
        ui.add_enabled_ui(self.gdb_flash, |ui| {
            kit::caption(
                ui,
                l.t(
                    "Flash Z0 backup (.json, blank disables)",
                    "Flash 软断点备份（.json，留空禁用）",
                ),
            );
            ui.text_edit_singleline(&mut self.gdb_flash_journal)
                .on_hover_text(l.t(
                    "Rewrites Flash sectors on continue and stop",
                    "继续和停止时将擦写 Flash 扇区",
                ));
            kit::caption(ui, l.t("Flash programming method", "Flash 烧录方式"));
            let automatic = l.t("Automatic", "自动");
            let current = labels
                .iter()
                .find(|(choice, _)| Some(*choice) == self.gdb_flash_choice)
                .map_or(automatic, |(_, label)| label.as_str());
            ComboBox::from_id_salt("gdb-flash-method")
                .width(ui.available_width())
                .selected_text(current)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.gdb_flash_choice, None, automatic);
                    for (choice, label) in &labels {
                        ui.selectable_value(&mut self.gdb_flash_choice, Some(*choice), label);
                    }
                });
            ui.collapsing(l.t("Flashloader parameters", "Flashloader 参数"), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(l.t("Work RAM start / size", "工作 RAM 起始地址 / 大小"));
                    ui.add(kit::input(&mut self.gdb_arm.ram_start, 100.).hint_text(automatic));
                    ui.add(kit::input(&mut self.gdb_arm.ram_size, 84.).hint_text(automatic));
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(l.t("CPU clock (Hz)", "CPU 时钟（Hz）"));
                    ui.add(
                        kit::input(&mut self.gdb_arm.cpu_hz, 100.).hint_text(if clock == 0 {
                            automatic.to_owned()
                        } else {
                            clock.to_string()
                        }),
                    );
                    ui.label(l.t("Stack (B), 0 for auto", "栈（B），0 为自动"));
                    ui.add(egui::DragValue::new(&mut self.gdb_arm.stack));
                });
            });
        });
    }

    pub(crate) fn gdb_board(&self) -> Option<String> {
        self.gdb_target
            .target()?
            .riscv_board(self.cortex.catalog.as_ref()?, &self.boards)
    }

    pub(crate) fn gdb_links(&self) -> Vec<Link> {
        if let Some((_, device, _)) = self.gdb_device() {
            target_picker::links_for_device(device)
        } else if let Some(board) = self.gdb_board() {
            target_picker::links_for_board(&self.boards, &board)
        } else if let (Some(target), Some(catalog)) =
            (self.gdb_target.target(), self.cortex.catalog.as_deref())
        {
            jtag_profile::standalone_links(target, catalog, &self.boards)
        } else {
            Vec::new()
        }
    }

    pub(crate) fn gdb_connection(&self) -> Option<(Link, u32)> {
        let link = self.gdb_link?;
        if matches!(link, Link::Riscv(_)) && self.gdb_hart.is_none() {
            return None;
        }
        let clocks = link.clocks(&self.hardware.as_ref()?.support);
        if !self.gdb_links().contains(&link) {
            return None;
        }
        let hz = if link.is_wch() {
            link.selected_clock(self.gdb_hz, clocks)?
        } else if self.gdb_hz == 0 {
            target_picker::automatic_clock(clocks)?
        } else {
            target_picker::clock_choices(clocks).find(|&hz| hz == self.gdb_hz)?
        };
        Some((link, hz))
    }

    pub(super) fn debug_link_settings(&mut self, ui: &mut egui::Ui, l: Language) -> Option<Link> {
        let mut links = self.gdb_links();
        if links.is_empty() {
            ui.label(l.t("GDB target profile unavailable", "该目标暂无 GDB 调试档案"));
            return None;
        }
        ui.separator();
        let support = self.hardware.as_ref().map(|h| &h.support);
        if let Some(support) = support {
            links.retain(|link| target_picker::automatic_clock(link.clocks(support)).is_some());
        }
        let Some(&first) = links.first() else {
            self.gdb_link = None;
            ui.label(l.t(
                "No compatible interface on this debugger",
                "当前调试器没有兼容的调试接口",
            ));
            return None;
        };
        let original = self.gdb_link;
        let mut link = original
            .filter(|link| links.contains(link))
            .unwrap_or(first);
        kit::caption(ui, l.t("Debug interface", "调试接口"));
        ComboBox::from_id_salt("gdb-link")
            .width(ui.available_width())
            .selected_text(link.label())
            .show_ui(ui, |ui| {
                for &option in &links {
                    ui.selectable_value(&mut link, option, option.label());
                }
            });
        self.gdb_link = Some(link);
        if original != Some(link) {
            self.gdb_hz = 0;
        }
        kit::caption(ui, l.t("Debug clock", "调试时钟"));
        if let Some(support) = support {
            let clocks = link.clocks(support);
            link.clock_selector(
                ui,
                l,
                ComboBox::from_id_salt("gdb-clock").width(ui.available_width()),
                &mut self.gdb_hz,
                clocks,
            );
        } else {
            ui.label(l.t(
                "Select a debugger to see available clocks",
                "选择调试器后显示可用时钟",
            ));
        }

        ui.horizontal_wrapped(|ui| {
            if matches!(link, Link::Riscv(_)) && self.gdb_core_count() > 1 {
                let harts = self.gdb_core_count();
                ui.vertical(|ui| {
                    kit::caption(ui, l.t("Target core", "目标核"));
                    ComboBox::from_id_salt("gdb-hart")
                        .selected_text(self.gdb_hart.map_or_else(
                            || l.t("Select a core", "选择核").into(),
                            |hart| format!("Hart {hart}"),
                        ))
                        .show_ui(ui, |ui| {
                            for hart in 0..u32::from(harts) {
                                ui.selectable_value(
                                    &mut self.gdb_hart,
                                    Some(hart),
                                    format!("Hart {hart}"),
                                );
                            }
                        });
                });
            }
        });
        Some(link)
    }

    pub(super) fn debug_link_bar(&mut self, ui: &mut egui::Ui, l: Language) -> Option<Link> {
        let mut links = self.gdb_links();
        if links.is_empty() {
            ui.weak(l.t("GDB target profile unavailable", "该目标暂无 GDB 调试档案"));
            return None;
        }
        let support = self.hardware.as_ref().map(|h| &h.support);
        if let Some(support) = support {
            links.retain(|link| target_picker::automatic_clock(link.clocks(support)).is_some());
        }
        let Some(&first) = links.first() else {
            self.gdb_link = None;
            ui.weak(l.t(
                "No compatible interface on this debugger",
                "当前调试器没有兼容的调试接口",
            ));
            return None;
        };
        let original = self.gdb_link;
        let mut link = original
            .filter(|link| links.contains(link))
            .unwrap_or(first);
        let harts = self.gdb_core_count();
        ui.horizontal_wrapped(|ui| {
            ui.weak(l.t("Interface", "接口"));
            ComboBox::from_id_salt("inspector-link")
                .width(136.)
                .selected_text(link.label())
                .show_ui(ui, |ui| {
                    for &option in &links {
                        ui.selectable_value(&mut link, option, option.label());
                    }
                });
            self.gdb_link = Some(link);
            if original != Some(link) {
                self.gdb_hz = 0;
            }
            ui.weak(l.t("Clock", "时钟"));
            if let Some(support) = support {
                let clocks = link.clocks(support);
                link.clock_selector(
                    ui,
                    l,
                    ComboBox::from_id_salt("inspector-clock").width(168.),
                    &mut self.gdb_hz,
                    clocks,
                );
            } else {
                ui.weak(l.t("Select a debugger", "请先选择调试器"));
            }
            if matches!(link, Link::Riscv(_)) && harts > 1 {
                ui.weak(l.t("Core", "目标核"));
                ComboBox::from_id_salt("inspector-hart")
                    .width(96.)
                    .selected_text(self.gdb_hart.map_or_else(
                        || l.t("Select", "选择核").into(),
                        |hart| format!("Hart {hart}"),
                    ))
                    .show_ui(ui, |ui| {
                        for hart in 0..u32::from(harts) {
                            ui.selectable_value(
                                &mut self.gdb_hart,
                                Some(hart),
                                format!("Hart {hart}"),
                            );
                        }
                    });
            }
            if link.is_arm() {
                ui.weak("MEM-AP");
                ui.add(egui::DragValue::new(&mut self.gdb_arm.ap));
            }
        });
        Some(link)
    }

    pub(crate) fn can_attach_both_harts(&self, link: Link) -> bool {
        link == Link::Riscv(TransportType::Jtag4Wire)
            && self.gdb_hart == Some(0)
            && matches!(self.gdb_board().as_deref(), Some("hpm6e00evk" | "hpm6e8y"))
            && self.gdb_core_count() == 2
    }

    pub(crate) fn has_gdb_profile(&self) -> bool {
        self.gdb_device().is_some() || self.gdb_board().is_some()
    }

    pub(crate) fn gdb_connection_settings(&mut self, ui: &mut egui::Ui, l: Language) {
        if !self.has_gdb_profile() {
            ui.label(l.t("GDB target profile unavailable", "该目标暂无 GDB 调试档案"));
            return;
        }
        let Some(link) = self.debug_link_settings(ui, l) else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                kit::caption(ui, l.t("TCP port", "TCP 端口"));
                ui.add(egui::DragValue::new(&mut self.gdb_port));
            });
        });
        if self.can_attach_both_harts(link) {
            ui.checkbox(
                &mut self.gdb_dual_attach,
                l.t("Attach both harts on one port", "单端口附加双核"),
            );
            if self.gdb_dual_attach {
                ui.label(l.t(
                    "Both harts must be available. Skips startup scripts and disables GDB load.",
                    "两颗核须已可调试。跳过启动脚本并禁用 GDB load。",
                ));
                return;
            }
        } else {
            self.gdb_dual_attach = false;
        }
        if matches!(link, Link::ArmSwd | Link::ArmJtag) {
            if let Some((_, device, _)) = self.gdb_device() {
                let core = device.core.clone();
                self.cortex.security_options(ui, l, &core);
            }
            ui.collapsing(l.t("Advanced debug settings", "高级调试设置"), |ui| {
                let ap_tip = l.t(
                    "CoreSight MEM-AP index on the Debug Port (usually 0 for single-core Cortex-M).",
                    "Debug Port 上的 CoreSight MEM-AP 编号（单核 Cortex-M 通常为 0）。",
                );
                kit::caption(ui, "MEM-AP");
                ui.add(egui::DragValue::new(&mut self.gdb_arm.ap))
                    .on_hover_text(ap_tip);
                let support_tip = l.t(
                    "Optional folder containing auxiliary CMSIS DFP script files referenced by custom .hpscript sequences.",
                    "可选目录，用于存放自定义 .hpscript 引用的辅助 CMSIS DFP 脚本文件。",
                );
                kit::caption(ui, l.t("Script support directory", "脚本支持目录"));
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        kit::input(&mut self.gdb_arm.dfp_support, 200.)
                            .hint_text(l.t("Optional", "可选")),
                    )
                    .on_hover_text(support_tip);
                    if ui.button(l.t("Browse", "浏览")).clicked() {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            self.gdb_arm.dfp_support = folder.display().to_string();
                        }
                    }
                });
                if link == Link::ArmJtag {
                    let bypass_tip = l.t(
                        "IR length of the additional TAP between TDI and the target DAP (0 for a single TAP).",
                        "TDI 与目标 DAP 之间额外 TAP 的 IR 位宽（单 TAP 链填 0）。",
                    );
                    kit::caption(ui, l.t("BYPASS IR bits", "BYPASS IR 位数"));
                    ui.add(egui::DragValue::new(&mut self.gdb_arm.bypass_ir_bits).range(0..=28))
                        .on_hover_text(bypass_tip);
                    let chain_tip = l.t(
                        "Comma-separated IR lengths in TDO → TDI order for multi-TAP JTAG chains, e.g. 4, 5, 6.",
                        "多 TAP JTAG 链按 TDO → TDI 顺序排列的 IR 位宽（逗号分隔），例如 4, 5, 6。",
                    );
                    kit::caption(
                        ui,
                        l.t("Chain IR bits (TDO → TDI)", "链 IR 位数（TDO → TDI）"),
                    );
                    ui.add(kit::input(&mut self.gdb_arm.jtag_ir, 160.).hint_text("4, 5, 6"))
                        .on_hover_text(chain_tip);
                } else {
                    let targetsel_tip = l.t(
                        "Multi-drop SWDv2 TARGETSEL entries as DP=0xVALUE (comma-separated), e.g. 0=0x01002927.",
                        "SWDv2 多点总线 TARGETSEL 映射，格式 DP=0xVALUE（逗号分隔），例如 0=0x01002927。",
                    );
                    kit::caption(ui, l.t("SWD TARGETSEL map", "SWD TARGETSEL 映射"));
                    ui.add(
                        kit::input(&mut self.gdb_arm.swd_targets, 180.).hint_text("0=0x01002927"),
                    )
                    .on_hover_text(targetsel_tip);
                }
            });
            self.gdb_flash_controls(ui, l, link);
        } else {
            ui.checkbox(&mut self.gdb_flash, l.t("Allow GDB load", "允许 GDB load"));
        }
        let default_script = if self
            .gdb_device()
            .is_some_and(|(_, device, _)| device.script.is_some())
        {
            l.t("Built-in target script", "内置目标脚本")
        } else if self
            .gdb_board()
            .is_some_and(|board| Script::default_board_source(&board).is_some())
        {
            l.t(
                "Built-in HPM6E00 board script",
                "内置 HPM6E00 板卡脚本",
            )
        } else {
            l.t("Optional .hpscript override", "可选 .hpscript 覆盖")
        };
        file_field(
            ui,
            l,
            l.t("Target script", "目标脚本"),
            &mut self.gdb_script,
            default_script,
            &["hpscript"],
        );
    }

    pub(crate) fn gdb(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        kit::page_title(ui, "GDB Server", "");
        kit::columns(ui, 0.60, 780., |index, ui| {
            if index == 0 {
                kit::card(ui, l.t("Connection settings", "连接设置"), |ui| {
                    ui.add_enabled_ui(self.gdb.is_none(), |ui| {
                        self.gdb_connection_settings(ui, l);
                    });
                });
            } else {
                kit::card(ui, l.t("Service", "服务状态"), |ui| {
                    if let Some(server) = &self.gdb {
                        ui.horizontal(|ui| {
                            kit::status(
                                ui,
                                if server.stopped() {
                                    l.t("Stopping", "正在停止")
                                } else {
                                    l.t("Listening", "监听中")
                                },
                                kit::SemanticPalette::from_visuals(ui.visuals()).success,
                            )
                        });
                        let endpoint = format!("target remote {}", server.endpoint());
                        kit::code(ui, &endpoint);
                        ui.horizontal_wrapped(|ui| {
                            kit::copy_button(
                                ui,
                                "gdb-endpoint",
                                l.t("Copy command", "复制命令"),
                                crate::app::i18n::copied(l),
                                &endpoint,
                            );
                            if ui
                                .add_enabled(
                                    !server.stopped(),
                                    egui::Button::new(l.t("Stop server", "停止服务")),
                                )
                                .clicked()
                            {
                                server.stop();
                            }
                        });
                    } else {
                        ui.horizontal(|ui| {
                            kit::status(
                                ui,
                                l.t("Stopped", "未启动"),
                                ui.visuals().weak_text_color(),
                            )
                        });
                        kit::code(ui, &format!("target remote 127.0.0.1:{}", self.gdb_port));
                        if kit::primary_enabled(
                            ui,
                            !self.selected.is_empty()
                                && !self.pending
                                && self.gdb_task.is_none()
                                && !self.busy()
                                && self.has_gdb_profile()
                                && self.gdb_connection().is_some(),
                            l.t("Start server", "启动服务"),
                        )
                        .clicked()
                        {
                            self.error = self.start_gdb(ui.ctx()).err();
                        }
                    }
                });
                kit::card(ui, l.t("Target description", "目标描述"), |ui| {
                    if ui
                        .button(if self.memory_visible {
                            l.t("Hide CPU memory map", "隐藏 CPU 内存映射")
                        } else {
                            l.t("CPU memory map", "查看 CPU 内存映射")
                        })
                        .clicked()
                    {
                        self.memory_visible = !self.memory_visible;
                    }
                    if self.memory_visible {
                        if let Some((_, device, bank)) = self.gdb_device() {
                            if let Some(ram) = device
                                .banks
                                .get(bank.unwrap_or(0))
                                .and_then(|bank| bank.ram)
                            {
                                kit::code(
                                    ui,
                                    &format!("{:#010x} + {:#x} · RAM", ram.start, ram.size),
                                );
                            }
                            for bank in &device.banks {
                                kit::code(
                                    ui,
                                    &format!(
                                        "{:#010x}{} · {}",
                                        bank.start,
                                        bank.size
                                            .map_or(String::new(), |size| format!(" + {size:#x}")),
                                        bank.name,
                                    ),
                                );
                            }
                        } else if let Some(board) = self.gdb_board() {
                            match self.boards.regions(&board) {
                                Ok(regions) => {
                                    let map = regions
                                        .iter()
                                        .map(|region| {
                                            format!(
                                                "{:#010x} + {:#x} · {:?} · {}",
                                                region.start,
                                                region.length,
                                                region.kind,
                                                region.label
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    kit::code(ui, &map);
                                }
                                Err(error) => {
                                    ui.label(error.to_string());
                                }
                            }
                        }
                    }
                    file_field(ui, l, "SVD", &mut self.svd, ".svd / .xml", &["svd", "xml"]);
                    let loading = self
                        .async_ops
                        .in_flight(crate::app::async_ops::Operation::InspectorSvd);
                    if ui
                        .add_enabled(
                            !loading && !self.svd.trim().is_empty(),
                            egui::Button::new(l.t("Inspect SVD", "查看 SVD")),
                        )
                        .clicked()
                    {
                        self.load_inspector_svd(PathBuf::from(self.svd.trim()));
                    }
                    if loading {
                        ui.spinner();
                    }
                    if let Some(summary) = self.inspector.svd_summary(&self.svd) {
                        egui::CollapsingHeader::new(l.t("SVD peripherals", "SVD 外设"))
                            .show(ui, |ui| kit::code(ui, summary));
                    }
                });
            }
        });
        if self.gdb_task.is_some() && self.gdb.is_none() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(l.t("Starting GDB Server…", "正在启动 GDB 服务器…"));
                if ui.button(l.t("Cancel", "取消")).clicked() {
                    if let Some(task) = self.gdb_task {
                        self.cancel_probe_task(task);
                    }
                }
            });
        }
        kit::card(ui, l.t("Event log", "事件日志"), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    kit::input(&mut self.gdb_event_filter, 165.)
                        .hint_text(l.t("Filter level or message", "筛选级别或消息")),
                );
                if ui.button(l.t("Clear", "清空")).clicked() {
                    self.gdb_events.clear();
                }
                ui.add_enabled_ui(!self.gdb_events.is_empty(), |ui| {
                    kit::copy_button(
                        ui,
                        "gdb-events",
                        l.t("Copy log", "复制日志"),
                        crate::app::i18n::copied(l),
                        &self.gdb_events.join("\n"),
                    );
                });
            });
            if self.gdb_events.is_empty() {
                ui.weak(l.t(
                    "Server and debugger events appear here.",
                    "这里显示服务和调试器事件。",
                ));
            } else {
                let query = self.gdb_event_filter.trim().to_ascii_lowercase();
                let height = (ui.ctx().screen_rect().height() * 0.28).clamp(90., 340.);
                egui::ScrollArea::vertical()
                    .id_salt("gdb-log")
                    .max_height(height)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for entry in self.gdb_events.iter().filter(|entry| {
                            query.is_empty() || entry.to_ascii_lowercase().contains(&query)
                        }) {
                            ui.monospace(entry);
                        }
                    });
            }
        });
    }
}
