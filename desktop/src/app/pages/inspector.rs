// SPDX-License-Identifier: BSD-3-Clause

pub(super) mod faults;
mod files;
mod hex;

use super::super::*;
use super::inspector_backend::{
    field_write, register_editable, register_width, value_from, Inspect, MEMORY_LIMIT,
};
use crate::app::async_ops::Operation;
use probex_symbols::{
    elf::ElfImage,
    svd::{ResolvedRegister, SvdDevice},
};

struct LoadedSvd {
    path: String,
    device: Arc<SvdDevice>,
    summary: String,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum InspectorTab {
    #[default]
    Memory,
    Peripherals,
    Faults,
}

#[derive(Default)]
pub(crate) struct Inspector {
    tab: InspectorTab,
    faults: faults::FaultState,
    pub(super) revision: u64,
    file_revision: u64,
    route: Option<Result<probex_runtime::TargetLink, String>>,
    pub(super) last_wch: Option<String>,
    address: String,
    length: u32,
    group: usize,
    base: u32,
    data: Vec<u8>,
    previous: Vec<u8>,
    pub(super) task: Option<u64>,
    elf: Option<Arc<ElfImage>>,
    elf_path: String,
    svd: Option<LoadedSvd>,
    filter: String,
    register: String,
    values: std::collections::BTreeMap<String, u32>,
    fields: std::collections::BTreeMap<String, String>,
    word: String,
    word_address: Option<u32>,
    confirm: Option<(u64, WritePlan)>,
}

pub(super) enum Readout {
    Memory(u32, Vec<u8>),
    Word(u32, Vec<u8>),
    Registers(Vec<(String, u32)>),
    WrittenFields {
        path: String,
        value: u32,
        edits: Vec<(String, u32)>,
    },
    Faults(faults::FaultSnapshot),
}

pub(super) enum WritePlan {
    Word {
        address: u32,
        old: u32,
        new: u32,
    },
    Field {
        device: Arc<SvdDevice>,
        register: ResolvedRegister,
        path: String,
        old: u32,
        edits: Vec<(String, u32)>,
    },
}

impl WritePlan {
    pub(super) fn is_register(&self) -> bool {
        matches!(self, Self::Field { .. })
    }

    pub(super) fn region(&self) -> (u32, usize) {
        match self {
            Self::Word { address, .. } => (*address, 4),
            Self::Field { register, .. } => {
                (register.address as u32, usize::from(register.size_bits / 8))
            }
        }
    }

    pub(super) fn before(&self) -> u32 {
        match self {
            Self::Word { old, .. } | Self::Field { old, .. } => *old,
        }
    }

    pub(super) fn compute(&self) -> Result<u32, String> {
        match self {
            Self::Word { new, .. } => Ok(*new),
            Self::Field {
                device,
                register,
                old,
                edits,
                ..
            } => field_write(device, register, *old, edits),
        }
    }

    fn register_path(&self) -> Option<&str> {
        match self {
            Self::Field { path, .. } => Some(path),
            _ => None,
        }
    }
}

impl Inspector {
    fn has_field_edits(&self) -> bool {
        self.fields.values().any(|value| !value.trim().is_empty())
    }

    fn pending_edits(&self) -> Result<Vec<(String, u32)>, String> {
        self.fields
            .iter()
            .filter(|(_, value)| !value.trim().is_empty())
            .map(|(name, value)| number(value).map(|raw| (name.clone(), raw)))
            .collect()
    }

    fn loaded_svd(&self, path: &str) -> Option<&LoadedSvd> {
        self.svd.as_ref().filter(|loaded| loaded.path == path)
    }

    pub(crate) fn svd_summary(&self, path: &str) -> Option<&str> {
        self.loaded_svd(path).map(|loaded| loaded.summary.as_str())
    }

    #[cfg(test)]
    pub(crate) fn test_register_is_loaded(&self, path: &str) -> bool {
        self.svd
            .as_ref()
            .is_some_and(|loaded| loaded.device.resolve_register(path).is_ok())
    }

    #[cfg(test)]
    pub(crate) fn test_select_register(&mut self, path: &str, value: u32) {
        self.tab = InspectorTab::Peripherals;
        self.register = path.to_owned();
        self.values.insert(path.to_owned(), value);
    }

    #[cfg(test)]
    pub(crate) fn test_show_faults(&mut self, snapshot: faults::FaultSnapshot) {
        self.tab = InspectorTab::Faults;
        self.faults.apply_live(snapshot);
    }

