// SPDX-License-Identifier: BSD-3-Clause

use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        mpsc::{Receiver, Sender},
        Arc,
    },
    time::Instant,
};

use eframe::egui;
use probex_core::{
    ElectricalCapabilities, ElectricalStatus, FirmwareBuildInfo, JtagFrequencySupport, ProbeInfo,
    RiscvCodeFlash, VoltagePreset,
};
use probex_cortex::{catalog::Catalog, flm::Loader, number, programmer, Range};
use probex_gdbserver::{
    boards::Boards,
    script::Script,
    server::{Event, Server},
};
use probex_proto::{BrokerEvent, TransportType};

use super::Link;
use super::{helpers::*, pinout, target_picker::Picker};
pub(crate) use crate::shared::{
    prefs::{Language, Theme},
    transfer_ui::{Transfer, TransferKind},
};
use crate::ui_kit as kit;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Page {
    MissionControl,
    View,
    Inspector,
    Debugger,
    Programmer,
    DfpPacks,
    Gdb,
    Rtt,
    Settings,
    Help,
    About,
}

impl Page {
    pub(crate) fn icon(self) -> kit::icons::Icon {
        use kit::icons::Icon;
        match self {
            Self::MissionControl => Icon::AiControl,
            Self::View => Icon::LiveView,
            Self::Inspector => Icon::Inspector,
            Self::Debugger => Icon::Probe,
            Self::Programmer => Icon::Programmer,
            Self::DfpPacks => Icon::DfpPacks,
            Self::Gdb => Icon::Gdb,
            Self::Rtt => Icon::Console,
            Self::Settings => Icon::Settings,
            Self::Help => Icon::Help,
            Self::About => Icon::About,
        }
    }

