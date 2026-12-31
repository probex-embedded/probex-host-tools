// SPDX-License-Identifier: BSD-3-Clause

use std::{sync::mpsc, thread};

use eframe::egui;
use probex_core::{JtagFrequencySupport, RttControlBlock};
use probex_proto::TransportType;

use crate::{
    app::{clock_label, Language, Link},
    rtt::{self, Command, ElfControlBlock, Event, Location},
    task_manager::CancelToken,
    ui_kit as kit,
};
use probex_cortex::{number, Range};

pub(crate) mod buffer;
mod compact;
pub(crate) mod console;
mod location;
pub(crate) mod recorder;
pub(crate) mod terminal;
use buffer::RttBuffer;

const ARM_LINKS: [Link; 2] = [Link::ArmSwd, Link::ArmJtag];
const RISCV_LINKS: [Link; 2] = [
    Link::Riscv(TransportType::Jtag4Wire),
    Link::Riscv(TransportType::Cjtag2WireOscan1),
];
const UNSELECTED_HART: u32 = u32::MAX;

pub struct TargetProfile {
    pub bypass_ir_bits: u8,
    pub wch_target: Option<probex_proto::WchTarget>,
    pub core: Option<String>,
    pub links: Vec<Link>,
    pub ap: u8,
    pub harts: u8,
    pub ram: Option<Range>,
}

type AuxResult = Box<dyn FnOnce(&mut State) + Send>;

#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Workspace {
    pub(crate) elf: Option<std::path::PathBuf>,
    pub(crate) start: String,
    pub(crate) length: String,
    pub(crate) link: Option<Link>,
    pub(crate) clock: Option<u32>,
}

pub(crate) struct Presentation {
    pub trustzone_disabled: bool,
    pub chinese: bool,
    pub dock_height: Option<f32>,
}

pub struct State {
    pub(crate) recorder: recorder::Recorder,
    aux: Option<mpsc::Receiver<AuxResult>>,
    runtime: probex_runtime::RuntimeClient,
    worker: Option<(mpsc::Sender<Command>, CancelToken)>,
    events: Option<mpsc::Receiver<Event>>,
    block: Option<RttControlBlock>,
    up: u8,
    down: Option<u8>,
    link: Link,
    core: u32,
    bypass_ir_bits: u8,
    clock: u32,
    start: String,
    length: String,
    elf: Option<ElfControlBlock>,
    elf_path: Option<std::path::PathBuf>,
    address: Option<String>,
    profile: Option<TargetProfile>,
    log: RttBuffer,
    filter: String,
    filtered: console::LineFilter,
    timestamps: bool,
    hex: bool,
    line_ending: console::LineEnding,
    terminal: bool,
    endpoint_pending: bool,
    auto_scroll: bool,
    input: String,
    bridge: String,
    port: u16,
    telnet: bool,
    pty: String,
    status: String,
}

impl State {
    pub fn with_runtime(runtime: probex_runtime::RuntimeClient) -> Self {
        Self {
            recorder: Default::default(),
            runtime,
            aux: None,
            worker: None,
            events: None,
            block: None,
            up: 0,
            down: None,
            link: RISCV_LINKS[0],
            core: 0,
            bypass_ir_bits: 0,
            clock: 1_000_000,
            start: "0x00200000".into(),
            length: "0x8000".into(),
            elf: None,
            elf_path: None,
            address: None,
            profile: None,
            log: RttBuffer::default(),
            filter: String::new(),
            filtered: Default::default(),
            timestamps: false,
            hex: false,
            line_ending: Default::default(),
            terminal: true,
            endpoint_pending: false,
            auto_scroll: true,
            input: String::new(),
            bridge: String::new(),
            port: 19021,
            telnet: true,
            pty: String::new(),
            status: String::new(),
        }
    }

    pub fn set_runtime(&mut self, runtime: probex_runtime::RuntimeClient) {
        debug_assert!(!self.active());
        self.runtime = runtime;
    }

