// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;

pub(super) struct ImageCheck {
    key: egui::Id,
    pub file: PathBuf,
    pub target: String,
    pub result: Result<(usize, u64), String>,
}

impl ImageCheck {
    pub(super) fn summary(l: Language, count: usize, bytes: u64) -> String {
        match l {
            Language::English => format!(
                "{count} {} · {bytes} bytes",
                if count == 1 { "segment" } else { "segments" }
            ),
            Language::Chinese => format!("{count} 个镜像段，共 {bytes} 字节"),
        }
    }

    fn detail(&self, l: Language) -> String {
        let detail = match &self.result {
            Ok((count, bytes)) => Self::summary(l, *count, *bytes),
            Err(reason) => reason.clone(),
        };
        format!(
            "{} · {}\n{}\n{}",
            self.file.file_name().unwrap_or_default().to_string_lossy(),
            self.target,
            detail,
            l.t(
                "Local image and address check only; target Flash was not read or written.",
                "仅检查本地镜像与地址范围，未读写目标 Flash。",
            )
        )
    }

    fn show(&self, ui: &mut egui::Ui, l: Language) {
        let colors = kit::SemanticPalette::from_visuals(ui.visuals());
        let (text, color) = if self.result.is_ok() {
            (l.t("Valid", "有效"), colors.success)
        } else {
            (l.t("Invalid", "无效"), colors.danger)
        };
        ui.label(egui::RichText::new(text).small().strong().color(color))
            .on_hover_ui(|ui| {
                ui.label(self.detail(l));
            });
    }
}

impl App {
    pub(super) fn finish_image_check(
        &mut self,
        key: egui::Id,
        file: PathBuf,
        target: String,
        result: Result<(usize, u64), String>,
    ) {
        if self.image_check_key() != key {
            return;
        }
        self.workbench.image_check = Some(ImageCheck {
            key,
            file,
            target,
            result,
        });
    }

    // A result belongs to the file and target configuration that were checked.
    // Hash borrowed inputs only when a check is requested or visible.
    pub(super) fn image_check_key(&self) -> egui::Id {
        let form = &self.cortex;
        let key = egui::Id::new((
            self.current_program_image().trim(),
            self.file_watch.current_crc(),
            self.program_target.label(),
            self.program_mode == ProgrammerMode::Hpm,
        ));
        if self.program_mode == ProgrammerMode::Hpm {
            key.with((&self.hpm_board, &self.hpm_address, &self.hpm_params))
        } else {
            key.with((
                self.loader_generation,
                form.device,
                form.bank,
                form.auto_banks,
                form.dfp_sequence,
                &form.address,
                &form.ram_start,
                &form.ram_size,
                &form.cpu_hz,
                form.stack,
            ))
            .with((
                &form.script_path,
                &form.dfp_override,
                form.script_alternate,
                form.ap,
                form.jtag,
                form.bypass_ir_bits,
                &form.swd_targets,
                &form.jtag_ir,
                form.clock_hz,
            ))
        }
    }

