// SPDX-License-Identifier: BSD-3-Clause
//! Host half of flashloader/zynq7000/loader.h. The sequence is written last.

use super::{
    dap::Dap,
    flash::Geometry,
    ocm::{Loan, DATA, ENTRY, MAIL, SCRATCH},
    operate, ps, Operation, Outcome, Progress, PsClock, Result, Sector, Wire, BASE,
};
use std::time::{Duration, Instant};

const IMAGE: &[u8] = include_bytes!("../../../../flashloader/zynq7000/loader.bin");
const _: () =
    assert!(IMAGE.len() >= 4 && IMAGE.len() % 4 == 0 && IMAGE.len() <= (MAIL - ENTRY) as usize);
const MANIFEST: &str = include_str!("../../../../flashloader/zynq7000/manifest.json");
const MAGIC: u32 = 0x5a51_4301;
const PING: u32 = 0;
const IDENTIFY: u32 = 1;
const READ: u32 = 2;
const VERIFY: u32 = 3;
const PROGRAM: u32 = 4;
const ERASE: u32 = 5;
const STOP: u32 = 6;
pub(super) const SECTOR_MODIFIED: u32 = 1 << 8;

// During PROGRAM and ERASE, a rejected write or verify mismatch implies
// an erase attempt and must carry SECTOR_MODIFIED.
fn valid_result(op: u32, raw: u32) -> bool {
    match (op, raw) {
        (PING | STOP, 0 | 1) | (IDENTIFY, 0..=3) => true,
        (READ | VERIFY | PROGRAM | ERASE, 0..=5 | 9) => true,
        (VERIFY, 7 | 8) | (PROGRAM, 8) | (PROGRAM | ERASE, 10) => true,
        (PROGRAM | ERASE, _) if raw & !0xff == SECTOR_MODIFIED => {
            matches!(raw & 0xff, 2 | 3 | 5 | 6 | 7 | 10)
        }
        _ => false,
    }
}

// The previous connection may have lost the reply and deliberately left
// CPU0 running. Check the mailbox before attempting even the initial halt.
pub(super) fn check_previous(dap: &mut Dap<'_>) -> Result<()> {
    if dap.read(MAIL + 12)? == MAGIC {
        let mut header = [0; 6];
        dap.read_words(MAIL, &mut header)?;
        if header[3] == MAGIC
            && matches!(header[4], PROGRAM | ERASE)
            && (header[0] != header[1] || !valid_result(header[4], header[2]))
        {
            return Err(format!("Previous Flash request {} at {:#010x} still unconfirmed; leave power on and wait for completion",header[0],BASE.wrapping_add(header[5])));
        }
    }
    Ok(())
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .chunks(4)
        .map(|chunk| {
            let mut buf = [0; 4];
            buf[..chunk.len()].copy_from_slice(chunk);
            u32::from_le_bytes(buf)
        })
        .collect()
}

fn image() -> Result<Vec<u32>> {
    let meta: serde_json::Value = serde_json::from_str(MANIFEST).map_err(|e| e.to_string())?;
    let map = &meta["layout"];
    if meta["abi"] != 1
        || meta["size"] != IMAGE.len()
        || meta["crc32"] != crc32fast::hash(IMAGE)
        || map["_start"] != ENTRY
        || map["_mailbox"] != MAIL
        || map["_stack_top"] != DATA
        || map["_data_buffer"] != DATA
        || map["_sector_buffer"] != SCRATCH
    {
        return Err("Inconsistent bundled Zynq loader image and manifest".into());
    }
    Ok(words(IMAGE))
}

struct Loader<'a, 'b> {
    dap: &'a mut Dap<'b>,
    loan: &'a mut Loan,
    reserved: Option<usize>,
    seq: u32,
}

impl Loader<'_, '_> {
    fn start(&mut self, allowed: u32) -> Result<()> {
        self.dap.checked_upload(MAIL, &[0; 15])?;
        self.seq = 0;
        self.dap.launch(ENTRY, allowed)?;
        self.wait(MAIL + 12, MAGIC, 2)?;
        if self.request([PING; 9])? != MAGIC {
            return Err("OCM handshake failed".into());
        }
        Ok(())
    }

