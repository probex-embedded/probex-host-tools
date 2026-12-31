// SPDX-License-Identifier: BSD-3-Clause
//! ADIv5 JTAG-DP on the PS TAP. All scans start and finish in Run-Test/Idle.

use super::{Jtag, Result};
use std::time::{Duration, Instant};

const DPACC: u8 = 0xa;
const APACC: u8 = 0xb;
const CTRL: u8 = 4;
const SELECT: u8 = 8;
const RDBUFF: u8 = 12;
const POWER: u32 = 0x5000_0000;
const POWER_ACK: u32 = 0xa000_0000;
const STICKY: u32 = 0x32; // STICKYERR, STICKYCMP and STICKYORUN (W1C on JTAG-DP)

pub(super) trait Scan {
    fn shift(&mut self, bits: u32, tms: &[u8], tdi: &[u8]) -> Result<Vec<u8>>;
}

impl Scan for Jtag {
    fn shift(&mut self, bits: u32, tms: &[u8], tdi: &[u8]) -> Result<Vec<u8>> {
        Jtag::shift(self, bits, tms, tdi)
    }
}

#[derive(Default)]
struct Scans {
    bits: usize,
    tms: Vec<u8>,
    tdi: Vec<u8>,
    ir: u8,
    replies: Vec<usize>,
}

impl Scans {
    fn push(&mut self, n: usize, tms: u64, tdi: u64) {
        let byte = self.bits / 8;
        let shift = self.bits % 8;
        self.bits += n;
        for (buf, value) in [(&mut self.tms, tms), (&mut self.tdi, tdi)] {
            buf.resize(self.bits.div_ceil(8), 0);
            for (out, data) in buf[byte..].iter_mut().zip((value << shift).to_le_bytes()) {
                *out |= data;
            }
        }
    }

    fn request(&mut self, ir: u8, reg: u8, write: Option<u32>) {
        if self.ir != ir {
            // TDI -> ARM (4) -> PL (6) -> TDO. Shift the PL BYPASS opcode first.
            self.push(4, 0b0011, 0); // Select-DR, Select-IR, Capture-IR, Shift-IR
            self.push(10, 1 << 9, (u64::from(ir) << 6) | 0x3f);
            self.push(2, 1, 0);
            self.ir = ir;
        }
        let request =
            (u64::from(write.unwrap_or(0)) << 3) | u64::from(reg >> 1) | u64::from(write.is_none());
        self.push(3, 1, 0); // Select-DR, Capture-DR, Shift-DR
        self.replies.push(self.bits + 1); // one PL BYPASS bit before ACK[2:0]
        self.push(36, 1 << 35, request << 1);
        self.push(10, 1, 0); // Update-DR, Idle, eight idle cycles for the AHB transfer
    }

    fn memory(&mut self, address: u32, values: impl IntoIterator<Item = Option<u32>>) {
        self.request(APACC, 4, Some(address)); // TAR
        for value in values {
            self.request(APACC, 12, value); // DRW, fixed address for FIFO accesses
        }
    }

    fn decode(&self, data: &[u8]) -> Result<Vec<u32>> {
        if data.len() != self.bits.div_ceil(8) {
            return Err("Short Zynq JTAG-DP response".into());
        }
        // A scan returns the previous request's result. Never replay a batch on WAIT:
        // FIFO reads/writes have side effects. ORUNDETECT stops subsequent AP accesses.
        self.replies
            .iter()
            .skip(1)
            .map(|&bit| {
                let mut buf = [0; 8];
                let count = (35 + bit % 8).div_ceil(8);
                buf[..count].copy_from_slice(&data[bit / 8..bit / 8 + count]);
                let reply = u64::from_le_bytes(buf) >> (bit % 8);
                match reply & 7 {
                    2 => Ok((reply >> 3) as u32),
                    1 => Err("Zynq JTAG-DP WAIT; check the link and TCK".into()),
                    ack => Err(format!("Invalid Zynq JTAG-DP ACK {ack:#x}")),
                }
            })
            .collect()
    }