    pub(super) fn image_file_field(&mut self, ui: &mut egui::Ui, extensions: &[&str]) {
        let l = self.prefs.language;
        let label = l.t("Image file", "镜像文件");
        // Status shares the caption baseline, even for files that cannot be parsed.
        // Checking an image never inserts another row or shifts the Flash map.
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 0.;
            ui.horizontal(|ui| {
                kit::caption(ui, label);
                self.inline_image_check(ui);
            });
        });
        let (path, hint) = match self.program_mode {
            ProgrammerMode::Zynq => (
                &mut self.zynq.image,
                ".bin / .hex / .ihex / .mcs / .elf / .axf",
            ),
            ProgrammerMode::Hpm => (&mut self.hpm_image, ".bin / .hex / .elf"),
            ProgrammerMode::Cortex => (&mut self.cortex.firmware, ".bin / .hex / .elf"),
        };
        crate::shared::form::file_input(ui, l, label, path, hint, extensions);
    }

    pub(super) fn inline_image_check(&mut self, ui: &mut egui::Ui) {
        if let Some(report) = &self.workbench.image_check {
            if self.image_check_key() == report.key {
                report.show(ui, self.prefs.language);
            } else {
                self.workbench.image_check = None;
            }
        }
    }

    pub(super) fn has_programmer_backend(&self) -> bool {
        matches!(
            self.program_mode,
            ProgrammerMode::Hpm | ProgrammerMode::Zynq
        ) || self.cortex.loader.is_some()
            || self.cortex.code_flash().is_some()
            || self.cortex.sequence_flash().is_some()
    }

    pub(crate) fn current_program_image(&self) -> &str {
        match self.program_mode {
            ProgrammerMode::Zynq => &self.zynq.image,
            ProgrammerMode::Hpm => &self.hpm_image,
            ProgrammerMode::Cortex => &self.cortex.firmware,
        }
    }

    fn program_image_ready(&self) -> bool {
        self.program_target.target().is_some()
            && self.has_programmer_backend()
            && !self.current_program_image().trim().is_empty()
    }

    pub(crate) fn can_program_image(&self) -> bool {
        if self.program_mode == ProgrammerMode::Zynq {
            return self.zynq_image_ready() && self.zynq_ready();
        }
        self.program_image_ready()
            && !self.transfer_busy()
            && self.hardware.is_some()
            && !self.selected.is_empty()
            && !self.pending
    }

    pub(crate) fn can_validate_program_image(&self) -> bool {
        self.program_mode != ProgrammerMode::Zynq
            && self.program_image_ready()
            && self.can_edit_programmer()
            && !self
                .async_ops
                .in_flight(crate::app::async_ops::Operation::ValidateImage)
    }

    pub(crate) fn program_image(&mut self) {
        if !self.can_program_image() {
            return;
        }
        if self.program_mode == ProgrammerMode::Zynq {
            return self.start_zynq(super::zynq::Action::Program);
        }
        let image = if self.program_mode == ProgrammerMode::Hpm {
            &self.hpm_image
        } else {
            &self.cortex.firmware
        };
        if !self
            .file_watch
            .request_program(Path::new(image.trim()), self.action_context())
        {
            self.start_program_image();
        }
    }

    fn start_program_image(&mut self) {
        if self.program_mode == ProgrammerMode::Hpm {
            self.error = self.start_hpm().err();
        } else {
            self.start_cortex();
        }
    }

    pub(crate) fn program_staged_image(&mut self, image: tempfile::NamedTempFile) -> Option<u64> {
        if self.program_mode == ProgrammerMode::Zynq {
            return None;
        }
        let input = if self.program_mode == ProgrammerMode::Hpm {
            &mut self.hpm_image
        } else {
            &mut self.cortex.firmware
        };
        let original = std::mem::replace(input, image.path().display().to_string());
        self.start_program_image();
        if self.program_mode == ProgrammerMode::Hpm {
            self.hpm_image = original;
        } else {
            self.cortex.firmware = original;
        }
        let job = self.transfer.as_mut()?;
        job.staged_image = Some(image);
        job.task_id
    }

    pub(crate) fn validate_program_image(&mut self) {
        if self.can_validate_program_image() {
            // A rebuild can replace an image at the same path without file watch.
            // Refresh the map and checksum alongside the explicit image check.
            self.workbench.invalidate_image();
            self.sync_programmer_image_inspection();
            if self.program_mode == ProgrammerMode::Hpm {
                self.validate_hpm();
            } else {
                self.validate_cortex();
            }
        }
    }

    pub(crate) fn programmer_actions(&mut self, ctx: &egui::Context, corners: egui::CornerRadius) {
        let l = self.prefs.language;
        let visuals = &ctx.style().visuals;
        egui::TopBottomPanel::bottom("cortex-actions")
            .frame(
                egui::Frame::new()
                    .fill(visuals.window_fill)
                    .stroke(visuals.window_stroke)
                    .corner_radius(corners)
                    .inner_margin(egui::Margin::symmetric(10, 5)),
            )
            .show(ctx, |ui| {
                let hpm = self.program_mode == ProgrammerMode::Hpm;
                let zynq = self.program_mode == ProgrammerMode::Zynq;
                let validating = self
                    .async_ops
                    .in_flight(crate::app::async_ops::Operation::ValidateImage);
                let has_loader = self.has_programmer_backend();
                let valid = self.program_image_ready();
                let needs_pack = !zynq
                    && self.cortex.catalog.as_ref().is_some_and(|catalog| {
                        let device = &catalog.devices[self.cortex.device];
                        device.banks.is_empty()
                            && device.dfp_flash.is_empty()
                            && device.pack_url.is_some()
                            && probex_cortex::catalog::is_cortex_m(&device.core)
                    });
                let status = if zynq {
                    self.zynq_status(l)
                } else if validating {
                    l.t("Validating image…", "正在校验镜像…")
                } else if !hpm && self.cortex.metadata_only() {
                    l.t(
                        "Flash programming is unavailable for this target.",
                        "此目标暂无烧录后端。",
                    )
                } else if !hpm && needs_pack {
                    l.t(
                        "Load the device's DFP to enable programming.",
                        "载入该设备的 DFP 后可配置烧录。",
                    )
                } else if !has_loader {
                    l.t(
                        "Select a Flashloader or board profile.",
                        "请选择烧录算法或板卡档案。",
                    )
                } else if !valid {
                    l.t("Select a firmware image to continue.", "请选择固件镜像。")
                } else if self.selected.is_empty() {
                    l.t(
                        "Select a debugger to program the target.",
                        "请选择用于烧录的调试器。",
                    )
                } else if self.pending {
                    l.t("Checking the debugger…", "正在检测调试器…")
                } else {
                    ""
                };
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if kit::primary_enabled(
                        ui,
                        self.can_program_image(),
                        l.t("Program & Verify", "烧录并校验"),
                    )
                    .clicked()
                    {
                        self.program_image();
                    }
                    if zynq {
                        if ui
                            .add_enabled(
                                self.can_program_image(),
                                egui::Button::new(l.t("Verify only", "仅校验")),
                            )
                            .clicked()
                        {
                            self.start_zynq(super::zynq::Action::Verify);
                        }
                    } else if ui
                        .add_enabled(
                            self.can_validate_program_image(),
                            egui::Button::new(l.t("Check image", "检查镜像")),
                        )
                        .on_hover_text(l.t(
                            "Check the image file and its addresses locally. No probe is needed.",
                            "在本地检查镜像文件和地址范围，不需要连接探针。",
                        ))
                        .clicked()
                    {
                        self.validate_program_image();
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if !status.is_empty() {
                            ui.add(egui::Label::new(egui::RichText::new(status).weak()).truncate());
                        } else if let Some(failure) =
                            self.workbench.last_transfer.as_ref().filter(|s| !s.ok)
                        {
                            ui.colored_label(
                                ui.visuals().error_fg_color,
                                format!(
                                    "{}: {}",
                                    l.t("Last operation", "上次操作"),
                                    failure.badge_text(l)
                                ),
                            );
                        } else if let Some(info) = self.workbench.inspected() {
                            let ready = format!(
                                "{} · {} · {} {} · CRC32 {:08X}",
                                l.t("Image loaded", "已载入镜像"),
                                super::programmer_map::format_bytes(info.total_bytes),
                                info.segments.len(),
                                l.t("seg", "段"),
                                info.crc32,
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(ready).monospace().small().weak(),
                                )
                                .truncate(),
                            );
                        }
                    });
                });
            });
    }
}

