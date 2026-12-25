// SPDX-License-Identifier: BSD-3-Clause
use probex_cortex::cortex_flash::{
    identity_for, probe_step, sector, Journal, Pages, CONFIG, PAGE, READY,
};
use probex_cortex::cortex_points::{
    backup_bytes, begin_pending, finish_pending, normalize_probe_state, remove_backup_file,
    sector_spans, verify_backup_file, write_backup_file, Profile, NVMC_ERASE_PAGE_ADDR,
    NVMC_READY_POLLS,
};
use probex_cortex::programmer::Arm;
use std::{collections::BTreeSet, path::PathBuf};

pub(super) struct Options {
    profile: Profile,
    pub path: PathBuf,
}
#[derive(Default)]
pub(super) struct Session {
    cache: std::sync::Mutex<probex_cortex::programmer::FlashStepCache>,
    pub points: BTreeSet<u32>,
    pub auto_hw: BTreeSet<u32>,
    pub heat: probex_cortex::cortex_points::BreakpointHeat,
    pub uncertain: bool,
    pub rearmed: bool,
    run: Option<Journal>,
}

fn checks(options: &Options, usb: &mut Arm<'_>) -> Result<[u32; 11], String> {
    let mut values = Vec::with_capacity(probex_cortex::cortex_flash::MAX_PROBE_WORDS);
    let profile = &options.profile;
    loop {
        let step = probe_step(
            profile.part,
            profile.pages,
            profile.device.as_deref(),
            &values,
        )
        .ok_or("Wrong or busy Cortex Flash target")?;
        if step.identity.is_some() {
            return Ok(values[..11].try_into().unwrap());
        }
        for address in step.reads {
            values.push(usb.word(address)?);
        }
    }
}
fn ready(usb: &mut Arm<'_>) -> Result<(), String> {
    for _ in 0..NVMC_READY_POLLS {
        if usb.word(READY)? == 1 {
            return Ok(());
        }
    }
    Err("NVMC timeout".into())
}
fn write(usb: &mut Arm<'_>, ops: &[(u32, u32)]) -> Result<(), String> {
    for &(addr, value) in ops {
        usb.write_word(addr, value)?;
        ready(usb)?;
        if addr == NVMC_ERASE_PAGE_ADDR
            && read(usb, value, PAGE as usize)?.iter().any(|&b| b != 255)
        {
            return Err("NVMC page erase was not confirmed".into());
        }
        if addr == CONFIG && usb.word(CONFIG)? != value {
            return Err("NVMC mode rejected".into());
        }
    }
    Ok(())
}
fn io(error: std::io::Error) -> String {
    error.to_string()
}
impl Session {
    pub fn displace(&self, options: &Options, arm: &mut Arm<'_>, pc: u32) -> Result<bool, String> {
        let Some(journal) = self
            .run
            .as_ref()
            .filter(|_| self.rearmed && !self.uncertain && options.uses_loader())
        else {
            return Ok(false);
        };
        verify_backup_file(
            &options.path,
            &backup_bytes(journal),
            "Flash backup changed",
        )?;
        Ok(arm
            .displace_flash_cached(
                journal,
                pc,
                &mut *self.cache.lock().map_err(|_| "Flash cache poisoned")?,
            )?
            .is_some())
    }
    pub fn active(&self) -> bool {
        self.run.is_some()
    }
    pub fn update(
        &mut self,
        options: &Options,
        usb: &mut Arm<'_>,
        restore: bool,
    ) -> Result<(), String> {
        if self.uncertain {
            return Err("Unconfirmed debug FLM context".into());
        }
        if restore != self.active() || self.points.is_empty() {
            return Ok(());
        }

        if !options.profile.valid() {
            return Err("Invalid profile".into());
        }
        let unit = sector(options.profile.part);
        let mut state = checks(options, usb)?;
        normalize_probe_state(&mut state);
        let mut live = Pages::new();
        let addresses: Vec<_> = self.points.iter().copied().collect();
        for (base, size) in sector_spans(&options.profile, &addresses)? {
            live.insert(base, read(usb, base, size as usize)?);
        }
        let journal = match &self.run {
            Some(j) => j.clone(),
            None => Journal {
                identity: identity_for(options.profile.part, state)?,
                addresses,
                original: live.clone(),
            },
        };
        let plan = journal.plan(state, &live, restore)?;
        let data = backup_bytes(&journal);
        let path = &options.path;
        if !restore {
            write_backup_file(path, &data)?;
            self.run = Some(journal.clone());
        } else {
            verify_backup_file(path, &data, "Backup changed")?;
        }
        let flm_executed = options
            .profile
            .device
            .as_ref()
            .is_some_and(|_| !plan.flm.is_empty());
        if let Some(device) = &options.profile.device {
            if flm_executed {
                begin_pending(path)?;
                self.uncertain = true;
                // `execute(preflight: false)` performs halt, identity, and
                // controller checks before erasing and verifies every sector
                // after programming; skip the redundant `preflight: true` pass.
                probex_cortex::cortex_patch::execute(
                    usb,
                    probex_cortex::cortex_patch::Request {
                        device: device.clone(),
                        journal: journal.clone(),
                        preflight: false,
                        restore,
                    },
                )?;
            }
        } else {
            self.uncertain = true;
            for (&base, ops) in &plan.actions {
                if let Err(e) = write(usb, ops) {
                    if ready(usb).is_ok() {
                        write(usb, &[(CONFIG, 0)])?
                    }
                    return Err(e);
                }
                let expected = if restore {
                    &journal.original
                } else {
                    &plan.patched
                };
                if read(usb, base, unit as usize)? != expected[&base] {
                    return Err("NVMC verification failed".into());
                }
            }
        }
        if flm_executed {
            finish_pending(path, &data)?;
        }
        self.uncertain = false;
        if restore {
            remove_backup_file(path, &data)?;
            self.run = None;
        }
        Ok(())
    }
}