    pub(crate) fn title(self, l: Language) -> &'static str {
        match self {
            Self::MissionControl => l.t("AI Control", "AI 控制中心"),
            Self::View => l.t("Live View", "实时视图"),
            Self::Inspector => l.t("Inspector", "在线检视"),
            Self::Debugger => l.t("Debugger", "调试器"),
            Self::Programmer => l.t("Programmer", "烧录器"),
            Self::DfpPacks => l.t("DFP Packs", "DFP 设备包"),
            Self::Gdb => l.t("GDB Server", "GDB 服务器"),
            Self::Rtt => l.t("Consoles", "控制台"),
            Self::Settings => l.t("Settings", "设置"),
            Self::Help => l.t("Help", "帮助"),
            Self::About => l.t("About", "关于"),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ProgrammerMode {
    Cortex,
    Hpm,
    Zynq,
}

impl ProgrammerMode {
    pub(crate) fn programming_only(self) -> bool {
        matches!(self, Self::Zynq)
    }
}

pub(crate) struct Hardware {
    pub(crate) version: String,
    pub(crate) build: Option<FirmwareBuildInfo>,
    pub(crate) support: JtagFrequencySupport,
    pub(crate) native_debug: Option<probex_proto::NativeDebugCapabilities>,
    pub(crate) electrical: Option<ElectricalCapabilities>,
    pub(crate) voltage: Option<ElectricalStatus>,
    pub(crate) led_brightness: Option<LedBrightness>,
    pub(crate) led_state: Option<probex_core::StatusLedState>,
    pub(crate) spi: Option<probex_devices::spi::Capabilities>,
    pub(crate) tunnels: Vec<(u8, u8, u8)>,
    pub(crate) status: Option<probex_core::TransportStatus>,
}

impl Hardware {
    pub(crate) fn pinout(&self) -> pinout::Capabilities<'_> {
        pinout::Capabilities {
            build: self.build.as_ref(),
            support: &self.support,
            spi: self.spi,
            tunnels: &self.tunnels,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct LedBrightness {
    pub(crate) current: u8,
    pub(crate) requested: u8,
}

pub(crate) enum Message {
    Jtag(Box<super::jtag_dialog::JtagDialog>),
    Debuggers(Result<Vec<ProbeInfo>, String>),
    Hardware(u64, String, Result<Box<Hardware>, String>),
    LedBrightness(String, Result<u8, String>),
    Progress(programmer::Progress),
    TransferBytes(usize),
    ProgramDone(Result<(), String>),
    Gdb(Event),
    GdbStarted(u64, Arc<Server>),
    TaskProgress(u64, programmer::Progress),
    GdbDone(Result<(), String>),
    McpDone(Result<crate::mcp::Catalog, String>),
    CortexIdentified(egui::Id, u64, Result<String, String>),
    Broker(u64, BrokerEvent),
    Async(super::async_ops::AsyncResult),
    PreferencesFailed(String),
    Watch(super::pages::live_view_setup::WatchEvent),
    CortexLoader(u64, Result<Box<Loader>, String>),
}

#[derive(Clone, Default)]
pub(crate) struct CortexForm {
    pub(crate) trustzone_disabled: bool,
    pub(crate) source: String,
    pub(crate) catalog: Option<Arc<Catalog>>,
    pub(crate) device: usize,
    pub(crate) bank: usize,
    pub(crate) dfp_sequence: Option<usize>,
    pub(crate) auto_banks: bool,
    pub(crate) pack_board: Option<usize>,
    pub(crate) loader: Option<Loader>,
    pub(crate) firmware: String,
    pub(crate) address: String,
    pub(crate) ram_start: String,
    pub(crate) ram_size: String,
    pub(crate) ap: u8,
    pub(crate) clock_hz: u32,
    pub(crate) jtag: bool,
    pub(crate) bypass_ir_bits: u8,
    pub(crate) cpu_hz: String,
    pub(crate) stack: u32,
    pub(crate) script_path: String,
    pub(crate) dfp_override: Option<String>,
    pub(crate) script_alternates: Vec<&'static probex_cortex::catalog::Device>,
    pub(crate) script_alternate: Option<usize>,
    pub(crate) dfp_support: String,
    pub(crate) swd_targets: String,
    pub(crate) jtag_ir: String,
    pub(crate) prepared: Option<String>,
}

impl CortexForm {
    pub(crate) fn security_state(&self) -> Option<programmer::CortexSecurityState> {
        self.trustzone_disabled
            .then_some(programmer::CortexSecurityState::Disabled)
    }

    pub(crate) fn sequence_flash(&self) -> Option<&probex_cortex::catalog::DfpFlashRegion> {
        self.catalog
            .as_ref()?
            .devices
            .get(self.device)?
            .dfp_flash
            .get(self.dfp_sequence?)
    }

    pub(crate) fn select_sequence(&mut self, index: usize) {
        // The previous FLM can carry a fixed memory AP that must not leak into DFP erase.
        self.loader = None;
        self.auto_banks = false;
        self.dfp_sequence = Some(index);
        if let Some(region) = self.sequence_flash() {
            self.address = format!("{:#010x}", region.region.start);
        }
        self.prepared = None;
    }

    pub(crate) fn dfp_inputs(
        &self,
        device: &probex_cortex::catalog::Device,
        flash_algorithms: Option<(&Catalog, Option<&probex_cortex::development_boards::Board>)>,
    ) -> Result<programmer::DfpInputs, String> {
        let selected_path = |value: &str| {
            let value = value.trim();
            (!value.is_empty())
                .then(|| PathBuf::from(value))
                .and_then(|path| path.canonicalize().ok())
        };
        let mut swd_targets = std::collections::BTreeMap::new();
        if !self.jtag {
            for item in self
                .swd_targets
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
            {
                let (port, value) = item
                    .split_once('=')
                    .ok_or("Use port=TARGETSEL for SWD targets")?;
                let port = number(port)?;
                let targetsel = number(value)?;
                if targetsel & 1 == 0 || swd_targets.insert(port, targetsel).is_some() {
                    return Err("SWD TARGETSEL entries need unique ports and bit 0 set".into());
                }
            }
        }
        let mut jtag_ir = Vec::new();
        if self.jtag {
            for item in self
                .jtag_ir
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
            {
                let width = u8::try_from(number(item)?).map_err(format_error)?;
                jtag_ir.push(width);
            }
            if jtag_ir.len() > 16
                || jtag_ir.contains(&0)
                || jtag_ir.iter().map(|&bits| u32::from(bits)).sum::<u32>() > 64
            {
                return Err("JTAG chain supports up to 16 TAPs and 64 IR bits".into());
            }
        }
        let mut algorithms = Vec::new();
        if let Some((catalog, board)) = flash_algorithms {
            for bank in device
                .banks
                .iter()
                .filter(|bank| board.is_none_or(|board| board.allows(bank)))
            {
                if let Some(path) = bank.algorithm_path() {
                    if let Ok(loader) = catalog.loader(bank) {
                        let path = path.replace('\\', "/").to_ascii_lowercase();
                        if !algorithms.iter().any(|(stored, _)| stored == &path) {
                            algorithms.push((path, loader));
                        }
                    }
                }
            }
        }
        let support = if self.dfp_support.trim().is_empty() {
            None
        } else {
            let path = Path::new(self.dfp_support.trim())
                .canonicalize()
                .map_err(|e| format!("DFP support folder: {e}"))?;
            if !path.is_dir() {
                return Err("DFP support folder must be a directory".into());
            }
            Some(path)
        };
        Ok(programmer::DfpInputs {
            query_timeout: Default::default(),
            device: device.name.clone(),
            support,
            image: selected_path(&self.firmware),
            swd_targets,
            jtag_ir,
            algorithms,
        })
    }

    pub(crate) fn link(&self) -> programmer::ArmLink {
        if self.jtag {
            programmer::ArmLink::Jtag {
                bypass_ir_bits: self.bypass_ir_bits,
            }
        } else {
            programmer::ArmLink::Swd
        }
    }

    pub(crate) fn match_clock(&mut self, support: &JtagFrequencySupport) {
        let clocks = if self.jtag {
            &support.arm_jtag
        } else {
            &support.arm_swd
        };
        if clocks
            .as_ref()
            .is_some_and(|arm| !arm.frequencies_hz.contains(&self.clock_hz))
        {
            self.clock_hz = 0;
        }
    }

    pub(crate) fn supports_jtag(&self) -> bool {
        self.catalog
            .as_ref()
            .and_then(|catalog| catalog.devices.get(self.device))
            .is_none_or(|device| device.supports_jtag_debug())
    }

    pub(crate) fn check_jtag_supported(&self) -> Result<(), String> {
        if self.jtag && !self.supports_jtag() {
            let name = self
                .catalog
                .as_ref()
                .and_then(|catalog| catalog.devices.get(self.device))
                .map_or("Selected target", |device| device.name.as_str());
            return Err(format!("{name} supports SWD debugging only"));
        }
        Ok(())
    }

    pub(crate) fn transport_control(
        &mut self,
        ui: &mut egui::Ui,
        l: Language,
        support: Option<&JtagFrequencySupport>,
    ) {
        let was_jtag = self.jtag;
        let supports_jtag = self.supports_jtag();
        if !supports_jtag {
            self.jtag = false;
        }
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.jtag, false, "SWD");
            let jtag = ui
                .add_enabled_ui(supports_jtag, |ui| {
                    ui.selectable_value(&mut self.jtag, true, "JTAG")
                })
                .inner;
            if !supports_jtag {
                jtag.on_disabled_hover_text(l.t(
                    "This target supports SWD debugging only.",
                    "此目标仅支持 SWD 调试。",
                ));
            }
        });
        if let Some(support) = support.filter(|_| was_jtag != self.jtag) {
            self.match_clock(support);
        }
    }

    pub(crate) fn code_flash(&self) -> Option<RiscvCodeFlash> {
        let device = self.catalog.as_ref()?.devices.get(self.device)?;
        RiscvCodeFlash::for_part(&device.name)
    }

    pub(crate) fn metadata_only(&self) -> bool {
        self.code_flash().is_none()
            && self.catalog.as_ref().is_some_and(|catalog| {
                let device = &catalog.devices[self.device];
                device.banks.is_empty() && !probex_cortex::catalog::is_cortex_m(&device.core)
            })
    }

    pub(crate) fn select(
        &mut self,
        device: usize,
        bank: Option<usize>,
    ) -> Result<Option<probex_cortex::catalog::Bank>, String> {
        if self.device != device {
            self.script_path.clear();
            self.dfp_override = None;
            self.script_alternate = None;
        }
        self.device = device;
        self.bank = bank.unwrap_or(0);
        self.auto_banks = false;
        self.dfp_sequence = None;
        self.prepared = None;
        self.loader = None;
        let catalog = self.catalog.as_ref().ok_or("Load a device catalog first")?;
        let d = catalog
            .devices
            .get(device)
            .ok_or("Select a Cortex-M device")?;
        self.script_alternates = d.bundled_script_alternates();
        if !d.supports_jtag_debug() {
            self.jtag = false;
        }
        self.cpu_hz = d.clock_hz.unwrap_or(0).to_string();
        self.ap = self
            .script_alternate
            .and_then(|index| self.script_alternates.get(index))
            .map_or(d.ap, |profile| profile.ap);
        let Some(b) = d.banks.get(self.bank) else {
            self.address = self
                .code_flash()
                .map(|_| format!("{:#010x}", RiscvCodeFlash::BASE))
                .unwrap_or_default();
            if let Some(ram) = d.ram_regions.first().filter(|_| !d.dfp_flash.is_empty()) {
                self.ram_start = format!("{:#010x}", ram.start);
                self.ram_size = format!("{:#x}", ram.size);
            } else {
                self.ram_start.clear();
                self.ram_size.clear();
            }
            if !d.dfp_flash.is_empty() {
                self.select_sequence(0);
            }
            return Ok(None);
        };
        self.address = format!("{:#010x}", b.start);
        self.ram_start = b
            .ram
            .map_or(String::new(), |value| format!("{:#010x}", value.start));
        self.ram_size = b
            .ram
            .map_or(String::new(), |value| format!("{:#x}", value.size));
        if bank.is_none() && b.board_profile.is_some() {
            self.address.clear();
            return Ok(None);
        }
        Ok(Some(b.clone()))
    }

    pub(crate) fn settings(&self, debugger: String) -> Result<programmer::Settings, String> {
        self.check_jtag_supported()?;
        let catalog = self
            .catalog
            .as_ref()
            .ok_or("Load a Cortex-M device definition")?;
        let device = &catalog.devices[self.device];
        let core = device.core.clone();
        Ok(programmer::Settings {
            security_state: self.security_state(),
            debugger,
            core,
            clock_hz: self.clock_hz,
            link: self.link(),
            cpu_hz: number(&self.cpu_hz)?,
            ap: self.ap,
            ram: if self.ram_start.trim().is_empty() && self.ram_size.trim().is_empty() {
                None
            } else {
                Some(Range::new(
                    number(&self.ram_start)?,
                    number(&self.ram_size)?,
                )?)
            },
            stack_bytes: self.stack,
            script: self.target_script()?,
            dfp_inputs: self
                .dfp_inputs(device, self.dfp_sequence.map(|_| (catalog.as_ref(), None)))?,
        })
    }

    pub(crate) fn target_script(&self) -> Result<Option<Script>, String> {
        if !self.script_path.trim().is_empty() {
            return Script::load(Path::new(self.script_path.trim())).map(Some);
        }
        if let Some(source) = &self.dfp_override {
            return Script::parse(source).map(Some);
        }
        if let Some(profile) = self
            .script_alternate
            .and_then(|index| self.script_alternates.get(index))
        {
            return profile.default_script();
        }
        let catalog = self.catalog.as_ref().ok_or("Select a Cortex-M device")?;
        catalog.devices[self.device].default_script()
    }
}

pub(crate) struct App {
    pub(super) flash_owners: super::flash_owner::FlashOwners,
    pub(crate) file_watch: super::file_watch::FileWatch,
    pub(crate) inspector: super::pages::inspector::Inspector,
    pub(crate) commands: super::command_palette::Palette,
    pub(crate) page: Page,
    pub(crate) window_display: Option<(egui::Vec2, f32)>,
    pub(crate) target_dialog: Option<(Page, Picker)>,
    pub(crate) prefs: super::persistence::Preferences,
    pub(crate) prefs_writer: super::persistence::PreferenceWriter,
    pub(crate) next_workspace_save: Instant,
    pub(crate) cjk: bool,
    pub(crate) devices: Vec<ProbeInfo>,
    pub(crate) tcp_mode: bool,
    pub(crate) last_usb: String,
    pub(crate) lan: super::tcp::lan::Lan,
    pub(crate) tcp_address: String,
    pub(crate) focus_tcp: bool,
    pub(crate) selected: String,
    pub(crate) hardware: Option<Hardware>,
    pub(crate) hardware_cache: BTreeMap<String, Hardware>,
    pub(crate) probe_selection_revision: u64,
    pub(super) pinout: Option<pinout::Mode>,
    pub(crate) pending: bool,
    pub(crate) shutting_down: bool,
    pub(crate) led_write_pending: bool,
    pub(crate) runtime: probex_runtime::RuntimeClient,
    pub(crate) async_ops: super::async_ops::AsyncOps,
    pub(crate) _daemon_session: crate::daemon_control::DaemonSession,
    pub(crate) mission: crate::mission_control::MissionControlState,
    pub(crate) discovery_task: Option<super::discovery::DiscoveryScan>,
    pub(crate) next_discovery: Instant,
    pub(crate) rediscover_at: Option<Instant>,
    pub(crate) inspection_task: Option<u64>,
    pub(crate) led_task: Option<u64>,
    pub(crate) gdb_task: Option<u64>,
    pub(crate) rtt_task: Option<u64>,
    #[cfg(feature = "embedded-mcp-http")]
    pub(crate) embedded_mcp: Option<crate::embedded_mcp::EmbeddedMcp>,
    pub(crate) preset: VoltagePreset,
    pub(crate) next_vtref: Instant,
    pub(crate) usb_diagnostics: Option<(String, probex_proto::UsbDiagnostics)>,
    pub(crate) bootloader_confirmation: Option<String>,
    pub(crate) direct_watch: super::pages::live_view_setup::DirectWatch,
    pub(crate) target_actions: super::pages::target_actions::TargetActions,
    pub(crate) workbench: super::pages::programmer_inspect::ProgrammerWorkbench,
    pub(crate) dfp_inspector: super::pages::dfp_packs::DfpInspectorState,
    pub(crate) voltage_confirmation: Option<(String, VoltagePreset)>,
    pub(crate) error: Option<String>,
    pub(crate) note: String,
    pub(crate) toast: Option<(String, Instant)>,
    pub(crate) gdb_event_filter: String,
    pub(crate) cortex: CortexForm,
    pub(crate) loader_generation: u64,
    pub(crate) loader_pending: bool,
    pub(crate) program_mode: ProgrammerMode,
    pub(crate) program_target: Picker,
    pub(crate) zynq: super::pages::zynq::ZynqForm,
    pub(crate) hpm_board: String,
    pub(crate) hpm_hart: u32,
    pub(crate) hpm_clock: u32,
    pub(crate) hpm_image: String,
    pub(crate) hpm_address: String,
    pub(crate) hpm_params: Option<[String; 5]>,
    pub(crate) transfer: Option<Transfer>,
    pub(crate) jtag_queries: VecDeque<super::jtag_dialog::JtagDialog>,
    pub(crate) jtag_result: Option<(egui::Id, Result<String, String>)>,
    pub(crate) dfp_queries: VecDeque<(Option<u64>, programmer::DfpQuery, String)>,
    pub(crate) tx: Sender<Message>,
    pub(crate) rx: Receiver<Message>,
    pub(crate) boards: Boards,
    pub(crate) gdb_target: Picker,
    pub(crate) gdb: Option<Arc<Server>>,
    pub(crate) gdb_port: u16,
    pub(crate) gdb_hart: Option<u32>,
    pub(crate) gdb_dual_attach: bool,
    pub(crate) gdb_hz: u32,
    pub(crate) gdb_link: Option<Link>,
    pub(crate) code_flash_transport: TransportType,
    pub(crate) code_flash_clock: u32,
    pub(crate) gdb_arm: CortexForm,
    pub(crate) gdb_flash: bool,
    pub(crate) gdb_flash_journal: String,
    pub(crate) gdb_flash_choice: Option<GdbFlashChoice>,
    pub(crate) gdb_events: Vec<String>,
    pub(crate) gdb_script: String,
    pub(crate) svd: String,
    pub(crate) memory_visible: bool,
    pub(crate) mcp_path: String,
    pub(crate) mcp_check_key: Option<egui::Id>,
    pub(crate) mcp_test: Option<Result<crate::mcp::Catalog, String>>,
    pub(crate) mcp_checking: bool,
    pub(crate) mcp_task: Option<u64>,
    pub(crate) rtt: crate::rtt_ui::State,
    pub(crate) uart: crate::uart_ui::State,
    pub(crate) rtt_target: Picker,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GdbFlashChoice {
    Flm(usize),
    Sequence(usize),
}

impl GdbFlashChoice {
    pub(crate) fn label(
        self,
        device: &probex_cortex::catalog::Device,
        language: Language,
    ) -> String {
        match self {
            Self::Flm(index) => format!(
                "{:#010x} · {}",
                device.banks[index].start, device.banks[index].name
            ),
            Self::Sequence(index) => format!(
                "{:#010x} · {} · {}",
                device.dfp_flash[index].region.start,
                device.dfp_flash[index].name,
                language.t("DFP sequence", "DFP 序列")
            ),
        }
    }
}
