// SPDX-License-Identifier: BSD-3-Clause
//! Zynq-7000 SLCR and PS QSPI, UG585 chapters 6, 12 and 27, register appendix.
//! Requires a fresh cascaded JTAG boot with no user code running.

use super::{dap::Dap, PsClock, Result};
use std::time::{Duration, Instant};

const BOOT_MODE: u32 = 0xf800_025c;
const ARM_PLL: u32 = 0xf800_0100;
const DDR_PLL: u32 = 0xf800_0104;
const ARM_CLK: u32 = 0xf800_0120;
const CLK_621_TRUE: u32 = 0xf800_01c4;
const IO_PLL: u32 = 0xf800_0108;
const PLL_STATUS: u32 = 0xf800_010c;
const PLL_CFG: u32 = 0xf800_0118;
const APER: u32 = 0xf800_012c;
const LOCK: u32 = 0xf800_0004;
const UNLOCK: u32 = 0xf800_0008;
const LOCK_STATUS: u32 = 0xf800_000c;
const LQSPI_CLK: u32 = 0xf800_014c;
const LQSPI_RST: u32 = 0xf800_0230;
const MIO: u32 = 0xf800_0700;
const CONFIG: u32 = 0xe000_d000;
const STATUS: u32 = CONFIG + 4;
const ENABLE: u32 = CONFIG + 0x14;
const SELECTED: u32 = 0x800a_c0d1;
const IDLE: u32 = SELECTED | (1 << 10);

impl PsClock {
    // Both profiles use PLL_CP=2, PLL_RES=12 and target a 1 GHz IO PLL.
    fn pll(self) -> Option<(u32, u32)> {
        match self {
            Self::Mhz33 => Some((30, 325)),
            Self::Mhz50 => Some((20, 500)),
            Self::NoPllInit => None,
        }
    }

    fn divider(self) -> u32 {
        match self {
            // 100 MHz reference, 12.5 MHz SCLK.
            Self::Mhz33 | Self::Mhz50 => 10,
            // Even a 1600 MHz IO PLL will produce at most 12.5 MHz SCLK.
            Self::NoPllInit => 16,
        }
    }
}

// UG585 pp.378, 726-727, 1640-1647. Both branches share PS_CLK, so
// compare exact ratios even when NoPLLInit leaves its frequency unknown.
fn check_clocks(dap: &mut Dap<'_>, clock: PsClock, boot: u32, io: u32) -> Result<()> {
    let arm = dap.read(ARM_CLK)?;
    let div = (arm >> 8) & 0x3f;
    // ARM_CLK_CTRL.CPU_1XCLKACT (UG585 register table, p.1646).
    if div < 2 || arm & (1 << 27) == 0 {
        return Err(format!("Invalid CPU_1x clock: ARM_CLK_CTRL={arm:#010x}"));
    }
    let ratio = if dap.read(CLK_621_TRUE)? & 1 != 0 {
        6
    } else {
        4
    };
    let locks = dap.read(PLL_STATUS)?;
    let multiplier = |ctrl: u32, lock: u32| -> Result<u32> {
        if ctrl & 0x10 != 0 || (ctrl & 8 != 0 && boot & 0x10 != 0) {
            return Ok(1);
        }
        let fdiv = (ctrl >> 12) & 0x7f;
        if ctrl & 3 != 0 || locks & lock == 0 || !(13..=66).contains(&fdiv) {
            return Err(format!(
                "Inactive or invalid PLL: CTRL={ctrl:#010x}, PLL_STATUS={locks:#x}"
            ));
        }
        Ok(fdiv)
    };
    let cpu_mul = match (arm >> 4) & 3 {
        0 | 1 => multiplier(dap.read(ARM_PLL)?, 1)?,
        2 => multiplier(dap.read(DDR_PLL)?, 2)?,
        _ if clock.pll().is_some() => return Err("CPU uses IO PLL; select NoPLLInit".into()),
        _ => multiplier(io, 4)?,
    };
    let io_mul = match clock.pll() {
        Some((planned, _)) => planned,
        None => multiplier(io, 4)?,
    };
    if io_mul * div * ratio <= cpu_mul * clock.divider() {
        return Err(format!(
            "QSPI_REF_CLK must exceed CPU_1x (PS_CLK × {io_mul}/{} vs {cpu_mul}/{})",
            clock.divider(),
            div * ratio
        ));
    }
    Ok(())
}

fn set_pll(dap: &mut Dap<'_>, cfg: u32, ctrl: u32) -> Result<()> {
    dap.update(IO_PLL, 0x10, 0x10)?; // force bypass until locked
    dap.update(PLL_CFG, 0x003f_fff0, cfg)?;
    dap.update(IO_PLL, 0x0007_f003, ctrl | 1)?;
    dap.update(IO_PLL, 1, ctrl)?;
    if ctrl & 0x13 == 0 {
        let deadline = Instant::now() + Duration::from_millis(500);
        while dap.read(PLL_STATUS)? & 4 == 0 {
            if Instant::now() > deadline {
                return Err("IO PLL did not lock; check PS_CLK and power-cycle".into());
            }
        }
    }
    dap.update(IO_PLL, 0x10, ctrl)
}