    pub fn set_target(&mut self, profile: Option<TargetProfile>) {
        self.aux = None;
        self.bypass_ir_bits = profile.as_ref().map_or(0, |target| target.bypass_ir_bits);
        self.link = profile
            .as_ref()
            .and_then(|target| target.links.first().copied())
            .unwrap_or(RISCV_LINKS[0]);
        if self.link.is_wch() {
            self.clock = 0;
        }
        self.core = profile.as_ref().map_or(0, |target| {
            if target.harts > 1 {
                UNSELECTED_HART
            } else {
                u32::from(target.ap)
            }
        });
        let ram = match &profile {
            Some(target) => target.ram,
            None => Some(Range {
                start: 0x0020_0000,
                size: 0x8000,
            }),
        };
        self.start = ram.map_or_else(String::new, |range| format!("{:#010x}", range.start));
        self.length = ram.map_or_else(String::new, |range| format!("{:#x}", range.size));
        self.profile = profile;
        self.elf = None;
        self.elf_path = None;
        self.address = None;
        self.status.clear();
    }

    pub(crate) fn can_send(&self) -> bool {
        self.active()
            && self.down.is_some()
            && !self.endpoint_pending
            && self.pty.is_empty()
            && self.bridge.is_empty()
    }

    pub(crate) fn send_macro(&self, bytes: Vec<u8>) {
        if self.can_send() {
            self.send(Command::Write(bytes));
        }
    }

    pub(crate) fn connected(&self) -> bool {
        self.block.is_some()
    }

    pub fn active(&self) -> bool {
        self.worker.is_some()
    }

    pub fn poll(&mut self) -> Option<Result<(), String>> {
        if let Some(aux) = &self.aux {
            match aux.try_recv() {
                Ok(apply) => {
                    self.aux = None;
                    apply(self);
                }
                Err(mpsc::TryRecvError::Disconnected) => self.aux = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        loop {
            let event = match self.events.as_ref()?.try_recv() {
                Ok(event) => event,
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Event::Closed(Err("RTT worker disconnected".into()))
                }
            };
            match event {
                Event::Open(block, clock) => {
                    self.up = block.up[0].index as u8;
                    self.down = block.down.first().map(|channel| channel.index as u8);
                    self.status = format!("RTT @ {:#010x} · {}", block.address, clock_label(clock));
                    self.block = Some(block);
                }
                Event::Data(bytes) => self.log.push_bytes(&bytes),
                Event::Error(error) => {
                    self.endpoint_pending = false;
                    self.status = error;
                }
                Event::Bridge(address) => {
                    self.endpoint_pending = false;
                    self.bridge = address;
                }
                Event::Pty(path) => {
                    self.endpoint_pending = false;
                    self.pty = path;
                }
                Event::Closed(result) => {
                    self.endpoint_pending = false;
                    self.log.end_stream();
                    self.worker = None;
                    self.block = None;
                    self.bridge.clear();
                    self.pty.clear();
                    self.events = None;
                    if let Err(error) = &result {
                        self.status = error.clone();
                    }
                    return Some(result);
                }
            }
        }
    }

    fn run_aux<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> T + Send + 'static,
        apply: impl FnOnce(&mut Self, T) + Send + 'static,
    ) {
        if self.aux.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel::<AuxResult>();
        self.aux = Some(rx);
        thread::spawn(move || {
            let result = work();
            let _ = tx.send(Box::new(move |state| apply(state, result)));
        });
    }

    fn start(
        &mut self,
        debugger: &str,
        trustzone_disabled: bool,
        reserve: &mut impl FnMut() -> Result<(CancelToken, Option<crate::app::JtagUi>), String>,
    ) -> Result<(), String> {
        let location = if let Some(elf) = &self.elf {
            Location::Elf(elf.address)
        } else if let Some(address) = &self.address {
            let address = number(address)?;
            if address % 4 != 0 {
                return Err("The RTT control block address must be word-aligned".into());
            }
            Range::new(address, 24)?;
            Location::Address(address)
        } else {
            Location::Scan(Range::new(number(&self.start)?, number(&self.length)?)?)
        };
        let (cancel, selector) = reserve()?;
        let config = rtt::Config {
            trustzone_disabled,
            recording: self.recorder.feed.clone(),
            cancel: cancel.clone(),
            runtime: selector.map_or_else(
                || self.runtime.clone(),
                |ui| ui.bind(&self.runtime, &cancel),
            ),
            debugger: debugger.to_owned(),
            link: self.link,
            clock: self.clock,
            wch_target: self.profile.as_ref().and_then(|p| p.wch_target),
            core: self.core,
            bypass_ir_bits: self.bypass_ir_bits,
            location,
        };
        let (tx, rx) = mpsc::channel();
        let (events, report) = mpsc::channel();
        self.worker = Some((tx, cancel));
        self.events = Some(report);
        self.status.clear();
        thread::spawn(move || rtt::run(config, rx, events));
        Ok(())
    }

