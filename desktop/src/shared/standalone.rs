// SPDX-License-Identifier: BSD-3-Clause

mod sheets;
#[cfg(test)]
pub mod test_support;

use std::{
    path::Path,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use eframe::egui::{self, Color32};

use super::{
    prefs::{add_cjk_font, Language, Theme},
    probe_host::{PollUpdate, ProbeHost},
    transfer_ui::Transfer,
};
use crate::{
    daemon_control::DaemonSession,
    pinout::{Board, Mode},
    ui_kit::{self as kit, icons::Icon},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UtilitySheet {
    Settings,
    Help,
    About,
}

pub trait StandaloneTool {
    fn icon(&self) -> Icon;
    fn window_title(&self, l: Language) -> &'static str;
    fn about_product_name(&self) -> &'static str;
    fn tool_tag(&self) -> &'static str;
    fn host(&self) -> &ProbeHost;
    fn host_mut(&mut self) -> &mut ProbeHost;
    fn language(&self) -> Language;
    fn theme(&self) -> Theme;
    fn use_native_decorations(&self) -> bool;
    fn prefs_mut(&mut self) -> (&mut Language, &mut Theme, &mut bool);
    fn save_prefs(&mut self);
    fn active_transfer_mut(&mut self) -> Option<&mut Transfer>;
    fn transfer_and_tasks_mut(
        &mut self,
    ) -> (
        Option<&mut Transfer>,
        &crate::task_manager::ProbeTaskManager,
    );
    fn on_transfer_closed(&mut self, completed: Transfer);
    fn cancel_probe_task(&mut self, task_id: u64);
    fn emergency_stop(&mut self);
    fn default_pinout_mode(&self) -> Mode;
    fn has_header_tabs(&self) -> bool {
        false
    }
    fn render_header_tabs(&mut self, _ui: &mut egui::Ui, _l: Language) {}
    fn render_main(&mut self, ui: &mut egui::Ui, l: Language);
    fn render_help(&self, ui: &mut egui::Ui, l: Language);
    fn render_about_notices(&self, ui: &mut egui::Ui, l: Language);
    fn handle_dropped_file(&mut self, path: &Path);
    fn poll_tool(&mut self, ctx: &egui::Context, update: PollUpdate);
    fn shutdown_tool(&mut self);
}

pub struct StandaloneShell<T> {
    pub tool: T,
    pub cjk: bool,
    pub sheet: Option<UtilitySheet>,
    pub pinout: Option<Mode>,
    pub close_warning: bool,
    toast: Option<(String, Instant)>,
    window_display: Option<(egui::Vec2, f32)>,
    dropped_flash: Option<Instant>,
    shutting_down: bool,
    pub(crate) prefs_error: Arc<Mutex<Option<String>>>,
}

impl<T: StandaloneTool> StandaloneShell<T> {
    pub fn new(ctx: &egui::Context, tool: T, prefs_error: Arc<Mutex<Option<String>>>) -> Self {
        let cjk = add_cjk_font(ctx);
        let theme = tool.theme();
        kit::configure(ctx, theme.visuals());
        Self {
            tool,
            cjk,
            sheet: None,
            pinout: None,
            close_warning: false,
            toast: None,
            window_display: None,
            dropped_flash: None,
            shutting_down: false,
            prefs_error,
        }
    }

    pub fn update_frame(&mut self, ctx: &egui::Context) {
        kit::fit_window_to_display(ctx, &mut self.window_display);
        kit::align_controls(ctx);
        if !self.tool.use_native_decorations() {
            kit::resize_window(ctx);
        }
        if let Some(error) = self.prefs_error.lock().ok().and_then(|mut e| e.take()) {
            self.tool.host_mut().error = Some(error);
        }
        let update = self.tool.host_mut().poll(ctx);
        self.tool.poll_tool(ctx, update);

        self.handle_file_drop(ctx);
        let close_requested = ctx.input(|input| input.viewport().close_requested());
        if close_requested && !self.window_close_allowed() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close_warning = true;
        } else if close_requested {
            self.shutdown();
        }

        let theme = self.tool.theme();
        let l = self.tool.language();
        let radius = if self.tool.use_native_decorations() {
            0
        } else {
            kit::window_radius(ctx)
        };
        let frame = egui::Frame::NONE
            .fill(ctx.style().visuals.panel_fill)
            .corner_radius(egui::CornerRadius::same(radius))
            .stroke(if radius == 0 {
                egui::Stroke::NONE
            } else {
                egui::Stroke::new(
                    1_f32,
                    ctx.style()
                        .visuals
                        .window_stroke
                        .color
                        .linear_multiply(0.95),
                )
            });

        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let clip = ui.max_rect();
            ui.set_clip_rect(clip);
            self.render_header_bar(ui);
            self.render_probe_toolbar(ui);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Frame::NONE
                        .inner_margin(egui::Margin::symmetric(16, 12))
                        .show(ui, |ui| {
                            self.tool.render_main(ui, l);
                        });
                });
        });

        self.render_utility_sheet(ctx);
        self.render_pinout_modal(ctx);
        self.render_transfer_modal(ctx);
        self.render_close_guard_modal(ctx);
        self.render_status_feedback(ctx);
        self.render_drop_overlay(ctx);

        let focused = ctx.input(|input| input.focused);
        let delay = self.tool.host().wakeup_delay(focused);
        ctx.request_repaint_after(delay);
        let _ = theme;
    }

    pub fn shutdown(&mut self) {
        if self.shutting_down {
            return;
        }
        self.shutting_down = true;
        self.tool.host_mut().shutting_down = true;
        self.tool.shutdown_tool();
    }

    pub fn window_close_allowed(&self) -> bool {
        !self.tool.host().tasks.is_any_probe_busy()
    }

    fn render_header_bar(&mut self, ui: &mut egui::Ui) {
        let l = self.tool.language();
        let v = ui.visuals().clone();
        let (chrome, text, muted, accent) = (
            v.faint_bg_color,
            v.strong_text_color(),
            v.weak_text_color(),
            v.hyperlink_color,
        );
        let frame = egui::Frame::NONE
            .fill(chrome)
            .inner_margin(egui::Margin::symmetric(12, 6))
            .stroke(egui::Stroke::NONE);
        frame.show(ui, |ui| {
            let maximized = ui.ctx().input(|i| i.viewport().maximized == Some(true));
            if !self.tool.use_native_decorations() {
                let drag = ui.interact(
                    ui.max_rect(),
                    ui.id().with("standalone-drag"),
                    egui::Sense::click_and_drag(),
                );
                kit::handle_window_drag(ui, &drag, maximized);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let (badge_rect, _) =
                    ui.allocate_exact_size(egui::vec2(20., 20.), egui::Sense::hover());
                self.tool
                    .icon()
                    .paint(ui.painter(), badge_rect.shrink(2.), text);

                ui.label(
                    egui::RichText::new(self.tool.window_title(l))
                        .strong()
                        .size(12.5)
                        .color(text),
                );
                ui.label(
                    egui::RichText::new(self.tool.tool_tag())
                        .monospace()
                        .size(10.5)
                        .color(muted),
                );

                if ui.available_width() >= 480. {
                    self.tool.render_header_tabs(ui, l);
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.;
                    if !self.tool.use_native_decorations() {
                        kit::window_controls(
                            ui,
                            maximized,
                            true,
                            [
                                l.t("Minimize", "最小化"),
                                if maximized {
                                    l.t("Restore", "还原")
                                } else {
                                    l.t("Maximize", "最大化")
                                },
                                l.t("Close", "关闭"),
                            ],
                        );
                        ui.separator();
                    }

                    for (sheet, icon, label) in [
                        (UtilitySheet::About, Icon::About, l.t("About", "关于")),
                        (UtilitySheet::Help, Icon::Help, l.t("Help", "帮助")),
                        (
                            UtilitySheet::Settings,
                            Icon::Settings,
                            l.t("Settings", "设置"),
                        ),
                    ] {
                        let active = self.sheet == Some(sheet);
                        let response = icon_pill_button(ui, icon, label, active, text, accent);
                        if response.clicked() {
                            self.sheet = if active { None } else { Some(sheet) };
                        }
                    }

                    if self.cjk {
                        let lang_label = match l {
                            Language::English => "中文",
                            Language::Chinese => "EN",
                        };
                        if ui
                            .button(lang_label)
                            .on_hover_text(l.t("Switch UI language", "切换界面语言"))
                            .clicked()
                        {
                            let (lang, _, _) = self.tool.prefs_mut();
                            *lang = match *lang {
                                Language::English => Language::Chinese,
                                Language::Chinese => Language::English,
                            };
                            self.tool.save_prefs();
                        }
                    }
                });
            });
        });
        let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), 1.));
        ui.painter().rect_filled(rect, 0., v.window_stroke.color);
        ui.allocate_space(egui::vec2(ui.available_width(), 1.));
    }

    fn render_probe_toolbar(&mut self, ui: &mut egui::Ui) {
        let l = self.tool.language();
        let surface = ui.visuals().faint_bg_color;
        let line = ui.visuals().window_stroke.color;
        egui::Frame::NONE
            .fill(surface)
            .inner_margin(egui::Margin::symmetric(14, 7))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    ui.spacing_mut().item_spacing.y = 6.;
                    self.render_probe_picker(ui, l, ui.visuals().strong_text_color());
                    self.render_vtref_badge(ui, l);
                    if let Some(hardware) = &self.tool.host().hardware {
                        if hardware
                            .build
                            .as_ref()
                            .and_then(Board::from_firmware)
                            .is_some()
                            && ui.button(l.t("Pinout…", "引脚…")).clicked()
                        {
                            self.pinout = Some(self.tool.default_pinout_mode());
                        }
                    }
                    if self.tool.host().tasks.is_any_probe_busy()
                        && ui
                            .add(kit::danger_button(ui, l.t("Emergency stop", "紧急停止")))
                            .clicked()
                    {
                        self.tool.emergency_stop();
                    }
                });
                if ui.ctx().screen_rect().width() < 760. && self.tool.has_header_tabs() {
                    ui.add_space(4.);
                    self.tool.render_header_tabs(ui, l);
                }
            });
        let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), 1.));
        ui.painter().rect_filled(rect, 0., line);
        ui.allocate_space(egui::vec2(ui.available_width(), 1.));
    }

    fn render_probe_picker(&mut self, ui: &mut egui::Ui, l: Language, text: Color32) {
        let mut picked: Option<String> = None;
        {
            let host = self.tool.host();
            let current_label = host
                .selected_probe()
                .map(|probe| host.probe_label(probe, l))
                .unwrap_or_else(|| {
                    if host.devices.is_empty() {
                        l.t("No USB probe", "未发现 USB 探针").to_owned()
                    } else {
                        l.t("Select probe…", "选择探针…").to_owned()
                    }
                });
            let width = (ui.available_width() - 40.).clamp(150., 250.);
            egui::ComboBox::from_id_salt("standalone-probe-selector")
                .width(width)
                .truncate()
                .selected_text(current_label)
                .show_ui(ui, |ui| {
                    if host.devices.is_empty() {
                        ui.weak(l.t("No ProbeX debugger connected", "未检测到 ProbeX 调试器"));
                    } else {
                        for probe in &host.devices {
                            let label = host.probe_label(probe, l);
                            if ui
                                .selectable_label(probe.id == host.selected, label)
                                .clicked()
                            {
                                picked = Some(probe.id.clone());
                            }
                        }
                    }
                });
        }
        if let Some(id) = picked {
            self.tool.host_mut().select_probe(&id);
        }

        let refreshing = self.tool.host().manual_refresh_pending();
        if refreshing {
            ui.spinner();
        } else {
            let (rect, response) = ui.allocate_exact_size(
                egui::vec2(kit::CONTROL_HEIGHT, kit::CONTROL_HEIGHT),
                egui::Sense::click(),
            );
            let fill = if response.hovered() {
                ui.visuals().widgets.hovered.weak_bg_fill
            } else {
                ui.visuals().widgets.inactive.weak_bg_fill
            };
            ui.painter()
                .rect_filled(rect, egui::CornerRadius::same(kit::RADIUS_SM), fill);
            ui.painter().rect_stroke(
                rect,
                egui::CornerRadius::same(kit::RADIUS_SM),
                ui.visuals().widgets.inactive.bg_stroke,
                egui::StrokeKind::Inside,
            );
            Icon::Refresh.paint(ui.painter(), rect.shrink(6.), text);
            if response
                .on_hover_text(l.t("Refresh USB debuggers", "刷新 USB 调试器"))
                .clicked()
            {
                self.tool.host_mut().refresh();
            }
        }
    }

    fn render_vtref_badge(&self, ui: &mut egui::Ui, l: Language) {
        let host = self.tool.host();
        let palette = kit::SemanticPalette::from_visuals(ui.visuals());
        let muted = ui.visuals().weak_text_color();
        let (label, color) = if let Some(hardware) = &host.hardware {
            if let Some(volt) = &hardware.voltage {
                (
                    format!("VTref {:.2} V", f32::from(volt.vref_mv) / 1000.),
                    if volt.vref_valid {
                        palette.success
                    } else {
                        palette.warning
                    },
                )
            } else {
                (format!("FW {}", hardware.version), palette.primary)
            }
        } else if !host.selected.is_empty() {
            (l.t("Inspecting…", "检测中…").to_owned(), muted)
        } else {
            (l.t("Offline", "未连接").to_owned(), muted)
        };
        kit::badge(ui, &label, color);
    }
}

