// SPDX-License-Identifier: BSD-3-Clause
//! Pico 2 software breakpoints grouped by erase sector in a live SWD session.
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
    journal: Journal,
    path: PathBuf,
}
fn finish_step(arm: &mut Arm<'_>) -> Result<(), String> {
    const DHCSR: u32 = 0xe000_edf0;
    if let Some(control) = probex_cortex::programmer::completed_step_control(arm.word(DHCSR)?) {
        arm.write_word(DHCSR, control)?;
        if arm.word(DHCSR)? & 0x027f_000f != 0x0013_0000 | (control & 15) {
            return Err("Secure step halt readback failed".into());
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
        finish_step(arm)?;
        cortex_patch::execute(
            arm,
            cortex_patch::Request {
                device: "Pico2-RP2350".into(),
                journal: self.journal.clone(),
                restore,
                preflight: false,
            },
        )
        .map_err(|e| format!("{e}. Flash backup path {}", self.path.display()))
    }
}

struct PicoPoints {
    clock: u32,
    sectors: std::collections::BTreeMap<u32, Point>,
    uncertain: bool,
}
pub fn install(clock: u32, address: u32) -> FlashPointOp {
    FlashPointOp::Set(
        address,
        Box::new(PicoPoints {
            clock,
            sectors: Default::default(),
            uncertain: false,
        }),
    )
}
impl Point {
    fn remove(&self) -> Result<(), String> {
        remove_backup_file(&self.path, &backup_bytes(&self.journal))
    }
    fn prepare(
        arm: &mut Arm<'_>,
        address: u32,
        addresses: Vec<u32>,
        old: Option<&Point>,
    ) -> Result<Self, String> {
        finish_step(arm)?;
        let catalog = Catalog::bundled_shared();
        let d = catalog
            .devices
            .iter()
            .find(|d| d.name == "Pico2-RP2350")
            .ok_or("Missing Pico 2 profile")?;
        let g = cortex_patch::download_binding(&catalog, d, &d.banks[0])?;
        if address & 1 != 0 || !(g.start()..g.base + g.size).contains(&address) {
            return Err("Expected a halfword-aligned Pico 2 Flash address".into());
        }

        let mut values = Vec::new();
        loop {
            let step = probe_step(g.part, g.pages(), Some(&g.device), &values)
                .ok_or("Halt Pico 2 core 0 in secure thread mode first")?;
            if step.identity.is_some() {
                break;
            }
            for addr in step.reads {
                values.push(arm.word(addr)?);
            }
        }
        let checks = values.try_into().map_err(|_| "Incomplete Flash probe")?;
        let base = address & !4095;
        let mut data = vec![0; 4096];
        if let Some(old) = old {
            data.clone_from(&old.journal.original[&base]);
        } else {
            arm.debug_memory(base, &mut data, true)?;
        }
        let journal = Journal {
            identity: identity_for(g.part, checks)?,
            addresses,
            original: [(base, data)].into(),
        };
        journal.plan(checks, &journal.original, false)?;
        let path = std::env::temp_dir().join(format!(
            "probex-pico2-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos()
        ));
        write_backup_file(&path, &backup_bytes(&journal))?;
        Ok(Self { journal, path })
    }
}
impl FlashPoint for PicoPoints {
    fn ready(&self) -> bool {
        !self.uncertain
    }
    fn addresses(&self) -> Vec<u32> {
        self.sectors
            .values()
            .flat_map(|p| p.journal.addresses.iter().copied())
            .collect()
    }
    fn edit(&mut self, wire: &mut dyn CortexWire, address: u32, set: bool) -> Result<(), String> {
        if self.uncertain {
            return Err("Restore Flash backups before editing".into());
        }
        let base = address & !4095;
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
            Some(Point::prepare(&mut arm, address, addresses, old)?)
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
            .get(&(pc & !4095))
            .ok_or("Missing Flash backup")?;
        verify_backup_file(
            &point.path,
            &backup_bytes(&point.journal),
            "Flash backup changed",
        )?;
        let mut arm = Arm::from_wire(Box::new(wire), self.clock, ArmLink::Swd, 0, None);
        self.uncertain = true;
        let next = arm.displace_pico2(&point.journal, pc)?;
        self.uncertain = false;
        Ok(next)
    }
    fn patch(&mut self, wire: &mut dyn CortexWire, pc: u32, restore: bool) -> Result<(), String> {
        if restore && self.uncertain {
            return Err("Flash recovery required".into());
        }
        let point = self
            .sectors
            .get(&(pc & !4095))
            .ok_or("Missing Flash backup")?;
        let mut arm = Arm::from_wire(Box::new(wire), self.clock, ArmLink::Swd, 0, None);
        self.uncertain = true;
        point.execute(&mut arm, restore)?;
        self.uncertain = restore;
        Ok(())
    }
    fn restore(&mut self, wire: &mut dyn CortexWire) -> Result<(), String> {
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