    pub fn stop(&self) {
        if let Some((worker, cancel)) = &self.worker {
            cancel.request_cancel();
            let _ = worker.send(Command::Stop);
        }
    }

    fn send(&self, command: Command) {
        if let Some((worker, _)) = &self.worker {
            let _ = worker.send(command);
        }
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        debugger: &str,
        support: Option<&JtagFrequencySupport>,
        held: bool,
        presentation: Presentation,
        mut reserve: impl FnMut() -> Result<(CancelToken, Option<crate::app::JtagUi>), String>,
    ) {
        let Presentation {
            trustzone_disabled,
            chinese,
            dock_height,
        } = presentation;
        let t = |en: &'static str, zh: &'static str| if chinese { zh } else { en };
        let link_available =
            |link| support.is_none_or(|support| !rtt::supported_clocks(link, support).is_empty());
        if let Some(height) = dock_height {
            ui.horizontal_wrapped(|ui| {
                if self.active() {
                    if ui.button(t("Stop RTT", "停止 RTT")).clicked() {
                        self.stop();
                    }
                } else {
                    let ready = !held
                        && !debugger.is_empty()
                        && self.aux.is_none()
                        && self.location_ready()
                        && self.elf_matches()
                        && self.core != UNSELECTED_HART
                        && link_available(self.link)
                        && self
                            .profile
                            .as_ref()
                            .is_none_or(|p| p.links.contains(&self.link));
                    if kit::primary_enabled(ui, ready, t("Connect RTT", "连接 RTT")).clicked() {
                        if let Err(error) = self.start(debugger, trustzone_disabled, &mut reserve) {
                            self.status = error;
                        }
                    }
                }
                self.compact_toolbar(ui, chinese);
            });
            self.compact_log(ui, chinese, height);
            return;
        }
        kit::page_title(
            ui,
            "SEGGER RTT",
            t(
                "Read target output, send input and expose the stream to local tools.",
                "读取目标输出、发送输入并将数据流提供给本机工具。",
            ),
        );
        let active = self.active();
        kit::card(ui, t("RTT connection", "RTT 连接"), |ui| {
            let inline = ui.available_width() >= 820.;
            let inline_actions = inline && ui.available_width() >= 940. && self.elf.is_none();
            let aux_pending = self.aux.is_some();
            let mut new_elf_path = None;
            let mut specify_address = false;
            let mut use_scan = false;
            let address_unset = self.address.is_none();
            let has_elf = self.elf.is_some();
            let elf_label = self.elf.as_ref().map(|elf| {
                (
                    elf.path
                        .file_name()
                        .unwrap_or(elf.path.as_os_str())
                        .to_string_lossy()
                        .into_owned(),
                    elf.path.to_string_lossy().into_owned(),
                )
            });
            let mut location_actions = |ui: &mut egui::Ui| {
                if ui
                    .add_enabled(!active, egui::Button::new(t("From ELF…", "从 ELF 获取…")))
                    .clicked()
                {
                    new_elf_path = rfd::FileDialog::new()
                        .set_title(t(
                            "Select the running firmware ELF",
                            "选择目标上运行的固件 ELF",
                        ))
                        // Some native file pickers match extensions case-sensitively.
                        .add_filter(
                            "ELF",
                            &[
                                "elf", "elF", "eLf", "eLF", "Elf", "ElF", "ELf", "ELF", "axf",
                                "axF", "aXf", "aXF", "Axf", "AxF", "AXf", "AXF", "out",
                            ],
                        )
                        .pick_file();
                }
                if let Some((name, full)) = &elf_label {
                    ui.label(name).on_hover_text(full);
                }
                if address_unset
                    && ui
                        .add_enabled(
                            !active,
                            egui::Button::new(t("Specify address…", "指定地址…")),
                        )
                        .clicked()
                {
                    specify_address = true;
                }
                if (has_elf || !address_unset)
                    && ui
                        .add_enabled(
                            !active,
                            egui::Button::new(t("Use memory scan", "切回内存扫描")),
                        )
                        .clicked()
                {
                    use_scan = true;
                }
            };
            let layout = if inline {
                egui::Layout::left_to_right(egui::Align::Min)
            } else {
                egui::Layout::top_down(egui::Align::Min)
            };
            ui.with_layout(layout, |ui| {
                ui.add_enabled_ui(!active, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.vertical(|ui| {
                            if let Some(profile) = &self.profile {
                                if let Some(core) = &profile.core {
                                    kit::caption(ui, t("Target core", "目标核"));
                                    egui::Frame::new()
                                        .fill(ui.visuals().faint_bg_color)
                                        .stroke(ui.visuals().window_stroke)
                                        .corner_radius(egui::CornerRadius::same(3))
                                        .inner_margin(egui::Margin::symmetric(8, 0))
                                        .show(ui, |ui| {
                                            kit::readout(ui, 130., egui::RichText::new(core).strong());
                                        });
                                } else if profile.harts > 1 {
                                    kit::caption(ui, t("Target core", "目标核"));
                                    egui::ComboBox::from_id_salt("rtt-hart")
                                        .selected_text(if self.core == UNSELECTED_HART { t("Select a core", "选择核").into() } else { format!("Hart {}", self.core) })
                                        .show_ui(ui, |ui| {
                                            for hart in 0..u32::from(profile.harts) {
                                                ui.selectable_value(&mut self.core, hart, format!("Hart {hart}"));
                                            }
                                        });
                                }
                                return;
                            }
                            kit::caption(ui, t("Core architecture", "内核类型"));
                            let mut arm = self.link.is_arm();
                            egui::ComboBox::from_id_salt("rtt-core")
                                .selected_text(if arm { "Cortex-M" } else { "RISC-V" })
                                .width(115.)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut arm, true, "Cortex-M");
                                    ui.selectable_value(&mut arm, false, "RISC-V");
                                });
                            self.set_architecture(arm);
                        });
                        ui.vertical(|ui| {
                            kit::caption(ui, t("Interface", "调试接口"));
                            let links = self.profile.as_ref().map_or_else(|| {
                                if self.link.is_arm() { ARM_LINKS.as_slice() } else { RISCV_LINKS.as_slice() }
                            }, |profile| profile.links.as_slice());
                            egui::ComboBox::from_id_salt("rtt-if")
                                .selected_text(if links.is_empty() { "—" } else { self.link.label() })
                                .width(131.)
                                .show_ui(ui, |ui| {
                                    for &link in links {
                                        let response = ui.add_enabled(
                                            link_available(link),
                                            egui::Button::selectable(self.link == link, link.label()),
                                        );
                                        if response.clicked() {
                                            if link != self.link && link.is_wch() { self.clock = 0; }
                                            self.link = link;
                                        }
                                        response.on_disabled_hover_text(t(
                                            "The selected debugger does not report RTT on this interface",
                                            "当前调试器未上报该接口的 RTT 能力",
                                        ));
                                    }
                                });
                        });
                        if self.link == Link::ArmJtag {
                            ui.vertical(|ui| {
                                kit::caption(ui, t("BYPASS IR bits", "BYPASS IR 位数"));
                                ui.add(egui::DragValue::new(&mut self.bypass_ir_bits).range(0..=28));
                            });
                        }
                        if self.profile.is_none() {
                            ui.vertical(|ui| {
                                kit::caption(ui, if self.link.is_arm() { "MEM-AP" } else { "Hart" });
                                ui.add(egui::DragValue::new(&mut self.core).range(0..=255));
                            });
                        }
                        ui.vertical(|ui| {
                            kit::caption(ui, t("Clock", "时钟"));
                            if let Some(support) = support {
                                let clocks = rtt::supported_clocks(self.link, support);
                                let selector = egui::ComboBox::from_id_salt("rtt-clock");
                                if self.link.is_wch() {
                                    let language = if chinese { Language::Chinese } else { Language::English };
                                    self.link.clock_selector(ui, language, selector.width(160.), &mut self.clock, clocks);
                                } else {
                                    if !active {
                                        if let Some(hz) = clocks.iter().copied().min_by_key(|hz| hz.abs_diff(self.clock)) {
                                            self.clock = hz;
                                        }
                                    }
                                    ui.add_enabled_ui(!clocks.is_empty(), |ui| {
                                        selector.selected_text(if clocks.is_empty() { "—".into() } else { clock_label(self.clock) })
                                            .width(92.)
                                            .show_ui(ui, |ui| {
                                                for &hz in clocks {
                                                    ui.selectable_value(&mut self.clock, hz, clock_label(hz));
                                                }
                                            });
                                    });
                                }
                            } else {
                                let min = u32::from(!self.link.is_wch());
                                ui.add(
                                    egui::DragValue::new(&mut self.clock)
                                        .range(min..=100_000_000)
                                        .suffix(" Hz"),
                                );
                            }
                        });
                        let location = |ui: &mut egui::Ui| {
                            if let Some(elf) = &self.elf {
                                kit::caption(ui, t("ELF control block", "ELF 控制块"));
                                ui.add_sized(
                                    [220., ui.spacing().interact_size.y],
                                    egui::Label::new(egui::RichText::new(format!(
                                        "{} @ {:#010x}", elf.symbol, elf.address
                                    )).monospace()).truncate(),
                                );
                            } else if let Some(address) = &mut self.address {
                                kit::caption(ui, t("Control block address", "控制块地址"));
                                ui.add(kit::input(address, 128.).hint_text("0x"));
                            } else {
                                kit::caption(ui, t("Scan start / length", "扫描起点 / 长度"));
                                ui.horizontal(|ui| {
                                    ui.add(kit::input(&mut self.start, 100.));
                                    ui.add(kit::input(&mut self.length, 70.));
                                });
                            }
                        };
                        ui.vertical(location);
                        if inline_actions {
                            ui.vertical(|ui| {
                                kit::caption(ui, " ");
                                ui.horizontal(&mut location_actions);
                            });
                        }
                    });
                });
                let can_connect = !debugger.is_empty()
                    && !held
                    && !aux_pending
                    && self.location_ready()
                    && self.elf_matches()
                    && self.core != UNSELECTED_HART
                    && self
                        .profile
                        .as_ref()
                        .is_none_or(|profile| profile.links.contains(&self.link))
                    && link_available(self.link);
                let mut connect_btn = |ui: &mut egui::Ui| {
                    ui.vertical(|ui| {
                        if inline {
                            kit::caption(ui, " ");
                        }
                        if active {
                            if ui.button(t("Stop RTT", "停止 RTT")).clicked() {
                                self.stop();
                            }
                        } else if kit::primary_enabled(ui, can_connect, t("Connect RTT", "连接 RTT"))
                            .clicked()
                        {
                            if let Err(e) = self.start(debugger, trustzone_disabled, &mut reserve) {
                                self.status = e;
                            }
                        }
                    });
                };
                if inline {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), connect_btn);
                } else {
                    connect_btn(ui);
                }
            });
            if !inline_actions {
                ui.horizontal_wrapped(&mut location_actions);
            }
            if let Some(path) = new_elf_path {
                self.load_elf(path);
            }
            if self.aux.is_some() {
                ui.spinner();
            }
            if specify_address {
                self.specify_address();
            }
            if use_scan {
                self.elf = None;
                self.elf_path = None;
                self.aux = None;
                self.address = None;
                self.status.clear();
            }
            if self
                .profile
                .as_ref()
                .is_some_and(|profile| profile.links.is_empty())
            {
                ui.label(t(
                    "This target has no supported RTT interface.",
                    "该目标暂无受支持的 RTT 接口。",
                ));
            }
            if !self.elf_matches() {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    t(
                        "The selected core architecture does not match the ELF.",
                        "所选内核类型与 ELF 不匹配。",
                    ),
                );
            }
            if !self.status.is_empty() {
                ui.label(egui::RichText::new(&self.status).weak());
            }
        });
        kit::columns(ui, 0.66, 710., |index, ui| {
            if index == 0 {
                self.console(ui, chinese, None);
            } else {
                self.endpoints(ui, chinese);
            }
        });
    }
}

#[cfg(test)]
mod tests;
