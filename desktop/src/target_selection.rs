// SPDX-License-Identifier: BSD-3-Clause

use super::*;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) enum RttTargetChoice {
    Device(Selection),
    Generic,
}

enum DialogAction {
    Confirm,
    Generic,
    Import,
    Cancel,
}

impl App {
    pub(crate) fn target_picker(&self) -> Option<&Picker> {
        match self.page {
            Page::Programmer => Some(&self.program_target),
            Page::Gdb | Page::Inspector => Some(&self.gdb_target),
            Page::Rtt => Some(&self.rtt_target),
            _ => None,
        }
    }

    fn generic_rtt(&self) -> bool {
        matches!(self.prefs.rtt_target, Some(RttTargetChoice::Generic))
    }

    pub(crate) fn rtt_ready(&self) -> bool {
        self.generic_rtt() || self.rtt_target.target().is_some()
    }

    pub(super) fn target_ready(&self) -> bool {
        (self.page == Page::Rtt && self.generic_rtt())
            || self
                .target_picker()
                .is_none_or(|picker| picker.target().is_some())
    }

    pub(super) fn can_select_target(&self) -> bool {
        !self.busy() && !self.pending && !self.rtt.active() && self.direct_watch.task.is_none()
    }

    pub(super) fn open_target_dialog(&mut self) {
        if !self.can_select_target() {
            return;
        }
        if let Some(picker) = self.target_picker() {
            self.target_dialog = Some((self.page, picker.draft()));
        }
    }