#[cfg(test)]
mod validation_tests {
    use super::*;

    #[test]
    fn id_and_image_feedback_stays_inline_and_discards_stale_results() {
        let ctx = egui::Context::default();
        let mut app = crate::app::e2e_tests::mock_app(&ctx);
        app.prefs.language = Language::English;
        app.program_mode = ProgrammerMode::Hpm;
        app.hpm_board = "hpm5100evk".into();
        app.hpm_image = "firmware.bin".into();
        app.note.clear();
        app.error = Some("existing operation error".into());
        let probe = app.identify_key();
        let image = app.image_check_key();
        app.finish_image_check(
            image,
            "firmware.bin".into(),
            "hpm5100evk".into(),
            Ok((1, 64)),
        );
        let render = |app: &mut App| {
            let out = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    app.programmer_telemetry_strip(ui, None);
                    app.inline_image_check(ui);
                });
            });
            assert!(ctx.memory(|m| m.top_modal_layer().is_none()));
            out.shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        app.finish_identify(probe, Ok("IDCODE [1000563D]".into()));
        let original = render(&mut app);
        assert!(
            original.contains("IDCODE [1000563D]") && original.lines().any(|text| text == "Valid")
        );
        app.finish_identify(probe, Err("No response on TDO".into()));
        let failed = render(&mut app);
        assert!(
            failed.contains("Read ID failed")
                && failed.contains("No response on TDO")
                && !failed.contains("IDCODE [1000563D]")
        );
        assert!(app.note.is_empty() && app.toast.is_none());
        assert_eq!(app.error.as_deref(), Some("existing operation error"));
        app.selected = "different-probe".into();
        app.hpm_address = "0x81000000".into();
        app.finish_identify(probe, Ok("stale id".into()));
        app.finish_image_check(
            image,
            "firmware.bin".into(),
            "hpm5100evk".into(),
            Ok((1, 64)),
        );
        let changed = render(&mut app);
        assert!(
            !changed.contains("stale id")
                && !changed.contains("No response on TDO")
                && !changed.lines().any(|text| text == "Valid")
        );
        assert!(app.workbench.last_identify.is_none() && app.workbench.image_check.is_none());
    }

    #[test]
    fn image_check_changes_only_the_status_text_not_the_next_rows_position() {
        for (l, valid, invalid, local, summary) in [
            (
                Language::English,
                "Valid",
                "Invalid",
                "target Flash was not read or written",
                "2 segments · 58192 bytes",
            ),
            (
                Language::Chinese,
                "有效",
                "无效",
                "未读写目标 Flash",
                "2 个镜像段，共 58192 字节",
            ),
        ] {
            let ctx = egui::Context::default();
            let mut app = crate::app::e2e_tests::mock_app(&ctx);
            app.prefs.language = l;
            app.program_mode = ProgrammerMode::Hpm;
            app.hpm_image = "fixture.elf".into();
            let mut baseline = None;
            for result in [
                None,
                Some(Ok((2, 58192))),
                Some(Err("segment outside XPI0".into())),
            ] {
                let expected = result
                    .as_ref()
                    .map(|r| if r.is_ok() { valid } else { invalid });
                if let Some(result) = result {
                    app.finish_image_check(
                        app.image_check_key(),
                        "fixture.elf".into(),
                        "hpm5100evk".into(),
                        result,
                    );
                    let detail = app.workbench.image_check.as_ref().unwrap().detail(l);
                    assert!(
                        detail.contains(local)
                            && detail.contains("hpm5100evk")
                            && detail.contains("fixture.elf")
                    );
                    assert!(detail.contains(if expected == Some(valid) {
                        summary
                    } else {
                        "segment outside XPI0"
                    }));
                }
                let mut next_row = 0.;
                let output = ctx.run(Default::default(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.set_width(260.);
                        app.image_file_field(ui, &["elf"]);
                        next_row = ui.cursor().top();
                    });
                });
                assert_eq!(next_row, *baseline.get_or_insert(next_row));
                let texts: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(t) => Some(t.galley.job.text.as_str()),
                        _ => None,
                    })
                    .collect();
                let labels: Vec<_> = texts
                    .iter()
                    .copied()
                    .filter(|s| *s == valid || *s == invalid)
                    .collect();
                assert_eq!(labels, expected.into_iter().collect::<Vec<_>>());
                assert!(!texts
                    .iter()
                    .any(|s| s.contains(local) || s.contains("XPI0") || s.contains(summary)));
            }
        }
    }
}
