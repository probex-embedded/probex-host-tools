// SPDX-License-Identifier: BSD-3-Clause
//! ARMv7-A external halting debug on CPU0. All addresses here are AP1 addresses.

use super::{dap::Dap, Result};
use std::time::{Duration, Instant};

const DBG: u32 = 0x8009_0000;
const RX: u32 = DBG + 0x80;
const ITR: u32 = DBG + 0x84;
const DSCR: u32 = DBG + 0x88;
const TX: u32 = DBG + 0x8c;
const DRCR: u32 = DBG + 0x90;
const HALTED: u32 = 1;
const RESTARTED: u32 = 2;
const ITR_EN: u32 = 1 << 13;
const HALT_EN: u32 = 1 << 14;
const COMPLETE: u32 = 1 << 24;
const TX_FULL: u32 = 1 << 29;
const RX_FULL: u32 = 1 << 30;
const STICKY_EXCEPTIONS: u32 = 7 << 6;

#[derive(PartialEq)]
pub(super) struct Context {
    regs: [u32; 15],
    pub pc: u32,
    pub cpsr: u32,
    pub sctlr: u32,
}

impl Dap<'_> {
    fn dscr(&mut self) -> Result<u32> {
        self.debug(DSCR, None)
    }

    fn wait_debug(&mut self, mask: u32, value: u32, phase: &str) -> Result<()> {
        let end = Instant::now() + Duration::from_millis(500);
        loop {
            let status = self.dscr()?;
            if status & STICKY_EXCEPTIONS != 0 || Instant::now() > end {
                return Err(format!("CPU0 {phase} failed: DBGDSCR={status:#010x}"));
            }
            if status & mask == value {
                return Ok(());
            }
        }
    }

    pub(super) fn halt(&mut self) -> Result<()> {
        if let Some(sector) = self.pending_sector {
            return Err(format!("Flash sector {sector:#010x} state unknown; CPU0 may still be writing. Keep power on, do not retry. OCM retained."));
        }
        let status = self.dscr()?;
        if status & HALTED == 0 {
            self.debug(DSCR, Some(status | HALT_EN))?;
            self.debug(DRCR, Some(1))?;
            self.wait_debug(HALTED, HALTED, "halt")?;
        }
        let status = self.dscr()?;
        self.debug(DSCR, Some(status | ITR_EN | HALT_EN))?;
        self.wait_debug(
            HALTED | ITR_EN | COMPLETE,
            HALTED | ITR_EN | COMPLETE,
            "ITR enable",
        )
    }

    fn inject(&mut self, instruction: u32) -> Result<()> {
        self.debug(ITR, Some(instruction))?;
        self.wait_debug(HALTED | COMPLETE, HALTED | COMPLETE, "instruction")
    }

    fn reg(&mut self, reg: u32) -> Result<u32> {
        // MCR p14,0,Rt,c0,c5,0: copy a general register into DBGDTRTX.
        self.inject(0xee00_0e15 | (reg << 12))?;
        self.wait_debug(TX_FULL, TX_FULL, "DTR TX")?;
        self.debug(TX, None)
    }

    fn put_reg(&mut self, reg: u32, value: u32) -> Result<()> {
        self.wait_debug(RX_FULL, 0, "DTR RX idle")?;
        self.debug(RX, Some(value))?;
        self.inject(0xee10_0e15 | (reg << 12))?; // MRC p14,0,Rt,c0,c5,0
        self.wait_debug(RX_FULL, 0, "DTR RX")
    }

    pub(super) fn restart(&mut self) -> Result<()> {
        let status = self.dscr()?;
        let required = HALTED | COMPLETE;
        let forbidden = STICKY_EXCEPTIONS | TX_FULL | RX_FULL;
        if status & (required | forbidden) != required {
            return Err(format!("Unsafe CPU0 restart: DBGDSCR={status:#010x}"));
        }
        self.debug(DSCR, Some(status & !ITR_EN))?;
        self.wait_debug(required | forbidden | ITR_EN, required, "restart precheck")?;
        self.debug(DRCR, Some(2))?;
        self.wait_debug(HALTED | RESTARTED, RESTARTED, "restart")
    }

    fn capture(&mut self, scratch: &mut Option<u32>) -> Result<Context> {
        let mut regs = [0; 15];
        for (i, v) in regs.iter_mut().enumerate() {
            *v = self.reg(i as u32)?;
        }
        *scratch = Some(regs[0]);
        let result = (|| {
            self.inject(0xe10f_0000)?; // MRS r0,CPSR
            let cpsr = self.reg(0)?;
            self.inject(0xe1a0_000f)?; // MOV r0,pc
            let pc = self
                .reg(0)?
                .wrapping_sub(if cpsr & 32 == 0 { 8 } else { 4 });
            self.inject(0xee11_0f10)?; // MRC p15,0,r0,c1,c0,0 (SCTLR)
            let sctlr = self.reg(0)?;
            Ok(Context {
                regs,
                pc,
                cpsr,
                sctlr,
            })
        })();
        self.put_reg(0, regs[0])?;
        *scratch = None;
        result
    }

    // Before a complete snapshot, R0 is the only register we may have changed.
    // Never restart with an unfinished injected instruction or stale DTR data.
    fn recover_attach(&mut self, saved: u32, scratch: Option<u32>) -> Result<()> {
        let status = self.dscr()?;
        if status & (TX_FULL | RX_FULL | STICKY_EXCEPTIONS) != 0 {
            return Err(format!("debug state uncertain: DBGDSCR={status:#010x}"));
        }
        if status & HALTED != 0 {
            if status & COMPLETE == 0 {
                return Err("instruction still pending".into());
            }
            if let Some(r0) = scratch {
                self.put_reg(0, r0)?;
                if self.reg(0)? != r0 {
                    return Err("R0 not restored".into());
                }
            }
            self.restart()?;
        } else if scratch.is_some() || status & RESTARTED == 0 {
            return Err("unknown CPU0 state".into());
        }
        self.debug(DSCR, Some(saved))?;
        Ok(())
    }

    fn set_pc(&mut self, address: u32) -> Result<()> {
        self.put_reg(0, address)?;
        self.inject(0xe1a0_f000) // MOV pc,r0 in ARM state
    }

    pub(super) fn launch(&mut self, entry: u32, argument: u32) -> Result<()> {
        self.inject(0xf57f_f04f)?; // DSB SY
        self.inject(0xf57f_f06f)?; // ISB
        self.set_pc(entry)?;
        self.put_reg(0, argument)?;
        self.restart()
    }

    fn restore(&mut self, state: &Context) -> Result<()> {
        let now = self.capture(&mut None)?;
        if now == *state {
            return Ok(());
        }
        if now.sctlr != state.sctlr || (now.cpsr ^ state.cpsr) & 0x3ff != 0 {
            return Err("Unexpected CPU0 mode change".into());
        }
        for i in 1..15 {
            self.put_reg(i as u32, state.regs[i])?;
        }
        self.put_reg(0, state.cpsr)?;
        self.inject(0xe12f_f000)?; // MSR CPSR_cxsf,r0
        self.set_pc(state.pc)?;
        self.put_reg(0, state.regs[0])?;
        if self.capture(&mut None)? != *state {
            return Err("CPU0 context restore mismatch".into());
        }
        Ok(())
    }

    pub(super) fn inspect_cpu<T>(
        &mut self,
        work: impl FnOnce(&mut Self, &Context) -> Result<T>,
    ) -> Result<T> {
        let mode = self.read(0xf800_025c)?;
        let map = self.read(0xf800_0910)?;
        if mode & 15 != 0 || map & 15 != 8 {
            return Err(format!(
                "Cold cascaded JTAG boot required: BOOT_MODE={mode:#x} OCM_CFG={map:#x}"
            ));
        }
        super::loader::check_previous(self)?;
        self.enable_debug_ap()?;
        let saved = self.dscr()?;
        if saved & (3 | TX_FULL | RX_FULL | STICKY_EXCEPTIONS | ITR_EN | (3 << 20)) != RESTARTED {
            return Err(format!("CPU0 debug port busy: DBGDSCR={saved:#010x}"));
        }
        let mut scratch = None;
        let state = match self.halt().and_then(|_| self.capture(&mut scratch)) {
            Ok(state) => state,
            Err(error) => {
                let recovery = self.recover_attach(saved, scratch);
                return match recovery {
                    Ok(()) => Err(error),
                    Err(e) => Err(format!(
                        "{error}; CPU0 attach recovery failed: {e}; power-cycle before retry"
                    )),
                };
            }
        };
        // Require the high OCM wait loop, ARM System mode with A/I/F masked,
        // and the MMU and caches disabled. Cold JTAG boot is a prerequisite.
        let result =
            if state.pc < 0xffff_fe00 || state.cpsr & 0x3ff != 0x1df || state.sctlr & 0x1005 != 0 {
                Err(format!(
                    "CPU0 not in JTAG boot wait state \
                 (PC={:#010x}, CPSR={:#010x}); power-cycle in JTAG boot",
                    state.pc, state.cpsr
                ))
            } else {
                work(self, &state)
            };
        if self.pending_sector.is_some() {
            // All cleanup layers must leave an unacknowledged write alone.
            return result;
        }
        let restored = self
            .halt()
            .and_then(|()| self.restore(&state))
            .and_then(|()| self.restart())
            .and_then(|()| self.debug(DSCR, Some(saved)));
        if let Err(error) = restored {
            return Err(format!(
                "{}CPU0 recovery failed: {error}; power-cycle before retry",
                result.err().map_or(String::new(), |s| format!("{s}; "))
            ));
        }
        result
    }
}
