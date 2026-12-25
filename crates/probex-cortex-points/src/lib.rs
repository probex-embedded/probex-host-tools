// SPDX-License-Identifier: BSD-3-Clause
//! Cortex-M software breakpoints grouped by erase sector in a live SWD session.
use probex_core::CortexWire;
use probex_cortex::{
    catalog::Catalog,
    cortex_flash::{identity_for, probe_step, Journal},
    cortex_patch,
    cortex_points::{backup_bytes, remove_backup_file, verify_backup_file, write_backup_file},
    programmer::{Arm, ArmLink},
};
use probex_runtime::{FlashPoint, FlashPointOp};
use std::path::PathBuf;

#[derive(Clone)]
struct Point {
    secure: bool,
    device: String,
    journal: Journal,
    path: PathBuf,
}
fn finish_step(secure: bool, arm: &mut Arm<'_>) -> Result<(), String> {
    const DHCSR: u32 = 0xe000_edf0;
    if let Some(control) = probex_cortex::programmer::completed_step_control(arm.word(DHCSR)?) {
        arm.write_word(DHCSR, control)?;
        if arm.word(DHCSR)? & 0x027f_000f != 0x30000 | (u32::from(secure) << 20) | (control & 15) {
            return Err("Core step halt readback failed".into());
        }
    }
    Ok(())
}
impl Point {
    fn execute(&self, arm: &mut Arm<'_>, restore: bool) -> Result<(), String> {
        verify_backup_file(
            &self.path,
            &backup_bytes(&self.journal),
            "Flash backup changed",
        )?;
        finish_step(self.secure, arm)?;
        in_view(arm, self.journal.identity[0], |arm| {
            cortex_patch::execute(
                arm,
                cortex_patch::Request {
                    device: self.device.clone(),
                    journal: self.journal.clone(),
                    restore,
                    preflight: false,
                },
            )
            .map_err(|e| format!("{e}. Flash backup path {}", self.path.display()))
        })
    }
}

