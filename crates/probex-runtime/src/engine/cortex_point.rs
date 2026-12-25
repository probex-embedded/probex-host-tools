// SPDX-License-Identifier: BSD-3-Clause
//! A session owns the restore operation until the original bytes are verified.
use super::{SessionEngine, SessionMode};
use probex_core::CortexWire;

pub trait FlashPoint: Send {
    fn address(&self) -> u32;
    fn install(&mut self, wire: &mut dyn CortexWire) -> Result<(), String>;
    fn restore(&mut self, wire: &mut dyn CortexWire) -> Result<(), String>;
}
pub enum FlashPointOp {
    List,
    Set(Box<dyn FlashPoint>),
    Clear(u32),
}
impl SessionEngine {
    pub(super) fn cortex_point(&mut self, op: FlashPointOp) -> Result<Option<u32>, String> {
        if self.mode != SessionMode::ArmSwd {
            return Err("Flash points require SWD".into());
        }
        let current = self.flash_point.as_ref().map(|p| p.address());
        match op {
            FlashPointOp::List => Ok(current),
            FlashPointOp::Clear(address) => {
                if current != Some(address) {
                    return Err("No matching Flash breakpoint".into());
                }
                self.restore_flash_point()?;
                Ok(None)
            }
            FlashPointOp::Set(point) => {
                if current.is_some() {
                    return Err("Clear the existing Flash breakpoint first".into());
                }
                let address = point.address();
                let active = self.flash_point.insert(point);
                if let Err(e) = active.install(&mut self.core_session) {
                    return match self.restore_flash_point() {
                        Ok(()) => Err(e),
                        Err(cleanup) => Err(format!("{e}. Restore failed: {cleanup}")),
                    };
                }
                Ok(Some(address))
            }
        }
    }
    pub(super) fn restore_flash_point(&mut self) -> Result<(), String> {
        if let Some(point) = &mut self.flash_point {
            point.restore(&mut self.core_session)?;
            self.flash_point = None;
        }
        Ok(())
    }
}
