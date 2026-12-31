// SPDX-License-Identifier: BSD-3-Clause
//! Sparse images use mapped PS QSPI addresses. Gaps do not count as image data.

use super::{checked_range, flash::Geometry, Result, Sector, Wire, BASE};
use std::{borrow::Cow, ops::Range};

#[derive(Debug)]
pub struct Segment {
    pub address: u32,
    pub bytes: Vec<u8>,
}

pub(super) fn span(parts: &[Segment], capacity: usize) -> Result<Range<usize>> {
    let first = parts.first().ok_or("Empty PS QSPI image")?;
    let mut end = 0;
    for part in parts {
        let range = checked_range(part.address, part.bytes.len(), capacity)?;
        if range.start < end {
            return Err(format!(
                "Unsorted or overlapping PS QSPI data at {:#010x}",
                part.address
            ));
        }
        end = range.end;
    }
    Ok((first.address - BASE) as usize..end)
}

#[derive(Clone)]
struct Chunk<'a> {
    start: usize,
    data: Cow<'a, [u8]>,
    count: usize,
}

pub(super) fn transfer(
    wire: &mut impl Wire,
    geometry: &Geometry,
    id: [u8; 3],
    parts: &[Segment],
    program: bool,
    cancel: impl Fn() -> Result<()>,
    mut report: impl FnMut(usize),
) -> Result<()> {
    let size = geometry.sector;
    let mut chunks = Vec::<Chunk>::new();
    for part in parts {
        let mut start = (part.address - BASE) as usize;
        let mut data = part.bytes.as_slice();
        while !data.is_empty() {
            let count = data.len().min(size - start % size);
            chunks.push(Chunk {
                start,
                data: Cow::Borrowed(&data[..count]),
                count,
            });
            data = &data[count..];
            start += count;
        }
    }
    if program {
        chunks = merge(wire, geometry, id, &chunks, &cancel)?;
        cancel()?;
        wire.begin_program()?;
    }
    // Verify only the image bytes. Program the boot sector last.
    for chunk in chunks.into_iter().rev() {
        cancel()?;
        let action = if program {
            Sector::Program(&chunk.data)
        } else {
            Sector::Verify(&chunk.data)
        };
        wire.sector(geometry, id, chunk.start, action)
            .map_err(|e| {
                let base = BASE as usize + chunk.start / size * size;
                format!("PS QSPI sector {base:#010x}: {e}")
            })?;
        report(chunk.count);
    }
    Ok(())
}

fn merge<'a>(
    wire: &mut impl Wire,
    geometry: &Geometry,
    id: [u8; 3],
    chunks: &[Chunk<'a>],
    cancel: impl Fn() -> Result<()>,
) -> Result<Vec<Chunk<'a>>> {
    let size = geometry.sector;
    let mut planned = Vec::new();
    for group in chunks.chunk_by(|a, b| a.start / size == b.start / size) {
        cancel()?;
        if let [single] = group {
            planned.push(single.clone());
            continue;
        }
        // The loader accepts one contiguous patch per write. Double-read
        // the span before overlaying fragments, preserving every interior gap.
        let start = group[0].start;
        let last = group.last().unwrap();
        let len = last.start + last.count - start;
        let mut data = vec![0; len];
        let mut check = vec![0; len];
        wire.sector(geometry, id, start, Sector::Read(&mut data))?;
        wire.sector(geometry, id, start, Sector::Read(&mut check))?;
        if data != check {
            return Err(format!(
                "Unstable PS QSPI read at {:#010x}; no erase attempted",
                BASE as usize + start
            ));
        }
        let mut count = 0;
        for c in group {
            let offset = c.start - start;
            data[offset..offset + c.count].copy_from_slice(&c.data);
            count += c.count;
        }
        planned.push(Chunk {
            start,
            data: Cow::Owned(data),
            count,
        });
    }
    Ok(planned)
}