fn read(arm: &mut Arm<'_>, address: u32, len: usize) -> Result<Vec<u8>, String> {
    let mut data = vec![0; len];
    arm.debug_memory(address, &mut data, true)?;
    Ok(data)
}

impl Options {
    pub fn part(&self) -> u32 {
        self.profile.part
    }
    pub fn base(&self, pc: u32) -> u32 {
        probex_cortex::cortex_flash::sector_base(self.profile.part, pc)
    }
    pub fn new(
        device: &probex_cortex::catalog::Device,
        ap: u8,
        path: PathBuf,
        bank: Option<u32>,
    ) -> Result<Self, String> {
        use probex_cortex::{catalog::Catalog, cortex_flash, cortex_patch, debug_mcu};
        if path.extension().and_then(|s| s.to_str()) != Some("json")
            || path.try_exists().map_err(io)?
            || path.with_extension("pending").try_exists().map_err(io)?
        {
            return Err(
                "Provide a new .json backup path, check for interrupted transactions first".into(),
            );
        }
        let catalog = Catalog::bundled_shared();
        let device = catalog
            .devices
            .iter()
            .find(|d| {
                d.name == device.name
                    && d.vendor == device.vendor
                    && d.core == device.core
                    && d.processor == device.processor
                    && d.ap == device.ap
            })
            .ok_or("Missing bundled device")?;
        let profile =
            if let Some((part, pages)) = debug_mcu::nvmc_binding(&device.vendor, &device.name) {
                Profile {
                    part,
                    pages,
                    device: None,
                }
            } else if let Ok((part, pages)) = cortex_patch::binding(&device.name) {
                Profile {
                    part,
                    pages,
                    device: Some(device.name.clone()),
                }
            } else {
                let mut matches = device
                    .banks
                    .iter()
                    .filter(|b| bank.is_none_or(|a| a == b.start))
                    .filter_map(|b| cortex_patch::download_binding(&catalog, device, b).ok());
                let g = matches.next().ok_or("No supported Flash breakpoint bank")?;
                if matches.next().is_some() {
                    return Err("Select a Flash breakpoint bank with --flash-base".into());
                }
                Profile {
                    part: g.part,
                    pages: g.pages(),
                    device: Some(device.name.clone()),
                }
            };
        if !profile.valid()
            || ap != profile.ap()
            || ap != device.ap
            || bank.is_some_and(|a| a != cortex_flash::flash_base(profile.part))
        {
            return Err("Incompatible Flash breakpoint profile, bank or AP".into());
        }
        Ok(Self { profile, path })
    }
    pub fn uses_loader(&self) -> bool {
        self.profile.part >> 30 == 1
    }
    pub fn is_stm32f103(&self) -> bool {
        self.profile.is_stm32f103()
    }

    pub fn bank(&self) -> Result<probex_cortex::Range, String> {
        self.profile.bank()
    }

    pub fn contains(&self, address: u32) -> bool {
        self.profile.contains(address)
    }
}
