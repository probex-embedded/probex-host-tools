// SPDX-License-Identifier: BSD-3-Clause

//! RISC-V GET_JTAG_CHAIN (0x41). TAP indices run from TDO to TDI.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JtagChain {
    pub generation: u32,
    pub ir_bits: u8,
    pub capture: u64,
    pub taps: Vec<JtagTap>,
    /// 0 = ambiguous, 1 = detected, 2 = supplied by the caller.
    pub layout: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JtagTap {
    /// Zero for a TAP that resets to BYPASS.
    pub idcode: u32,
    pub ir_bits: u8,
    /// 0 = excluded, 1 = verified DTM, 2 = unverified.
    pub state: u8,
}

fn total_bits(lengths: &[u8]) -> Result<u8, String> {
    if !(1..=16).contains(&lengths.len()) || lengths.iter().any(|&n| n < 2) {
        return Err("Expected 1–16 TAPs with at least 2 IR bits each".into());
    }
    let total: u16 = lengths.iter().map(|&n| u16::from(n)).sum();
    if total > 64 {
        return Err("Total IR length exceeds 64 bits".into());
    }
    Ok(total as u8)
}

pub fn parse_ir_lengths(text: &str) -> Result<Vec<u8>, String> {
    let lengths = text
        .split(',')
        .take(17)
        .map(|s| s.trim().parse())
        .collect::<Result<Vec<u8>, _>>()
        .map_err(|_| "Enter comma-separated IR lengths, e.g. 5,8")?;
    total_bits(&lengths)?;
    Ok(lengths)
}

impl JtagChain {
    /// Decode a response body without its tunnel header. Ignore future trailing fields.
    pub fn decode(body: &[u8]) -> Result<Self, String> {
        let (header, entries) = body
            .split_at_checked(16)
            .ok_or("Truncated JTAG chain header")?;
        let count = usize::from(header[0]);
        let ir_bits = header[1];
        let layout = header[2];
        if !(1..=16).contains(&count)
            || !(2 * count..=64).contains(&usize::from(ir_bits))
            || layout > 2
            || entries.len() < count * 6
        {
            return Err("Invalid JTAG chain header or missing TAP records".into());
        }
        let mut chain = Self {
            generation: u32::from_le_bytes(header[4..8].try_into().unwrap()),
            capture: u64::from_le_bytes(header[8..16].try_into().unwrap()),
            ir_bits,
            layout,
            taps: Vec::with_capacity(count),
        };
        let mut offset = 0;
        for entry in entries.chunks_exact(6).take(count) {
            let idcode = u32::from_le_bytes(entry[..4].try_into().unwrap());
            let bits = entry[4];
            let state = entry[5];
            let valid = if layout == 0 {
                bits == 0 && state == if idcode == 0 { 0 } else { 2 }
            } else {
                bits >= 2
                    && bits <= ir_bits - offset
                    && chain.boundary(offset)
                    && (state == 0 || (state == 1 && idcode != 0 && bits >= 5))
            };
            if !valid || idcode == u32::MAX || (idcode != 0 && idcode & 1 == 0) {
                return Err(format!("Invalid JTAG record for TAP {}", chain.taps.len()));
            }
            chain.taps.push(JtagTap {
                idcode,
                ir_bits: bits,
                state,
            });
            offset += bits;
        }
        if !chain.boundary(0)
            || (layout != 0 && offset != ir_bits)
            || chain.verified().len() != usize::from(header[3])
        {
            return Err("Inconsistent JTAG chain response".into());
        }
        Ok(chain)
    }

    pub fn lengths(&self) -> Vec<u8> {
        self.taps.iter().map(|tap| tap.ir_bits).collect()
    }

    pub fn verified(&self) -> Vec<usize> {
        self.taps
            .iter()
            .enumerate()
            .filter_map(|(i, tap)| (tap.state == 1).then_some(i))
            .collect()
    }

    fn boundary(&self, offset: u8) -> bool {
        offset <= 62 && (self.capture >> offset) & 3 == 1
    }

    pub fn validate_lengths(&self, lengths: &[u8]) -> Result<(), String> {
        if lengths.len() != self.taps.len() || total_bits(lengths)? != self.ir_bits {
            return Err(format!(
                "Expected {} TAPs and {} IR bits",
                self.taps.len(),
                self.ir_bits
            ));
        }
        let mut offset = 0;
        let mut possible = false;
        for (tap, &width) in self.taps.iter().zip(lengths) {
            if !self.boundary(offset) {
                return Err(format!("Missing Capture-IR 01 at bit {offset}"));
            }
            possible |= tap.idcode != 0 && width >= 5;
            offset += width;
        }
        if !possible {
            return Err("A DTM needs an IDCODE and at least 5 IR bits".into());
        }
        Ok(())
    }

