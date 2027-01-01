// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;
use super::programmer_map::{draw_flash_memory_map, draw_image_inspection, FlashBankGeometry};

impl CortexForm {
    pub(super) fn security_options(&mut self, ui: &mut egui::Ui, l: Language, core: &str) {
        if programmer::CortexSecurityState::Disabled
            .security_view_for_core(core)
            .is_some()
        {
            ui.checkbox(&mut self.trustzone_disabled, l.t("TrustZone disabled on target", "目标已禁用 TrustZone"))
                .on_hover_text(l.t("Use the disabled target's memory view for Flash, GDB and RTT. Does not change chip settings.",
                    "烧录、回读、GDB 和 RTT 使用目标禁用 TrustZone 时的访问视图。不会修改芯片配置。"));
        }
    }
}

impl App {
    pub(crate) fn active_flash_geometry(&self) -> Option<FlashBankGeometry> {
        if self.program_mode == ProgrammerMode::Zynq {
            return self.detected_bank().cloned();
        }
        if self.program_mode == ProgrammerMode::Hpm {
            let banks = probex_targets::xpi::banks(&self.hpm_board).unwrap_or_default();
            let active = number(&self.hpm_address)
                .ok()
                .and_then(|addr| {
                    probex_targets::xpi::bank_for_range(&self.hpm_board, u64::from(addr), 1).ok()
                })
                .or_else(|| probex_targets::xpi::default_bank(&self.hpm_board).ok())
                .or_else(|| banks.first().cloned())?;
            let (flash_len, _) = super::hpm::hpm_flash_size(&self.hpm_board, &active);
            return Some(FlashBankGeometry::from_hpm_bank(&active, flash_len));
        }
        if let Some(profile) = self.cortex.code_flash() {
            return Some(FlashBankGeometry::from_code_flash(profile));
        }
        if let Some(region) = self.cortex.sequence_flash() {
            return Some(FlashBankGeometry::from_dfp_sequence(region));
        }
        let catalog = self.cortex.catalog.as_ref()?;
        let device = catalog.devices.get(self.cortex.device)?;
        let board = self.program_target.development_board();
        let bank = device
            .banks
            .get(self.cortex.bank)
            .filter(|bank| board.is_none_or(|b| b.allows(bank)))?;
        let loader = self.cortex.loader.as_ref()?;
        let size = bank.size.unwrap_or(loader.flash.size);
        Some(FlashBankGeometry::from_flm(
            &bank.name, bank.start, size, loader,
        ))
    }

