// SPDX-License-Identifier: BSD-3-Clause

use std::{
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

use eframe::egui;
use probex_core::{ElectricalStatus, FirmwareBuildInfo, JtagFrequencySupport, ProbeInfo};
use probex_runtime::RuntimeClient;

use super::{
    form::{compact_probe_serial, format_error},
    prefs::Language,
};
use crate::{
    daemon_control::DaemonSession,
    pinout, spi,
    task_manager::{run_worker, ProbeTaskManager, TaskKind},
};

pub const PROBE_POLL_INTERVAL: Duration = Duration::from_secs(2);
pub const DISCONNECT_DEBOUNCE: Duration = Duration::from_millis(300);

#[derive(Default)]
pub struct DiscoveryScan {
    pub manual_task: Option<u64>,
}

#[derive(Clone)]
pub struct ProbeHardware {
    pub version: String,
    pub build: Option<FirmwareBuildInfo>,
    pub support: JtagFrequencySupport,
    pub tunnels: Vec<(u8, u8, u8)>,
    pub voltage: Option<ElectricalStatus>,
    pub spi: Option<spi::Capabilities>,
}

impl ProbeHardware {
    pub fn pinout(&self) -> pinout::Capabilities<'_> {
        pinout::Capabilities {
            build: self.build.as_ref(),
            support: &self.support,
            spi: self.spi,
            tunnels: &self.tunnels,
        }
    }

    pub fn available_spi(&self) -> Option<spi::Capabilities> {
        probex_core::SpiCapabilities::negotiated_minor(&self.tunnels)?;
        self.spi
    }

    pub fn default_jtag_clocks(&self) -> Vec<u32> {
        self.support.transport_clocks(1).to_vec()
    }
}

pub fn inspect_spi(
    runtime: &RuntimeClient,
    id: &str,
    tunnels: &[(u8, u8, u8)],
) -> Result<Option<spi::Capabilities>, String> {
    if probex_core::SpiCapabilities::negotiated_minor(tunnels).is_none() {
        return Ok(None);
    }
    Ok(runtime
        .spi_capabilities(id)
        .map_err(|error| error.to_string())?
        .into_iter()
        .find_map(spi::Capabilities::from_probe))
}

pub fn inspect_probe_hardware(runtime: &RuntimeClient, id: &str) -> Result<ProbeHardware, String> {
    let probe = runtime
        .probe_status(id)
        .map_err(|error| error.to_string())?;
    let capabilities = probe.capabilities;
    let support = JtagFrequencySupport {
        maximum_hz: capabilities.maximum_hz,
        frequency_bitmap: None,
        supports_sub_1mhz: capabilities.supports_sub_1mhz,
        frequencies_hz: capabilities.frequencies_hz,
        cjtag_frequencies_hz: capabilities.cjtag_frequencies_hz,
        arm_swd: capabilities.arm_swd,
        arm_jtag: capabilities.arm_jtag,
        wch_sdi: capabilities.wch_sdi,
        wch_rvswd: capabilities.wch_rvswd,
        arm_memap_dmi: capabilities.arm_memap_dmi,
        available_transports: capabilities
            .available_transports
            .into_iter()
            .map(probex_runtime::kind_byte_of)
            .collect(),
    };
    let tunnels = runtime
        .probe_tunnels(id)
        .map_err(|error| error.to_string())?;
    let spi = inspect_spi(runtime, id, &tunnels)?;
    let build = probe.firmware.clone();
    let version = build
        .as_ref()
        .map(|build| build.version.clone())
        .filter(|version| !version.is_empty())
        .unwrap_or(capabilities.firmware_version);
    let voltage = probe
        .electrical_capabilities
        .as_ref()
        .filter(|cap| cap.supports_status_read)
        .and(probe.electrical);
    Ok(ProbeHardware {
        version,
        build,
        support,
        tunnels,
        voltage,
        spi,
    })
}

fn format_probe_label(device: &ProbeInfo, board: Option<pinout::Board>, l: Language) -> String {
    let model = board.map(pinout::Board::name).unwrap_or(&device.label);
    match device
        .serial_number
        .as_deref()
        .map(|serial| compact_probe_serial(serial).unwrap_or_else(|| serial.to_owned()))
    {
        Some(serial) => format!("{model} · {serial}"),
        None => format!("{model} ({})", l.t("no serial reported", "未读取到序列号")),
    }
}

