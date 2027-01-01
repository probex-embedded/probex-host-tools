// SPDX-License-Identifier: BSD-3-Clause

use std::{collections::BTreeSet, sync::Arc};

use probex_core::{JtagFrequencySupport, RiscvCodeFlash};
use probex_proto::TransportType;
use probex_targets::xpi;
use probex_targets::Boards;
use serde::{Deserialize, Serialize};

use super::{device_label, kit, manufacturer_label, manufacturer_select, Language};
use probex_cortex::catalog::{is_cortex_m, Catalog, Device};
use probex_cortex::development_boards;
use probex_devices::zynq;

#[path = "target_picker/ui.rs"]
mod ui;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Catalog { device: usize, bank: Option<usize> },
    Board(String),
    Zynq(zynq::Device),
}

impl Target {
    pub fn riscv_board(&self, catalog: &Catalog, boards: &Boards) -> Option<String> {
        match self {
            Self::Zynq(_) => None,
            Self::Board(name) => Some(name.clone()),
            Self::Catalog { device, .. } => {
                let part = catalog.devices.get(*device)?;
                let flash = RiscvCodeFlash::for_part(&part.name)?;
                boards.board_for(flash.name(), flash.name())
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) enum Link {
    ArmSwd,
    ArmJtag,
    Riscv(TransportType),
}

impl Link {
    pub(crate) fn target_link(
        self,
        ap: u8,
        bypass_ir_bits: u8,
        hart: u32,
    ) -> probex_runtime::TargetLink {
        use probex_runtime::TargetLink;
        match self {
            Self::ArmSwd => TargetLink::ArmSwd { ap },
            Self::ArmJtag => TargetLink::ArmJtag { ap, bypass_ir_bits },
            Self::Riscv(transport) => TargetLink::Riscv { transport, hart },
        }
    }

    pub fn is_arm(self) -> bool {
        matches!(self, Self::ArmSwd | Self::ArmJtag)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ArmSwd => "SWD",
            Self::ArmJtag | Self::Riscv(TransportType::Jtag4Wire) => "JTAG",
            Self::Riscv(TransportType::Cjtag2WireOscan1) => "cJTAG (OScan1)",
            Self::Riscv(TransportType::WchSdi) => "WCH SDI",
            Self::Riscv(TransportType::WchRvswd) => "WCH RVSWD",
            Self::Riscv(TransportType::ArmMemapDmi) => "ARM MEM-AP DMI",
        }
    }

    pub fn is_wch(self) -> bool {
        matches!(
            self,
            Self::Riscv(TransportType::WchSdi | TransportType::WchRvswd)
        )
    }

    pub fn recommended(self, clocks: &[u32]) -> Option<u32> {
        if self.is_wch() {
            probex_core::wch_recommended_hz(self.kind(), clocks)
        } else {
            automatic_clock(clocks)
        }
    }

    // WCH Auto must reach the runtime, which owns retries and mode switching.
    pub fn selected_clock(self, setting: u32, clocks: &[u32]) -> Option<u32> {
        if self.is_wch() {
            self.recommended(clocks)?;
            (setting == 0 || clocks.contains(&setting)).then_some(setting)
        } else {
            kit::selected_clock(setting, clocks)
        }
    }

    fn kind(self) -> u8 {
        match self {
            Self::ArmSwd => 3,
            Self::ArmJtag => 4,
            Self::Riscv(transport) => probex_runtime::kind_byte_of(transport),
        }
    }

    pub fn clocks(self, support: &JtagFrequencySupport) -> &[u32] {
        support.transport_clocks(self.kind())
    }
}

pub(super) fn links_for_device(device: &Device) -> Vec<Link> {
    if !is_cortex_m(&device.core) {
        return Vec::new();
    }
    let mut links = vec![Link::ArmSwd];
    if device.supports_jtag_debug() {
        links.push(Link::ArmJtag);
    }
    links
}

pub(super) fn links_for_board(boards: &Boards, name: &str) -> Vec<Link> {
    boards
        .connection_transports(name)
        .iter()
        .copied()
        .map(Link::Riscv)
        .collect()
}

pub(super) fn clock_choices(clocks: &[u32]) -> impl Iterator<Item = u32> + '_ {
    clocks
        .iter()
        .copied()
        .filter(|hz| (1..=50_000_000).contains(hz))
}

pub(super) fn automatic_clock(clocks: &[u32]) -> Option<u32> {
    clocks
        .iter()
        .copied()
        .filter(|hz| (1..=50_000_000).contains(hz))
        .max()
}

pub(crate) fn clock_label(hz: u32) -> String {
    if hz < 1_000_000 {
        format!("{} kHz", f64::from(hz) / 1_000.)
    } else {
        format!("{} MHz", f64::from(hz) / 1_000_000.)
    }
}

struct Entry {
    target: Target,
    development_board: Option<&'static development_boards::Board>,
    pack_board: Option<usize>,
    core_ap: Option<(String, u8)>,
    arm: bool,
    board: bool,
    vendor: String,
    vendor_alias: Option<&'static str>,
    series: String,
    label: String,
    model: String,
    processor: Option<String>,
    programmable: bool,
    builtin: bool,
    search: String,
}

impl Entry {
    fn architecture(&self) -> &'static str {
        match self.target {
            Target::Zynq(_) => "Cortex-A",
            _ if self.arm => "Cortex-M",
            _ => "RISC-V",
        }
    }