    fn execute(mut self, jtag: &mut dyn Scan) -> Result<Vec<u32>> {
        self.request(DPACC, CTRL, None);
        self.request(DPACC, RDBUFF, None);
        let tdo = jtag.shift(self.bits as u32, &self.tms, &self.tdi)?;
        let replies = self.decode(&tdo)?;
        let status = *replies.last().unwrap();
        if status & STICKY != 0 {
            return Err(format!("Zynq DAP fault: CTRL/STAT={status:#010x}"));
        }
        Ok(replies)
    }
}

pub(super) struct Dap<'a> {
    scan: &'a mut dyn Scan,
    // Must survive errors and unwinding out of the mailbox client. Neither
    // the CPU nor its OCM/PS resources may be reclaimed while this is set.
    pub(super) pending_sector: Option<u32>,
}

const AHB_FIXED: u32 = 0x2300_0002;
const AHB_INCREMENT: u32 = AHB_FIXED | 0x10;
const APB: u32 = 1 << 24;

impl<'a> Dap<'a> {
    pub(super) fn connect(jtag: &'a mut dyn Scan) -> Result<Self> {
        jtag.shift(6, &[0x1f], &[0])?;
        let mut init = Scans::default();
        init.request(DPACC, SELECT, Some(0));
        init.request(DPACC, CTRL, Some(POWER | STICKY | 1));
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut status = *init.execute(jtag)?.last().unwrap();
        while status & POWER_ACK != POWER_ACK {
            if Instant::now() >= deadline {
                return Err(format!("Zynq DAP power-up timeout: {status:#010x}"));
            }
            status = Scans::default().execute(jtag)?[0];
        }
        let mut id = Scans::default();
        id.request(DPACC, SELECT, Some(0xf0));
        id.request(APACC, 12, None); // AP0 IDR
        id.request(DPACC, SELECT, Some(0));
        let idr = id.execute(jtag)?[1];
        if idr & 0xf != 1 || (idr >> 13) & 0xf != 8 {
            return Err(format!("Expected Zynq AHB-AP at AP0, IDR={idr:#010x}"));
        }
        let mut csw = Scans::default();
        csw.request(APACC, 0, Some(AHB_FIXED));
        csw.request(APACC, 0, None);
        if csw.execute(jtag)?[1] & 0x77 != 0x42 {
            return Err("Zynq AHB-AP unavailable or fixed word access disabled".into());
        }
        Ok(Self {
            scan: jtag,
            pending_sector: None,
        })
    }

    pub(super) fn enable_debug_ap(&mut self) -> Result<()> {
        let mut s = Scans::default();
        s.request(DPACC, SELECT, Some(APB | 0xf0));
        s.request(APACC, 12, None);
        s.request(DPACC, SELECT, Some(0));
        let id = s.execute(self.scan)?[1];
        if id & 0x1_e00f != 0x1_0002 {
            return Err(format!("Expected APB-AP at AP1, IDR={id:#010x}"));
        }
        let mut s = Scans::default();
        s.request(DPACC, SELECT, Some(APB));
        s.request(APACC, 0, Some(0x8000_0002));
        s.request(APACC, 0, None);
        s.request(DPACC, SELECT, Some(0));
        let csw = s.execute(self.scan)?[2];
        if csw & 0x77 != 0x42 {
            return Err(format!("AP1 unavailable: CSW={csw:#010x}"));
        }
        Ok(())
    }

    // Never leave AP1 selected across calls: FIFO and mailbox operations use AP0.
    pub(super) fn debug(&mut self, address: u32, write: Option<u32>) -> Result<u32> {
        let mut s = Scans::default();
        s.request(DPACC, SELECT, Some(APB));
        s.memory(address, [write]);
        s.request(DPACC, SELECT, Some(0));
        Ok(s.execute(self.scan)?[2])
    }

