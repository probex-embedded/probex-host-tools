// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;
use crate::app::async_ops::Operation;
use crate::task_manager::TaskKind;
use probex_cortex::development_boards::Board;

impl App {
    pub(crate) fn validate_cortex(&mut self) {
        self.cortex.prepared = None;
        let form = self.cortex.clone();
        let target = self.program_target.selection();
        let path = form.firmware.clone();
        let address = form.address.clone();
        let debugger = self.selected.clone();
        let board = self.program_target.development_board();
        let language = self.prefs.language;
        self.run_async(
            Operation::ValidateImage,
            move || {
                let segments = if let Some(profile) = form.code_flash() {
                    probex_core::FlashLoader::with_bundled_image(&profile.manifest_reference())
                        .map_err(format_error)?;
                    form.load_code_flash_image(profile)?
                } else {
                    let (_, _, image) = form.prepare_arm_image(debugger, board)?;
                    image
                };
                Ok::<_, String>(format!(
                    "{} B · {} {}",
                    segments.iter().map(|s| s.region.size as u64).sum::<u64>(),
                    segments.len(),
                    language.t("segments", "个镜像段")
                ))
            },
            move |app, result| {
                if app.program_target.selection() != target
                    || app.cortex.firmware != path
                    || app.cortex.address != address
                {
                    return;
                }
                match result {
                    Ok(note) => {
                        app.cortex.prepared = Some(note);
                        app.error = None;
                    }
                    Err(error) => app.error = Some(error),
                }
            },
        );
    }

    pub(crate) fn start_cortex(&mut self) {
        if let Some(profile) = self.cortex.code_flash() {
            self.error = self.start_code_flash(profile).err();
            return;
        }
        let debugger = self.selected.clone();
        let link = if self.cortex.jtag {
            Link::ArmJtag
        } else {
            Link::ArmSwd
        };
        let Some(rate) = self.hardware.as_ref().and_then(|hardware| {
            kit::selected_clock(self.cortex.clock_hz, link.clocks(&hardware.support))
        }) else {
            self.error = Some(
                self.prefs
                    .language
                    .t(
                        "Select a probe with a supported debug clock.",
                        "请选择支持调试时钟的探针。",
                    )
                    .into(),
            );
            return;
        };
        let Some((task_id, cancel)) = self.begin_probe_task(
            TaskKind::CortexFlash,
            format!("Cortex-M flash {debugger}"),
            true,
        ) else {
            return;
        };
        self.transfer = Some(Transfer {
            task_id: Some(task_id),
            running: true,
            step: "Prepare".into(),
            ..Default::default()
        });
        let mut form = self.cortex.clone();
        form.clock_hz = rate;
        let board = self.program_target.development_board();
        let tx = self.tx.clone();
        let runtime = self.runtime.clone();
        thread::spawn(move || {
            let progress = |p| {
                let _ = tx.send(Message::Progress(p));
            };
            let result = crate::task_manager::run_worker(|| {
                let (method, settings, image) = form.prepare_arm_image(debugger, board)?;
                cancel.check()?;
                let wire = runtime
                    .open_cortex_wire(&settings.debugger)
                    .map_err(format_error)?;
                cancel.check()?;
                match method {
                    CortexProgram::Flm(loader, bank) => programmer::program_with_cancel(
                        wire,
                        &loader,
                        &bank,
                        &image,
                        settings,
                        progress,
                        || cancel.check(),
                    ),
                    CortexProgram::Sequence(flash) => programmer::program_sequence_with_cancel(
                        wire,
                        &flash,
                        &image,
                        settings,
                        progress,
                        || cancel.check(),
                    ),
                }
            });
            let _ = tx.send(Message::ProgramDone(result));
        });
    }

