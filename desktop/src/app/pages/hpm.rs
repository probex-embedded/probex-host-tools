// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;
use super::programmer_map::{draw_image_inspection, FlashBankGeometry};

// Keep manual choices, including 1 MHz for long cables. The general UI
// fallback is deliberately conservative for other debug interfaces.
pub(super) fn flash_clock(board: &str, setting: u32, clocks: &[u32]) -> Option<u32> {
    if App::default_hpm_clock(board) != 0 {
        return kit::selected_clock(setting, clocks);
    }
    if setting != 0 && clocks.contains(&setting) {
        return Some(setting);
    }
    clocks
        .iter()
        .copied()
        .filter(|hz| (1..=30_000_000).contains(hz))
        .max()
        .or_else(|| kit::selected_clock(0, clocks))
}

pub(super) fn hpm_flash_size(board: &str, bank: &probex_targets::xpi::FlashBank) -> (u32, bool) {
    if let Ok(regions) = probex_targets::Boards::bundled().regions(board) {
        if let Some(region) = regions.iter().find(|r| {
            r.kind == probex_targets::RegionKind::Flash
                && r.start == bank.config.flash_base
                && r.length > 0
        }) {
            return (region.length, true);
        }
    }
    (bank.length, false)
}

impl App {
    pub(crate) fn default_hpm_clock(board: &str) -> u32 {
        match board {
            "hpm6e00evk" | "hpm6e8y" => 0,
            _ => 1_000_000,
        }
    }