    pub(super) fn read_words(&mut self, address: u32, words: &mut [u32]) -> Result<()> {
        for (addr, part) in chunks(address, words.len()) {
            let mut s = Scans::default();
            s.request(APACC, 0, Some(AHB_INCREMENT));
            s.memory(addr, std::iter::repeat_n(None, part.len()));
            s.request(APACC, 0, Some(AHB_FIXED));
            let r = s.execute(self.scan)?;
            words[part.clone()].copy_from_slice(&r[2..2 + part.len()]);
        }
        Ok(())
    }

    pub(super) fn write_words(&mut self, address: u32, words: &[u32]) -> Result<()> {
        for (addr, part) in chunks(address, words.len()) {
            let mut s = Scans::default();
            s.request(APACC, 0, Some(AHB_INCREMENT));
            s.memory(addr, words[part].iter().copied().map(Some));
            s.request(APACC, 0, Some(AHB_FIXED));
            s.execute(self.scan)?;
        }
        Ok(())
    }

    pub(super) fn read(&mut self, address: u32) -> Result<u32> {
        let mut s = Scans::default();
        s.memory(address, [None]);
        Ok(s.execute(self.scan)?[1])
    }

    pub(super) fn write(&mut self, address: u32, value: u32) -> Result<()> {
        let mut s = Scans::default();
        s.memory(address, [Some(value)]);
        s.execute(self.scan).map(|_| ())
    }

    pub(super) fn update(&mut self, addr: u32, mask: u32, value: u32) -> Result<()> {
        let old = self.read(addr)?;
        self.write(addr, (old & !mask) | (value & mask))
    }
}

// ADIv5 guarantees TAR auto-increment only inside a 1 KiB window.
fn chunks(address: u32, count: usize) -> impl Iterator<Item = (u32, std::ops::Range<usize>)> {
    let mut pos = 0;
    std::iter::from_fn(move || {
        if pos == count {
            return None;
        }
        let addr = address + 4 * pos as u32;
        let end = count.min(pos + 256 - (addr as usize / 4 % 256));
        let part = pos..end;
        pos = end;
        Some((addr, part))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bursts_restart_tar_at_one_kib_boundaries() {
        assert_eq!(
            chunks(0x43fc, 258).collect::<Vec<_>>(),
            [(0x43fc, 0..1), (0x4400, 1..257), (0x4800, 257..258)]
        );
    }

    #[test]
    fn bypass_and_pipelined_replies() {
        let mut s = Scans::default();
        s.memory(0xe000_d020, [None, None]);
        s.request(DPACC, CTRL, None);
        s.request(DPACC, RDBUFF, None);
        let bits = |buf: &[u8], start: usize, n: usize| {
            (0..n).fold(0u64, |v, i| {
                v | (u64::from(buf[(start + i) / 8] >> ((start + i) % 8) & 1) << i)
            })
        };
        assert_eq!(bits(&s.tdi, 4, 10), 0x2ff);
        assert_eq!(bits(&s.tdi, 19, 36), 0xe000_d0204);
        assert_eq!(bits(&s.tdi, 68, 36), 14);
        let mut reply = vec![0; s.tdi.len()];
        for (bit, word) in [
            (69, 0),
            (118, 0x1234_5678),
            (183, 0xfedc_ba98),
            (232, 0xf000_0001u32),
        ] {
            let value = (u64::from(word) << 3) | 2;
            for i in 0..35 {
                reply[(bit + i) / 8] |= (((value >> i) & 1) as u8) << ((bit + i) % 8);
            }
        }
        assert_eq!(
            s.decode(&reply).unwrap(),
            [0, 0x1234_5678, 0xfedc_ba98, 0xf000_0001]
        );
        reply[69 / 8] ^= 3 << (69 % 8);
        assert!(s.decode(&reply).unwrap_err().contains("WAIT"));
    }
}
