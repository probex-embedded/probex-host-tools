// SPDX-License-Identifier: BSD-3-Clause

use super::{command, Result, Wire, BLOCK, WINDOW};
use crate::spi_sfdp::{self, EraseType};

#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    pub capacity: usize,
    pub sector: usize,
    pub(super) erase: u8,
    pub page: usize,
}

fn supported(e: &EraseType) -> bool {
    matches!(
        (e.size, e.opcode),
        (4096, 0x20) | (32768, 0x52) | (65536, 0xd8)
    )
}

// 5Ah, 24-bit address, eight dummy clocks, then data. Keep CS asserted for
// each complete request, including the dummy byte. Parameter tables can span FIFOs.
fn read_sfdp(wire: &mut impl Wire, address: u32, count: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(count);
    while bytes.len() < count {
        let n = (count - bytes.len()).min(BLOCK);
        let mut words = vec![0; 1 + (n + 1).div_ceil(4)];
        words[0] = command(0x5a, address as usize + bytes.len());
        wire.transfer(&mut words)?;
        bytes.extend(
            words
                .into_iter()
                .skip(1)
                .flat_map(u32::to_le_bytes)
                .skip(1)
                .take(n),
        );
    }
    Ok(bytes)
}

#[derive(Default)]
struct Catalog {
    label: String,
    capacity: Option<u32>,
    erase: Option<EraseType>,
}

#[cfg(feature = "bundled-assets")]
fn catalog(id: [u8; 3]) -> Catalog {
    // The board powers the NOR. Variants may differ in voltage, so report
    // only their common model prefix and never guess the exact suffix.
    let mut matches = crate::spi::matching(id);
    let Some(first) = matches.next() else {
        return Catalog::default();
    };
    let mut model = first.model.as_str();
    let mut capacity = Some(first.capacity);
    // All aliases must explicitly allow the same legacy layout. An alias
    // requiring SFDP cannot be ruled out from the three ID bytes alone.
    let mut erase = first.legacy_erase_3b();
    for chip in matches {
        if chip.capacity != first.capacity {
            capacity = None;
        }
        if chip.legacy_erase_3b() != erase {
            erase = None;
        }
        while !chip.model.starts_with(model) {
            model = &model[..model.char_indices().next_back().unwrap().0];
        }
    }
    Catalog {
        label: format!("{} {model}", first.vendor).trim_end().to_owned(),
        capacity,
        erase,
    }
}

#[cfg(not(feature = "bundled-assets"))]
fn catalog(_: [u8; 3]) -> Catalog {
    Catalog::default()
}

pub(super) fn discover(wire: &mut impl Wire, id: [u8; 3]) -> Result<(String, Option<Geometry>)> {
    let known = catalog(id);
    let name = if known.label.is_empty() {
        "SPI NOR"
    } else {
        &known.label
    };
    let mut label = format!("{name} · JEDEC {:02X} {:02X} {:02X}", id[0], id[1], id[2]);
    let live = spi_sfdp::read(|addr, len| read_sfdp(wire, addr, len))
        .map_err(|e| format!("{label} · SFDP: {e}"))?;
    // Only an absent SFDP signature permits legacy fallback. An unsupported
    // sector map, a malformed table or conflicting densities must stop writes.
    let (capacity, page, erase) = match live {
        Some(table) => {
            if known.capacity.is_some_and(|n| n != table.capacity) {
                return Ok((format!("{label} · SFDP capacity mismatch"), None));
            }
            label.push_str(" · SFDP");
            // program_erase also guards against nonuniform maps and ambiguous
            // addressing. The smallest advertised erase may be a 256 B page.
            let erase = if table.address_bytes == 3 && table.program_erase.is_some() {
                table.erase_types.into_iter().find(supported)
            } else {
                None
            };
            (table.capacity, table.page.unwrap_or(256), erase)
        }
        None => match known.capacity {
            Some(n) => (n, 256, known.erase),
            None => return Ok((format!("{label} · No SFDP or known geometry"), None)),
        },
    };
    if capacity % (1 << 20) == 0 {
        label.push_str(&format!(" · {} MiB", capacity >> 20));
    } else {
        label.push_str(&format!(" · {} KiB", capacity >> 10));
    }
    let Some(erase) = erase.filter(|e| {
        // Never forward arbitrary opcodes from a device-provided table.
        supported(e)
            && (e.size..=WINDOW as u32).contains(&capacity)
            && capacity % e.size == 0
            && page.is_power_of_two()
            && (4..=e.size).contains(&page)
    }) else {
        return Ok((format!("{label} · Unsupported PS QSPI geometry"), None));
    };
    label.push_str(&format!(" · {} KiB/sector", erase.size / 1024));
    Ok((
        label,
        Some(Geometry {
            capacity: capacity as usize,
            page: page as usize,
            sector: erase.size as usize,
            erase: erase.opcode,
        }),
    ))
}