mod adaptive;
struct FlashPoints {
    cache: probex_cortex::programmer::FlashStepCache,
    heat: probex_cortex::cortex_points::BreakpointHeat,
    tokens: std::collections::BTreeMap<u32, u32>,
    stepping: Option<u32>,
    g: Generic,
    clock: u32,
    sectors: std::collections::BTreeMap<u32, Point>,
    uncertain: bool,
}
use probex_cortex::cortex_flash::{sector_at, sector_base, Generic};
pub fn binding(device: &str, address: u32) -> Result<Generic, String> {
    let c = Catalog::bundled_shared();
    let mut matches = c
        .devices
        .iter()
        .filter(|d| d.name == device && d.ap == 0)
        .flat_map(|d| {
            d.banks
                .iter()
                .filter_map(|b| cortex_patch::download_binding(&c, d, b).ok())
                .collect::<Vec<_>>()
        })
        .filter(|g| address & 1 == 0 && (g.start()..g.base + g.size).contains(&address));
    let g = matches
        .next()
        .ok_or("No SWD AP0 loader for this device and address")?;
    if matches.next().is_some() {
        return Err("Ambiguous loader".into());
    }
    Ok(g)
}
pub fn install(clock: u32, address: u32, g: Generic) -> FlashPointOp {
    FlashPointOp::Set(address, owner(clock, g))
}
pub fn automatic(clock: u32, address: u32, g: Generic) -> FlashPointOp {
    FlashPointOp::Automatic(address, owner(clock, g))
}
fn owner(clock: u32, g: Generic) -> Box<dyn FlashPoint> {
    Box::new(FlashPoints {
        cache: Default::default(),
        heat: Default::default(),
        tokens: Default::default(),
        stepping: None,
        g,
        clock,
        sectors: Default::default(),
        uncertain: false,
    })
}
impl Point {
    fn remove(&self) -> Result<(), String> {
        remove_backup_file(&self.path, &backup_bytes(&self.journal))
    }
    fn prepare(
        g: &Generic,
        arm: &mut Arm<'_>,
        address: u32,
        addresses: Vec<u32>,
        old: Option<&Point>,
    ) -> Result<Self, String> {
        finish_step(g.secure, arm)?;
        let mut values = Vec::new();
        loop {
            let step = probe_step(g.part, g.pages(), Some(&g.device), &values)
                .ok_or("Halt Cortex-M core 0 in secure thread mode first")?;
            if step.identity.is_some() {
                break;
            }
            for addr in step.reads {
                values.push(arm.word(addr)?);
            }
        }
        let checks = values.try_into().map_err(|_| "Incomplete Flash probe")?;
        let base = sector_base(g.part, address);
        let mut data = vec![0; sector_at(g.part, address) as usize];
        if let Some(old) = old {
            data.clone_from(&old.journal.original[&base]);
        } else {
            in_view(arm, g.part, |arm| arm.debug_memory(base, &mut data, true))?;
        }
        let journal = Journal {
            identity: identity_for(g.part, checks)?,
            addresses,
            original: [(base, data)].into(),
        };
        journal.plan(checks, &journal.original, false)?;
        let path = std::env::temp_dir().join(format!(
            "probex-flash-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos()
        ));
        write_backup_file(&path, &backup_bytes(&journal))?;
        Ok(Self {
            journal,
            path,
            secure: g.secure,
            device: g.device.clone(),
        })
    }
}
fn in_view<T>(
    arm: &mut Arm<'_>,
    part: u32,
    op: impl FnOnce(&mut Arm<'_>) -> Result<T, String>,
) -> Result<T, String> {
    if let Some(core) = cortex_patch::attached_view(part) {
        arm.with_secure_debug_view(&core, op)
    } else {
        op(arm)
    }
}
impl FlashPoint for FlashPoints {
    fn part(&self) -> u32 {
        self.g.part
    }
    fn ready(&self) -> bool {
        !self.uncertain
    }
    fn hardware(&self) -> Vec<u32> {
        self.tokens.keys().copied().collect()
    }
    fn automatic(&mut self, wire: &mut dyn CortexWire, pc: u32) -> Result<(), String> {
        if self.uncertain || self.addresses().contains(&pc) {
            return Err("Point already owned or recovery pending".into());
        }
        let hw = {
            let mut arm = Arm::from_wire(Box::new(&mut *wire), self.clock, ArmLink::Swd, 0, None);
            if !arm.halted()? {
                return Err("Halt before automatic placement".into());
            }
            in_view(&mut arm, self.g.part, |arm| use_fpb(pc, |a| arm.word(a)))?
        };
        if hw {
            self.claim(wire, pc)?;
            self.uncertain = false;
        } else {
            self.edit(wire, pc, true)?;
        }
        self.heat.track(pc);
        Ok(())
    }
    fn before_hardware_step(&mut self, wire: &mut dyn CortexWire, pc: u32) -> Result<(), String> {
        self.heat.hit(pc, false);
        self.release(wire, pc)?;
        self.stepping = Some(pc);
        Ok(())
    }
    fn rearm(&mut self, wire: &mut dyn CortexWire, pc: u32, completed: bool) -> Result<(), String> {
        self.reassign(wire, pc, completed)
    }
    fn addresses(&self) -> Vec<u32> {
        self.sectors
            .values()
            .flat_map(|p| p.journal.addresses.iter().copied())
            .chain(self.tokens.keys().copied())
            .collect()
    }
    fn edit(&mut self, wire: &mut dyn CortexWire, address: u32, set: bool) -> Result<(), String> {
        if self.uncertain {
            return Err("Restore Flash backups before editing".into());
        }
        if self.tokens.contains_key(&address) {
            if set {
                return Err("Address already assigned to FPB".into());
            }
            self.release(wire, address)?;
            self.heat.forget(address);
            self.uncertain = false;
            return Ok(());
        }
        let base = sector_base(self.g.part, address);
        let old = self.sectors.get(&base);
        let mut addresses = old.map(|p| p.journal.addresses.clone()).unwrap_or_default();
        if !edit_addresses(&mut addresses, address, set)? {
            return Ok(());
        }
        let mut arm = Arm::from_wire(Box::new(wire), self.clock, ArmLink::Swd, 0, None);
        if !arm.halted()? {
            if set {
                return Err("Halt before setting a Flash breakpoint".into());
            }
            arm.halt()?;
        }
        // Validate the complete new layout against the saved original before erasing.
        let next = if addresses.is_empty() {
            None
        } else {
            Some(Point::prepare(&self.g, &mut arm, address, addresses, old)?)
        };
        self.uncertain = true;
        if let Some(old) = old {
            old.execute(&mut arm, true)?;
        }
        if let Some(next) = &next {
            if let Err(e) = next.execute(&mut arm, false) {
                if let Err(cleanup) = next.execute(&mut arm, true) {
                    self.sectors.insert(base, next.clone());
                    return Err(format!("{e}. Restore failed: {cleanup}"));
                }
                if let Some(old) = old {
                    old.execute(&mut arm, false)?;
                }
                self.uncertain = false;
                next.remove()?;
                return Err(e);
            }
        }
        if !set {
            self.heat.forget(address);
        }
        let prev = if let Some(next) = next {
            self.sectors.insert(base, next)
        } else {
            self.sectors.remove(&base)
        };
        self.uncertain = false;
        if let Some(prev) = prev {
            prev.remove()?;
        }
        Ok(())
    }
    fn displace(&mut self, wire: &mut dyn CortexWire, pc: u32) -> Result<Option<u32>, String> {
        let point = self
            .sectors
            .get(&(sector_base(self.g.part, pc)))
            .ok_or("Missing Flash backup")?;
        verify_backup_file(
            &point.path,
            &backup_bytes(&point.journal),
            "Flash backup changed",
        )?;
        let mut arm = Arm::from_wire(Box::new(wire), self.clock, ArmLink::Swd, 0, None);
        self.uncertain = true;
        let next = in_view(&mut arm, self.g.part, |arm| {
            arm.displace_flash_cached(&point.journal, pc, &mut self.cache)
        })?;
        self.uncertain = false;
        if next.is_some() {
            self.heat.hit(pc, false);
        }
        Ok(next)
    }
    fn patch(&mut self, wire: &mut dyn CortexWire, pc: u32, restore: bool) -> Result<(), String> {
        if restore && self.uncertain {
            return Err("Flash recovery required".into());
        }
        let point = self
            .sectors
            .get(&(sector_base(self.g.part, pc)))
            .ok_or("Missing Flash backup")?;
        let mut arm = Arm::from_wire(Box::new(wire), self.clock, ArmLink::Swd, 0, None);
        self.uncertain = true;
        point.execute(&mut arm, restore)?;
        self.uncertain = restore;
        Ok(())
    }
    fn restore(&mut self, wire: &mut dyn CortexWire) -> Result<(), String> {
        while let Some((&pc, _)) = self.tokens.first_key_value() {
            self.release(wire, pc)?;
        }
        if self.sectors.is_empty() {
            return Ok(());
        }
        let mut arm = Arm::from_wire(Box::new(wire), self.clock, ArmLink::Swd, 0, None);
        if !arm.halted()? {
            arm.halt()?;
        }
        self.uncertain = true;
        while let Some((&base, p)) = self.sectors.first_key_value() {
            p.execute(&mut arm, true)?;
            p.remove()?;
            self.sectors.remove(&base);
        }
        Ok(())
    }
}

fn edit_addresses(addresses: &mut Vec<u32>, address: u32, set: bool) -> Result<bool, String> {
    match (addresses.binary_search(&address), set) {
        (Ok(_), true) => return Ok(false),
        (Err(_), false) => return Err("No matching Flash breakpoint".into()),
        (Ok(i), false) => {
            addresses.remove(i);
        }
        (Err(i), true) => addresses.insert(i, address),
    }
    Ok(true)
}

#[test]
fn adjacent_points_are_sorted_and_independently_removable() {
    let mut list = vec![0x10200004];
    assert!(edit_addresses(&mut list, 0x10200002, true).unwrap());
    assert!(!edit_addresses(&mut list, 0x10200002, true).unwrap());
    assert_eq!(list, [0x10200002, 0x10200004]);
    assert!(edit_addresses(&mut list, 0x10200002, false).unwrap());
    assert!(edit_addresses(&mut list, 0x10200002, false).is_err());
    assert_eq!(list, [0x10200004]);
}
pub fn sector(g: &Generic, a: u32) -> (u32, u32) {
    (sector_base(g.part, a), sector_at(g.part, a))
}

#[test]
fn sector_policy_follows_catalog_regions() {
    let g = binding("ADuCM410", 0x4002).unwrap();
    assert_eq!(sector(&g, 0x4002), (0x4000, 8192));
    assert!(binding("ADuCM410", 0x4001).is_err());
    assert!(binding("ADuCM410", 0x10000000).is_err());
}

/// Choose a placement only after binding the address to a Flash bank.
/// The caller retains ownership of policy checks and point handles.
pub fn use_fpb<E>(address: u32, mut read: impl FnMut(u32) -> Result<u32, E>) -> Result<bool, E> {
    use probex_cortex::cortex_points::{free_fpb, prefer_fpb};
    let free = free_fpb(&mut read)?;
    let first = if free == 1 {
        (read(address & !3)? >> ((address & 2) * 8)) as u16
    } else {
        0
    };
    Ok(prefer_fpb(first, free))
}

#[test]
fn automatic_placement_checks_the_correct_halfword_and_propagates_read_failures() {
    let word = |a| match a {
        0xe0002000 => Ok(0x10),
        0xe0002008 => Ok(0),
        0x08000000 => Ok(0xe8502001),
        _ => Err("unexpected read"),
    };
    assert_eq!(use_fpb(0x08000000, word), Ok(false));
    assert_eq!(use_fpb(0x08000002, word), Ok(true));
    assert_eq!(use_fpb(0x08000004, word), Err("unexpected read"));
}
