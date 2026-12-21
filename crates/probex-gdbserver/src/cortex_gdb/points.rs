// SPDX-License-Identifier: BSD-3-Clause
use probex_cortex::cortex_flash::{
    code_start, nvmc_profile, probe_step, sector, sector_at, sector_base,
};
use probex_cortex::cortex_flash::{identity_for, Journal, Pages, CONFIG, PAGE, READY};
use probex_cortex::programmer::Arm;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs, io::Write, path::PathBuf};

struct Profile {
    pub part: u32,
    pub pages: u32,
    pub device: Option<String>,
}
impl Profile {
    pub fn ap(&self) -> u8 {
        probex_cortex::cortex_flash::generic(self.part).map_or(0, |g| g.ap)
    }
    pub fn valid(&self) -> bool {
        if self.part >> 30 == 1 {
            return probex_cortex::cortex_flash::generic(self.part).is_some_and(|g| {
                self.device.as_ref() == Some(&g.device) && self.pages == g.pages()
            });
        }
        match &self.device {
            Some(device) => {
                probex_cortex::cortex_patch::binding(device) == Ok((self.part, self.pages))
            }
            None => nvmc_profile(self.part, self.pages),
        }
    }
    pub fn contains(&self, addr: u32) -> bool {
        let start = code_start(self.part);
        let end =
            probex_cortex::cortex_flash::flash_base(self.part) + sector(self.part) * self.pages;
        addr >= start && addr < end && addr & 1 == 0
    }
}
pub(super) struct Options {
    profile: Profile,
    pub path: PathBuf,
}
#[derive(Default)]
pub(super) struct Session {
    pub points: BTreeSet<u32>,
    pub uncertain: bool,
    run: Option<Journal>,
}

fn backup(journal: &Journal) -> Vec<u8> {
    #[derive(serde::Serialize)]
    struct Backup<'a> {
        journal: &'a Journal,
        checksum: [u8; 32],
    }
    let checksum = Sha256::digest(serde_json::to_vec(journal).unwrap()).into();
    serde_json::to_vec(&Backup { journal, checksum }).unwrap()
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
    for _ in 0..512 {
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
        if addr == 0x4001e508 && read(usb, value, PAGE as usize)?.iter().any(|&b| b != 255) {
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
        // S_RETIRE_ST may describe application execution before the first
        // halt sample. A new retirement after this point invalidates it.
        state[1] &= !(1 << 24);
        let mut live = Pages::new();
        let addresses: Vec<_> = self.points.iter().copied().collect();
        for base in addresses
            .iter()
            .map(|&a| sector_base(options.profile.part, a))
            .collect::<BTreeSet<_>>()
        {
            if !options.profile.contains(base) {
                return Err("Outside code Flash".into());
            }
            let unit = sector_at(options.profile.part, base);
            live.insert(base, read(usb, base, unit as usize)?);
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
        if let Some(device) = &options.profile.device {
            if !plan.flm.is_empty() {
                probex_cortex::cortex_patch::execute(
                    usb,
                    probex_cortex::cortex_patch::Request {
                        device: device.clone(),
                        journal: journal.clone(),
                        restore,
                        preflight: true,
                    },
                )?;
            }
        }
        let data = backup(&journal);
        let path = &options.path;
        if !restore {
            if path.with_extension("pending").try_exists().map_err(io)? {
                return Err("Interrupted Flash transaction".into());
            }
            let mut open = fs::OpenOptions::new();
            open.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                open.mode(0o600);
            }
            let mut file = open.open(path).map_err(io)?;
            file.write_all(&data).map_err(io)?;
            file.sync_all().map_err(io)?;
            self.run = Some(journal.clone());
        }
        if fs::read(path).map_err(io)? != data {
            return Err("Backup changed".into());
        }
        if let Some(device) = &options.profile.device {
            if !plan.flm.is_empty() {
                let pending = path.with_extension("pending");
                if pending.try_exists().map_err(io)? {
                    return Err("Interrupted debug FLM".into());
                }
                fs::rename(path, &pending).map_err(io)?;
                self.uncertain = true;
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
                if checks(options, usb)? != state
                    || read(usb, base, unit as usize)? != live[&base]
                    || fs::read(path).map_err(io)? != data
                {
                    return Err("Flash target changed".into());
                }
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
        if checks(options, usb)? != state {
            return Err("Target changed during Flash verification".into());
        }
        for (&base, page) in if restore {
            &journal.original
        } else {
            &plan.patched
        } {
            if read(usb, base, page.len())? != *page {
                return Err("Flash page changed during transaction".into());
            }
        }
        if options.profile.device.is_some() && self.uncertain {
            let pending = path.with_extension("pending");
            if fs::read(&pending).map_err(io)? != data || path.try_exists().map_err(io)? {
                return Err("FLM backup changed".into());
            }
            fs::rename(&pending, path).map_err(io)?;
        }
        self.uncertain = false;
        if restore {
            if fs::read(path).map_err(io)? != data {
                return Err("Backup changed".into());
            }
            fs::remove_file(path).map_err(io)?;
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
    pub fn is_stm32f103(&self) -> bool {
        self.profile
            .device
            .as_deref()
            .is_some_and(|name| name.starts_with("STM32F103"))
    }

    pub fn bank(&self) -> Result<probex_cortex::Range, String> {
        let id = self.profile.part;
        probex_cortex::Range::new(
            probex_cortex::cortex_flash::flash_base(id),
            sector(id)
                .checked_mul(self.profile.pages)
                .ok_or("Flash bank overflow")?,
        )
    }

    pub fn contains(&self, address: u32) -> bool {
        self.profile.contains(address)
    }
}