enum HostMessage {
    Probes(Result<Vec<ProbeInfo>, String>),
    Hardware(u64, String, Result<Box<ProbeHardware>, String>),
}

#[derive(Default)]
pub struct PollUpdate {
    pub selection_changed: bool,
    pub hardware_ready: bool,
}

pub struct ProbeHost {
    pub runtime: RuntimeClient,
    pub _daemon: DaemonSession,
    pub tasks: ProbeTaskManager,
    pub devices: Vec<ProbeInfo>,
    pub selected: String,
    pub hardware: Option<ProbeHardware>,
    pub selection_revision: u64,
    pub pending: bool,
    pub shutting_down: bool,
    pub error: Option<String>,
    pub note: String,
    discovery_task: Option<DiscoveryScan>,
    next_discovery: Instant,
    missing_since: Option<(String, Instant)>,
    rediscover_at: Option<Instant>,
    rx: Receiver<HostMessage>,
    tx: Sender<HostMessage>,
}

impl ProbeHost {
    pub fn with_daemon(ctx: &egui::Context, daemon: DaemonSession) -> Self {
        let runtime = daemon.client.clone();
        let (tx, rx) = mpsc::channel();
        let mut host = Self {
            runtime,
            _daemon: daemon,
            tasks: ProbeTaskManager::default(),
            devices: Vec::new(),
            selected: String::new(),
            hardware: None,
            selection_revision: 0,
            pending: false,
            shutting_down: false,
            error: None,
            note: String::new(),
            discovery_task: None,
            next_discovery: Instant::now(),
            missing_since: None,
            rediscover_at: None,
            rx,
            tx,
        };
        let _ = ctx;
        host.discover_probes();
        host
    }

    pub fn for_test(ctx: &egui::Context, runtime: RuntimeClient) -> Self {
        Self::with_daemon(ctx, DaemonSession::for_test(runtime))
    }

    pub fn probe_label(&self, device: &ProbeInfo, l: Language) -> String {
        let board = self
            .hardware
            .as_ref()
            .filter(|_| device.id == self.selected)
            .and_then(|hw| hw.build.as_ref())
            .and_then(pinout::Board::from_firmware);
        format_probe_label(device, board, l)
    }

    pub fn selected_probe(&self) -> Option<&ProbeInfo> {
        self.devices
            .iter()
            .find(|device| device.id == self.selected)
    }

    pub fn active_usb(&self) -> Result<&str, String> {
        if self.selected.is_empty() {
            Err("Select a ProbeX debugger".into())
        } else {
            Ok(&self.selected)
        }
    }

    pub fn manual_refresh_pending(&self) -> bool {
        self.discovery_task
            .as_ref()
            .is_some_and(|scan| scan.manual_task.is_some())
    }

    pub fn refresh(&mut self) {
        self.discover_probes();
        if let Some(scan) = &mut self.discovery_task {
            scan.manual_task.get_or_insert_with(|| {
                self.tasks
                    .begin_background(TaskKind::Discovery, "Discover USB probes")
            });
            self.pending = true;
        }
    }

    fn discover_probes(&mut self) {
        if self.shutting_down || self.discovery_task.is_some() {
            return;
        }
        self.discovery_task = Some(DiscoveryScan::default());
        self.next_discovery = Instant::now() + PROBE_POLL_INTERVAL;
        let tx = self.tx.clone();
        let mut runtime = self.runtime.clone();
        thread::spawn(move || {
            let result = run_worker(|| runtime.list_probes().map_err(format_error));
            let _ = tx.send(HostMessage::Probes(result));
        });
    }

    pub fn select_probe(&mut self, id: &str) -> bool {
        if id == self.selected && (id.is_empty() || self.hardware.is_some()) {
            return false;
        }
        self.selection_revision += 1;
        self.selected = id.to_owned();
        self.hardware = None;
        self.missing_since = None;
        if id.is_empty() {
            return true;
        }
        if self.tasks.is_probe_busy(id) {
            return true;
        }
        let revision = self.selection_revision;
        let id = id.to_owned();
        let tx = self.tx.clone();
        let runtime = self.runtime.clone();
        thread::spawn(move || {
            let result = run_worker(|| inspect_probe_hardware(&runtime, &id)).map(Box::new);
            let _ = tx.send(HostMessage::Hardware(revision, id, result));
        });
        true
    }

