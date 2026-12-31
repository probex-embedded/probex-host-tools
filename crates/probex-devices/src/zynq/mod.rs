// SPDX-License-Identifier: BSD-3-Clause
//! Single PS QSPI on Zynq-7000. CPU0 runs the OCM loader during JTAG boot.

use crate::xvc::Jtag;
use probex_core::util::Progress;
use probex_runtime::RuntimeClient;

mod a9;
mod dap;
mod flash;
mod loader;
mod ocm;
mod ps;
mod segments;
pub use flash::Geometry;
pub use segments::Segment;
#[cfg(test)]
mod tests;

type Result<T> = std::result::Result<T, String>;
pub const BASE: u32 = 0xfc00_0000;
pub const WINDOW: usize = 16 << 20;
pub const MAX_TCK: u32 = 5_000_000;
// Keep the command and payload within the 63-word PS FIFOs.
const BLOCK: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: &'static str,
    pl_id: u32,
}

// UG585 PSS_IDCODE: ignore the silicon revision, keep the device and vendor bits.
// Device codes match the Xilinx/Vivado BSDL IDCODE_REGISTER values.
pub const DEVICES: &[Device] = &[
    Device {
        name: "XC7Z007S",
        pl_id: 0x0372_3093,
    },
    Device {
        name: "XC7Z010",
        pl_id: 0x0372_2093,
    },
    Device {
        name: "XC7Z012S",
        pl_id: 0x0373_c093,
    },
    Device {
        name: "XC7Z014S",
        pl_id: 0x0372_8093,
    },
    Device {
        name: "XC7Z015",
        pl_id: 0x0373_b093,
    },
    Device {
        name: "XC7Z020",
        pl_id: 0x0372_7093,
    },
    Device {
        name: "XC7Z030",
        pl_id: 0x0372_c093,
    },
    Device {
        name: "XC7Z035",
        pl_id: 0x0373_2093,
    },
    Device {
        name: "XC7Z045",
        pl_id: 0x0373_1093,
    },
    Device {
        name: "XC7Z100",
        pl_id: 0x0373_6093,
    },
];

impl Device {
    pub fn for_part(part: &str) -> Option<Self> {
        DEVICES.iter().find(|device| device.name == part).copied()
    }