    pub(crate) fn show_peripherals(&mut self) {
        self.tab = InspectorTab::Peripherals;
    }

    pub(crate) fn has_confirmation(&self) -> bool {
        self.confirm.is_some()
    }

    pub(crate) fn clear_target(&mut self) {
        self.file_revision = self.file_revision.wrapping_add(1);
        self.clear_readings();
        self.elf = None;
        self.elf_path.clear();
        self.svd = None;
    }

    pub(crate) fn clear_readings(&mut self) {
        self.last_wch = None;
        self.data.clear();
        self.previous.clear();
        self.word_address = None;
        self.faults.clear_live();
        self.clear_registers();
    }

    fn clear_registers(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.values.clear();
        self.fields.clear();
        self.register.clear();
        self.confirm = None;
    }

    pub(super) fn apply_completed(
        &mut self,
        current: bool,
        result: Result<(Readout, Result<(), String>), String>,
    ) -> Result<(), String> {
        if current && result.is_err() {
            // A failed read invalidates live values, but preserve uncommitted field edits.
            self.data.clear();
            self.previous.clear();
            self.word_address = None;
            self.values.clear();
            self.faults.clear_live();
            self.confirm = None;
        }
        let (readout, release) = result?;
        if current {
            self.apply(readout);
        }
        release
    }

    fn apply(&mut self, result: Readout) {
        match result {
            Readout::Memory(address, data) => {
                self.previous = if address == self.base {
                    std::mem::replace(&mut self.data, data)
                } else {
                    self.base = address;
                    self.data = data;
                    Vec::new()
                };
                self.word_address = None;
            }
            Readout::Word(address, word) => {
                if let Some(offset) = address.checked_sub(self.base).map(|offset| offset as usize) {
                    if self.data.get(offset..offset + word.len()).is_some() {
                        self.previous.clone_from(&self.data);
                        self.data[offset..offset + word.len()].copy_from_slice(&word);
                    }
                }
                self.word_address = None;
            }
            Readout::Registers(entries) => self.values.extend(entries),
            Readout::WrittenFields { path, value, edits } => {
                // A fresh read must not discard pending edits. Retire only the writes
                // confirmed by this readback, preserving any edits made in flight.
                if self.register == path {
                    for (name, submitted) in edits {
                        if self.fields.get(&name).and_then(|v| number(v).ok()) == Some(submitted) {
                            self.fields.remove(&name);
                        }
                    }
                }
                self.values.insert(path, value);
            }
            Readout::Faults(snapshot) => self.faults.apply_live(snapshot),
        }
    }
}

impl App {
    pub(crate) fn inspector(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        kit::page_header(
            ui,
            l.t("Inspector", "在线检视"),
            l.t(
                "Inspect live memory, decode SVD peripherals and diagnose core faults.",
                "在线检视内存、解码 SVD 外设寄存器并进行内核故障速查。",
            ),
            |ui| {
                kit::segmented(
                    ui,
                    &mut self.inspector.tab,
                    &[
                        (InspectorTab::Memory, l.t("Memory", "内存")),
                        (
                            InspectorTab::Peripherals,
                            l.t("Peripherals (SVD)", "外设 (SVD)"),
                        ),
                        (InspectorTab::Faults, l.t("Faults", "故障速查")),
                    ],
                );
                if let Some(id) = self.inspector.task {
                    ui.spinner();
                    if ui.button(l.t("Cancel", "取消")).clicked() {
                        self.cancel_probe_task(id);
                    }
                }
            },
        );
        if self.gdb_target.target().is_some() {
            kit::card(ui, "", |ui| {
                ui.add_enabled_ui(!self.busy(), |ui| {
                    self.debug_link_bar(ui, l);
                    if let Some(actual) = &self.inspector.last_wch {
                        ui.label(format!("{} {actual}", l.t("Last connection", "上次连接")));
                    }
                });
            });
        }
        let route = self.inspector_route();
        if route != self.inspector.route {
            self.inspector.clear_readings();
            self.inspector.route = route;
        }
        match self.inspector.tab {
            InspectorTab::Peripherals => self.svd_panel(ui),
            InspectorTab::Memory => self.hex_panel(ui),
            InspectorTab::Faults => self.faults_panel(ui),
        }
    }