    fn new(
        target: Target,
        arm: bool,
        board: bool,
        vendor: &str,
        series: &str,
        label: String,
    ) -> Self {
        let vendor_alias = (matches!(vendor, "Cypress" | "Infineon" | "Infineon (Cypress)")
            && (label.contains("CY8C6") || series.starts_with("PSoC 6")))
        .then_some("Infineon (Cypress)");
        let search = format!(
            "{} {} {}",
            manufacturer_label(Language::Chinese, vendor_alias.unwrap_or(vendor)),
            series,
            label
        )
        .to_lowercase();
        Self {
            target,
            development_board: None,
            pack_board: None,
            core_ap: None,
            arm,
            board,
            vendor: vendor.into(),
            vendor_alias,
            series: series.into(),
            model: label.clone(),
            label,
            processor: None,
            programmable: true,
            builtin: true,
            search,
        }
    }

    fn processor(mut self, model: String, processor: Option<String>, programmable: bool) -> Self {
        self.model = model;
        self.processor = processor.map(|processor| match processor.as_str() {
            "CM0+" | "Cortex-M0p" if self.vendor_alias.is_some() => "Cortex-M0+".into(),
            "CM4" if self.vendor_alias.is_some() => "Cortex-M4".into(),
            _ => processor,
        });
        self.programmable = programmable;
        self
    }

    fn with_builtin(mut self, builtin: bool) -> Self {
        self.builtin = builtin;
        self
    }

    fn core_label(&self) -> &str {
        self.processor
            .as_deref()
            .unwrap_or(if self.arm { "Cortex-M" } else { "RISC-V" })
    }

    fn group(&self) -> (&str, &str, bool) {
        (self.manufacturer(), &self.model, self.board)
    }

    fn manufacturer(&self) -> &str {
        self.vendor_alias.unwrap_or(&self.vendor)
    }

