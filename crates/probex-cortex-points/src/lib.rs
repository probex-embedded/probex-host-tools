// SPDX-License-Identifier: BSD-3-Clause
//! An opt-in software point owned by the live SWD session.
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

struct Point {
    journal: Journal,
    path: PathBuf,
}
impl Point {
    fn execute(&self, arm: &mut Arm<'_>, restore: bool) -> Result<(), String> {
        verify_backup_file(
            &self.path,
            &backup_bytes(&self.journal),
            "Flash backup changed",
        )?;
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

struct PicoPoint {
    clock: u32,
    address: u32,
    backup: Option<Point>,
}

pub fn install(clock: u32, address: u32) -> FlashPointOp {
    FlashPointOp::Set(Box::new(PicoPoint {
        clock,
        address,
        backup: None,
    }))
}
impl FlashPoint for PicoPoint {
    fn address(&self) -> u32 {
        self.address
    }
    fn install(&mut self, wire: &mut dyn CortexWire) -> Result<(), String> {
        let address = self.address;
        let clock = self.clock;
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
        let mut arm = Arm::from_wire(Box::new(wire), clock, ArmLink::Swd, 0, None);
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
        arm.debug_memory(base, &mut data, true)?;
        let journal = Journal {
            identity: identity_for(g.part, checks)?,
            addresses: vec![address],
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
        let point = self.backup.insert(Point { journal, path });
        point.execute(&mut arm, false)
    }

    fn restore(&mut self, wire: &mut dyn CortexWire) -> Result<(), String> {
        let Some(point) = &self.backup else {
            return Ok(());
        };
        let mut arm = Arm::from_wire(Box::new(wire), self.clock, ArmLink::Swd, 0, None);
        if !arm.halted()? {
            arm.halt()?;
        }
        point.execute(&mut arm, true)?;
        remove_backup_file(&point.path, &backup_bytes(&point.journal))?;
        self.backup = None;
        Ok(())
    }
}