fn icon_pill_button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    active: bool,
    text: Color32,
    accent: Color32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(kit::CONTROL_HEIGHT, kit::CONTROL_HEIGHT),
        egui::Sense::click(),
    );
    let fill = if active {
        accent.linear_multiply(0.22)
    } else if response.hovered() {
        ui.visuals().widgets.hovered.weak_bg_fill
    } else {
        Color32::TRANSPARENT
    };
    if fill != Color32::TRANSPARENT {
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(kit::RADIUS_SM), fill);
    }
    if active {
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::same(kit::RADIUS_SM),
            egui::Stroke::new(1_f32, accent.linear_multiply(0.6)),
            egui::StrokeKind::Inside,
        );
    }
    icon.paint(
        ui.painter(),
        rect.shrink(6.),
        if active { accent } else { text },
    );
    response.on_hover_text(label)
}

enum LaunchStage<T> {
    Starting(mpsc::Receiver<StandaloneShell<T>>),
    Ready(Box<StandaloneShell<T>>),
    Failed,
}

pub struct StandaloneLauncher<T> {
    native_decorations: bool,
    language: Language,
    title: &'static str,
    stage: LaunchStage<T>,
}

impl<T: StandaloneTool + Send + 'static> StandaloneLauncher<T> {
    pub fn launch(
        ctx: &egui::Context,
        native_decorations: bool,
        language: Language,
        theme: Theme,
        title: &'static str,
        build: impl FnOnce(&egui::Context, DaemonSession) -> StandaloneShell<T> + Send + 'static,
    ) -> Self {
        kit::configure(ctx, theme.visuals());
        let ctx_clone = ctx.clone();
        let (ready, startup) = mpsc::channel();
        thread::spawn(move || {
            let daemon = DaemonSession::open();
            let shell = build(&ctx_clone, daemon);
            let _ = ready.send(shell);
            ctx_clone.request_repaint();
        });
        Self {
            native_decorations,
            language,
            title,
            stage: LaunchStage::Starting(startup),
        }
    }
}