    fn prefer_builtin_psoc6(&self) -> bool {
        self.vendor == "Infineon (Cypress)"
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Selection {
    vendor: String,
    label: String,
    board: bool,
    arm: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    core_ap: Option<(String, u8)>,
}

impl Selection {
    pub(crate) fn programming_only(&self) -> bool {
        self.vendor == "AMD / Xilinx"
            && !self.board
            && zynq::Device::for_part(&self.label).is_some()
    }

    pub(crate) fn label(&self) -> &str {
        &self.label
    }

    pub(crate) fn workspace_key(&self) -> String {
        serde_json::to_string(self).expect("target selection is JSON serializable")
    }
}

#[derive(Clone, Default)]
pub(crate) struct Picker {
    entries: Arc<Vec<Entry>>,
    architecture: Option<&'static str>,
    board: Option<bool>,
    vendor: Option<String>,
    series: Option<String>,
    search: String,
    model: Option<usize>,
    selected: Option<usize>,
    focus_search: bool,
}

impl Picker {
    pub fn rebuild(&mut self, catalog: &Catalog, boards: &Boards, programming: bool) {
        let previous = self.selection();
        let mut entries = Vec::new();
        for (index, device) in catalog.devices.iter().enumerate() {
            let arm = is_cortex_m(&device.core) || (programming && device.vendor == "External");
            if !arm && !device.core.starts_with("RISC-V") {
                continue;
            }
            let label = device_label(device);
            let processor = device
                .processor
                .clone()
                .or_else(|| Some(device.core.clone()));
            let builtin =
                !device.banks.is_empty() || RiscvCodeFlash::for_part(&device.name).is_some();
            let programmable = builtin || !device.dfp_flash.is_empty();
            entries.push(
                Entry::new(
                    Target::Catalog {
                        device: index,
                        bank: None,
                    },
                    arm,
                    false,
                    &device.vendor,
                    &device.family,
                    label.clone(),
                )
                .processor(device.name.clone(), processor.clone(), programmable)
                .with_builtin(builtin),
            );
            if arm {
                for (board_index, board) in catalog
                    .pack_boards
                    .iter()
                    .enumerate()
                    .filter(|(_, board)| device.matches_pack_board(board))
                {
                    let bank = device.preferred_pack_bank(board);
                    if programming && bank.is_none() {
                        continue;
                    }
                    // Distinct board IDs may share a display name and the very same MCU.
                    // Keep their rows and saved selections separate.
                    let title = if catalog
                        .pack_boards
                        .iter()
                        .any(|b| b.name == board.name && b.id != board.id)
                    {
                        format!("{} [{}]", board.name, board.id)
                    } else {
                        board.name.clone()
                    };
                    let mut entry = Entry::new(
                        Target::Catalog {
                            device: index,
                            bank,
                        },
                        true,
                        true,
                        &device.vendor,
                        &device.family,
                        format!("{title} · {label}"),
                    )
                    .processor(
                        format!("{title} · {}", device.name),
                        processor.clone(),
                        bank.is_some(),
                    );
                    entry.pack_board = Some(board_index);
                    entry.search.push_str(
                        &format!(" {} {}", board.id, board.aliases.join(" ")).to_ascii_lowercase(),
                    );
                    entries.push(entry);
                }
                for board in development_boards::supported()
                    .iter()
                    .filter(|board| board.matches(device))
                {
                    let programming_core = board.programs_on(device);
                    if programming && !programming_core {
                        continue;
                    }
                    let bank = board.preferred_bank(device);
                    if programming_core && device.pack_url.is_none() && bank.is_none() {
                        continue;
                    }
                    if programming
                        && !board.allows_local_pack()
                        && (bank.is_none() || !matches!(device.script, Some(Ok(_))))
                    {
                        continue;
                    }
                    let mut entry = Entry::new(
                        Target::Catalog {
                            device: index,
                            bank,
                        },
                        arm,
                        true,
                        &device.vendor,
                        &device.family,
                        format!("{} · {label}", board.name),
                    )
                    .processor(
                        format!("{} · {}", board.name, board.part),
                        processor.clone(),
                        bank.is_some(),
                    )
                    .with_builtin(bank.is_some());
                    entry.development_board = Some(board);
                    entry.search.push(' ');
                    entry.search.push_str(&board.aliases.to_ascii_lowercase());
                    entries.push(entry);
                }
            }
            if device.vendor == "NXP" {
                continue;
            }
            let mut named_boards = BTreeSet::new();
            for (bank, bank_info) in device.banks.iter().enumerate() {
                let Some(board) = bank_info.board_name() else {
                    continue;
                };
                if catalog.pack_board(board).is_none() && named_boards.insert(board) {
                    entries.push(
                        Entry::new(
                            Target::Catalog {
                                device: index,
                                bank: Some(bank),
                            },
                            arm,
                            true,
                            &device.vendor,
                            &device.family,
                            format!("{board} · {label}"),
                        )
                        .processor(
                            format!("{board} · {}", device.name),
                            processor.clone(),
                            true,
                        ),
                    );
                }
            }
        }
        for name in boards.known() {
            let Ok(identity) = boards.identity(name) else {
                continue;
            };
            let matching_device = catalog
                .devices
                .iter()
                .enumerate()
                .find(|(_, device)| device.name.eq_ignore_ascii_case(&identity.part_number));
            let vendor = if identity.part_number.starts_with("HPM") {
                "HPMicro"
            } else if identity.part_number.starts_with("CH") {
                "WCH"
            } else {
                matching_device.map_or("Other", |(_, device)| device.vendor.as_str())
            };
            let is_board = !name.eq_ignore_ascii_case(&identity.part_number);
            if programming && boards.riscv_code_flash(name).is_some() {
                if let Some((device, part)) = matching_device.filter(|_| is_board) {
                    let label = format!("{name} · {}", identity.part_number);
                    entries.push(
                        Entry::new(
                            Target::Catalog { device, bank: None },
                            false,
                            true,
                            vendor,
                            &identity.family,
                            label.clone(),
                        )
                        .processor(label, Some(part.core.clone()), true),
                    );
                }
                continue;
            }
            if programming && xpi::default_bank(name).is_err() {
                continue;
            }
            let target = Target::Board(name.to_owned());
            if is_board {
                entries.push(Entry::new(
                    target.clone(),
                    false,
                    true,
                    vendor,
                    &identity.family,
                    format!("{name} · {}", identity.part_number),
                ));
            }
            // A programming alias must disclose which board's XPI settings it uses.
            let model = if programming && is_board {
                format!("{} · {name}", identity.part_number)
            } else {
                identity.part_number.clone()
            };
            if !identity.part_number.is_empty()
                && !entries
                    .iter()
                    .any(|e| !e.arm && !e.board && e.model == model && e.vendor == vendor)
            {
                entries.push(
                    Entry::new(
                        target,
                        false,
                        false,
                        vendor,
                        &identity.family,
                        if is_board {
                            format!("{} · {name}", identity.part_number)
                        } else {
                            identity.part_number.clone()
                        },
                    )
                    .processor(model, None, true),
                );
            }
        }
        for entry in entries.iter_mut().filter(|e| e.arm) {
            if let Target::Catalog { device, .. } = entry.target {
                let d = &catalog.devices[device];
                entry.core_ap = Some((d.core.clone(), d.ap));
                entry
                    .search
                    .push_str(&format!(" {} ap{}", d.core.to_ascii_lowercase(), d.ap));
            }
        }
        if programming {
            for &device in zynq::DEVICES {
                let mut entry = Entry::new(
                    Target::Zynq(device),
                    true,
                    false,
                    "AMD / Xilinx",
                    "Zynq-7000",
                    device.name.into(),
                )
                .processor(device.name.into(), Some("Cortex-A9".into()), true);
                entry.search.push_str(" zynq7000 arm cortex-a9 ps qspi");
                entries.push(entry);
            }
        }
        entries.sort_by(|a, b| {
            (
                &a.model,
                !a.prefer_builtin_psoc6(),
                a.development_board.is_some() && !a.programmable,
                &a.label,
            )
                .cmp(&(
                    &b.model,
                    !b.prefer_builtin_psoc6(),
                    b.development_board.is_some() && !b.programmable,
                    &b.label,
                ))
        });
        self.entries = Arc::new(entries);
        self.restore(previous.as_ref());
    }

    pub fn selection(&self) -> Option<Selection> {
        let entry = self.entries.get(self.selected?)?;
        Some(Selection {
            vendor: entry.vendor.clone(),
            label: entry.label.clone(),
            board: entry.board,
            arm: entry.arm,
            core_ap: entry.core_ap.clone(),
        })
    }

    pub fn restore(&mut self, selection: Option<&Selection>) {
        self.selected = selection.and_then(|saved| {
            self.entries.iter().position(|entry| {
                entry.vendor == saved.vendor
                    && entry.board == saved.board
                    && entry.arm == saved.arm
                    && (saved.core_ap.is_none() || entry.core_ap == saved.core_ap)
                    && (entry.label == saved.label
                        || entry.development_board.is_some_and(|board| {
                            let Some((old_board, old_device)) = saved.label.split_once(" · ")
                            else {
                                return false;
                            };
                            board.aliases.split(';').any(|alias| alias == old_board)
                                && entry
                                    .label
                                    .split_once(" · ")
                                    .is_some_and(|(_, device)| device == old_device)
                        }))
            })
        });
        self.model = self.selected;
    }

    pub fn draft(&self) -> Self {
        Self {
            entries: self.entries.clone(),
            model: self.selected,
            selected: self.selected,
            focus_search: true,
            ..Default::default()
        }
    }

    pub fn select_device(&mut self, device: usize) {
        if let Some(index) = self
            .entries
            .iter()
            .position(|e| e.target == (Target::Catalog { device, bank: None }))
        {
            self.select(index);
        }
    }

    pub fn select_board_device(&mut self, board: &development_boards::Board, device: usize) {
        if let Some(index) = self.entries.iter().position(|entry| {
            entry.development_board.is_some_and(|candidate| candidate.name == board.name && candidate.vendor == board.vendor)
                && matches!(entry.target, Target::Catalog { device: selected, .. } if selected == device)
        }) {
            self.select(index);
        }
    }

    fn select(&mut self, index: usize) {
        self.model = Some(index);
        self.selected = Some(index);
    }

    pub fn target(&self) -> Option<&Target> {
        Some(&self.entries[self.selected?].target)
    }

    pub fn pack_board(&self) -> Option<usize> {
        self.entries.get(self.selected?)?.pack_board
    }

    pub fn development_board(&self) -> Option<&'static development_boards::Board> {
        self.entries.get(self.selected?)?.development_board
    }

    pub fn label(&self) -> Option<&str> {
        Some(&self.entries[self.selected?].label)
    }
}

#[cfg(test)]
#[path = "target_picker/tests.rs"]
mod tests;