    fn wait(&mut self, addr: u32, expected: u32, timeout: u64) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(timeout);
        loop {
            let value = self.dap.read(addr)?;
            if value == expected {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!("OCM timeout at {addr:#x}: expected {expected:#x}, got {value:#x}; do not retry automatically"));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn reply(&mut self, params: &[u32; 10]) -> Result<[u32; 15]> {
        let mut reply = [0; 15];
        self.dap.read_words(MAIL, &mut reply)?;
        if reply[0] != self.seq
            || reply[1] != self.seq
            || reply[3] != MAGIC
            || reply[4..14] != *params
        {
            return Err("Inconsistent OCM mailbox reply".into());
        }
        // Reject malformed results before acknowledging a pending write.
        let raw = reply[2];
        if !valid_result(params[0], raw) {
            return Err(format!("Invalid OCM mailbox result {raw:#010x}"));
        }
        Ok(reply)
    }

    fn request(&mut self, cmd: [u32; 9]) -> Result<u32> {
        self.seq = self.seq.checked_add(1).ok_or("OCM sequence overflow")?;
        let mut params = [0; 10];
        params[..9].copy_from_slice(&cmd);
        let bytes: Vec<_> = cmd.iter().flat_map(|v| v.to_le_bytes()).collect();
        params[9] = crc32fast::hash(&bytes) ^ self.seq;
        self.dap.write_words(MAIL + 16, &params)?;
        let writing = matches!(cmd[0], PROGRAM | ERASE);
        if writing {
            let Some(sector) = cmd[1].checked_div(cmd[5]).map(|index| index * cmd[5]) else {
                return Err("Invalid PS QSPI sector size".into());
            };
            self.dap.pending_sector = Some(BASE + sector);
        }
        // A failed doorbell write may have reached CPU0. Never reissue the request.
        let response = self
            .dap
            .write(MAIL, self.seq)
            .and_then(|_| self.wait(MAIL + 4, self.seq, if writing { 60 } else { 5 }))
            .and_then(|_| self.reply(&params));
        let reply = match response {
            Err(first) if writing => {
                // Recover only by observing the original request. A short link
                // failure must not interrupt CPU0 between erase and reprogram.
                let deadline = Instant::now() + Duration::from_secs(3);
                loop {
                    match self.reply(&params) {
                        Ok(reply) => break reply,
                        Err(last) if Instant::now() >= deadline => {
                            return Err(format!("{first}; completion unconfirmed: {last}"))
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(20)),
                    }
                }
            }
            other => other?,
        };
        // A matching reply ends the CPU command, but does not prove that
        // the NOR completed every page after the sector erase.
        let sector = self.dap.pending_sector.take();
        let detail = reply[14];
        let status = reply[2] & 0xff;
        let sector_modified = reply[2] & SECTOR_MODIFIED != 0;
        let mismatch;
        let error = match status {
            0 => return Ok(detail),
            1 => "invalid command or geometry",
            2 => "Flash or FIFO timeout",
            3 => "FIFO fault",
            4 => "JEDEC ID changed",
            5 => "Flash busy or protected",
            6 => "write command rejected",
            7 => {
                mismatch = format!("QSPI verify mismatch at {:#010x}", BASE.wrapping_add(detail));
                &mismatch
            }
            8 => "OCM input CRC mismatch",
            9 => "unstable flash read; no erase attempted",
            10 => "NOR busy or write-enable status unknown; keep power on until idle, then power-cycle",
            _ => "unknown loader result",
        };
        let mut message = format!("CPU0 loader: {error} (op {}, status {status})", cmd[0]);
        if let Some(start) = sector.filter(|_| sector_modified) {
            let end = start + cmd[5] - 1;
            message.push_str(&format!(
                ". Sector {start:#010x}–{end:#010x} may be erased or partially written. \
                 Verify the entire sector before retrying. If needed, restore it from a known-good full-sector image."
            ));
        }
        Err(message)
    }

    fn download(&mut self, out: &mut [u8], crc: u32) -> Result<()> {
        let mut data = vec![0; out.len().div_ceil(4)];
        self.dap.read_words(DATA, &mut data)?;
        for (dest, word) in out.chunks_mut(4).zip(data) {
            dest.copy_from_slice(&word.to_le_bytes()[..dest.len()]);
        }
        if crc32fast::hash(out) != crc {
            return Err("OCM output CRC mismatch".into());
        }
        Ok(())
    }
}

impl Wire for Loader<'_, '_> {
    fn begin_program(&mut self) -> Result<()> {
        // Sparse preparation runs read-only. Start a fresh mailbox only
        // after the read loader has acknowledged STOP and CPU0 is halted.
        self.request([STOP, 0, 0, 0, 0, 0, 0, 0, 0])?;
        self.dap.halt()?;
        self.start(PROGRAM)
    }