    fn inspector_idle(&self) -> bool {
        !self.pending
            && !self.busy()
            && !self.async_ops.in_flight(Operation::InspectorSymbol)
            && self.inspector.task.is_none()
            && self.hardware.is_some()
            && self.gdb_connection().is_some()
    }

    fn inspector_may_write(&self) -> bool {
        self.inspector_idle() && (!self.runtime.is_daemon() || self.mission.approvals_allowed())
    }

    fn svd_panel(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let idle = self.inspector_idle();
        let allow_write = self.inspector_may_write();
        let narrow_reads = self.gdb_link.is_some_and(|link| !link.is_arm());
        let readable = |reg: &ResolvedRegister| {
            register_width(reg).is_ok() && (reg.size_bits == 32 || narrow_reads)
        };
        if file_field(
            ui,
            l,
            l.t("SVD file", "SVD 文件"),
            &mut self.svd,
            ".svd / .xml",
            &["svd", "xml"],
        ) || (!self.async_ops.in_flight(Operation::InspectorSvd)
            && self.inspector.loaded_svd(&self.svd).is_none()
            && !self.svd.trim().is_empty()
            && ui.button(l.t("Load SVD", "载入 SVD")).clicked())
        {
            self.load_inspector_svd(PathBuf::from(self.svd.trim()));
        }
        if self.async_ops.in_flight(Operation::InspectorSvd) {
            ui.spinner();
        }
        let Some(loaded) = self.inspector.loaded_svd(&self.svd) else {
            return;
        };
        let device = Arc::clone(&loaded.device);
        ui.add(
            kit::input(&mut self.inspector.filter, 200.)
                .hint_text(l.t("Filter registers", "筛选寄存器")),
        );
        let filter = self.inspector.filter.to_ascii_lowercase();
        let mut read = None;
        egui::ScrollArea::vertical()
            .id_salt("svd-tree")
            .max_height(185.)
            .show(ui, |ui| {
                for (name, peripheral) in &device.peripherals {
                    let registers = peripheral
                        .registers
                        .keys()
                        .filter(|key| {
                            format!("{name}.{key}")
                                .to_ascii_lowercase()
                                .contains(&filter)
                        })
                        .collect::<Vec<_>>();
                    if registers.is_empty() {
                        continue;
                    }
                    egui::CollapsingHeader::new(name)
                        .default_open(!filter.is_empty())
                        .show(ui, |ui| {
                            if ui
                                .add_enabled(
                                    idle,
                                    egui::Button::new(l.t("Read peripheral", "读取外设")),
                                )
                                .clicked()
                            {
                                let readable = peripheral
                                    .registers
                                    .keys()
                                    .filter_map(|reg| {
                                        let path = format!("{name}.{reg}");
                                        let r = device.resolve_register(&path).ok()?;
                                        Some((path, r))
                                    })
                                    .filter(|(_, register)| readable(register))
                                    .collect::<Vec<_>>();
                                if !readable.is_empty() {
                                    read = Some(readable);
                                }
                            }
                            for key in registers {
                                let path = format!("{name}.{key}");
                                if ui
                                    .selectable_label(path == self.inspector.register, key.as_str())
                                    .clicked()
                                {
                                    self.inspector.register = path;
                                    self.inspector.fields.clear();
                                }
                            }
                        });
                }
            });
        if let Ok(register) = device.resolve_register(&self.inspector.register) {
            ui.horizontal(|ui| {
                ui.monospace(format!(
                    "{} · {:#010X}",
                    self.inspector.register, register.address
                ));
                if ui
                    .add_enabled(
                        idle && readable(&register),
                        egui::Button::new(l.t("Read register", "读取寄存器")),
                    )
                    .clicked()
                {
                    read = Some(vec![(self.inspector.register.clone(), register.clone())]);
                }
            });
            if let Some(&old) = self.inspector.values.get(&self.inspector.register) {
                self.svd_fields(ui, &device, &register, old);
                if ui
                    .add_enabled(
                        allow_write && self.inspector.has_field_edits(),
                        egui::Button::new(l.t("Review write…", "复核写入…")),
                    )
                    .clicked()
                {
                    let result = self.inspector.pending_edits().and_then(|edits| {
                        u32::try_from(register.address).map_err(format_error)?;
                        field_write(&device, &register, old, &edits)?;
                        Ok(WritePlan::Field {
                            device,
                            register,
                            path: self.inspector.register.clone(),
                            old,
                            edits,
                        })
                    });
                    match result {
                        Ok(plan) => self.inspector.confirm = Some((self.inspector.revision, plan)),
                        Err(error) => self.error = Some(error),
                    }
                }
            }
        }
        if let Some(registers) = read {
            self.inspect_request(Inspect::Registers(registers));
        }
    }