    /// Show possible splits for an ambiguous capture. Only the probe can verify a DTM.
    pub fn candidates(&self) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        if self.layout == 0
            && (1..=16).contains(&self.taps.len())
            && (2 * self.taps.len()..=64).contains(&usize::from(self.ir_bits))
            && self.boundary(0)
        {
            self.extend(0, false, &mut Vec::new(), &mut HashSet::new(), &mut out);
        }
        out
    }

    fn extend(
        &self,
        start: u8,
        possible: bool,
        path: &mut Vec<u8>,
        dead: &mut HashSet<(usize, u8, bool)>,
        out: &mut Vec<Vec<u8>>,
    ) {
        // Only the TAP index, bit offset and whether a DTM already fits affect
        // the remaining search. Remember failed suffixes to avoid exponential work.
        let key = (path.len(), start, possible);
        if dead.contains(&key) {
            return;
        }
        let before = out.len();
        let remaining = self.taps.len() - path.len() - 1;
        let last = self.ir_bits - 2 * remaining as u8;
        for end in start + 2..=last {
            if (remaining == 0 && end != last) || (remaining != 0 && !self.boundary(end)) {
                continue;
            }
            let width = end - start;
            let fits = possible || (width >= 5 && self.taps[path.len()].idcode != 0);
            path.push(width);
            if remaining > 0 {
                self.extend(end, fits, path, dead, out);
            } else if fits {
                out.push(path.clone());
            }
            path.pop();
            if out.len() == 12 {
                return;
            }
        }
        if out.len() == before {
            dead.insert(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(layout: u8, widths: [u8; 2], states: [u8; 2]) -> Vec<u8> {
        let mut body = vec![
            2,
            13,
            layout,
            states.iter().filter(|&&s| s == 1).count() as u8,
        ];
        body.extend(0x12345678u32.to_le_bytes());
        body.extend(0x25u64.to_le_bytes()); // possible starts 0, 2, 5
        for i in 0..2 {
            body.extend(0x10307a6du32.to_le_bytes());
            body.extend([widths[i], states[i]]);
        }
        body
    }

    #[test]
    fn keeps_duplicate_ids_and_distinct_dtm_indices() {
        let mut data = reply(2, [5, 8], [1, 1]);
        data.push(0); // a future extension
        let chain = JtagChain::decode(&data).unwrap();
        assert_eq!(chain.generation, 0x12345678);
        assert_eq!(chain.taps[1].idcode, 0x10307a6d);
        assert_eq!(chain.lengths(), [5, 8]);
        assert_eq!(chain.verified(), [0, 1]);
        assert!(chain.candidates().is_empty());
    }

    #[test]
    fn candidates_respect_idcodes_and_capture_boundaries() {
        let mut data = reply(0, [0, 0], [2, 2]);
        let chain = JtagChain::decode(&data).unwrap();
        assert_eq!(chain.candidates(), [vec![2, 11], vec![5, 8]]);
        assert!(chain.verified().is_empty());
        data[22..28].fill(0); // TAP 1 resets to BYPASS
        let chain = JtagChain::decode(&data).unwrap();
        assert_eq!(chain.candidates(), [vec![5, 8]]);
        assert!(chain.validate_lengths(&[5, 8]).is_ok());
        for lengths in [&[2, 11][..], &[6, 7], &[5, 7], &[13], &[255, 14]] {
            assert!(chain.validate_lengths(lengths).is_err());
        }
    }

    #[test]
    fn accepts_no_dtm_but_rejects_invalid_records_and_truncation() {
        let data = reply(1, [5, 8], [0, 0]);
        assert!(JtagChain::decode(&data).unwrap().verified().is_empty());
        for end in 0..data.len() {
            assert!(JtagChain::decode(&data[..end]).is_err());
        }
        for (offset, byte) in [
            (0, 17),
            (1, 65),
            (2, 3),
            (3, 1),
            (8, 0),
            (16, 2),
            (20, 1),
            (21, 3),
        ] {
            let mut bad = data.clone();
            bad[offset] = byte;
            assert!(JtagChain::decode(&bad).is_err());
        }
    }

    #[test]
    fn dense_capture_is_bounded_even_without_a_viable_dtm() {
        let mut chain = JtagChain::decode(&reply(0, [0, 0], [2, 2])).unwrap();
        chain.ir_bits = 64;
        chain.capture = 0x5555555555555555;
        chain.taps.resize(16, chain.taps[0].clone());
        let candidates = chain.candidates();
        assert_eq!(candidates.len(), 12);
        for lengths in candidates {
            chain.validate_lengths(&lengths).unwrap();
        }
        for tap in &mut chain.taps {
            tap.idcode = 0;
        }
        assert!(chain.candidates().is_empty());
    }

    #[test]
    fn parses_bounded_decimal_lengths() {
        assert_eq!(parse_ir_lengths("5, 8").unwrap(), [5, 8]);
        for text in ["", "1,5", "5,,8", "5,60", "5,256", "5,", &"2,".repeat(17)] {
            assert!(parse_ir_lengths(text).is_err());
        }
    }
}