    pub(crate) fn hpm(&mut self, ui: &mut egui::Ui, bank: Option<&FlashBankGeometry>) {
        let l = self.prefs.language;
        let target_busy = self.transfer_busy();
        ui.add_enabled_ui(self.can_edit_programmer(), |ui| {
            kit::columns(ui, 0.52, 860., |index, ui| {
                if index == 0 {
                    kit::card(ui, l.t("Firmware image", "固件镜像"), |ui| {
                        self.image_file_field(ui, &["bin", "hex", "elf", "axf"]);
                        let colors = kit::SemanticPalette::from_visuals(ui.visuals());
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.;
                            ui.label(
                                egui::RichText::new(l.t("Flash address", "烧录地址"))
                                    .small()
                                    .weak(),
                            );
                            ui.add(
                                kit::input(&mut self.hpm_address, 122.)
                                    .font(egui::TextStyle::Monospace)
                                    .hint_text("0x80000000"),
                            );
                            match number(&self.hpm_address).and_then(|addr| {
                                probex_targets::xpi::bank_for_range(
                                    &self.hpm_board,
                                    u64::from(addr),
                                    1,
                                )
                                .map(|bank| (addr, bank))
                            }) {
                                Ok((addr, xpi_bank)) => {
                                    let offset = addr.saturating_sub(xpi_bank.config.flash_base);
                                    let (flash_len, _) = hpm_flash_size(&self.hpm_board, &xpi_bank);
                                    let detail = format!(
                                        "{} · +{offset:#x} · {}",
                                        xpi_bank.name.to_ascii_uppercase(),
                                        super::hpm_xpi::format_size(flash_len),
                                    );
                                    kit::badge(ui, &detail, colors.success);
                                }
                                Err(_) if !self.hpm_board.is_empty() => {
                                    kit::badge(
                                        ui,
                                        l.t("Address outside XPI bank", "地址超出已声明 XPI 分区"),
                                        colors.warning,
                                    );
                                }
                                Err(_) => {}
                            }
                        });

                        let inspecting = self
                            .async_ops
                            .in_flight(crate::app::async_ops::Operation::InspectImage);
                        if let Some((start, size)) = draw_image_inspection(
                            ui,
                            l,
                            inspecting,
                            self.workbench.inspection.as_ref(),
                            bank,
                        ) {
                            self.set_target_action_range(start, size);
                        }

                        ui.separator();
                        ui.add_enabled_ui(!target_busy, |ui| self.file_watch_controls(ui));
                    });

                    self.programmer_memory_and_range_card(ui, bank);
                } else {
                    kit::card(ui, l.t("Debug connection", "调试连接"), |ui| {
                        if target_busy && ui.is_enabled() {
                            ui.label(l.t("Settings below apply to the next session only. The retained session is unchanged.", "以下设置仅用于下一次连接，不会更改当前保留的会话。"));
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.;
                            ui.vertical(|ui| {
                                kit::caption(ui, "Hart");
                                ui.add(egui::DragValue::new(&mut self.hpm_hart));
                            });
                            ui.vertical(|ui| {
                                kit::caption(ui, l.t("JTAG clock", "JTAG 时钟"));
                                let link = Link::Riscv(TransportType::Jtag4Wire);
                                let clocks = self
                                    .hardware
                                    .as_ref()
                                    .map_or(&[][..], |info| link.clocks(&info.support));
                                let auto = flash_clock(&self.hpm_board, 0, clocks)
                                    .map(|hz| format!("{} · {}", l.t("Auto", "自动"), clock_label(hz)))
                                    .unwrap_or_else(|| l.t("Automatic", "自动").to_owned());
                                kit::clock_selector(
                                    ui,
                                    "hpm-clock",
                                    &mut self.hpm_clock,
                                    clocks,
                                    &auto,
                                );
                            });
                        });
                    });
                    kit::card(
                        ui,
                        l.t("Flashloader parameters", "Flashloader 参数"),
                        |ui| {
                            super::hpm_xpi::draw_xpi_parameters_card(
                                ui,
                                l,
                                &self.hpm_board,
                                &mut self.hpm_address,
                                &mut self.hpm_params,
                                &mut self.error,
                            );
                        },
                    );
                }
            });
        });
    }

    pub(crate) fn validate_hpm(&mut self) {
        let path = PathBuf::from(self.hpm_image.trim());
        let address = self.hpm_address.clone();
        let board = self.hpm_board.clone();
        let params = self.hpm_params.clone();
        let key = self.image_check_key();
        let file = path.clone();
        let target = board.clone();
        self.run_async(
            crate::app::async_ops::Operation::ValidateImage,
            move || {
                let segments = prepare_image(&path, &address, &board, params.as_ref())?;
                Ok((
                    segments.len(),
                    segments.iter().map(|(s, _)| u64::from(s.region.size)).sum(),
                ))
            },
            move |app, result| app.finish_image_check(key, file, target, result),
        );
    }

    pub(crate) fn start_hpm(&mut self) -> Result<(), String> {
        let path = PathBuf::from(self.hpm_image.trim());
        let address = self.hpm_address.clone();
        let board = self.hpm_board.clone();
        let params = self.hpm_params.clone();
        let id = self.selected.clone();
        let hart = self.hpm_hart;
        let link = Link::Riscv(TransportType::Jtag4Wire);
        let rate = self
            .hardware
            .as_ref()
            .and_then(|info| {
                flash_clock(&self.hpm_board, self.hpm_clock, link.clocks(&info.support))
            })
            .ok_or("Select a debugger with a supported JTAG clock")?;
        let tx = self.tx.clone();
        let owner = self.flash_scope();
        let (task_id, cancel) = self
            .begin_probe_task(
                crate::task_manager::TaskKind::HpmFlash,
                format!("HPMicro flash {}", path.display()),
                true,
            )
            .ok_or("probe is busy")?;
        let runtime = self.jtag_runtime(&self.program_target, &cancel);
        self.transfer = Some(Transfer::new(TransferKind::Programmer, task_id, "Attach"));
        thread::spawn(move || {
            let result = crate::task_manager::run_worker(|| {
                let prepared = prepare_image(&path, &address, &board, params.as_ref())?;
                cancel.check()?;
                owner.run(
                    || {
                        runtime
                            .open_riscv_flash(&id, TransportType::Jtag4Wire, rate, hart)
                            .map_err(format_error)
                    },
                    |session| {
                        let mut completed = 0;
                        for (segment, loader) in prepared {
                            let mut last_progress = None;
                            cancel.check()?;
                            session.select_loader(loader).map_err(format_error)?;
                            let address = u64::from(segment.region.start);
                            session
                                .program_verified(
                                    &segment.bytes,
                                    address,
                                    true,
                                    |phase, done, total| {
                                        let sample = (phase, done, total);
                                        if last_progress != Some(sample) {
                                            report_segment_progress(
                                                &tx,
                                                phase,
                                                done,
                                                total,
                                                completed,
                                                segment.bytes.len(),
                                            );
                                            last_progress = Some(sample);
                                        }
                                        cancel.check().map_err(probex_core::ProberError::Protocol)
                                    },
                                )
                                .map_err(format_error)?;
                            completed += segment.bytes.len();
                        }
                        Ok(())
                    },
                )
            });
            let _ = tx.send(Message::ProgramDone(result));
        });
        Ok(())
    }
}

fn load_hpm_image(path: &Path, address: &str, board: &str) -> Result<Vec<image::Segment>, String> {
    let base = if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("bin"))
    {
        number(address)?
    } else {
        0
    };
    let segments = image::load_for(path, base, image::EM_RISCV)?;
    for segment in &segments {
        probex_targets::xpi::bank_for_range(
            board,
            u64::from(segment.region.start),
            segment.bytes.len(),
        )?;
    }
    Ok(segments)
}

fn prepare_image(
    path: &Path,
    address: &str,
    board: &str,
    params: Option<&[String; 5]>,
) -> Result<Vec<(image::Segment, probex_core::FlashLoader)>, String> {
    load_hpm_image(path, address, board)?
        .into_iter()
        .map(|segment| {
            let loader = xpi_loader(
                board,
                u64::from(segment.region.start),
                segment.bytes.len(),
                params,
            )?;
            Ok((segment, loader))
        })
        .collect()
}