    pub(super) fn target_header(&mut self, ui: &mut egui::Ui) {
        if self.page == Page::Rtt && self.prefs.show_uart {
            return;
        }
        let Some(picker) = self.target_picker() else {
            return;
        };
        let l = self.prefs.language;
        let label = if self.page == Page::Rtt && self.generic_rtt() {
            Some(l.t("Generic target", "通用目标"))
        } else {
            picker.label()
        };
        let name = label.unwrap_or_else(|| l.t("Select target…", "选择目标…"));
        let available_width = ui.ctx().available_rect().width();
        let width = if available_width < 820. {
            112.
        } else if available_width < 960. {
            142.
        } else {
            188.
        };
        let button = egui::Button::new(name)
            .wrap_mode(egui::TextWrapMode::Truncate)
            .min_size(egui::vec2(width, 0.));
        if ui
            .allocate_ui_with_layout(
                egui::vec2(width, ui.spacing().interact_size.y),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.add_enabled(self.can_select_target(), button)
                        .on_hover_text(name)
                        .clicked()
                },
            )
            .inner
        {
            self.open_target_dialog();
        }
    }

    pub(super) fn target_empty(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let title = match self.page {
            Page::Programmer => l.t("Programmer", "烧录器"),
            Page::Gdb => "GDB Server",
            Page::Rtt => "SEGGER RTT",
            _ => return,
        };
        kit::page_title(
            ui,
            title,
            l.t(
                "Select the MCU, SoC or development board to continue.",
                "选择 MCU、SoC 或开发板后继续。",
            ),
        );
        kit::card(ui, l.t("Quick start", "快速开始"), |ui| {
            for step in [
                l.t(
                    "1. Choose a target chip or development board (shared across Programmer, GDB and RTT).",
                    "1. 选择目标芯片或开发板（烧录、GDB Server 与 RTT 共用目标配置）。",
                ),
                l.t(
                    "2. Verify a ProbeX debugger is connected in the top toolbar.",
                    "2. 确认顶部工具栏已选中在线的 ProbeX 调试器。",
                ),
                l.t(
                    "3. Or drag a .probex.json project file onto this window to restore a saved workspace.",
                    "3. 也可以直接将 .probex.json 项目文件拖入窗口以恢复团队配置。",
                ),
            ] {
                ui.weak(step);
            }
            ui.add_space(4.);
            ui.horizontal_wrapped(|ui| {
                if kit::primary_enabled(
                    ui,
                    self.can_select_target(),
                    l.t("Select target…", "选择目标…"),
                )
                .clicked()
                {
                    self.open_target_dialog();
                }
                if self.hardware.is_none()
                    && ui.button(l.t("Open Debugger", "前往调试器页")).clicked()
                {
                    self.page = Page::Debugger;
                }
                if ui.button(l.t("Open project…", "打开项目…")).clicked() {
                    self.pick_project();
                }
            });
        });
    }

    pub(super) fn show_target_dialog(&mut self, ctx: &egui::Context) {
        let Some((page, mut draft)) = self.target_dialog.take() else {
            return;
        };
        if page != self.page {
            return;
        }
        let l = self.prefs.language;
        let enabled = self.can_select_target();
        let response = kit::window_modal(ctx, "select-target").show(ctx, |ui| {
            let screen = ctx.screen_rect();
            ui.set_width((screen.width() - 42.).clamp(0., 630.));
            ui.heading(l.t("Select target", "选择目标"));
            let confirm = egui::ScrollArea::vertical()
                .max_height((screen.height() - 116.).max(72.))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    draft.show(ui, l, page == Page::Programmer, &self.prefs.recent_targets)
                })
                .inner;
            ui.separator();
            let mut action = if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                Some(DialogAction::Cancel)
            } else {
                (enabled && confirm).then_some(DialogAction::Confirm)
            };
            ui.horizontal_wrapped(|ui| {
                if kit::primary_enabled(
                    ui,
                    enabled && draft.target().is_some(),
                    l.t("Continue", "继续"),
                )
                .clicked()
                {
                    action = Some(DialogAction::Confirm);
                }
                if ui.button(l.t("Cancel", "取消")).clicked() {
                    action = Some(DialogAction::Cancel);
                }
                if page == Page::Rtt
                    && ui
                        .add_enabled(
                            enabled,
                            egui::Button::new(l.t("Generic target…", "通用目标…")),
                        )
                        .clicked()
                {
                    action = Some(DialogAction::Generic);
                }
                if page == Page::Programmer
                    && ui
                        .add_enabled(
                            enabled,
                            egui::Button::new(l.t("Import device definition…", "导入设备定义…")),
                        )
                        .clicked()
                {
                    action = Some(DialogAction::Import);
                }
            });
            action
        });
        match response.inner {
            Some(DialogAction::Confirm) => {
                let selection = draft.selection();
                if let Err(error) = self.sync_target_selection(selection) {
                    self.error = Some(error);
                }
                self.save_prefs();
            }
            Some(DialogAction::Generic) => {
                if !self.generic_rtt() {
                    self.prefs.rtt_target = Some(RttTargetChoice::Generic);
                    self.rtt_target.restore(None);
                    self.apply_rtt_target();
                    self.save_prefs();
                }
            }
            Some(DialogAction::Import) => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter(
                        "Device definition",
                        &["pack", "json", "pdsc", "zip", "xml", "flm", "elf"],
                    )
                    .pick_file()
                {
                    self.load_cortex_pack(&path, None);
                } else {
                    self.target_dialog = Some((page, draft));
                }
            }
            Some(DialogAction::Cancel) => {}
            None if response.should_close() => {}
            None => self.target_dialog = Some((page, draft)),
        }
    }

    pub(super) fn apply_program_target(&mut self) -> Result<(), String> {
        let Some(target) = self.program_target.target().cloned() else {
            // A debug-only core can have no corresponding Programmer entry.
            if self.program_mode == ProgrammerMode::Zynq {
                self.program_mode = ProgrammerMode::Cortex;
            }
            // A reimport can remove the active board while its loader is in flight.
            self.loader_generation = self.loader_generation.wrapping_add(1);
            self.loader_pending = false;
            self.cortex = CortexForm {
                catalog: self.cortex.catalog.take(),
                ..Default::default()
            };
            return Ok(());
        };
        self.note.clear();
        match target {
            Target::Zynq(_) => {
                self.loader_generation = self.loader_generation.wrapping_add(1);
                self.loader_pending = false;
                self.program_mode = ProgrammerMode::Zynq;
                self.file_watch.disarm();
                self.workbench.invalidate_image();
                self.cortex.loader = None;
                self.cortex.dfp_sequence = None;
            }
            Target::Board(board) => {
                self.loader_generation = self.loader_generation.wrapping_add(1);
                self.loader_pending = false;
                self.program_mode = ProgrammerMode::Hpm;
                if self.hpm_board != board {
                    self.hpm_clock = Self::default_hpm_clock(&board);
                }
                self.hpm_board = board;
                self.hpm_params = None;
                self.hpm_hart = 0;
                self.hpm_address = probex_targets::xpi::default_bank(&self.hpm_board).map_or_else(
                    |_| String::new(),
                    |bank| format!("{:#010x}", bank.config.flash_base),
                );
            }
            Target::Catalog { device, bank } => {
                self.program_mode = ProgrammerMode::Cortex;
                self.cortex.jtag = false;
                self.cortex.pack_board = self.program_target.pack_board();
                self.select_cortex_device(device, bank)?;
                self.cortex.bypass_ir_bits = self
                    .cortex
                    .catalog
                    .as_ref()
                    .and_then(|catalog| catalog.devices.get(device))
                    .map_or(0, |d| d.default_bypass_ir_bits());
                if bank.is_none() && self.program_target.development_board().is_some() {
                    self.cortex.loader = None;
                    self.cortex.dfp_sequence = None;
                    self.cortex.address.clear();
                }
            }
        }
        Ok(())
    }

    pub(super) fn gdb_core_count(&self) -> u8 {
        self.gdb_board()
            .filter(|board| self.boards.riscv_code_flash(board).is_none())
            .and_then(|board| self.boards.core_count(&board).ok())
            .unwrap_or(1)
    }

    pub(super) fn apply_gdb_target(&mut self) {
        let (ap, bypass_ir_bits) = self.gdb_device().map_or((0, 0), |(_, device, _)| {
            (device.ap, device.default_bypass_ir_bits())
        });
        self.gdb_arm = CortexForm {
            ap,
            bypass_ir_bits,
            ..Default::default()
        };
        self.gdb_flash_choice = None;
        self.gdb_link = None;
        self.gdb_hz = 0;
        self.gdb_dual_attach = false;
        self.gdb_hart = (self.gdb_core_count() == 1).then_some(0);
        self.gdb_script.clear();
        self.svd.clear();
    }

    pub(super) fn sync_target_selection(
        &mut self,
        selection: Option<Selection>,
    ) -> Result<(), String> {
        self.record_target_workspace();
        if selection != self.prefs.shared_target {
            self.jtag_result = None;
            if self.program_mode == ProgrammerMode::Zynq
                || selection.as_ref().is_some_and(Selection::programming_only)
            {
                self.workbench.clear_target_results();
            }
            self.direct_watch.reset_target();
            self.inspector.clear_target();
            self.file_watch.disarm();
            self.cortex.firmware.clear();
            self.cortex.trustzone_disabled = false;
            self.cortex.script_path.clear();
            self.cortex.dfp_override = None;
            self.cortex.script_alternate = None;
            self.cortex.clock_hz = 1_000_000;
            self.code_flash_clock = 0;
            self.code_flash_transport = TransportType::WchSdi;
            self.gdb_port = 3333;
            self.hpm_image.clear();
            self.hpm_clock = 1_000_000;
            self.zynq = Default::default();
        }
        self.program_target.restore(selection.as_ref());
        self.gdb_target.restore(selection.as_ref());
        self.rtt_target.restore(selection.as_ref());
        self.prefs.shared_target = selection.clone();
        self.prefs.program_target = selection.clone();
        self.prefs.gdb_target = selection.clone();
        if let Some(target) = &selection {
            self.prefs.remember_recent(target.clone());
        }
        self.prefs.rtt_target = selection.map(RttTargetChoice::Device);
        let result = self.apply_program_target();
        self.apply_gdb_target();
        self.apply_rtt_target();
        self.restore_target_workspace();
        self.reset_target_action_range();
        result
    }

    pub(super) fn apply_rtt_target(&mut self) {
        if self.generic_rtt() {
            self.rtt.set_target(None);
            return;
        }
        let Some(target) = self.rtt_target.target() else {
            if self.program_mode == ProgrammerMode::Zynq {
                self.rtt.set_target(None);
            }
            return;
        };
        let Some(catalog) = self.cortex.catalog.as_ref() else {
            return;
        };
        let profile = match target {
            Target::Catalog { device, .. }
                if probex_cortex::catalog::is_cortex_m(&catalog.devices[*device].core) =>
            {
                let device = &catalog.devices[*device];
                crate::rtt_ui::TargetProfile {
                    bypass_ir_bits: device.default_bypass_ir_bits(),
                    wch_target: None,
                    core: device
                        .processor
                        .clone()
                        .or_else(|| Some(device.core.clone())),
                    links: target_picker::links_for_device(device),
                    ap: device.ap,
                    harts: 1,
                    ram: device.rtt_ram(),
                }
            }
            _ => {
                let board = target.riscv_board(catalog, &self.boards);
                let (links, harts) = board.as_deref().map_or_else(
                    || {
                        (
                            jtag_profile::standalone_links(target, catalog, &self.boards),
                            1,
                        )
                    },
                    |board| {
                        let links = target_picker::links_for_board(&self.boards, board);
                        (links, self.boards.core_count(board).unwrap_or(1))
                    },
                );
                let ram = board
                    .as_deref()
                    .and_then(|board| self.boards.regions(board).ok())
                    .and_then(|regions| {
                        regions.into_iter().find(|region| {
                            region.kind == probex_targets::RegionKind::Ram
                                && (region.label == "DLM"
                                    || (links.iter().any(|l| l.is_wch()) && region.label == "SRAM"))
                        })
                    })
                    .and_then(|region| Range::new(region.start, region.length).ok());
                crate::rtt_ui::TargetProfile {
                    bypass_ir_bits: 0,
                    wch_target: board
                        .as_deref()
                        .and_then(probex_proto::WchTarget::from_board),
                    core: None,
                    links,
                    ap: 0,
                    harts,
                    ram,
                }
            }
        };
        self.rtt.set_target(Some(profile));
    }
}
