// SPDX-License-Identifier: BSD-3-Clause

use std::path::PathBuf;

use eframe::egui::{self, ComboBox};

use super::*;
use crate::shared::form::{clock_label, file_field, fpga_mode_label, parse_u32};
use crate::ui_kit::programmer::{balanced_columns, section, section_to_bottom};

impl FpgaApp {
    pub(super) fn render_board_workspace(&mut self, ui: &mut egui::Ui, l: Language) {
        let boards = fpga::boards();
        let hardware_ready =
            self.host.selected_probe().is_some() && !self.host.pending && !self.transfer_busy();
        let before = self.prefs.clone();
        let mut offset: Option<u32> = None;

        balanced_columns(
            ui,
            "fpga-board-cols",
            0.57,
            720.,
            |col, target_bottom, ui| {
                if col == 0 {
                    let title = format!("{} ({})", l.t("FPGA boards", "FPGA 板卡"), boards.len());
                    section(ui, &title, |ui| {
                        ComboBox::from_id_salt("fpga-board")
                            .width(ui.available_width())
                            .height(360.)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .selected_text(&boards[self.board].name)
                            .show_ui(ui, |ui| {
                                ui.add(
                                    kit::input(&mut self.board_query, ui.available_width())
                                        .hint_text(l.t(
                                            "Search board or FPGA part",
                                            "搜索板卡或 FPGA 型号",
                                        )),
                                );
                                let query = self.board_query.trim().to_ascii_lowercase();
                                for (index, board) in boards.iter().enumerate() {
                                    if (board.name.to_ascii_lowercase().contains(&query)
                                        || board.part.to_ascii_lowercase().contains(&query))
                                        && ui
                                            .selectable_label(
                                                index == self.board,
                                                format!("{} · {}", board.name, board.part),
                                            )
                                            .clicked()
                                    {
                                        self.board = index;
                                        self.mode =
                                            board.modes().next().expect("validated FPGA profile");
                                        self.isolated = false;
                                        self.level_shifter = false;
                                        self.prefs.clock_hz = board.suggested_hz(self.mode);
                                        self.prefs.image_path.clear();
                                        self.prefs.bridge_path.clear();
                                        self.efinity_target = fpga::EfinityFlashTarget::default();
                                        self.prefs.offset = "0x0".into();
                                        self.arria_slot = fpga::ArriaBootSlot::default();
                                        self.scu35_slot = fpga::Scu35Slot::default();
                                        self.prefs.secondary_image.clear();
                                        self.nor_lane = fpga::NorLane::default();
                                        ui.close();
                                    }
                                }
                            });
                        kit::detail(ui, l.t("FPGA part", "FPGA 型号"), &boards[self.board].part);
                    });

                    let board = &boards[self.board];
                    section_to_bottom(ui, l.t("Operation", "操作"), target_bottom, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for mode in board.modes() {
                                let label = fpga_mode_label(l, board, mode);
                                if ui.selectable_value(&mut self.mode, mode, label).changed() {
                                    self.isolated = false;
                                    self.level_shifter = false;
                                    self.prefs.clock_hz = board.suggested_hz(mode);
                                    self.prefs.image_path.clear();
                                    self.prefs.secondary_image.clear();
                                    self.nor_lane = fpga::NorLane::default();
                                    self.prefs.offset = "0x0".into();
                                }
                            }
                        });
                        let mode = self.mode;
                        let spi = mode.spi();
                        let spi_wire = board.spi_mode(mode);
                        let flash = mode.flash();
                        let flash_svf = mode == fpga::Mode::EfinityFlashSvf;
                        let dual_nor = board.dual_nor(mode);
                        let versal_location = board
                            .versal_qspi
                            .as_ref()
                            .filter(|_| mode == fpga::Mode::SpiFlash)
                            .map(|profile| profile.location);
                        let versal_qspi = versal_location.is_some();
                        let serial_nor_pair =
                            versal_qspi || dual_nor == Some(fpga::DualNor::Innova2);
                        let replay_paths = flash_svf.then(|| {
                            (
                                self.prefs.image_path.clone(),
                                self.prefs.bridge_path.clone(),
                            )
                        });
                        let scu35 = mode == fpga::Mode::SpiFlash
                            && board.family == fpga::Family::SpartanUltraScale;
                        if scu35 {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(l.t("Boot slot", "启动区"));
                                ui.selectable_value(
                                    &mut self.scu35_slot,
                                    fpga::Scu35Slot::Update,
                                    l.t("Update · 0x00000000", "更新 · 0x00000000"),
                                );
                                ui.selectable_value(
                                    &mut self.scu35_slot,
                                    fpga::Scu35Slot::Fallback,
                                    l.t("Fallback · 0x00180000", "回退 · 0x00180000"),
                                );
                            });
                        }
                        let arria = (mode == fpga::Mode::SpiFlash
                            && board.family == fpga::Family::Arria10)
                            .then(|| {
                                let previous = self.arria_slot;
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(l.t("Boot partition", "启动分区"));
                                    ComboBox::from_id_salt("fpga-arria-boot-slot")
                                        .selected_text(format!(
                                            "{:#010x} · {}",
                                            previous.start(),
                                            previous.filename()
                                        ))
                                        .show_ui(ui, |ui| {
                                            for slot in fpga::ArriaBootSlot::ALL {
                                                ui.selectable_value(
                                                    &mut self.arria_slot,
                                                    slot,
                                                    format!(
                                                        "{:#010x} · {}",
                                                        slot.start(),
                                                        slot.filename()
                                                    ),
                                                );
                                            }
                                        });
                                });
                                if self.arria_slot != previous {
                                    self.prefs.image_path.clear();
                                }
                                self.arria_slot
                            });
                        let formats =
                            arria.map_or_else(|| board.formats(mode), fpga::ArriaBootSlot::formats);
                        let hint = formats
                            .iter()
                            .map(|format| format!(".{format}"))
                            .collect::<Vec<_>>()
                            .join(" / ");
                        let image_label = if dual_nor.is_some() {
                            l.t("Primary image", "主片镜像")
                        } else if flash_svf {
                            "Flash SVF"
                        } else {
                            l.t("Configuration file", "配置文件")
                        };
                        file_field(
                            ui,
                            l,
                            image_label,
                            &mut self.prefs.image_path,
                            &hint,
                            formats,
                        );
                        if dual_nor.is_some() {
                            file_field(
                                ui,
                                l,
                                l.t("Secondary image", "辅片镜像"),
                                &mut self.prefs.secondary_image,
                                &hint,
                                formats,
                            );
                            ui.label(l.t(
                                "Use both files from the same SPI x8 export.",
                                "请选择同一次 SPI x8 导出的两份镜像。",
                            ));
                        }
                        if let Some((image, bridge)) = replay_paths {
                            use fpga::EfinityFlashTarget;
                            file_field(
                                ui,
                                l,
                                l.t("Matching Efinity bridge", "配套的 Efinity 桥接文件"),
                                &mut self.prefs.bridge_path,
                                ".bit",
                                &["bit"],
                            );
                            if self.prefs.image_path != image || self.prefs.bridge_path != bridge {
                                self.isolated = false;
                            }
                            kit::detail(
                                ui,
                                l.t("Boot NOR", "启动 NOR"),
                                l.t("MX25U25645G · 32 MiB per chip", "MX25U25645G · 每片 32 MiB"),
                            );
                            ui.horizontal_wrapped(|ui| {
                                ui.label(l.t("SVF export target", "SVF 导出目标"));
                                let mut changed = false;
                                for (target, label) in [
                                    (EfinityFlashTarget::Lower, "U26 · lower"),
                                    (EfinityFlashTarget::Upper, "U27 · upper"),
                                    (EfinityFlashTarget::Both, "U26 + U27 · both"),
                                ] {
                                    changed |= ui
                                        .selectable_value(&mut self.efinity_target, target, label)
                                        .changed();
                                }
                                if changed {
                                    self.isolated = false;
                                }
                            });
                        }
                        if spi && flash && serial_nor_pair {
                            use fpga::versal::NorLocation;
                            let (primary_label, secondary_label) = match versal_location {
                                Some(NorLocation::Onboard) => ("QSPI0 · U12", "QSPI1 · U11"),
                                Some(NorLocation::Xebm01) => ("QSPI0", "QSPI1"),
                                None => (l.t("Primary", "主片"), l.t("Secondary", "辅片")),
                            };
                            ui.horizontal_wrapped(|ui| {
                                ui.label(l.t("Connected NOR", "当前连接的 NOR"));
                                let primary = ui
                                    .selectable_value(
                                        &mut self.nor_lane,
                                        fpga::NorLane::Primary,
                                        primary_label,
                                    )
                                    .changed();
                                let secondary = ui
                                    .selectable_value(
                                        &mut self.nor_lane,
                                        fpga::NorLane::Secondary,
                                        secondary_label,
                                    )
                                    .changed();
                                if primary || secondary {
                                    self.isolated = false;
                                }
                            });
                        }

                        let spi_clocks = self
                            .host
                            .hardware
                            .as_ref()
                            .and_then(|info| info.available_spi())
                            .and_then(|caps| spi_wire.and_then(|wire| caps.clocks(wire)))
                            .map(|(min, max)| {
                                (
                                    min.max(board.minimum_hz(mode)),
                                    max.min(board.maximum_hz(mode)),
                                )
                            })
                            .filter(|&(min, max)| min <= max);
                        let connected = if spi {
                            spi_clocks.is_some()
                        } else {
                            !self.fpga_clocks(board.max_hz).is_empty()
                        };
                        if spi {
                            ui.horizontal(|ui| {
                                ui.label("SPI Hz");
                                if let Some((min, max)) = spi_clocks {
                                    self.prefs.clock_hz = self.prefs.clock_hz.clamp(min, max);
                                    ui.add(
                                        egui::DragValue::new(&mut self.prefs.clock_hz)
                                            .range(min..=max),
                                    );
                                } else {
                                    ui.label("—");
                                }
                            });
                        } else {
                            let limit = board.maximum_hz(mode);
                            let clocks: Vec<_> = self
                                .fpga_clocks(limit)
                                .into_iter()
                                .filter(|&hz| hz >= board.minimum_hz(mode))
                                .collect();
                            let clock = &mut self.prefs.clock_hz;
                            if !clocks.contains(clock) {
                                if let Some(&hz) = clocks.first() {
                                    *clock = hz;
                                }
                            }
                            ui.horizontal(|ui| {
                                ui.label("TCK");
                                ComboBox::from_id_salt("fpga-tck")
                                    .selected_text(if clocks.is_empty() {
                                        "—".into()
                                    } else {
                                        clock_label(*clock)
                                    })
                                    .show_ui(ui, |ui| {
                                        for hz in &clocks {
                                            ui.selectable_value(clock, *hz, clock_label(*hz));
                                        }
                                    });
                            });
                            if clocks.is_empty() && connected {
                                ui.label(l.t(
                                    "No supported TCK for this operation.",
                                    "当前调试器没有适用于此操作的 TCK 档位。",
                                ));
                                self.prefs.clock_hz = 0;
                            }
                        }

                        offset = Some(if let Some(dual) = dual_nor {
                            dual.offset()
                        } else if scu35 {
                            self.scu35_slot.start()
                        } else if board.family == fpga::Family::QuickLogicQorc {
                            fpga::qorc::APP_OFFSET
                        } else if let Some(start) = board.fixed_flash_offset(mode) {
                            start
                        } else {
                            arria.map_or(0, fpga::ArriaBootSlot::start)
                        });
                        if let Some(capacity) = board.capacity(mode) {
                            let direct_rpd = mode == fpga::Mode::SpiFlash
                                && board.direct_rpd()
                                && std::path::Path::new(self.prefs.image_path.trim())
                                    .extension()
                                    .and_then(|ext| ext.to_str())
                                    .is_some_and(|ext| ext.eq_ignore_ascii_case("rpd"));
                            if board.flash_offset(mode) || direct_rpd {
                                ui.horizontal(|ui| {
                                    ui.label(l.t("Flash offset", "Flash 偏移"));
                                    ui.add(kit::input(&mut self.prefs.offset, 120.));
                                });
                                offset = parse_u32(&self.prefs.offset)
                                    .ok()
                                    .filter(|&offset| offset < capacity);
                            } else if let Some(start) = board.fixed_flash_offset(mode) {
                                kit::detail(
                                    ui,
                                    l.t("Flash offset", "Flash 偏移"),
                                    format!("{start:#x}"),
                                );
                            }
                        }

                        if !connected {
                            ui.weak(if let Some(wire) = spi_wire.filter(|_| !flash) {
                                format!(
                                    "{} {} · {}",
                                    "SPI Mode",
                                    wire.number(),
                                    l.t("Configuration GPIO required", "需要配置 GPIO")
                                )
                            } else if spi {
                                l.t(
                                    "Requires SPI tunnel 0x11 and a compatible clock.",
                                    "需要 SPI 隧道 0x11 和兼容时钟。",
                                )
                                .to_owned()
                            } else {
                                l.t(
                                    "Select a debugger that advertises Raw JTAG.",
                                    "请选择支持原始 JTAG 的调试器。",
                                )
                                .to_owned()
                            });
                        }
                        let backend = if spi {
                            Ok(())
                        } else {
                            fpga::backend().map(|_| ())
                        };
                        if let Err(error) = &backend {
                            ui.weak(error);
                        }
                        let ready = hardware_ready && connected && self.prefs.clock_hz > 0;
                        ui.add_space(4.);
                        ui.horizontal_wrapped(|ui| {
                            if !spi
                                && ui
                                    .add_enabled(
                                        ready,
                                        egui::Button::new(l.t("Detect target", "探测目标")),
                                    )
                                    .clicked()
                            {
                                self.start_fpga(board, fpga::Action::Detect);
                            }
                            let launch = ready
                                && backend.is_ok()
                                && !self.prefs.image_path.trim().is_empty()
                                && (!(spi || flash_svf || dual_nor.is_some()) || self.isolated)
                                && (!flash_svf || !self.prefs.bridge_path.trim().is_empty())
                                && (dual_nor.is_none()
                                    || !self.prefs.secondary_image.trim().is_empty());
                            let label = if flash_svf {
                                l.t("Replay Flash SVF", "回放 Flash SVF")
                            } else if versal_qspi {
                                match self.nor_lane {
                                    fpga::NorLane::Primary => {
                                        l.t("Program & verify QSPI0", "烧录并校验 QSPI0")
                                    }
                                    fpga::NorLane::Secondary => {
                                        l.t("Program & verify QSPI1", "烧录并校验 QSPI1")
                                    }
                                }
                            } else if dual_nor == Some(fpga::DualNor::Innova2) {
                                match self.nor_lane {
                                    fpga::NorLane::Primary => {
                                        l.t("Program & verify primary", "烧录并校验主片")
                                    }
                                    fpga::NorLane::Secondary => {
                                        l.t("Program & verify secondary", "烧录并校验辅片")
                                    }
                                }
                            } else if flash {
                                l.t("Program & Verify", "烧录并校验")
                            } else if spi || board.reports_sram_status() {
                                l.t("Load and check status", "加载并检查状态")
                            } else {
                                l.t("Load to SRAM", "加载到 SRAM")
                            };
                            if let Some(offset) = offset {
                                if kit::primary_enabled(ui, launch, label).clicked() {
                                    let action = if flash_svf {
                                        fpga::Action::ReplayEfinityFlash {
                                            bridge: PathBuf::from(self.prefs.bridge_path.trim()),
                                            target: self.efinity_target,
                                        }
                                    } else if dual_nor.is_some() {
                                        fpga::Action::ProgramDualNor {
                                            secondary: PathBuf::from(
                                                self.prefs.secondary_image.trim(),
                                            ),
                                            selected: self.nor_lane,
                                        }
                                    } else if versal_qspi {
                                        fpga::Action::ProgramVersalQspi(self.nor_lane)
                                    } else {
                                        fpga::Action::Program(mode, offset)
                                    };
                                    self.start_fpga(board, action);
                                }
                            }
                        });
                    })
                    .1
                } else {
                    let board = &boards[self.board];
                    let mode = self.mode;
                    self.render_board_controls(ui, l, board, mode, target_bottom)
                }
            },
        );

        if self.prefs.board_id != before.board_id
            || self.prefs.image_path != before.image_path
            || self.prefs.secondary_image != before.secondary_image
            || self.prefs.bridge_path != before.bridge_path
            || self.prefs.offset != before.offset
            || self.prefs.clock_hz != before.clock_hz
        {
            self.save_prefs();
        }
    }
}