    fn transfer(&mut self, data: &mut [u32]) -> Result<()> {
        let len = data.len() * 4;
        let crc = self.request([IDENTIFY, data[0], len as u32, 0, 0, 0, 0, 0, 0])?;
        let mut bytes = vec![0; len];
        self.download(&mut bytes, crc)?;
        data.copy_from_slice(&words(&bytes));
        Ok(())
    }

    fn sector(
        &mut self,
        geometry: &Geometry,
        id: [u8; 3],
        start: usize,
        action: Sector<'_>,
    ) -> Result<()> {
        // CPU0 is waiting for a new sequence. Only now do we know the NOR
        // sector size, and neither buffer has been used beyond the ID reply.
        if let Some(size) = self.reserved {
            if size != geometry.sector {
                return Err("Flash geometry changed during operation".into());
            }
        } else {
            self.loan
                .reserve(self.dap, DATA + 256, geometry.sector - 256)?;
            self.loan.reserve(self.dap, SCRATCH, geometry.sector)?;
            self.reserved = Some(geometry.sector);
        }
        let (op, len, crc) = match action {
            Sector::Program(input) | Sector::Verify(input) => {
                self.dap.write_words(DATA, &words(input))?;
                (
                    if matches!(action, Sector::Program(_)) {
                        PROGRAM
                    } else {
                        VERIFY
                    },
                    input.len(),
                    crc32fast::hash(input),
                )
            }
            Sector::Read(ref out) => (READ, out.len(), 0),
            Sector::Erase => (ERASE, geometry.sector, 0),
        };
        let id = u32::from_le_bytes([id[0], id[1], id[2], 0]);
        let result = self.request([
            op,
            start as u32,
            len as u32,
            id,
            geometry.capacity as u32,
            geometry.sector as u32,
            geometry.page as u32,
            geometry.erase as u32,
            crc,
        ])?;
        if let Sector::Read(out) = action {
            self.download(out, result)?;
        }
        Ok(())
    }
}

pub(super) fn run(
    dap: &mut Dap<'_>,
    clock: PsClock,
    operation: Operation<'_>,
    progress: &impl Fn(Progress),
    check_cancel: impl Fn() -> Result<()>,
) -> Result<Outcome> {
    let code = image()?;
    let allowed = match operation {
        Operation::Detect => IDENTIFY,
        Operation::Read { .. } | Operation::ProgramSegments(_) => READ,
        Operation::Program { .. } => PROGRAM,
        Operation::Verify { .. } | Operation::VerifySegments(_) => VERIFY,
        Operation::Erase { .. } => ERASE,
    };
    // Stack is bounded by the freestanding build; no other OCM is touched.
    let regions = [
        (ENTRY, IMAGE.len()),
        (MAIL, 60),
        (DATA - 4096, 4096),
        (DATA, 256),
    ];
    check_cancel()?;
    progress(Progress::Stage("LoaderSetup", 0, 0));
    dap.inspect_cpu(|dap, _| {
        ps::with_controller(dap, clock, |dap| {
            dap.with_ocm(&regions, |dap, loan| {
                check_cancel()?;
                dap.checked_upload(ENTRY, &code)?;
                let mut loader = Loader {
                    dap,
                    loan,
                    reserved: None,
                    seq: 0,
                };
                loader.start(allowed)?;
                progress(Progress::Message("CPU0 · OCM loader ready".into()));
                let outcome = operate(&mut loader, operation, progress, check_cancel)?;
                loader.request([STOP, 0, 0, 0, 0, 0, 0, 0, 0])?;
                Ok(outcome)
            })
        })
    })
}

#[test]
fn bundled_loader_matches_layout() {
    assert!(!image().unwrap().is_empty());
    assert_eq!(words(&[1, 2, 3, 4, 5]), [0x04030201, 5]);
}

#[cfg(test)]
pub(super) fn test_program_switch(dap: &mut Dap<'_>, loan: &mut Loan) -> Result<()> {
    Loader {
        dap,
        loan,
        reserved: Some(4096),
        seq: 9,
    }
    .begin_program()
}

#[cfg(test)]
pub(super) fn test_sector_request(
    dap: &mut Dap<'_>,
    loan: &mut Loan,
    action: Sector<'_>,
) -> Result<()> {
    let geometry = Geometry {
        capacity: 4 << 20,
        sector: 4096,
        page: 256,
        erase: 0x20,
    };
    Loader {
        dap,
        loan,
        reserved: Some(geometry.sector),
        seq: 0,
    }
    .sector(&geometry, [0x85, 0x60, 0x16], 0, action)
}