    fn svd_fields(
        &mut self,
        ui: &mut egui::Ui,
        device: &SvdDevice,
        register: &ResolvedRegister,
        old: u32,
    ) {
        let l = self.prefs.language;
        let editable = register_editable(register);
        egui::ScrollArea::horizontal()
            .id_salt("svd-fields-x")
            .show(ui, |ui| {
                egui::Grid::new("svd-fields").striped(true).show(ui, |ui| {
                    for header in [
                        l.t("Bits", "位段"),
                        l.t("Field", "字段"),
                        l.t("Access", "访问"),
                        l.t("Value", "当前值"),
                        l.t("Meaning", "枚举"),
                        l.t("Write value", "写入值"),
                    ] {
                        ui.strong(header);
                    }
                    ui.end_row();
                    for row in device.decode_value(register, old) {
                        let field = register
                            .fields
                            .iter()
                            .find(|field| field.name == row.name)
                            .unwrap();
                        ui.monospace(format!(
                            "[{}:{}]",
                            u16::from(row.lsb) + u16::from(row.width) - 1,
                            row.lsb
                        ));
                        ui.label(&row.name)
                            .on_hover_text(row.description.as_deref().unwrap_or_default());
                        ui.monospace(field_access_label(field));
                        ui.monospace(format!("{:#X} · {:#b}", row.raw, row.raw));
                        if let Some(name) = row.enum_name {
                            ui.label(name);
                        } else {
                            ui.label("");
                        }
                        if editable && field.access.writable() {
                            let mut edit = self
                                .inspector
                                .fields
                                .get(&row.name)
                                .cloned()
                                .unwrap_or_default();
                            if ui
                                .add(kit::input(&mut edit, 78.).hint_text("0x…"))
                                .changed()
                            {
                                self.inspector.fields.insert(row.name, edit);
                            }
                        } else {
                            ui.label("—");
                        }
                        ui.end_row();
                    }
                });
            });
    }

    pub(crate) fn inspector_confirmation(&mut self, ctx: &egui::Context) {
        let Some((revision, plan)) = &self.inspector.confirm else {
            return;
        };
        let l = self.prefs.language;
        let mut write = false;
        let allow = *revision == self.inspector.revision && self.inspector_may_write();
        let response = kit::window_modal(ctx, "inspector-write").show(ctx, |ui| {
            ui.heading(l.t("Write target value?", "将值写入目标？"));
            let (address, size) = plan.region();
            ui.monospace(format!("{} · {address:#010x}", self.selected));
            if let Some(path) = plan.register_path() {
                ui.label(path);
            }
            let before = plan.before();
            if let Ok(after) = plan.compute() {
                ui.monospace(format!(
                    "{before:#0width$b} → {after:#0width$b}",
                    width = size * 8 + 2
                ));
                ui.monospace(format!("{before:#X} → {after:#X}"));
                write = ui
                    .add_enabled(
                        allow,
                        kit::danger_button(ui, l.t("Confirm write", "确认写入")),
                    )
                    .clicked();
            }
            ui.button(l.t("Cancel", "取消")).clicked()
        });
        if write {
            if let Some((_, plan)) = self.inspector.confirm.take() {
                self.inspect_request(Inspect::Write(plan));
            }
        } else if response.inner || response.should_close() {
            self.inspector.confirm = None;
        }
    }
}

fn field_access_label(field: &probex_symbols::svd::FieldDef) -> &'static str {
    use probex_symbols::svd::{FieldAccess as Access, ModifiedWriteValues as Write};
    match (field.access, field.modified_write_values) {
        (Access::ReadOnly, _) => "RO",
        (_, Write::OneToClear) => "W1C",
        (_, Write::ZeroToClear) => "W0C",
        (_, Write::OneToSet) => "W1S",
        (_, Write::ZeroToSet) => "W0S",
        (_, Write::OneToToggle) => "W1T",
        (_, Write::ZeroToToggle) => "W0T",
        (Access::WriteOnly, _) => "WO",
        (Access::WriteOnce | Access::ReadWriteOnce, _) => "Once",
        _ => "RW",
    }
}

#[cfg(test)]
mod tests;