    fn check_chain(self, ids: &[u32], extra_taps: bool) -> Result<()> {
        if extra_taps {
            return Err("The JTAG chain contains more TAPs than the selected target".into());
        }
        match ids {
            [0x4ba0_0477, pl] if pl & 0x0fff_ffff == self.pl_id => Ok(()),
            [0x4ba0_0477, pl] => {
                let actual = DEVICES
                    .iter()
                    .find(|chip| chip.pl_id == pl & 0x0fff_ffff)
                    .map_or("unknown Zynq", |chip| chip.name);
                Err(format!(
                    "Selected {}, detected {actual} ({pl:#010x})",
                    self.name
                ))
            }
            _ => Err(format!(
                "{} requires cascaded JTAG (Arm DAP → {:#010x}); detected {ids:08x?}",
                self.name, self.pl_id
            )),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Connection {
    pub device: Device,
    pub clock: PsClock,
    pub tck: u32,
}

#[derive(Clone, Copy)]
pub enum Operation<'a> {
    Detect,
    Program { address: u32, bytes: &'a [u8] },
    Verify { address: u32, bytes: &'a [u8] },
    ProgramSegments(&'a [Segment]),
    VerifySegments(&'a [Segment]),
    Read { address: u32, length: usize },
    Erase { address: u32, length: usize },
}

impl Operation<'_> {
    fn range(self, capacity: usize) -> Result<std::ops::Range<usize>> {
        let (address, length) = match self {
            Self::Detect => return Ok(0..0),
            Self::ProgramSegments(parts) | Self::VerifySegments(parts) => {
                return segments::span(parts, capacity);
            }
            Self::Program { address, bytes } | Self::Verify { address, bytes } => {
                (address, bytes.len())
            }
            Self::Read { address, length } | Self::Erase { address, length } => (address, length),
        };
        checked_range(address, length, capacity)
    }
}

fn checked_range(address: u32, length: usize, capacity: usize) -> Result<std::ops::Range<usize>> {
    let start = address
        .checked_sub(BASE)
        .ok_or("PS QSPI starts at 0xFC000000")? as usize;
    if length == 0 || start.checked_add(length).is_none_or(|end| end > capacity) {
        return Err(format!(
            "Invalid PS QSPI range: {address:#010x} + {length} bytes, capacity {capacity} bytes"
        ));
    }
    Ok(start..start + length)
}

#[derive(Debug)]
pub struct Outcome {
    pub flash: String,
    /// Display information only. Every operation discovers the live part again.
    pub geometry: Option<Geometry>,
    pub readback: Vec<u8>,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum PsClock {
    #[default]
    Mhz33,
    Mhz50,
    NoPllInit,
}

impl PsClock {
    pub const PROFILES: [Self; 3] = [Self::Mhz33, Self::Mhz50, Self::NoPllInit];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mhz33 => "Default",
            Self::Mhz50 => "50M",
            Self::NoPllInit => "NoPLLInit",
        }
    }
}

enum Sector<'a> {
    Read(&'a mut [u8]),
    Verify(&'a [u8]),
    Program(&'a [u8]),
    Erase,
}

trait Wire: Sized {
    fn transfer(&mut self, words: &mut [u32]) -> Result<()>;

    fn begin_program(&mut self) -> Result<()>;

    fn sector(
        &mut self,
        geometry: &flash::Geometry,
        id: [u8; 3],
        start: usize,
        action: Sector<'_>,
    ) -> Result<()>;
}

fn read_id(wire: &mut impl Wire) -> Result<[u8; 3]> {
    let mut words = [0x9f];
    wire.transfer(&mut words)?;
    let [_, mfr, kind, density] = words[0].to_le_bytes();
    Ok([mfr, kind, density])
}

fn status(wire: &mut impl Wire) -> Result<u8> {
    let mut data = [5];
    wire.transfer(&mut data)?;
    Ok(data[0].to_le_bytes()[1])
}

fn command(op: u8, addr: usize) -> u32 {
    let [_, hi, mid, lo] = (addr as u32).to_be_bytes();
    u32::from_le_bytes([op, hi, mid, lo])
}

fn operate(
    wire: &mut impl Wire,
    operation: Operation<'_>,
    progress: &impl Fn(Progress),
    check_cancel: impl Fn() -> Result<()>,
) -> Result<Outcome> {
    let id = read_id(wire)?;
    progress(Progress::Message(format!("PS QSPI CS0 · JEDEC {id:02X?}")));
    if matches!(id[0], 0 | 0xff) || read_id(wire)? != id {
        return Err("Unstable PS QSPI JEDEC ID".into());
    }
    check_cancel()?;
    let (flash, geometry) = flash::discover(wire, id)?;
    progress(Progress::Message(flash.clone()));
    let mut result = Outcome {
        flash,
        geometry,
        readback: Vec::new(),
    };
    if matches!(operation, Operation::Detect) {
        return Ok(result);
    }
    let geometry = geometry.ok_or_else(|| result.flash.clone())?;
    let range = operation.range(geometry.capacity)?;
    let size = geometry.sector;
    if matches!(operation, Operation::Erase { .. })
        && (range.start % size != 0 || range.len() % size != 0)
    {
        return Err(format!(
            "PS QSPI erase address and length must be {} KiB aligned",
            size / 1024
        ));
    }
    check_cancel()?;
    let writing = matches!(
        operation,
        Operation::Program { .. } | Operation::ProgramSegments(_) | Operation::Erase { .. }
    );
    if read_id(wire)? != id || status(wire)? & (if writing { 0x1f } else { 1 }) != 0 {
        return Err(
            "QSPI identity changed, busy, write-enabled or protected; no erase attempted".into(),
        );
    }
    let stage = match operation {
        Operation::Detect => unreachable!(),
        Operation::Program { .. } | Operation::ProgramSegments(_) => "Program",
        Operation::Read { .. } => {
            result.readback.resize(range.len(), 0);
            "Readback"
        }
        Operation::Erase { .. } => "Erase",
        Operation::Verify { .. } | Operation::VerifySegments(_) => "Verify",
    };
    progress(Progress::Message(format!(
        "{stage} · {:#010x}..{:#010x}",
        BASE as usize + range.start,
        BASE as usize + range.end
    )));
    let total = match operation {
        Operation::ProgramSegments(parts) | Operation::VerifySegments(parts) => {
            parts.iter().map(|part| part.bytes.len()).sum()
        }
        _ => range.len(),
    };
    progress(Progress::Stage(stage, 0, total));
    let mut done = 0;
    let mut report = |count| {
        done += count;
        progress(Progress::TransferredBytes(count));
        progress(Progress::Stage(stage, done, total));
    };
    if let Operation::ProgramSegments(parts) | Operation::VerifySegments(parts) = operation {
        segments::transfer(wire, &geometry, id, parts, writing, &check_cancel, report)?;
        return Ok(result);
    }
    // Write sector zero last. Check cancellation only between complete sectors.
    for i in (range.start / size..range.end.div_ceil(size)).rev() {
        check_cancel()?;
        let address = i * size;
        let start = address.max(range.start);
        let end = (address + size).min(range.end);
        let file = start - range.start..end - range.start;
        let action = match operation {
            Operation::Program { bytes, .. } => Sector::Program(&bytes[file]),
            Operation::Erase { .. } => Sector::Erase,
            Operation::Read { .. } => Sector::Read(&mut result.readback[file]),
            Operation::Verify { bytes, .. } => Sector::Verify(&bytes[file]),
            _ => unreachable!(),
        };
        wire.sector(&geometry, id, start, action)
            .map_err(|e| format!("PS QSPI sector {:#010x}: {e}", BASE as usize + address))?;
        report(end - start);
    }
    Ok(result)
}

impl Connection {
    pub fn run(
        self,
        runtime: &RuntimeClient,
        probe: &str,
        operation: Operation<'_>,
        progress: impl Fn(Progress),
        check_cancel: impl Fn() -> Result<()>,
    ) -> Result<Outcome> {
        operation.range(WINDOW)?;
        if !(1..=MAX_TCK).contains(&self.tck) {
            return Err("Select a Zynq JTAG clock up to 5 MHz".into());
        }
        check_cancel()?;
        progress(Progress::Stage("Attach", 0, 0));
        let mut jtag = Jtag::open_selector(runtime, probe, self.tck)?;
        jtag.set_period(0)?;
        if jtag.hz() != self.tck {
            return Err(format!(
                "Zynq JTAG TCK mismatch: requested {} Hz, got {} Hz",
                self.tck,
                jtag.hz()
            ));
        }
        let (ids, extra_taps) = jtag.scan_idcodes(2)?;
        self.device.check_chain(&ids, extra_taps)?;
        progress(Progress::Message(format!(
            "{} · {ids:08X?} · TCK {} Hz · PS_CLK {}",
            self.device.name,
            jtag.hz(),
            self.clock.label()
        )));
        let mut dap = dap::Dap::connect(&mut jtag)?;
        let outcome = loader::run(&mut dap, self.clock, operation, &progress, check_cancel)?;
        jtag.release()?;
        Ok(outcome)
    }
}
