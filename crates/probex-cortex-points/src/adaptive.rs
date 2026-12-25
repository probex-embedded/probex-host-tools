// SPDX-License-Identifier: BSD-3-Clause
use super::*;
use probex_core::{ArmNativeOp as Op, ArmPointKind, FirmwareStatus};

impl FlashPoints {
    pub(super) fn claim(&mut self, wire: &mut dyn CortexWire, addr: u32) -> Result<(), String> {
        self.uncertain = true;
        let r = wire
            .arm_native_command(
                self.clock,
                0,
                Op::Install {
                    kind: ArmPointKind::Execute,
                    address: addr,
                    size: 2,
                },
            )
            .map_err(|e| e.to_string())?;
        if r.token != 0 && r.point_slot().is_some() {
            self.tokens.insert(addr, r.token);
        }
        if r.status != FirmwareStatus::Ok
            || r.cleanup != FirmwareStatus::Ok
            || r.token == 0
            || r.point_slot().is_none()
        {
            return Err(format!("Unconfirmed automatic FPB install: {r:?}"));
        }
        Ok(())
    }
    pub(super) fn release(&mut self, wire: &mut dyn CortexWire, addr: u32) -> Result<(), String> {
        let point_id = *self.tokens.get(&addr).ok_or("Missing owned FPB token")?;
        self.uncertain = true;
        let r = wire
            .arm_native_command(self.clock, 0, Op::Remove { point_id })
            .map_err(|e| e.to_string())?;
        if r.status != FirmwareStatus::Ok || r.cleanup != FirmwareStatus::Ok {
            return Err(format!("Unconfirmed automatic FPB removal: {r:?}"));
        }
        self.tokens.remove(&addr);
        Ok(())
    }
    pub(super) fn reassign(
        &mut self,
        wire: &mut dyn CortexWire,
        pc: u32,
        completed: bool,
    ) -> Result<(), String> {
        if self.stepping.take() == Some(pc) {
            self.claim(wire, pc)?;
            self.uncertain = false;
            return Ok(());
        }
        let base = sector_base(self.g.part, pc);
        if completed {
            self.heat.hit(pc, true);
        }
        let victim = self.heat.victim(
            pc,
            self.tokens
                .keys()
                .copied()
                .filter(|&p| sector_base(self.g.part, p) == base),
        );
        let Some(cold) = victim.filter(|_| completed) else {
            return self.patch(wire, pc, false);
        };
        // The sector is already restored for the CPU step. Replace one address
        // before the scheduled reinsert; never touch an unrelated sector.
        let old = self.sectors.get(&base).ok_or("Missing restored sector")?;
        let mut addresses = old.journal.addresses.clone();
        edit_addresses(&mut addresses, pc, false)?;
        edit_addresses(&mut addresses, cold, true)?;
        let next = {
            let mut arm = Arm::from_wire(Box::new(&mut *wire), self.clock, ArmLink::Swd, 0, None);
            Point::prepare(&self.g, &mut arm, cold, addresses, Some(old))?
        };
        self.release(wire, cold)?;
        self.claim(wire, pc)?;
        let old = self
            .sectors
            .insert(base, next)
            .ok_or("Lost restored sector")?;
        old.remove()?;
        self.patch(wire, pc, false)
    }
}