    pub(crate) fn start_code_flash(&mut self, profile: RiscvCodeFlash) -> Result<(), String> {
        let transports = profile.transports();
        let transport = if transports.contains(&self.code_flash_transport) {
            self.code_flash_transport
        } else {
            transports[0]
        };
        let link = Link::Riscv(transport);
        let clocks = self
            .hardware
            .as_ref()
            .map_or(&[][..], |hardware| link.clocks(&hardware.support));
        let clock = link
            .selected_clock(self.code_flash_clock, clocks)
            .ok_or("Select a debugger and an available Code Flash clock")?;
        let id = self.selected.clone();
        let tx = self.tx.clone();
        let runtime = self.runtime.clone();
        let (task_id, cancel) = self
            .begin_probe_task(
                crate::task_manager::TaskKind::CortexFlash,
                format!("RISC-V Code Flash {}", profile.name()),
                true,
            )
            .ok_or("probe is busy")?;
        self.transfer = Some(Transfer {
            task_id: Some(task_id),
            running: true,
            step: "Attach".into(),
            ..Default::default()
        });
        let form = self.cortex.clone();
        thread::spawn(move || {
            let result = crate::task_manager::run_worker(|| {
                let segments = form.load_code_flash_image(profile)?;
                let loader =
                    probex_core::FlashLoader::with_bundled_image(&profile.manifest_reference())
                        .map_err(format_error)?;
                cancel.check()?;
                let mut session = runtime
                    .open_riscv_flash(&id, transport, clock, 0)
                    .map_err(format_error)?;
                cancel.check()?;
                session.select_loader(loader).map_err(format_error)?;
                for segment in segments {
                    cancel.check()?;
                    let base = u64::from(segment.region.start);
                    session
                        .program_verified(&segment.bytes, base, false, |phase, done, total| {
                            report_flash_progress(&tx, phase, done, total);
                            cancel.check().map_err(probex_core::ProberError::Protocol)
                        })
                        .map_err(format_error)?;
                }
                session.finish().map_err(format_error)
            });
            let _ = tx.send(Message::ProgramDone(result));
        });
        Ok(())
    }
}

impl CortexForm {
    fn prepare_arm_image(
        &self,
        debugger: String,
        board: Option<&Board>,
    ) -> Result<(CortexProgram, programmer::Settings, Vec<image::Segment>), String> {
        let settings = self.settings(debugger)?;
        let image = self.load_image()?;
        let method = if let Some(flash) = self.sequence_flash() {
            programmer::prepare_sequence(flash, &image, &settings)?;
            CortexProgram::Sequence(flash.clone())
        } else {
            let bank = self
                .catalog
                .as_ref()
                .and_then(|catalog| catalog.devices.get(self.device))
                .and_then(|device| device.banks.get(self.bank))
                .ok_or("Choose a Flash region")?;
            if board.is_some_and(|board| !board.allows(bank)) {
                return Err(
                    "The selected Flash algorithm does not match this development board".into(),
                );
            }
            let loader = self.loader.as_ref().ok_or("Load a CMSIS Flashloader")?;
            programmer::prepare(loader, bank, &image, &settings)?;
            CortexProgram::Flm(loader.clone(), bank.clone())
        };
        Ok((method, settings, image))
    }

    pub(super) fn binary_limit(&self) -> usize {
        if self.dfp_sequence.is_some() {
            return programmer::MAX_WORK_BYTES as usize;
        }
        self.catalog
            .as_ref()
            .and_then(|catalog| catalog.devices.get(self.device))
            .and_then(|device| device.banks.get(self.bank))
            .map_or(
                programmer::MAX_WORK_BYTES,
                programmer::flash_transaction_limit,
            ) as usize
    }

    fn load_image(&self) -> Result<Vec<image::Segment>, String> {
        let path = Path::new(self.firmware.trim());
        let binary = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("bin"));
        image::load(
            path,
            if binary { number(&self.address)? } else { 0 },
            self.binary_limit(),
        )
    }
    fn load_code_flash_image(
        &self,
        profile: RiscvCodeFlash,
    ) -> Result<Vec<image::Segment>, String> {
        let path = Path::new(self.firmware.trim());
        let base = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("bin"))
            .then(|| number(&self.address))
            .transpose()?
            .unwrap_or(0);
        let mut segments = image::load_for(path, base, image::EM_RISCV)?;
        for segment in &mut segments {
            segment.region.start = profile
                .flash_address(u64::from(segment.region.start), segment.bytes.len())
                .ok_or_else(|| {
                    format!(
                        "Image segment at {:#010x} is outside the {} Code Flash",
                        segment.region.start,
                        profile.name()
                    )
                })?;
        }
        segments.sort_unstable_by_key(|segment| segment.region.start);
        if segments
            .windows(2)
            .any(|pair| pair[0].region.end() > u64::from(pair[1].region.start))
        {
            return Err("Image segments overlap after resolving Code Flash addresses".into());
        }
        Ok(segments)
    }
}
