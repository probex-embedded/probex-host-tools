// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;
use super::mission_widgets::DashboardData;
use crate::{
    app::async_ops::Operation,
    mission_control::{ViewSample, ViewSignal, ViewWidget, ViewWidgetKind},
};
use probex_symbols::{ElfImage, Location, Scalar, SymbolKind, SymbolSummary};

mod capture;
mod scope_ui;
mod session;
mod workspace;
pub(crate) use workspace::WatchWorkspace;
pub(crate) mod oscilloscope;
mod recording;
#[cfg(test)]
pub(crate) use session::test_riscv_capture;
pub(crate) use session::WatchEvent;

const SIGNAL_LIMIT: usize = 8;
const SAMPLE_LIMIT: usize = 8192;
const COLORS: [[u8; 3]; SIGNAL_LIMIT] = [
    [67, 155, 252],
    [50, 184, 117],
    [249, 164, 74],
    [196, 115, 235],
    [237, 108, 133],
    [81, 190, 219],
    [121, 166, 78],
    [221, 121, 60],
];

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Variable {
    name: String,
    location: Location,
    #[serde(default)]
    expression: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Method {
    #[default]
    Firmware,
    Poll,
}

impl Method {
    fn max_hz(self) -> u32 {
        match self {
            Self::Firmware => 300_000,
            Self::Poll => 100,
        }
    }
}

pub(crate) struct DirectWatch {
    pub(crate) show_local: bool,
    pub(crate) task: Option<u64>,
    file_revision: u64,
    path: String,
    elf: Option<Arc<ElfImage>>,
    symbols: Vec<SymbolSummary>,
    search: String,
    variables: Vec<Variable>,
    recorded: Vec<Variable>,
    recording: Option<recording::Recording>,
    address: String,
    scalar: Scalar,
    ap: Option<u8>,
    hart: Option<u32>,
    architecture: Option<bool>,
    expression: String,
    firmware_error: bool,
    trigger: oscilloscope::Trigger,
    hz: u32,
    method: Method,
    samples: VecDeque<ViewSample>,
    paused_at: Option<f64>,
    window_ms: f64,
}

impl DirectWatch {
    fn effective_hz(&self) -> u32 {
        self.hz.clamp(4, self.method.max_hz())
    }

    pub(crate) fn reset_target(&mut self) {
        *self = Self {
            file_revision: self.file_revision.wrapping_add(1),
            show_local: self.show_local,
            method: self.method,
            hz: self.hz,
            window_ms: self.window_ms,
            ..Self::default()
        };
    }
}

impl Default for DirectWatch {
    fn default() -> Self {
        Self {
            show_local: false,
            task: None,
            file_revision: 0,
            path: String::new(),
            elf: None,
            symbols: Vec::new(),
            search: String::new(),
            variables: Vec::new(),
            recorded: Vec::new(),
            recording: None,
            address: String::new(),
            scalar: Scalar::U32,
            ap: None,
            hart: None,
            architecture: None,
            expression: String::new(),
            firmware_error: false,
            trigger: Default::default(),
            hz: 50,
            method: Method::Firmware,
            samples: VecDeque::new(),
            paused_at: None,
            window_ms: 10_000.,
        }
    }
}

impl App {
    pub(crate) fn direct_watch_ui(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let running = self.direct_watch.task.is_some();
        if !running && self.program_mode.programming_only() {
            kit::card(ui, l.t("Direct Watch", "本地实时采样"), |ui| {
                ui.weak(l.t(
                    "Zynq supports PS QSPI programming only.",
                    "Zynq 目前仅支持 PS QSPI 烧录。",
                ));
            });
            return;
        }
        let loading = self.async_ops.in_flight(Operation::WatchSymbols);
        let mut load_elf = None;
        let mut symbol = None;
        let mut add_address = false;
        let mut expression = None;
        let mut riscv = self.watch_riscv();
        let mut start = false;
        let mut stop = false;
        kit::card(ui, l.t("Direct Watch", "本地实时采样"), |ui| {
            ui.add_enabled_ui(!running, |ui| {
                if file_field(
                    ui,
                    l,
                    l.t("Symbols", "符号文件"),
                    &mut self.direct_watch.path,
                    ".elf / .axf",
                    &["elf", "axf"],
                ) {
                    load_elf = Some(PathBuf::from(self.direct_watch.path.trim()));
                }
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            !loading && !self.direct_watch.path.trim().is_empty(),
                            egui::Button::new(l.t("Load ELF", "载入 ELF")),
                        )
                        .clicked()
                    {
                        load_elf = Some(PathBuf::from(self.direct_watch.path.trim()));
                    }
                    let path = Path::new(self.current_program_image().trim());
                    if ui
                        .add_enabled(
                            !loading
                                && path.extension().is_some_and(|ext| {
                                    ext.eq_ignore_ascii_case("elf")
                                        || ext.eq_ignore_ascii_case("axf")
                                }),
                            egui::Button::new(l.t("Use Programmer ELF", "使用烧录器 ELF")),
                        )
                        .clicked()
                    {
                        load_elf = Some(path.to_owned());
                    }
                    if loading {
                        ui.spinner();
                    }
                });
                if self.direct_watch.elf.is_some() {
                    ui.add(
                        kit::input(&mut self.direct_watch.search, 232.)
                            .hint_text(l.t("Find a global variable", "搜索全局变量")),
                    );
                    let query = self.direct_watch.search.trim().to_ascii_lowercase();
                    let entries = self
                        .direct_watch
                        .symbols
                        .iter()
                        .filter(|entry| {
                            query.is_empty() || entry.name.to_ascii_lowercase().contains(&query)
                        })
                        .collect::<Vec<_>>();
                    egui::ScrollArea::vertical()
                        .id_salt("watch-symbols")
                        .max_height(130.)
                        .show_rows(ui, 23., entries.len(), |ui, rows| {
                            for row in rows {
                                let entry = entries[row];
                                let chosen = self
                                    .direct_watch
                                    .variables
                                    .iter()
                                    .any(|var| var.name == entry.name);
                                if ui
                                    .add_enabled(
                                        !loading,
                                        egui::Button::new(format!(
                                            "{}   {:#010X}   {} B",
                                            entry.name, entry.address, entry.size
                                        ))
                                        .selected(chosen),
                                    )
                                    .clicked()
                                {
                                    symbol = Some((entry.name.clone(), chosen));
                                }
                            }
                        });
                }
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        kit::input(&mut self.direct_watch.address, 112.)
                            .hint_text(l.t("RAM address", "RAM 地址")),
                    );
                    ComboBox::from_id_salt("watch-scalar")
                        .selected_text(type_label(self.direct_watch.scalar))
                        .show_ui(ui, |ui| {
                            for scalar in [Scalar::U8, Scalar::I16, Scalar::U32, Scalar::F32] {
                                ui.selectable_value(
                                    &mut self.direct_watch.scalar,
                                    scalar,
                                    type_label(scalar),
                                );
                            }
                        });
                    add_address = ui.button(l.t("Add address", "添加地址")).clicked();
                    if self.direct_watch.elf.is_some() {
                        let input = ui.add(
                            kit::input(&mut self.direct_watch.expression, 170.)
                                .hint_text("g_ctrl.pid.out"),
                        );
                        if ui
                            .add_enabled(
                                !loading && !self.direct_watch.expression.trim().is_empty(),
                                egui::Button::new(l.t("Add expression", "添加表达式")),
                            )
                            .clicked()
                            || (input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        {
                            expression = Some(self.direct_watch.expression.trim().to_owned());
                        }
                    }
                });
                let mut remove = None;
                for (index, variable) in self.direct_watch.variables.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.small_button("×").clicked() {
                            remove = Some(index);
                        }
                        ui.label(format!(
                            "{} · {:#010X} · {} ({} B)",
                            variable.name,
                            variable.location.address,
                            type_label(variable.location.scalar),
                            variable.location.scalar.size()
                        ));
                    });
                }
                if let Some(index) = remove {
                    self.direct_watch.variables.remove(index);
                }
                ui.horizontal_wrapped(|ui| {
                    if self.direct_watch.elf.is_none() {
                        ComboBox::from_id_salt("watch-architecture")
                            .selected_text(if riscv { "RISC-V" } else { "Arm" })
                            .show_ui(ui, |ui| {
                                if ui.selectable_value(&mut riscv, false, "Arm").clicked()
                                    || ui.selectable_value(&mut riscv, true, "RISC-V").clicked()
                                {
                                    self.direct_watch.architecture = Some(riscv);
                                }
                            });
                    }
                    kit::segmented(
                        ui,
                        &mut self.direct_watch.method,
                        &[
                            (
                                Method::Firmware,
                                l.t("Probe-timed sampling", "探针定时采样"),
                            ),
                            (Method::Poll, l.t("Host polling", "主机轮询")),
                        ],
                    );
                    let max_rate = self.direct_watch.method.max_hz();
                    ui.add(
                        egui::DragValue::new(&mut self.direct_watch.hz)
                            .range(4..=max_rate)
                            .suffix(" Hz"),
                    ).on_hover_text(l.t(
                        "Probe timing depends on clock and word count. Pico 1 at 25 MHz and Pico 2 at 30 MHz support single-word sampling up to 300 kHz.",
                        "探针定时能力取决于调试时钟和采样字数。Pico 1 在 25 MHz、Pico 2 在 30 MHz 时单字采样最高可选 300 kHz。"
                    ));
                    if riscv {
                        let mut hart = self
                            .direct_watch
                            .hart
                            .or(self.gdb_hart)
                            .unwrap_or(self.hpm_hart);
                        ui.label("Hart");
                        if ui.add(egui::DragValue::new(&mut hart)).changed() {
                            self.direct_watch.hart = Some(hart);
                        }
                    } else {
                        let mut ap = self.direct_watch.ap.unwrap_or(
                            if self.gdb_link.is_some_and(|link| link.is_arm()) {
                                self.gdb_arm.ap
                            } else {
                                self.cortex.ap
                            },
                        );
                        ui.label("MEM-AP");
                        if ui.add(egui::DragValue::new(&mut ap)).changed() {
                            self.direct_watch.ap = Some(ap);
                        }
                    }
                });
            });
            if self.direct_watch.firmware_error && self.direct_watch.method == Method::Firmware {
                ui.horizontal_wrapped(|ui| {
                    ui.label(l.t(
                        "Probe-timed capture failed. Try host polling.",
                        "探针定时采样失败，可尝试主机轮询。",
                    ));
                    if ui
                        .button(l.t("Use host polling", "切换到主机轮询"))
                        .clicked()
                    {
                        self.direct_watch.method = Method::Poll;
                        self.direct_watch.firmware_error = false;
                    }
                });
            }
            if running {
                stop = ui.button(l.t("Stop capture", "停止采集")).clicked();
            } else {
                start = kit::primary_enabled(
                    ui,
                    !self.busy()
                        && !self.pending
                        && !loading
                        && !self.direct_watch.variables.is_empty()
                        && self.hardware.is_some(),
                    l.t("Start capture", "开始采集"),
                )
                .clicked();
            }
        });
        if let Some(path) = load_elf {
            self.import_watch_elf(path);
        }
        if let Some((name, chosen)) = symbol {
            if chosen {
                self.direct_watch
                    .variables
                    .retain(|variable| variable.name != name);
            } else {
                self.add_watch_symbol(name);
            }
        }
        if let Some(name) = expression.filter(|name| !name.is_empty()) {
            self.add_watch_symbol(name);
        }
        if add_address {
            match number(&self.direct_watch.address) {
                Ok(address) => self.add_watch_variable(Variable {
                    name: format!("{address:#010X}"),
                    expression: false,
                    location: Location {
                        address: u64::from(address),
                        scalar: self.direct_watch.scalar,
                        bit_offset: None,
                        bit_width: None,
                    },
                }),
                Err(error) => self.error = Some(error),
            }
        }
        if start {
            self.start_watch();
        }
        if stop {
            if let Some(task) = self.direct_watch.task {
                self.cancel_probe_task(task);
            }
        }
        if self.direct_watch.samples.is_empty() && self.direct_watch.task.is_none() {
            kit::card(ui, l.t("Oscilloscope preview", "波形视图"), |ui| {
                let width = ui.available_width();
                let height = 160_f32;
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, 6., ui.visuals().extreme_bg_color);
                painter.rect_stroke(
                    rect,
                    6.,
                    ui.visuals().window_stroke,
                    egui::StrokeKind::Inside,
                );
                let grid = ui.visuals().window_stroke.color.linear_multiply(0.45);
                for step in 1..4 {
                    let y = rect.top() + rect.height() * (step as f32 / 4.);
                    painter.hline(rect.x_range(), y, egui::Stroke::new(1_f32, grid));
                }
                for step in 1..6 {
                    let x = rect.left() + rect.width() * (step as f32 / 6.);
                    painter.vline(x, rect.y_range(), egui::Stroke::new(1_f32, grid));
                }
                let accent = ui.visuals().hyperlink_color.linear_multiply(0.35);
                let points: Vec<_> = (0..=48)
                    .map(|i| {
                        let t = i as f32 / 48.;
                        let x = rect.left() + 12. + t * (rect.width() - 24.).max(0.);
                        let y = rect.center().y - (t * std::f32::consts::TAU * 2.).sin() * 28.;
                        egui::pos2(x, y)
                    })
                    .collect();
                painter.add(egui::Shape::line(
                    points,
                    egui::Stroke::new(1.6_f32, accent),
                ));
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    l.t(
                        "Load an ELF symbol or add a RAM address above, then click Start capture.",
                        "在上方载入 ELF 符号或添加 RAM 地址，然后点击「开始采集」。",
                    ),
                    egui::TextStyle::Body.resolve(ui.style()),
                    ui.visuals().weak_text_color(),
                );
            });
        } else {
            self.render_watch(ui);
        }
    }

    fn add_watch_symbol(&mut self, name: String) {
        let Some(elf) = self.direct_watch.elf.clone() else {
            return;
        };
        let revision = self.direct_watch.file_revision;
        self.run_async(
            Operation::WatchSymbols,
            move || {
                elf.resolve_variable(&name)
                    .map(|location| Variable {
                        name,
                        location,
                        expression: true,
                    })
                    .map_err(format_error)
            },
            move |app, result| {
                if app.direct_watch.file_revision == revision {
                    match result {
                        Ok(variable) => app.add_watch_variable(variable),
                        Err(error) => app.error = Some(error),
                    }
                }
            },
        );
    }

    fn add_watch_variable(&mut self, variable: Variable) {
        if self.direct_watch.variables.len() >= SIGNAL_LIMIT {
            self.error = Some(
                self.prefs
                    .language
                    .t("Select up to 8 variables.", "最多选择 8 个变量。")
                    .into(),
            );
        } else if !self
            .direct_watch
            .variables
            .iter()
            .any(|item| item.location == variable.location)
        {
            self.direct_watch.variables.push(variable);
        }
    }

    fn watch_riscv(&self) -> bool {
        self.direct_watch
            .elf
            .as_ref()
            .map(|elf| !elf.is_arm())
            .or(self.direct_watch.architecture)
            .unwrap_or_else(|| {
                self.program_mode == ProgrammerMode::Hpm
                    || self.cortex.code_flash().is_some()
                    || self
                        .gdb_links()
                        .iter()
                        .any(|link| matches!(link, Link::Riscv(_)))
            })
    }
}

fn type_label(scalar: Scalar) -> &'static str {
    match scalar {
        Scalar::Bool => "bool",
        Scalar::U8 => "u8",
        Scalar::I8 => "i8",
        Scalar::U16 => "u16",
        Scalar::I16 => "i16",
        Scalar::U32 => "u32",
        Scalar::I32 => "i32",
        Scalar::U64 => "u64",
        Scalar::I64 => "i64",
        Scalar::F32 => "f32",
        Scalar::F64 => "f64",
    }
}
