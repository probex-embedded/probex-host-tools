// SPDX-License-Identifier: BSD-3-Clause
//! Bounded, reversible use of low OCM. The upper bank contains the BootROM wait loops.

use super::{dap::Dap, Result};

pub(super) const ENTRY: u32 = 0x4000;
pub(super) const MAIL: u32 = 0xc000;
pub(super) const DATA: u32 = 0x10000;
pub(super) const SCRATCH: u32 = 0x20000;

#[derive(Default)]
pub(super) struct Loan(Vec<(u32, Vec<u32>)>);

impl Loan {
    pub(super) fn reserve(&mut self, dap: &mut Dap<'_>, start: u32, size: usize) -> Result<()> {
        let end = self
            .0
            .last()
            .map_or(ENTRY, |(addr, data)| addr + data.len() as u32 * 4);
        if start < end
            || start & 3 != 0
            || size & 3 != 0
            || size > 0x10000
            || start > 0x30000 - size as u32
        {
            return Err("Invalid or overlapping OCM reservation".into());
        }
        let mut saved = vec![0; size / 4];
        dap.read_words(start, &mut saved)?;
        self.0.push((start, saved));
        Ok(())
    }
}

impl Dap<'_> {
    pub(super) fn checked_upload(&mut self, start: u32, code: &[u32]) -> Result<()> {
        self.write_words(start, code)?;
        let mut actual = vec![0; code.len()];
        self.read_words(start, &mut actual)?;
        if code != actual {
            return Err(format!("OCM verification failed at {start:#x}"));
        }
        Ok(())
    }

    pub(super) fn with_ocm<T>(
        &mut self,
        regions: &[(u32, usize)],
        work: impl FnOnce(&mut Self, &mut Loan) -> Result<T>,
    ) -> Result<T> {
        let mut loan = Loan::default();
        for &(start, size) in regions {
            loan.reserve(self, start, size)?;
        }
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(self, &mut loan)))
                .unwrap_or_else(|_| Err("Zynq operation interrupted by a host panic".into()));
        // Do not overwrite any running code, even if the mailbox timed out.
        if let Err(error) = self.halt() {
            let prior = result
                .as_ref()
                .err()
                .map_or(String::new(), |e| format!("{e}; "));
            return Err(if self.pending_sector.is_some() {
                format!("{prior}{error}")
            } else {
                format!("{prior}OCM cleanup failed: {error}; OCM not restored; power-cycle before retry")
            });
        }
        for (start, words) in loan.0 {
            if let Err(error) = self.checked_upload(start, &words) {
                let message = format!(
                    "OCM recovery: {error}; borrowed OCM may remain modified; power-cycle before retry"
                );
                return Err(match &result {
                    Err(prior) => format!("{prior}; {message}"),
                    Ok(_) => message,
                });
            }
        }
        result
    }
}
