// SPDX-License-Identifier: BSD-3-Clause
//! One owner per session. The adapter keeps independent sector backups.
use super::{SessionEngine, SessionMode};
use crate::errors::SessionError;
use probex_core::{ArmNativeOp as Op, ArmNativeReceipt, CortexWire, FirmwareStatus};

pub trait FlashPoint: Send {
    fn part(&self) -> u32;
    fn ready(&self) -> bool;
    fn addresses(&self) -> Vec<u32>;
    fn edit(&mut self, wire: &mut dyn CortexWire, address: u32, set: bool) -> Result<(), String>;
    /// Only Ok(None) permits replay through the Flash restore path.
    fn displace(&mut self, wire: &mut dyn CortexWire, pc: u32) -> Result<Option<u32>, String>;
    fn patch(&mut self, wire: &mut dyn CortexWire, pc: u32, restore: bool) -> Result<(), String>;
    fn restore(&mut self, wire: &mut dyn CortexWire) -> Result<(), String>;
}
pub enum FlashPointOp {
    List,
    Set(u32, Box<dyn FlashPoint>),
    Clear(u32),
    ClearBank(u32, u32),
    ClearAll,
}
fn failed(reason: String) -> SessionError {
    SessionError::FlashFailed { reason }
}
impl SessionEngine {
    pub(super) fn cortex_point(&mut self, op: FlashPointOp) -> Result<Vec<u32>, String> {
        if self.mode != SessionMode::ArmSwd {
            return Err("Flash points require SWD".into());
        }
        let (address, set) = match op {
            FlashPointOp::List => {
                return Ok(self
                    .flash_point
                    .as_ref()
                    .map(|p| p.addresses())
                    .unwrap_or_default())
            }
            FlashPointOp::Set(a, p) => {
                if self
                    .flash_point
                    .as_ref()
                    .is_some_and(|old| old.part() != p.part())
                {
                    return Err("Cannot mix Flash banks".into());
                }
                self.flash_point.get_or_insert(p);
                (a, true)
            }
            FlashPointOp::ClearAll => {
                self.restore_flash_point()?;
                return Ok(Vec::new());
            }
            FlashPointOp::ClearBank(a, id) => {
                if self.flash_point.as_ref().is_none_or(|p| p.part() != id) {
                    return Err("Wrong Flash bank".into());
                }
                (a, false)
            }
            FlashPointOp::Clear(a) => (a, false),
        };
        let p = self.flash_point.as_mut().ok_or("No Flash breakpoint")?;
        let result = p.edit(&mut self.core_session, address, set);
        let list = p.addresses();
        if list.is_empty() {
            self.flash_point = None;
        }
        result.map(|_| list)
    }
    pub(super) fn restore_flash_point(&mut self) -> Result<(), String> {
        if let Some(point) = &mut self.flash_point {
            point.restore(&mut self.core_session)?;
            self.flash_point = None;
        }
        Ok(())
    }

    // The Flash loader creates its own stops. Validate the caller's guard before
    // unpatching, then use the new stop after the verified reinsert.
    pub(super) fn flash_control(
        &mut self,
        hz: u32,
        ap: u8,
        op: Op,
    ) -> Result<ArmNativeReceipt, SessionError> {
        let wire = &mut self.core_session;
        let Some(points) = self.flash_point.as_mut().filter(|_| ap == 0) else {
            return Ok(wire.arm_native_command(hz, ap, op)?);
        };
        let (id, resume, wait_ms) = match op {
            Op::Step { stop_id, wait_ms } => (stop_id, false, wait_ms),
            Op::Resume { stop_id, wait_ms } => (stop_id, true, wait_ms),
            _ => return Ok(wire.arm_native_command(hz, ap, op)?),
        };
        if !points.ready() {
            return Err(failed("Restore Flash backups before execution".into()));
        }
        let snap = wire.arm_native_command(hz, ap, Op::Snapshot)?;
        if snap.status != FirmwareStatus::Ok
            || snap.cleanup != FirmwareStatus::Ok
            || (id != 0 && snap.stop_id != Some(id))
        {
            return Err(failed("Invalid or stale Flash breakpoint stop".into()));
        }
        let Some(pc) = snap.pc.map(|pc| pc & !1).filter(|pc| {
            points.addresses().contains(pc)
                && snap
                    .core
                    .is_some_and(|s| s.halted && (!resume || s.dfsr & 2 != 0))
        }) else {
            return Ok(wire.arm_native_command(hz, ap, op)?);
        };
        if let Some(next) = points.displace(wire, pc).map_err(failed)? {
            let mut after = wire.arm_native_command(hz, ap, Op::Snapshot)?;
            if after.status != FirmwareStatus::Ok
                || after.cleanup != FirmwareStatus::Ok
                || after.pc != Some(next)
                || !after.core.is_some_and(|s| s.halted)
            {
                return Err(failed(
                    "Cannot verify stop after displaced Thumb instruction".into(),
                ));
            }
            if resume {
                return Ok(wire.arm_native_command(
                    hz,
                    ap,
                    Op::Resume {
                        stop_id: after
                            .stop_id
                            .ok_or_else(|| failed("Missing displaced stop".into()))?,
                        wait_ms,
                    },
                )?);
            }
            // The snapshot supplies the current stop and register context.
            // Keep the observed DFSR for both simulated and RAM steps.
            after.command_attempted = true;
            after.command_accepted = true;
            return Ok(after);
        }
        points.patch(wire, pc, true).map_err(failed)?;
        let step = wire.arm_native_command(
            hz,
            ap,
            Op::Step {
                stop_id: 0,
                wait_ms,
            },
        );
        points.patch(wire, pc, false).map_err(failed)?;
        let mut step = step?;
        let after = wire.arm_native_command(hz, ap, Op::Snapshot)?;
        if after.status != FirmwareStatus::Ok
            || after.cleanup != FirmwareStatus::Ok
            || after.pc != step.pc
            || !after.core.is_some_and(|s| s.halted)
        {
            return Err(failed("Cannot verify stop after Flash reinsert".into()));
        }
        step.stop_id = after.stop_id;
        if !resume {
            return Ok(step);
        }
        if step.status != FirmwareStatus::Ok
            || step.cleanup != FirmwareStatus::Ok
            || !step.core.is_some_and(|s| s.halted && s.dfsr & 31 == 1)
        {
            return Err(failed("Interrupted Flash breakpoint step".into()));
        }
        Ok(wire.arm_native_command(
            hz,
            ap,
            Op::Resume {
                stop_id: after
                    .stop_id
                    .ok_or_else(|| failed("Missing reinsert stop".into()))?,
                wait_ms,
            },
        )?)
    }
}
