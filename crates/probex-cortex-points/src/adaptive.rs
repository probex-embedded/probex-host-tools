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
        let Some(cold) = completed
            .then(|| {
                self.heat
                    .select(self.g.part, pc, self.tokens.keys().copied(), |b| {
                        self.sectors.contains_key(&b)
                    })
            })
            .flatten()
        else {
            return self.patch(wire, pc, false);
        };
        let dest = sector_base(self.g.part, cold);
        let old = self.sectors.get(&base).ok_or("Missing restored sector")?;
        let mut remaining = old.journal.addresses.clone();
        edit_addresses(&mut remaining, pc, false)?;
        let other = self.sectors.get(&dest);
        let mut addresses = if dest == base {
            remaining.clone()
        } else {
            other
                .map(|p| p.journal.addresses.clone())
                .unwrap_or_default()
        };
        edit_addresses(&mut addresses, cold, true)?;
        // Stage backups before changing either comparator. The source is
        // already restored; a patched destination still needs a restore.
        let mut arm = Arm::from_wire(Box::new(&mut *wire), self.clock, ArmLink::Swd, 0, None);
        let next = Point::prepare(&self.g, &mut arm, cold, addresses, other)?;
        let source = if dest != base && !remaining.is_empty() {
            Some(Point::prepare(&self.g, &mut arm, pc, remaining, Some(old))?)
        } else {
            None
        };
        if dest != base {
            if let Some(p) = other {
                p.execute(&mut arm, true)?;
            }
        }
        drop(arm);
        self.release(wire, cold)?;
        self.claim(wire, pc)?;
        if dest != base {
            if let Some(old) = self.sectors.remove(&base) {
                old.remove()?;
            }
            if let Some(p) = source {
                self.sectors.insert(base, p);
                self.patch(wire, pc, false)?;
                self.uncertain = true;
            }
        }
        if let Some(prev) = self.sectors.insert(dest, next) {
            prev.remove()?;
        }
        self.patch(wire, cold, false)
    }
}
