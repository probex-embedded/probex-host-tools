// SPDX-License-Identifier: BSD-3-Clause

use std::path::{Path, PathBuf};

use crate::types::Bank;
use crate::{
    catalog::{Catalog, Device},
    programmer::{self, ArmLink, DfpInputs, FlashMethod, Progress, Settings},
};
use probex_script::Script;

fn selected_catalog(pack: Option<&Path>) -> Result<Catalog, String> {
    match pack {
        Some(path) => Catalog::open(path),
        #[cfg(feature = "bundled-catalog")]
        None => Ok(Catalog::bundled()),
        #[cfg(not(feature = "bundled-catalog"))]
        None => Err(
            "No built-in Cortex-M catalog in this build. Pass --dfp <pack> to select a device pack."
                .into(),
        ),
    }
}

pub fn list_devices(pack: Option<&Path>, mut out: impl std::io::Write) -> Result<(), String> {
    let catalog = selected_catalog(pack)?;
    for device in catalog.devices {
        writeln!(
            out,
            "{}\t{}\t{}\t{}",
            device.name,
            device.vendor,
            device.core,
            device.processor.as_deref().unwrap_or("")
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

pub struct Profile {
    catalog: Catalog,
    index: usize,
    flash_board: Option<String>,
}

impl Profile {
    pub fn load(
        part: &str,
        vendor: Option<&str>,
        processor: Option<&str>,
        pack: Option<&Path>,
    ) -> Result<Self, String> {
        let catalog = selected_catalog(pack)?;
        let mut matches = catalog.devices.iter().enumerate().filter(|(_, target)| {
            target.name.eq_ignore_ascii_case(part)
                && vendor.is_none_or(|name| target.vendor.eq_ignore_ascii_case(name))
                && processor.is_none_or(|name| {
                    target
                        .processor
                        .as_deref()
                        .is_some_and(|candidate| candidate.eq_ignore_ascii_case(name))
                })
        });
        let index = matches
            .next()
            .map(|(index, _)| index)
            .ok_or_else(|| format!("Cortex-M part {part} is absent from the selected catalog"))?;
        if matches.next().is_some() {
            return Err(format!(
                "Cortex-M part {part} has multiple profiles. Select --vendor, --processor or a specific --dfp."
            ));
        }
        Ok(Self {
            catalog,
            index,
            flash_board: None,
        })
    }

    /// Restrict board-specific Flashloaders to the named board, even if several
    /// boards use the same part and memory window.
    pub fn with_flash_board(mut self, board: &str) -> Self {
        self.flash_board = (!board.is_empty()).then(|| board.to_owned());
        self
    }

    pub fn device(&self) -> &Device {
        &self.catalog.devices[self.index]
    }

    pub fn default_bank(&self, address: Option<u32>, link: ArmLink) -> Result<&Bank, String> {
        let suitable = |bank: &&Bank| {
            (match link {
                ArmLink::Swd => true,
                ArmLink::Jtag { bypass_ir_bits } => bank.supports_jtag_flash(bypass_ir_bits),
            }) && address.is_none_or(|base| base == bank.start)
                && self.flash_board.as_ref().is_none_or(|name| {
                    bank.board_name()
                        .is_some_and(|board| board.eq_ignore_ascii_case(name))
                })
        };
        let mut candidates = self.device().banks.iter().filter(suitable);
        let first = candidates.next().ok_or("No compatible Flash bank")?;
        if candidates.next().is_none() {
            return Ok(first);
        }
        let mut defaults = self
            .device()
            .banks
            .iter()
            .filter(suitable)
            .filter(|bank| bank.default);
        if let Some(bank) = defaults.next() {
            if defaults.next().is_none() {
                return Ok(bank);
            }
        }
        let boards: Vec<_> = self
            .device()
            .banks
            .iter()
            .filter(suitable)
            .filter_map(Bank::board_name)
            .collect();
        if boards.len() > 1 {
            return Err(format!(
                "Multiple Flash banks match. Select a board from {}",
                boards.join(", ")
            ));
        }
        Err("Multiple Flash banks match. Specify the Flash bank start address.".into())
    }

    pub fn settings(
        &self,
        probe: String,
        clock_hz: u32,
        link: ArmLink,
        ap: Option<u8>,
        script: Option<Script>,
    ) -> Result<Settings, String> {
        let device = self.device();
        if clock_hz == 0 {
            return Err("Set a nonzero --clock-hz for Cortex-M GDB or Flash".into());
        }
        if matches!(link, ArmLink::Jtag { .. }) && !device.supports_jtag_debug() {
            return Err(format!("{} uses --transport swd", device.name));
        }
        Ok(Settings {
            debugger: probe,
            core: device.core.clone(),
            clock_hz,
            link,
            cpu_hz: device.clock_hz.unwrap_or_default(),
            ap: ap.unwrap_or(device.ap),
            ram: None,
            stack_bytes: 1024,
            script: match script {
                Some(script) => Some(script),
                None => device.default_script()?,
            },
            dfp_inputs: DfpInputs {
                device: device.name.clone(),
                ..DfpInputs::default()
            },
        })
    }

    pub fn flash_method(
        &self,
        settings: &mut Settings,
        bank_base: Option<u32>,
    ) -> Result<FlashMethod, String> {
        let device = self.device();
        let needs_sequence = settings.script.as_ref().is_some_and(|script| {
            script.has("DfpFlashEraseSetup") || script.has("DfpFlashProgramSetup")
        });
        if needs_sequence {
            if self.flash_board.is_some() {
                return Err(
                    "A board Flashloader cannot be selected for DFP sequence programming".into(),
                );
            }
            let mut regions = device
                .dfp_flash
                .iter()
                .filter(|flash| bank_base.is_none_or(|base| flash.region.start == base));
            let flash = regions.next().ok_or("No matching DFP Flash region")?;
            if regions.next().is_some() {
                return Err(
                    "Multiple DFP Flash regions match. Specify the Flash bank start address."
                        .into(),
                );
            }
            settings.ram = device
                .banks
                .iter()
                .find(|bank| bank.start == flash.region.start)
                .and_then(|bank| bank.ram);
            settings.dfp_inputs.algorithms = device
                .banks
                .iter()
                .filter_map(|bank| {
                    Some((
                        bank.algorithm_path()?.into(),
                        self.catalog.loader(bank).ok()?,
                    ))
                })
                .collect();
            return Ok(FlashMethod::Sequence(flash.clone()));
        }
        let bank = self.default_bank(bank_base, settings.link)?;
        let loader = self.catalog.loader(bank)?;
        settings.ram = bank.ram;
        settings.stack_bytes = programmer::default_stack(&loader, bank.ram);
        Ok(FlashMethod::Flm(loader, bank.clone()))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn flash(
        &self,
        mut settings: Settings,
        wire: Option<Box<dyn probex_core::CortexWire>>,
        path: PathBuf,
        address: Option<u32>,
        bank: Option<u32>,
        dry_run: bool,
        report: impl FnMut(Progress),
    ) -> Result<(), String> {
        let method = self.flash_method(&mut settings, bank)?;
        let segments = method.load_image(&path, address)?;
        settings.dfp_inputs.image = Some(path);
        match method {
            FlashMethod::Flm(loader, bank) if dry_run => {
                programmer::prepare(&loader, &bank, &segments, &settings)
            }
            FlashMethod::Sequence(flash) if dry_run => {
                programmer::prepare_sequence(&flash, &segments, &settings)
            }
            FlashMethod::Flm(loader, bank) => programmer::program(
                wire.ok_or("Cortex-M Flash requires an attached debug session")?,
                &loader,
                &bank,
                &segments,
                settings,
                report,
            ),
            FlashMethod::Sequence(flash) => programmer::program_sequence(
                wire.ok_or("Cortex-M Flash requires an attached debug session")?,
                &flash,
                &segments,
                settings,
                report,
            ),
        }
    }
}

impl FlashMethod {
    /// Build the same validated plan for daemon uploads and in-process MCP execution.
    pub fn upload_plan(
        self,
        settings: Settings,
        path: &Path,
        address: Option<u32>,
    ) -> Result<(probex_proto::FlashPlan, Vec<Vec<u8>>), String> {
        use probex_proto::{
            AddressRange, CortexFlashLink, CortexFlashSettings, FlashPlan, FlashSegment,
        };

        let image = self.load_image(path, address)?;
        let segments = image
            .iter()
            .map(|segment| FlashSegment {
                address: u64::from(segment.region.start),
                length: u64::from(segment.region.size),
                erase: true,
            })
            .collect();
        let (link, bypass_ir_bits) = match settings.link {
            ArmLink::Swd => (CortexFlashLink::Swd, 0),
            ArmLink::Jtag { bypass_ir_bits } => (CortexFlashLink::Jtag, bypass_ir_bits),
        };
        let proto = CortexFlashSettings {
            clock_hz: settings.clock_hz,
            cpu_hz: settings.cpu_hz,
            ap: settings.ap,
            ram: settings.ram.map(|range| AddressRange {
                start: u64::from(range.start),
                end: range.end(),
            }),
            stack_bytes: settings.stack_bytes,
            link,
            bypass_ir_bits,
        };
        let encode_error = |error: serde_json::Error| error.to_string();
        let plan = match self {
            Self::Flm(loader, bank) => {
                programmer::prepare(&loader, &bank, &image, &settings)?;
                FlashPlan::CortexLoader {
                    context: Some(Box::new(probex_proto::CortexLoaderContext {
                        device: settings.dfp_inputs.device,
                        core: settings.core,
                        script_source: settings.script.map(|script| script.source),
                    })),
                    loader: serde_json::to_value(loader).map_err(encode_error)?,
                    bank: serde_json::to_value(bank).map_err(encode_error)?,
                    settings: proto,
                    segments,
                }
            }
            Self::Sequence(flash) => {
                programmer::prepare_sequence(&flash, &image, &settings)?;
                let script = settings
                    .script
                    .ok_or("DFP sequence flashing requires a script")?;
                let algorithms = settings
                    .dfp_inputs
                    .algorithms
                    .into_iter()
                    .map(|(name, loader)| serde_json::to_value(loader).map(|value| (name, value)))
                    .collect::<Result<_, _>>()
                    .map_err(encode_error)?;
                FlashPlan::CortexSequence {
                    script_source: script.source,
                    dfp_flash: serde_json::to_value(flash).map_err(encode_error)?,
                    algorithms,
                    settings: proto,
                    segments,
                }
            }
        };
        Ok((
            plan,
            image.into_iter().map(|segment| segment.bytes).collect(),
        ))
    }
}

#[cfg(all(test, feature = "bundled-catalog"))]
mod tests {
    use super::*;

    #[test]
    fn shared_xspi_base_requires_a_matching_board_and_preserves_attach_settings() {
        let profile = Profile::load("STM32N657X0HxQ", None, None, None).unwrap();
        let base = Some(0x7000_0000);
        assert!(profile
            .default_bank(base, ArmLink::Swd)
            .unwrap_err()
            .contains("STM32N6570-DK"));
        let profile = profile.with_flash_board("unknown");
        assert!(profile.default_bank(base, ArmLink::Swd).is_err());
        let profile = profile.with_flash_board("STM32N6570-DK");
        let mut settings = profile
            .settings("test".into(), 1_000_000, ArmLink::Swd, None, None)
            .unwrap();
        let method = profile.flash_method(&mut settings, base).unwrap();
        assert_eq!(method.work_limit(), 128 << 20);
        let file = tempfile::Builder::new().suffix(".bin").tempfile().unwrap();
        std::fs::write(file.path(), [1, 2, 3, 4]).unwrap();
        let source = settings.script.as_ref().unwrap().source.clone();
        let (plan, data) = method.upload_plan(settings, file.path(), None).unwrap();
        let mut wire = serde_json::to_value(plan).unwrap();
        let plan = serde_json::from_value::<probex_proto::FlashPlan>(wire.clone()).unwrap();
        wire.as_object_mut().unwrap().remove("context");
        assert!(matches!(
            serde_json::from_value::<probex_proto::FlashPlan>(wire).unwrap(),
            probex_proto::FlashPlan::CortexLoader { context: None, .. }
        ));
        let probex_proto::FlashPlan::CortexLoader {
            context: Some(context),
            segments,
            ..
        } = plan
        else {
            panic!("expected an FLM plan");
        };
        assert_eq!(context.device, "STM32N657X0HxQ");
        assert_eq!(context.core, "Cortex-M55");
        assert_eq!(context.script_source, Some(source));
        assert_eq!(segments[0].address, 0x7000_0000);
        assert_eq!(data, [vec![1, 2, 3, 4]]);
    }

    #[test]
    fn large_bin_dry_run_uses_the_selected_xspi_bank_limit() {
        let profile = Profile::load("STM32H7S7L8HxH", None, None, None).unwrap();
        let file = tempfile::Builder::new().suffix(".bin").tempfile().unwrap();
        file.as_file()
            .set_len(programmer::MAX_WORK_BYTES + 1)
            .unwrap();
        let dry_run = |base| {
            let settings = profile
                .settings("test".into(), 1_000_000, ArmLink::Swd, None, None)
                .unwrap();
            profile.flash(
                settings,
                None,
                file.path().to_owned(),
                None,
                Some(base),
                true,
                |_| {},
            )
        };
        dry_run(0x7000_0000).unwrap();
        assert!(dry_run(0x0800_0000).unwrap_err().contains("File exceeds"));
    }
}
