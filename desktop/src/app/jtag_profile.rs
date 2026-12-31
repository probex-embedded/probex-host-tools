// SPDX-License-Identifier: BSD-3-Clause
//! Optional hints for four-wire RISC-V JTAG. Unknown parts use discovery.

use super::{Link, Target};
use probex_core::{FlashloaderManifest, Gd32vf103Flash, Gd32vw553Flash};
use probex_cortex::catalog::Catalog;
use probex_proto::TransportType;
use probex_targets::{xpi, Boards};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum JtagProfile {
    Dtm(u32),
    /// (IDCODE, IR width) in TDO to TDI order. The package may be part of a longer chain.
    Chain {
        active: usize,
        taps: &'static [(u32, u8)],
    },
}

impl JtagProfile {
    pub(super) fn expected_idcode(self) -> u32 {
        match self {
            Self::Dtm(id) => id,
            Self::Chain { active, taps } => taps[active].0,
        }
    }

    pub(super) fn matching_layout(
        self,
        chain: &probex_runtime::jtag_chain::JtagChain,
    ) -> Option<Vec<u8>> {
        let Self::Chain { taps, .. } = self else {
            return None;
        };
        if chain
            .taps
            .iter()
            .map(|tap| tap.idcode)
            .ne(taps.iter().map(|tap| tap.0))
        {
            return None;
        }
        let lengths: Vec<_> = taps.iter().map(|tap| tap.1).collect();
        chain.validate_lengths(&lengths).ok()?;
        Some(lengths)
    }
}

pub(super) fn for_target(
    target: &Target,
    catalog: &Catalog,
    boards: &Boards,
) -> Option<JtagProfile> {
    match target {
        Target::Zynq(_) => None, // PS QSPI checks the raw DAP/PL chain itself.
        Target::Catalog { device, .. } => {
            // Use the selected row, never a display label or a family fallback.
            let device = catalog.devices.get(*device)?;
            let core = device.core.trim().to_ascii_uppercase();
            if !core.starts_with("RISC-V") {
                return None;
            }
            if device.vendor.trim().eq_ignore_ascii_case("GigaDevice") {
                return gigadevice(&device.name);
            }
            if device.vendor.trim().eq_ignore_ascii_case("HPMicro") {
                let board = boards.resolve_device(device.name.trim()).ok()?;
                return xpi_profile(board);
            }
            None
        }
        Target::Board(name) => {
            let board = boards.resolve_device(name.trim()).ok()?;
            // WCH code-flash profiles use a chip ID, not a JTAG DTM IDCODE.
            if !boards
                .connection_transports(board)
                .contains(&TransportType::Jtag4Wire)
            {
                return None;
            }
            let identity = boards.identity(board).ok()?;
            gigadevice(&identity.part_number).or_else(|| xpi_profile(board))
        }
    }
}

/// Some catalog parts have a documented JTAG interface but no board or flash profile.
pub(super) fn standalone_links(target: &Target, catalog: &Catalog, boards: &Boards) -> Vec<Link> {
    if matches!(
        for_target(target, catalog, boards),
        Some(JtagProfile::Chain { .. })
    ) {
        vec![Link::Riscv(TransportType::Jtag4Wire)]
    } else {
        Vec::new()
    }
}

fn gigadevice(part: &str) -> Option<JtagProfile> {
    let part = part.trim().to_ascii_uppercase();
    let taps: &'static [(u32, u8)] =
        if part == "GD32VF103" || Gd32vf103Flash::for_part(&part).is_some() {
            &[(Gd32vf103Flash::DTM_IDCODE, 5), (0x7900_07a3, 5)]
        } else if part == "GD32VW553" || Gd32vw553Flash::for_part(&part).is_some() {
            &[(Gd32vw553Flash::DTM_IDCODE, 5), (0x7900_07a3, 5)]
        } else {
            return None;
        };
    // The measured DTM is nearest TDO, followed by the boundary-scan TAP.
    Some(JtagProfile::Chain { active: 0, taps })
}

fn xpi_profile(board: &str) -> Option<JtagProfile> {
    // The loader identifies the DTM but does not specify the whole board chain.
    let manifest = xpi::default_bank(board).ok()?.board_manifest(board).ok()?;
    let idcode = FlashloaderManifest::from_json(&manifest)
        .ok()?
        .expected_idcode;
    (idcode & 1 != 0 && idcode != u32::MAX).then_some(JtagProfile::Dtm(idcode))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_gigadevice_variants_use_the_selected_dtm() {
        let catalog = Catalog::bundled_shared();
        let boards = Boards::bundled();
        for (family, count, idcode) in [
            ("GD32VF103", 14, 0x1000_563d),
            ("GD32VW553", 8, 0x1030_7a6d),
        ] {
            let mut seen = 0;
            for (device, row) in catalog.devices.iter().enumerate() {
                if row.vendor != "GigaDevice" || row.family != family {
                    continue;
                }
                let target = Target::Catalog { device, bank: None };
                let hint = for_target(&target, &catalog, &boards).unwrap();
                assert!(matches!(
                    hint,
                    JtagProfile::Chain {
                        active: 0,
                        taps: [(_, 5), (0x7900_07a3, 5)]
                    }
                ));
                assert_eq!(hint.expected_idcode(), idcode, "{}", row.name);
                seen += 1;
            }
            assert_eq!(seen, count, "{family}");
            assert_eq!(gigadevice(family).unwrap().expected_idcode(), idcode);
        }
    }

    #[test]
    fn same_name_does_not_override_vendor_core_or_part_number() {
        let mut catalog = Catalog::psoc6();
        let boards = Boards::bundled();
        let mut row = catalog.devices[0].clone();
        row.vendor = "gigadevice".into();
        row.name = "gd32vw553kiq7".into();
        catalog.devices.clear();
        catalog.devices.push(row.clone());
        row.core = "risc-v".into();
        catalog.devices.push(row.clone());
        row.vendor = "Other".into();
        catalog.devices.push(row);
        let get = |device| for_target(&Target::Catalog { device, bank: None }, &catalog, &boards);
        assert_eq!(get(0), None);
        assert_eq!(get(1).unwrap().expected_idcode(), 0x1030_7a6d);
        assert_eq!(get(2), None);
        assert_eq!(get(3), None);
        for name in [
            "GD32VW5530",
            "GD32VW553KIQ7X",
            "GD32VF103XYZ",
            "GD32F103CBT6",
        ] {
            assert_eq!(gigadevice(name), None, "{name}");
        }
    }

    #[test]
    fn board_identity_distinguishes_shared_ids_and_non_jtag_targets() {
        let boards = Boards::bundled();
        let catalog = Catalog::empty();
        let board = |name: &str| for_target(&Target::Board(name.into()), &catalog, &boards);
        let gd = board("gd32vf103c-start").unwrap();
        assert_eq!(gd, gigadevice("gd32vf103cbt6").unwrap());
        let hpm = board("hpm5100evk").unwrap();
        assert_eq!(hpm, JtagProfile::Dtm(0x1000_563d));
        // Three different board entries carry this exact part.
        assert_eq!(board("HPM6750xVMx"), None);
        assert_eq!(board("ch32v407vet6"), None);
        assert_eq!(board("GD32VF103C-START-extra"), None);
    }
}