fn configure(dap: &mut Dap<'_>, clock: PsClock) -> Result<()> {
    dap.update(LQSPI_CLK, 1, 0)?;
    if let Some((fdiv, lock_count)) = clock.pll() {
        set_pll(dap, (lock_count << 12) | 0x2c0, fdiv << 12)?;
    }
    dap.update(APER, 1 << 23, 1 << 23)?;
    dap.update(LQSPI_CLK, 0x3f31, (clock.divider() << 8) | 1)?;
    // Locked SLCR writes can be silently ignored. Confirm the clock plan
    // before resetting the controller or routing any MIO pins.
    if dap.read(LQSPI_CLK)? & 0x3f31 != (clock.divider() << 8) | 1
        || dap.read(APER)? & (1 << 23) == 0
    {
        return Err("PS QSPI clock configuration did not take effect".into());
    }
    if let Some((fdiv, _)) = clock.pll() {
        if dap.read(IO_PLL)? & 0x0007_f013 != fdiv << 12 {
            return Err("IO PLL configuration did not take effect".into());
        }
    }
    dap.update(LQSPI_RST, 3, 3)?;
    dap.update(LQSPI_RST, 3, 0)?;
    // Preserve the Bank 0 I/O standard selected by VMODE during BootROM.
    // Route CS0 last, keep its pull-up and enable the receivers.
    for pin in [2, 3, 4, 5, 6, 1] {
        dap.update(MIO + pin * 4, 0x20ff, 2)?;
    }
    Ok(())
}

pub(super) fn with_controller<T>(
    dap: &mut Dap<'_>,
    clock: PsClock,
    work: impl FnOnce(&mut Dap<'_>) -> Result<T>,
) -> Result<T> {
    let boot = dap.read(BOOT_MODE)?;
    if boot & 0xf != 0 {
        return Err(format!(
            "BOOT_MODE={boot:#x}: select cascaded JTAG boot and power-cycle first"
        ));
    }
    if boot & 0x10 != 0 && clock != PsClock::NoPllInit {
        return Err("PLL bypass strap is set; select NoPLLInit".into());
    }
    let io = dap.read(IO_PLL)?;
    check_clocks(dap, clock, boot, io)?;
    let locked = dap.read(LOCK_STATUS)? & 1 != 0;
    let aper = dap.read(APER)?;
    let clk = dap.read(LQSPI_CLK)?;
    let rst = dap.read(LQSPI_RST)?;
    let pll = if clock == PsClock::NoPllInit {
        None
    } else {
        Some((dap.read(PLL_CFG)?, io))
    };
    let mut pins = [0; 6];
    for (i, pin) in pins.iter_mut().enumerate() {
        *pin = dap.read(MIO + 4 * (i as u32 + 1))?;
    }

    let mut controller_accessible = false;
    let result = (|| {
        dap.write(UNLOCK, 0xdf0d)?;
        configure(dap, clock)?;
        controller_accessible = true;
        dap.write(LOCK, 0x767b)?;
        enable(dap)?;
        work(dap)
    })();
    if dap.pending_sector.is_some() {
        return result;
    }
    let cleanup_error = |error: String| {
        let prior = result
            .as_ref()
            .err()
            .map_or(String::new(), |e| format!("{e}; "));
        format!("{prior}PS cleanup failed: {error}; power-cycle before retry")
    };
    // The loader must be stopped before we change any clocks or pin muxes.
    dap.halt()
        .map_err(|e| cleanup_error(format!("CPU0 halt unconfirmed, PS state not restored: {e}")))?;
    let disabled = if controller_accessible {
        let idle = dap.write(CONFIG, IDLE);
        idle.and(dap.write(ENABLE, 0))
    } else {
        Ok(())
    };
    let restored = (|| -> Result<()> {
        dap.write(UNLOCK, 0xdf0d)?;
        for (i, pin) in pins.iter().enumerate() {
            dap.update(MIO + 4 * (i as u32 + 1), 0x20ff, *pin)?;
        }
        dap.update(LQSPI_RST, 3, rst)?;
        dap.update(LQSPI_CLK, 1, 0)?;
        if let Some((cfg, ctrl)) = pll {
            set_pll(dap, cfg, ctrl)?;
        }
        dap.update(LQSPI_CLK, 0x3f31, clk)?;
        dap.update(APER, 1 << 23, aper)
    })();
    let lock = if locked {
        dap.write(LOCK, 0x767b)
    } else {
        Ok(())
    };
    disabled.and(restored).and(lock).map_err(cleanup_error)?;
    result
}

fn enable(dap: &mut Dap<'_>) -> Result<()> {
    dap.write(ENABLE, 0)?;
    dap.write(CONFIG + 0x0c, 0x7d)?; // disable interrupts
    dap.write(CONFIG + 0xa0, 0)?; // single memory, I/O mode
    dap.write(CONFIG, IDLE)?;
    dap.write(STATUS, 0x41)?;
    dap.write(ENABLE, 1)?;
    if dap.read(ENABLE)? & 1 == 0 || dap.read(STATUS)? & 0x1d != 4 {
        return Err("PS QSPI failed to enter idle state".into());
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn clock_profiles_bound_the_serial_clock() {
    for (clock, hz, expected) in [
        (PsClock::Mhz33, 33_333_333, 12_499_999),
        (PsClock::Mhz50, 50_000_000, 12_500_000),
    ] {
        let (fdiv, _) = clock.pll().unwrap();
        assert_eq!(hz * fdiv / clock.divider() / 8, expected);
    }
    assert_eq!(PsClock::NoPllInit.pll(), None);
    assert_eq!(1_600_000_000 / PsClock::NoPllInit.divider() / 8, 12_500_000);
}
