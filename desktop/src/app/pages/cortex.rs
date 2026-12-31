// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;
use crate::app::async_ops::Operation;
use crate::task_manager::TaskKind;
use probex_cortex::{development_boards::Board, programmer::batch};

impl App {
    pub(crate) fn validate_cortex(&mut self) {
        self.cortex.prepared = None;
        let form = self.cortex.clone();
        let key = self.image_check_key();
        let path = form.firmware.clone();

        let debugger = self.selected.clone();
        let board = self.program_target.development_board();
        let checked_target = self.program_target.label().unwrap_or_default().to_owned();
        self.run_async(
            Operation::ValidateImage,
            move || {
                let segments = if let Some(profile) = form.code_flash() {
                    probex_core::FlashLoader::with_bundled_image(&profile.manifest_reference())
                        .map_err(format_error)?;
                    form.load_code_flash_image(profile)?
                } else {
                    let (bindings, settings, image) = form.arm_image(debugger, board)?;
                    batch::prepare(&bindings, &image, &[], &settings)?;
                    image
                };
                Ok((
                    segments.len(),
                    segments.iter().map(|s| u64::from(s.region.size)).sum(),
                ))
            },
            move |app, result| {
                app.finish_image_check(key, PathBuf::from(path), checked_target, result);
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
                let (bindings, settings, image) = form.arm_image(debugger, board)?;
                let prepared = batch::prepare(&bindings, &image, &[], &settings)?;
                cancel.check()?;
                let wire = runtime
                    .open_cortex_wire(&settings.debugger)
                    .map_err(format_error)?;
                cancel.check()?;
                prepared.program(wire, progress, || cancel.check())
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
        let (task_id, cancel) = self
            .begin_probe_task(
                crate::task_manager::TaskKind::CortexFlash,
                format!("RISC-V Code Flash {}", profile.name()),
                true,
            )
            .ok_or("probe is busy")?;
        let runtime = self.jtag_runtime(&self.program_target, &cancel);
        self.transfer = Some(Transfer {
            task_id: Some(task_id),
            running: true,
            step: "Attach".into(),
            ..Default::default()
        });
        let form = self.cortex.clone();
        let owner = self.flash_scope();
        thread::spawn(move || {
            let result = crate::task_manager::run_worker(|| {
                let segments = form.load_code_flash_image(profile)?;
                let loader =
                    probex_core::FlashLoader::with_bundled_image(&profile.manifest_reference())
                        .map_err(format_error)?;
                cancel.check()?;
                owner.run(
                    || {
                        runtime
                            .open_riscv_flash(&id, transport, clock, 0)
                            .map_err(format_error)
                    },
                    |session| {
                        cancel.check()?;
                        session.select_loader(loader).map_err(format_error)?;
                        for segment in segments {
                            cancel.check()?;
                            let base = u64::from(segment.region.start);
                            session
                                .program_verified(
                                    &segment.bytes,
                                    base,
                                    false,
                                    |phase, done, total| {
                                        report_flash_progress(&tx, phase, done, total);
                                        cancel.check().map_err(probex_core::ProberError::Protocol)
                                    },
                                )
                                .map_err(format_error)?;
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

impl CortexForm {
    fn arm_image(
        &self,
        debugger: String,
        board: Option<&Board>,
    ) -> Result<
        (
            Vec<batch::Binding>,
            programmer::Settings,
            Vec<image::Segment>,
        ),
        String,
    > {
        let mut settings = self.settings(debugger)?;
        let image = self.load_image()?;
        let bindings = if self.auto_banks && board.is_none() && self.pack_board.is_none() {
            let catalog = self.catalog.as_ref().ok_or("Choose a target")?;
            let d = &catalog.devices[self.device];
            let profile = probex_cortex::profile::Profile::exact(
                catalog.clone(),
                &d.name,
                &d.vendor,
                &d.core,
                d.processor.as_deref(),
                d.ap,
            )?;
            profile.bindings(&mut settings, None, None, Some(&image))?
        } else {
            let binding = self.selected_binding(&settings)?;
            if let CortexProgram::Flm(_, bank) = &binding.method {
                if board.is_some_and(|b| !b.allows(bank)) {
                    return Err(
                        "The selected Flash algorithm does not match this development board".into(),
                    );
                }
            }
            vec![binding]
        };
        Ok((bindings, settings, image))
    }

    pub(super) fn selected_binding(
        &self,
        settings: &programmer::Settings,
    ) -> Result<batch::Binding, String> {
        let catalog = self.catalog.as_ref().ok_or("Choose a target")?;
        let device = catalog.devices.get(self.device).ok_or("Choose a target")?;
        if let Some(index) = self.pack_board {
            if self.dfp_sequence.is_some()
                || !device.board_allows_bank(&catalog.pack_boards[index], self.bank)
            {
                return Err("The selected Flash algorithm does not match this pack board".into());
            }
        }
        let method = if let Some(flash) = self.sequence_flash() {
            CortexProgram::Sequence(flash.clone())
        } else {
            let bank = device.banks.get(self.bank).ok_or("Choose a Flash region")?;
            let loader = self.loader.as_ref().ok_or("Load a CMSIS Flashloader")?;
            CortexProgram::Flm(loader.clone(), bank.clone())
        };
        device.bind_flash(method, settings)
    }

    pub(super) fn binary_limit(&self) -> usize {
        if self.dfp_sequence.is_some() {
            return self.sequence_flash().map_or(0, |f| f.region.size as usize);
        }
        self.catalog
            .as_ref()
            .and_then(|catalog| catalog.devices.get(self.device))
            .and_then(|device| device.banks.get(self.bank))
            .map_or(0, |bank| {
                usize::try_from(programmer::flash_transaction_limit(bank)).unwrap_or(usize::MAX)
            })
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

#[test]
fn cross_bank_hex_requires_automatic_routing() {
    let catalog = Catalog::bundled_shared();
    let index = catalog
        .devices
        .iter()
        .position(|d| d.name == "MKE14Z128VLH7" && d.banks.len() == 2)
        .unwrap();
    let file = tempfile::Builder::new().suffix(".hex").tempfile().unwrap();
    std::fs::write(
        file.path(),
        ":0400000001020304F2\n:020000041000EA\n:0400000005060708E2\n:00000001FF\n",
    )
    .unwrap();
    let mut form = CortexForm {
        catalog: Some(catalog.clone()),
        clock_hz: 1_000_000,
        firmware: file.path().display().to_string(),
        ..Default::default()
    };
    let bank = form.select(index, Some(0)).unwrap().unwrap();
    let loader = catalog.loader(&bank).unwrap();
    form.stack = programmer::default_stack(&loader, bank.ram);
    form.loader = Some(loader);
    let (bindings, settings, image) = form.arm_image("model".into(), None).unwrap();
    assert!(batch::prepare(&bindings, &image, &[], &settings).is_err());
    form.auto_banks = true;
    let (bindings, settings, image) = form.arm_image("model".into(), None).unwrap();
    assert_eq!(bindings.len(), 2);
    batch::prepare(&bindings, &image, &[], &settings).unwrap();
}