    pub(crate) fn programmer(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        self.sync_programmer_image_inspection();
        let active_bank = self.active_flash_geometry();

        let description = if self.program_mode == ProgrammerMode::Zynq {
            "AMD / Xilinx · Zynq-7000 SoC"
        } else {
            l.t(
                "Inspect firmware segments, Flash geometry and target parameters before programming.",
                "检视固件分段、Flash 几何布局与目标连接参数，完成烧录与校验。",
            )
        };
        kit::page_header(ui, l.t("Programmer", "烧录器"), description, |ui| {
            self.project_buttons(ui)
        });

        self.programmer_telemetry_strip(ui, active_bank.as_ref());

        match self.program_mode {
            ProgrammerMode::Hpm => return self.hpm(ui, active_bank.as_ref()),
            ProgrammerMode::Zynq => return self.zynq_programmer(ui, active_bank.as_ref()),
            ProgrammerMode::Cortex => (),
        }
        if self.loader_pending {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(l.t("Loading Flashloader…", "正在载入 Flashloader…"));
            });
        }
        let metadata_only = self.cortex.metadata_only();

        let target_busy = self.transfer_busy();
        ui.add_enabled_ui(self.can_edit_programmer(), |ui| {
            kit::columns(ui, 0.57, 860., |index, ui| {
                if index == 0 && !metadata_only {
                    self.cortex_image_card(ui, active_bank.as_ref());
                    self.programmer_memory_and_range_card(ui, active_bank.as_ref());
                    return;
                }
                // These mixed cards can change the active target/loader, start an
                // Identify, or open GDB. Preserve their existing hardware gate.
                ui.add_enabled_ui(!target_busy, |ui| {
                    if index == 0 {
                        self.cortex_device_card(ui);
                    } else if let Some(profile) = self.cortex.code_flash() {
                        self.cortex_device_card(ui);
                        self.code_flash_connection_card(ui, profile);
                    } else if metadata_only {
                        self.metadata_only_gdb_card(ui);
                    } else {
                        self.cortex_device_card(ui);
                        self.cortex_advanced_loader_card(ui);
                        ui.add_space(6.);
                        self.cortex_init_and_dfp_card(ui);
                        ui.add_space(6.);
                    }
                });
            });
        });
    }

    fn cortex_image_card(&mut self, ui: &mut egui::Ui, bank: Option<&FlashBankGeometry>) {
        let l = self.prefs.language;
        let is_bin = Path::new(self.cortex.firmware.trim())
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("bin"));
        kit::card(ui, l.t("Firmware image", "固件镜像"), |ui| {
            self.image_file_field(ui, &["bin", "hex", "ihex", "elf", "axf"]);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                ui.label(
                    egui::RichText::new(if is_bin {
                        l.t("BIN base address", "BIN 基址")
                    } else {
                        l.t("BIN base (for .bin)", "BIN 基址（仅 .bin）")
                    })
                    .small()
                    .weak(),
                );
                ui.add(
                    kit::input(&mut self.cortex.address, 128.)
                        .font(egui::TextStyle::Monospace)
                        .hint_text("0x08000000"),
                );
            });

            let inspecting = self
                .async_ops
                .in_flight(crate::app::async_ops::Operation::InspectImage);
            if let Some((start, size)) =
                draw_image_inspection(ui, l, inspecting, self.workbench.inspection.as_ref(), bank)
            {
                self.set_target_action_range(start, size);
            }

            ui.separator();
            ui.add_enabled_ui(!self.transfer_busy(), |ui| self.file_watch_controls(ui));
        });
    }

    pub(crate) fn programmer_memory_and_range_card(
        &mut self,
        ui: &mut egui::Ui,
        bank: Option<&FlashBankGeometry>,
    ) {
        let l = self.prefs.language;
        let image_span = self.workbench.inspected().and_then(|info| info.span());
        let action_range = self.current_action_range();
        let inspection = self.workbench.inspected().cloned();

        kit::card(
            ui,
            l.t("Flash map & range operations", "Flash 映射与区间操作"),
            |ui| {
                if let Some(b) = bank {
                    draw_flash_memory_map(
                        ui,
                        l,
                        b,
                        inspection.as_ref(),
                        action_range,
                        &mut self.workbench.sectors_open,
                    );
                    ui.separator();
                }
                self.target_range_controls(ui, image_span, bank);
            },
        );
    }

    fn code_flash_connection_card(&mut self, ui: &mut egui::Ui, profile: RiscvCodeFlash) {
        let l = self.prefs.language;
        kit::card(ui, l.t("Connection & algorithm", "连接与算法"), |ui| {
            let (capacity, sector, _) = profile.geometry();
            kit::detail(
                ui,
                l.t("Algorithm", "算法"),
                format!("ProbeX · {}", profile.name()),
            );
            kit::detail(
                ui,
                "Flash",
                format!("{:#010x} · {} KiB", RiscvCodeFlash::BASE, capacity / 1024),
            );
            kit::detail(
                ui,
                l.t("Erase sector", "擦除扇区"),
                format!("{} KiB", sector / 1024),
            );
            kit::caption(ui, l.t("Debug interface", "调试接口"));
            if !profile.transports().contains(&self.code_flash_transport) {
                self.code_flash_transport = profile.transports()[0];
            }
            ComboBox::from_id_salt("riscv-code-flash-interface")
                .selected_text(transport_name(self.code_flash_transport))
                .show_ui(ui, |ui| {
                    for &transport in profile.transports() {
                        ui.selectable_value(
                            &mut self.code_flash_transport,
                            transport,
                            transport_name(transport),
                        );
                    }
                });
            if matches!(profile, RiscvCodeFlash::Gd32vw553(_)) {
                ui.weak(l.t(
                    "Flash size comes from the part number. Check the I (2 MiB) or M (4 MiB) code before erasing.",
                    "容量取自料号。擦写前请核对芯片丝印，I 为 2 MiB，M 为 4 MiB。",
                ));
            }
            if self.code_flash_transport == TransportType::Jtag4Wire {
                self.jtag_profile_hint(ui);
                if matches!(profile, RiscvCodeFlash::Gd32vw553(_))
                    && self.jtag_scan_button(ui, !self.busy() && !self.pending)
                {
                    self.start_jtag_scan();
                }
            }
            kit::caption(ui, l.t("Clock", "时钟"));
            let link = Link::Riscv(self.code_flash_transport);
            let clocks = self
                .hardware
                .as_ref()
                .map_or(&[][..], |info| link.clocks(&info.support));
            if link.is_wch() {
                link.clock_selector(
                    ui,
                    l,
                    ComboBox::from_id_salt("riscv-code-flash-clock"),
                    &mut self.code_flash_clock,
                    clocks,
                );
            } else {
                kit::clock_selector(
                    ui,
                    "riscv-code-flash-clock",
                    &mut self.code_flash_clock,
                    clocks,
                    l.t("Automatic", "自动"),
                );
            }
            if self
                .boards
                .board_for(profile.name(), profile.name())
                .is_some()
                && ui
                    .button(l.t("Open GDB Server", "打开 GDB Server"))
                    .clicked()
            {
                self.page = Page::Gdb;
            }
        });
    }

    fn metadata_only_gdb_card(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let device = &self.cortex.catalog.as_ref().unwrap().devices[self.cortex.device];
        let riscv = device
            .core
            .trim()
            .to_ascii_uppercase()
            .starts_with("RISC-V");
        let board = self.boards.known().into_iter().find(|name| {
            self.boards.riscv_code_flash(name).is_some()
                && self.boards.identity(name).is_ok_and(|identity| {
                    identity.part_number == device.name || identity.part_number == device.family
                })
        });
        if let Some(board) = board {
            kit::card(ui, "GDB Server", |ui| {
                let interfaces = self
                    .boards
                    .debug_transports(board)
                    .iter()
                    .copied()
                    .map(transport_name)
                    .collect::<Vec<_>>()
                    .join(" / ");
                ui.label(interfaces);
                if ui
                    .button(l.t("Open GDB Server", "打开 GDB Server"))
                    .clicked()
                {
                    self.page = Page::Gdb;
                }
            });
        }
        if riscv
            && kit::card(ui, "RISC-V JTAG", |ui| {
                self.jtag_profile_hint(ui);
                self.jtag_scan_button(ui, !self.busy() && !self.pending)
            })
        {
            self.start_jtag_scan();
        }
    }

    pub(crate) fn cortex_device_card(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let board = self.program_target.development_board();
        let show_connection = !self.cortex.metadata_only() && self.cortex.code_flash().is_none();
        kit::card(ui, l.t("Device & connection", "设备与连接"), |ui| {
            let Some(catalog) = &self.cortex.catalog else {
                return;
            };
            let mut selection = None;
            let current = &catalog.devices[self.cortex.device];
            let pack_board = self
                .program_target
                .pack_board()
                .map(|i| &catalog.pack_boards[i]);
            if let Some(board) = board {
                ui.hyperlink_to(
                    l.t("Development board documentation", "开发板资料"),
                    board.source,
                );
                if board.preferred_bank(current).is_none() {
                    ui.label(l.t(
                        "Load this board's official DFP to enable programming.",
                        "载入该板的官方 DFP 后可启用烧录。",
                    ));
                }
            }
            if board.is_none()
                && pack_board.is_none()
                && current.dfp_flash.is_empty()
                && current
                    .banks
                    .iter()
                    .filter(|b| current.auto_bank(b))
                    .count()
                    > 1
            {
                ui.checkbox(
                    &mut self.cortex.auto_banks,
                    l.t(
                        "Route downloads across Flash banks",
                        "按镜像地址自动选择多个 Flash 区域",
                    ),
                );
                if self.cortex.auto_banks {
                    ui.weak(l.t("Downloads use each bank's RAM and stack. Range operations use the selected bank.",
                        "下载使用各区域预设的 RAM 和栈，区间操作仍使用下方选中的区域。"));
                }
            }
            if let Some(bank) = current
                .banks
                .get(self.cortex.bank)
                .filter(|bank| board.is_none_or(|board| board.allows(bank)))
                .filter(|bank| current.banks.len() > 1 || bank.board_profile.is_some())
            {
                let needs_board = bank.board_profile.is_some() && self.cortex.loader.is_none();
                kit::caption(
                    ui,
                    if bank.is_external_flash() {
                        l.t(
                            "External Flash board and controller",
                            "外置 Flash 板卡及控制器",
                        )
                    } else if bank.board_profile.is_some() {
                        l.t("Board-specific Flashloader", "板卡专用 Flashloader")
                    } else {
                        l.t("Flash bank", "Flash 区域")
                    },
                );
                ComboBox::from_id_salt("cortex_bank")
                    .width(ui.available_width())
                    .selected_text(if needs_board {
                        l.t("Select board profile", "选择板卡档案").to_owned()
                    } else {
                        format!("{} · {:#010x}", bank.name, bank.start)
                    })
                    .show_ui(ui, |ui| {
                        for (index, item) in current.banks.iter().enumerate() {
                            if board.is_some_and(|board| !board.allows(item))
                                || pack_board.is_some_and(|b| !current.board_allows_bank(b, index))
                            {
                                continue;
                            }
                            if ui
                                .selectable_label(
                                    !needs_board && index == self.cortex.bank,
                                    format!("{} · {:#010x}", item.name, item.start),
                                )
                                .clicked()
                            {
                                selection = Some((self.cortex.device, Some(index)));
                            }
                        }
                    });
            }
            if let Some((device, bank)) = selection {
                self.error = self.select_cortex_device(device, bank).err();
                self.reset_target_action_range();
            }
            let mut choose_sequence = None;
            let mut choose_loader = false;
            let device = &self.cortex.catalog.as_ref().unwrap().devices[self.cortex.device];
            if self.program_target.pack_board().is_none()
                && board.is_none()
                && !device.dfp_flash.is_empty()
                && self.cortex.code_flash().is_none()
            {
                let label = |region: &probex_cortex::catalog::DfpFlashRegion| {
                    format!("{} · {:#010x}", region.name, region.region.start)
                };
                kit::caption(ui, l.t("Programming method", "烧录方式"));
                ComboBox::from_id_salt("cortex_flash_method")
                    .width(ui.available_width())
                    .selected_text(
                        self.cortex
                            .sequence_flash()
                            .map_or_else(|| "FLM".to_owned(), label),
                    )
                    .show_ui(ui, |ui| {
                        if !device.banks.is_empty()
                            && ui
                                .selectable_label(self.cortex.dfp_sequence.is_none(), "FLM")
                                .clicked()
                        {
                            choose_loader = true;
                        }
                        for (index, region) in device.dfp_flash.iter().enumerate() {
                            if ui
                                .selectable_label(
                                    self.cortex.dfp_sequence == Some(index),
                                    format!("DFP · {}", label(region)),
                                )
                                .clicked()
                            {
                                choose_sequence = Some(index);
                            }
                        }
                    });
            }
            if choose_loader || choose_sequence.is_some() {
                self.select_flash_method(choose_sequence);
            }
            let catalog = self.cortex.catalog.as_ref().unwrap().clone();
            let device = &catalog.devices[self.cortex.device];
            let bank = self
                .cortex
                .dfp_sequence
                .is_none()
                .then(|| device.banks.get(self.cortex.bank))
                .flatten()
                .filter(|bank| board.is_none_or(|board| board.allows(bank)));
            if !device.core.is_empty() {
                kit::detail(ui, l.t("Core", "内核"), &device.core);
            }
            if let (Some(loader), Some(bank)) = (&self.cortex.loader, bank) {
                kit::detail(
                    ui,
                    l.t("Algorithm", "算法"),
                    format!("{} · {}", bank.source(), loader.name),
                );
                if loader.fixed.is_some()
                    && ui
                        .add_enabled(
                            !self.pending && !self.selected.is_empty(),
                            egui::Button::new(l.t("Identify PSoC 6", "读取 PSoC 6 标识")),
                        )
                        .clicked()
                {
                    self.start_psoc6_identify();
                }
            }
            if let Some(setup) = bank.and_then(|bank| bank.setup.as_deref()) {
                kit::row(ui, l.t("Required setup", "所需初始化"), setup);
            }
            if self.cortex.sequence_flash().is_none() && bank.is_none() {
                for region in &device.flash_regions {
                    let capacity = if region.size.is_multiple_of(1024) {
                        format!("{} KiB", region.size / 1024)
                    } else {
                        format!("{} B", region.size)
                    };
                    kit::detail(ui, "Flash", format!("{:#010x} · {capacity}", region.start));
                }
                if self.cortex.code_flash().is_none() {
                    ui.label(if device.pack_url.is_some() {
                        l.t(
                            "Flash algorithms are supplied by the device's DFP.",
                            "烧录算法由该设备的 DFP 提供。",
                        )
                    } else {
                        l.t(
                            "Flash programming requires a loader for this target.",
                            "烧录需要该目标对应的 Flashloader。",
                        )
                    });
                }
            }

            // Core high-frequency connection controls right in the primary card
            if show_connection {
                ui.separator();
                let inner_w = ui.available_width();
                let spacing_x = 10.;
                let label_w = ((inner_w - spacing_x) * 0.40).clamp(84., 144.);
                egui::Grid::new("cortex_primary_link")
                        .spacing([spacing_x, 4.])
                        .show(ui, |ui| {
                            ui.add_sized(
                                [label_w, 0.],
                                egui::Label::new(l.t("Debug interface", "调试接口")).wrap(),
                            );
                            self.cortex
                                .transport_control(ui, l, self.hardware.as_ref().map(|h| &h.support));
                            ui.end_row();

                            ui.add_sized(
                                [label_w, 0.],
                                egui::Label::new(l.t("Debug clock", "调试时钟")).wrap(),
                            );
                            let link = if self.cortex.jtag {
                                Link::ArmJtag
                            } else {
                                Link::ArmSwd
                            };
                            let clocks = self
                                .hardware
                                .as_ref()
                                .map_or(&[][..], |info| link.clocks(&info.support));
                            kit::clock_selector(
                                ui,
                                "cortex-clock",
                                &mut self.cortex.clock_hz,
                                clocks,
                                l.t("Automatic", "自动"),
                            );
                            ui.end_row();

                            let ap_tip = l.t(
                                "CoreSight MEM-AP index on the Debug Port (usually 0 for single-core Cortex-M).",
                                "Debug Port 上的 CoreSight MEM-AP 编号（单核 Cortex-M 通常为 0）。",
                            );
                            ui.add_sized([label_w, 0.], egui::Label::new("MEM-AP").wrap())
                                .on_hover_text(ap_tip);
                            ui.add(egui::DragValue::new(&mut self.cortex.ap))
                                .on_hover_text(ap_tip);
                            ui.end_row();
                        });
            }

            self.cortex.security_options(ui, l, &device.core);

            // Documentation & local DFP quick links
            let has_links = device.source_url.is_some() || device.pack_url.is_some();
            if has_links {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if let Some(url) = &device.source_url {
                        ui.hyperlink_to(l.t("Device docs", "设备资料"), url);
                    }
                    if let Some(url) = device.pack_url.clone() {
                        let model = device.name.clone();
                        let core = device.core.clone();
                        let processor = device.processor.clone();
                        ui.hyperlink_to(l.t("Official DFP", "官方设备包"), url);
                        if ui
                            .small_button(l.t("Load local DFP", "载入本地 DFP"))
                            .clicked()
                        {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("CMSIS DFP", &["pack", "pdsc", "zip"])
                                .pick_file()
                            {
                                self.load_cortex_pack(
                                    &path,
                                    Some((&model, &core, processor.as_deref(), device.ap)),
                                );
                            }
                        }
                    }
                });
            }
            if self
                .async_ops
                .in_flight(crate::app::async_ops::Operation::PackImport)
            {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(l.t("Loading device pack…", "正在载入设备包…"));
                });
            }
        });
    }

    fn start_psoc6_identify(&mut self) {
        let Some(task) = self.begin_task(
            crate::task_manager::TaskKind::Identify,
            "Identify PSoC 6",
            false,
        ) else {
            return;
        };
        let key = self.identify_key();
        self.workbench.last_identify = None;
        let tx = self.tx.clone();
        let debugger = self.selected.clone();
        let runtime = self.runtime.clone();
        thread::spawn(move || {
            let result = crate::task_manager::run_worker(|| {
                let wire = runtime.open_cortex_wire(&debugger).map_err(format_error)?;
                programmer::identify_psoc6(wire)
            });
            let _ = tx.send(Message::CortexIdentified(key, task, result));
        });
    }
}