impl<T: StandaloneTool + Send + 'static> eframe::App for StandaloneLauncher<T> {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let LaunchStage::Starting(startup) = &self.stage {
            match startup.try_recv() {
                Ok(shell) => self.stage = LaunchStage::Ready(Box::new(shell)),
                Err(mpsc::TryRecvError::Disconnected) => self.stage = LaunchStage::Failed,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        match &mut self.stage {
            LaunchStage::Ready(shell) => shell.update_frame(ctx),
            LaunchStage::Starting(_) | LaunchStage::Failed => {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.centered_and_justified(|ui| {
                        if matches!(self.stage, LaunchStage::Failed) {
                            ui.label(self.language.t(
                                "Application could not finish starting.",
                                "应用未能完成启动。",
                            ));
                        } else {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(match self.language {
                                    Language::English => format!("Starting {}…", self.title),
                                    Language::Chinese => format!("正在启动 {}…", self.title),
                                });
                            });
                        }
                    });
                });
                if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                ctx.request_repaint_after(Duration::from_millis(150));
            }
        }
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        let native = match &self.stage {
            LaunchStage::Ready(shell) => shell.tool.use_native_decorations(),
            LaunchStage::Starting(_) | LaunchStage::Failed => self.native_decorations,
        };
        if native {
            egui::Rgba::from(visuals.panel_fill).to_array()
        } else {
            [0.; 4]
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let LaunchStage::Ready(shell) = &mut self.stage {
            shell.shutdown();
        }
    }
}