pub(super) fn xpi_loader(
    board: &str,
    address: u64,
    length: usize,
    params: Option<&[String; 5]>,
) -> Result<probex_core::FlashLoader, String> {
    use probex_targets::xpi::{bank_for_range, XpiConfig};
    let bank = bank_for_range(board, address, length)?;
    let config = if let Some([base, controller, header, a, b]) = params {
        let config = XpiConfig {
            flash_base: number(base)?,
            controller_base: number(controller)?,
            configuration_header: number(header)?,
            option0: number(a)?,
            option1: number(b)?,
        };
        if config.flash_base != bank.config.flash_base
            || config.controller_base != bank.config.controller_base
        {
            return Err(
                "XPI Flash base and controller must match the selected board's bank".into(),
            );
        }
        config
    } else {
        bank.config
    };
    probex_core::FlashLoader::with_bundled_image(&config.manifest(board)?).map_err(format_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hpm_auto_clock_uses_supported_rates_and_preserves_manual_choices() {
        let rates = [50_000_000, 1_000_000, 30_000_000, 20_000_000, 0];
        for board in ["hpm5100evk", "hpm6750evk2", "unknown"] {
            assert_eq!(App::default_hpm_clock(board), 1_000_000);
            for setting in [0, 1_000_000, 20_000_000, 50_000_000] {
                assert_eq!(
                    flash_clock(board, setting, &rates),
                    kit::selected_clock(setting, &rates)
                );
            }
        }
        assert_eq!(flash_clock("hpm6e8y", 0, &rates), Some(30_000_000));
        assert_eq!(flash_clock("hpm6e00evk", 0, &rates), Some(30_000_000));
        assert_eq!(
            flash_clock("hpm6e00evk", 1_000_000, &rates),
            Some(1_000_000)
        );
        assert_eq!(
            flash_clock("hpm6e00evk", 50_000_000, &rates),
            Some(50_000_000)
        );
        assert_eq!(
            flash_clock("hpm6e00evk", 0, &[0, 10_000_000]),
            Some(10_000_000)
        );
        assert_eq!(flash_clock("hpm6e00evk", 0, &[0]), None);
    }

    fn riscv_elf(address: u32) -> Vec<u8> {
        let mut elf = vec![0; 85];
        elf[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
        elf[16..18].copy_from_slice(&2u16.to_le_bytes());
        elf[18..20].copy_from_slice(&image::EM_RISCV.to_le_bytes());
        for (at, value) in [
            (20, 1u32),
            (28, 52),
            (52, 1),
            (56, 84),
            (60, address),
            (64, address),
            (68, 1),
            (72, 1),
        ] {
            elf[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        for (at, value) in [(40, 52u16), (42, 32), (44, 1), (46, 40)] {
            elf[at..at + 2].copy_from_slice(&value.to_le_bytes());
        }
        elf[84] = 0xa5;
        elf
    }

    #[test]
    fn hpm_maps_bin_hex_and_elf_addresses_and_rejects_out_of_bank_data() {
        let dir = tempfile::tempdir().unwrap();
        let board = "hpm5301evklite";
        let binary = dir.path().join("image.bin");
        let hex = dir.path().join("image.hex");
        let elf = dir.path().join("image.elf");
        std::fs::write(&binary, [0xa5]).unwrap();
        std::fs::write(&hex, ":0200000480007A\n:01010000A559\n:00000001FF\n").unwrap();
        std::fs::write(&elf, riscv_elf(0x8000_0100)).unwrap();

        for path in [&binary, &hex, &elf] {
            let image = load_hpm_image(path, "0x80000100", board).unwrap();
            assert_eq!(image[0].region.start, 0x8000_0100);
            assert_eq!(image[0].bytes, [0xa5]);
        }
        assert!(load_hpm_image(&binary, "0x0", board).is_err());
        std::fs::write(&elf, riscv_elf(0)).unwrap();
        assert!(load_hpm_image(&elf, "", board).is_err());
    }

    #[test]
    fn hpm_flash_size_prefers_board_flash_over_ahb_window() {
        for (board, expected) in [
            ("hpm5300evk", 1024 * 1024),
            ("hpm5100evk", 1024 * 1024),
            ("hpm6750evkmini", 8 * 1024 * 1024),
            ("hpm6750evk", 16 * 1024 * 1024),
        ] {
            let bank = probex_targets::xpi::default_bank(board).unwrap();
            assert_eq!(hpm_flash_size(board, &bank), (expected, true), "{board}");
        }
        let banks = probex_targets::xpi::banks("hpm5e00evk").unwrap();
        let hybrid = banks.iter().find(|b| b.name == "xpi0_hybrid").unwrap();
        assert_eq!(hpm_flash_size("hpm5e00evk", hybrid), (hybrid.length, false));
    }
}