    pub fn poll(&mut self, ctx: &egui::Context) -> PollUpdate {
        let mut update = PollUpdate::default();
        while let Ok(message) = self.rx.try_recv() {
            match message {
                HostMessage::Probes(result) => {
                    let scan = self.discovery_task.take();
                    if let Some(task_id) = scan.as_ref().and_then(|s| s.manual_task) {
                        self.tasks
                            .finish(task_id, result.as_ref().map(|_| ()).map_err(Clone::clone));
                        self.pending = false;
                    }
                    match result {
                        Ok(probes) => {
                            self.error = None;
                            let manual = scan.is_some_and(|s| s.manual_task.is_some());
                            let replaced = self.devices.iter().any(|old| {
                                old.id == self.selected
                                    && probes.iter().any(|new| {
                                        new.id == old.id
                                            && (new.serial_number != old.serial_number
                                                || new.port_path != old.port_path
                                                || new.address != old.address)
                                    })
                            });
                            self.apply_probe_list(probes, &mut update);
                            if (manual || replaced)
                                && !update.selection_changed
                                && !self.selected.is_empty()
                                && self.missing_since.is_none()
                                && !self.tasks.is_probe_busy(&self.selected)
                            {
                                self.hardware = None;
                                let id = self.selected.clone();
                                self.select_probe(&id);
                                update.selection_changed = replaced;
                            }
                        }
                        Err(error) => {
                            self.error = Some(error);
                        }
                    }
                }
                HostMessage::Hardware(revision, id, result) => match result {
                    Ok(hardware) => {
                        let hardware = *hardware;
                        if revision == self.selection_revision && self.selected == id {
                            self.hardware = Some(hardware);
                            self.error = None;
                            update.hardware_ready = true;
                        }
                    }
                    Err(error) => {
                        if revision == self.selection_revision && self.selected == id {
                            self.hardware = None;
                            self.error = Some(error);
                        }
                    }
                },
            }
        }
        let focused = ctx.input(|input| input.focused);
        if !self.shutting_down && self.discovery_task.is_none() {
            let now = Instant::now();
            if self.rediscover_at.is_some_and(|at| now >= at) {
                self.rediscover_at = None;
                self.discover_probes();
            } else if focused && now >= self.next_discovery {
                self.discover_probes();
            }
        }
        update
    }

    fn apply_probe_list(&mut self, probes: Vec<ProbeInfo>, update: &mut PollUpdate) {
        self.devices = probes;
        if self.selected.is_empty() {
            if self.devices.len() == 1 {
                let first = self.devices[0].id.clone();
                if self.select_probe(&first) {
                    update.selection_changed = true;
                }
            }
            return;
        }
        if self.devices.iter().any(|probe| probe.id == self.selected) {
            self.missing_since = None;
            return;
        }
        let now = Instant::now();
        let (_, missing_at) = self
            .missing_since
            .get_or_insert_with(|| (self.selected.clone(), now));
        if now.duration_since(*missing_at) >= DISCONNECT_DEBOUNCE {
            self.missing_since = None;
            self.selected.clear();
            self.hardware = None;
            self.selection_revision += 1;
            update.selection_changed = true;
            if self.devices.len() == 1 {
                let first = self.devices[0].id.clone();
                let _ = self.select_probe(&first);
            }
        } else {
            self.rediscover_at = Some(*missing_at + DISCONNECT_DEBOUNCE);
        }
    }

    pub fn wakeup_delay(&self, focused: bool) -> Duration {
        let mut delay = Duration::from_secs(5);
        if focused {
            delay = delay.min(
                self.next_discovery
                    .saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(200)),
            );
        }
        if let Some(at) = self.rediscover_at {
            delay = delay.min(
                at.saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(40)),
            );
        }
        if self.pending || self.tasks.is_any_probe_busy() {
            delay = delay.min(Duration::from_millis(60));
        }
        delay
    }
}
