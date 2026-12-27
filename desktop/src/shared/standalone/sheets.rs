// SPDX-License-Identifier: BSD-3-Clause

use std::time::{Duration, Instant};

use eframe::egui;

use super::*;
use crate::{
    pinout::{self, Board},
    shared::{
        prefs::{apply_window_decorations, draw_appearance_controls, Language},
        transfer_ui::draw_transfer_modal,
    },
    ui_kit as kit,
};

impl<T: StandaloneTool> StandaloneShell<T> {
    pub(super) fn render_utility_sheet(&mut self, ctx: &egui::Context) {
        let Some(sheet) = self.sheet else {
            return;
        };
        let l = self.tool.language();
        let mut open = true;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 48.).clamp(280., 680.);
        let title = match sheet {
            UtilitySheet::Settings => l.t("Settings", "设置"),
            UtilitySheet::Help => l.t("Help", "帮助"),
            UtilitySheet::About => l.t("About", "关于"),
        };
        let modal = kit::window_modal(ctx, "standalone-utility-sheet").show(ctx, |ui| {
            ui.set_width(max_w);
            ui.horizontal(|ui| {
                ui.heading(title);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(l.t("Close", "关闭")).clicked() {
                        open = false;
                    }
                });
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height((screen.height() - 140.).max(160.))
                .show(ui, |ui| match sheet {
                    UtilitySheet::Settings => self.render_settings_body(ui),
                    UtilitySheet::Help => self.tool.render_help(ui, l),
                    UtilitySheet::About => self.render_about_body(ui),
                });
        });
        if modal.is_top_modal
            && !modal.any_popup_open
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            open = false;
        }
        if !open {
            self.sheet = None;
        }
    }

    fn render_settings_body(&mut self, ui: &mut egui::Ui) {
        let l = self.tool.language();
        let (old_lang, old_theme, old_native) = (
            self.tool.language(),
            self.tool.theme(),
            self.tool.use_native_decorations(),
        );
        kit::card(ui, l.t("Language", "界面语言"), |ui| {
            let cjk = self.cjk;
            let (lang, _, _) = self.tool.prefs_mut();
            ui.horizontal_wrapped(|ui| {
                if cjk {
                    kit::segmented(
                        ui,
                        lang,
                        &[
                            (Language::English, "English"),
                            (Language::Chinese, "简体中文"),
                        ],
                    );
                } else {
                    kit::segmented(ui, lang, &[(Language::English, "English")]);
                    ui.add_enabled(false, egui::Button::new("简体中文"));
                }
            });
            if !cjk {
                ui.weak("Install a system CJK font or set PROBEX_CJK_FONT to enable Chinese.");
            }
        });
        kit::card(ui, l.t("Appearance", "外观"), |ui| {
            let (lang_val, theme, native) = self.tool.prefs_mut();
            let current_lang = *lang_val;
            draw_appearance_controls(
                ui,
                current_lang,
                theme,
                native,
                crate::shared::prefs::desktop_sidebar_colors,
            );
        });
        let (new_lang, new_theme, new_native) = (
            self.tool.language(),
            self.tool.theme(),
            self.tool.use_native_decorations(),
        );
        if old_native != new_native {
            apply_window_decorations(ui.ctx(), new_native);
        }
        if old_theme != new_theme {
            kit::configure(ui.ctx(), new_theme.visuals());
        }
        if old_lang != new_lang || old_theme != new_theme || old_native != new_native {
            self.tool.save_prefs();
        }
    }

    fn render_about_body(&self, ui: &mut egui::Ui) {
        let l = self.tool.language();
        kit::card(ui, self.tool.about_product_name(), |ui| {
            kit::detail(
                ui,
                l.t("App version", "应用版本"),
                crate::shared::APP_VERSION,
            );
            kit::detail(ui, l.t("License", "项目许可"), "BSD-3-Clause");
            kit::copy_button(
                ui,
                "standalone-version",
                l.t("Copy version", "复制版本信息"),
                super::super::prefs::copied(l),
                &format!(
                    "{} {}",
                    self.tool.about_product_name(),
                    crate::shared::APP_VERSION
                ),
            );
        });
        self.tool.render_about_notices(ui, l);
    }

    pub(super) fn render_pinout_modal(&mut self, ctx: &egui::Context) {
        let Some(mode) = &mut self.pinout else {
            return;
        };
        let l = self.tool.language();
        let Some(hardware) = &self.tool.host().hardware else {
            self.pinout = None;
            return;
        };
        let Some(board) = hardware.build.as_ref().and_then(Board::from_firmware) else {
            self.pinout = None;
            return;
        };
        let caps = hardware.pinout();
        if !board.modes(caps).any(|candidate| candidate == *mode) {
            *mode = board
                .modes(caps)
                .next()
                .unwrap_or_else(|| self.tool.default_pinout_mode());
        }
        if pinout::show(ctx, l, board, caps, mode) {
            self.pinout = None;
        }
    }

    pub(super) fn render_transfer_modal(&mut self, ctx: &egui::Context) {
        let l = self.tool.language();
        let outcome = {
            let (Some(job), tasks) = self.tool.transfer_and_tasks_mut() else {
                return;
            };
            draw_transfer_modal(ctx, l, job, tasks, |_, _, _, _| {})
        };
        if outcome.close {
            if let Some(job) = self.tool.active_transfer_mut() {
                let completed = std::mem::take(job);
                self.tool.on_transfer_closed(completed);
            }
        }
        if let Some(task_id) = outcome.cancel_task {
            self.tool.cancel_probe_task(task_id);
        }
    }

    pub(super) fn render_close_guard_modal(&mut self, ctx: &egui::Context) {
        if !self.close_warning {
            return;
        }
        if self.window_close_allowed() {
            self.close_warning = false;
            return;
        }
        let l = self.tool.language();
        let mut stop_and_close = false;
        let modal = kit::window_modal(ctx, "standalone-close-guard").show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 48.).clamp(240., 400.));
            ui.heading(l.t("Operation in progress", "操作正在进行"));
            ui.label(l.t(
                "A probe operation is still active. Cancel it before closing the window so the probe shuts down cleanly.",
                "仍有探针任务正在运行。请先中止操作再关闭窗口，以确保探针安全释放。",
            ));
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(kit::danger_button(ui, l.t("Stop & close", "中止并关闭")))
                    .clicked()
                {
                    stop_and_close = true;
                }
                if ui.button(l.t("Keep running", "继续运行")).clicked() {
                    self.close_warning = false;
                }
            });
        });
        if modal.is_top_modal
            && !modal.any_popup_open
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.close_warning = false;
        }
        if stop_and_close {
            self.close_warning = false;
            self.tool.emergency_stop();
            self.shutdown();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    pub(super) fn render_status_feedback(&mut self, ctx: &egui::Context) {
        let l = self.tool.language();
        let host = self.tool.host_mut();
        if let Some(error) = &host.error {
            let mut dismiss = false;
            egui::TopBottomPanel::top("standalone-error").show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    dismiss = ui
                        .small_button("×")
                        .on_hover_text(l.t("Dismiss error", "关闭错误提示"))
                        .clicked();
                    ui.colored_label(ui.visuals().error_fg_color, error);
                });
            });
            if dismiss {
                host.error = None;
            }
        }
        if !host.note.is_empty() {
            self.toast = Some((std::mem::take(&mut host.note), Instant::now()));
        }
        let ttl = Duration::from_millis(3500);
        let Some((message, started)) = &self.toast else {
            return;
        };
        let remaining = ttl.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(remaining.min(Duration::from_millis(70)));
        let mut dismiss = false;
        egui::Area::new(egui::Id::new("standalone-toast"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16., -18.))
            .show(ctx, |ui| {
                ui.set_opacity((remaining.as_secs_f32() / 0.35).min(1.));
                egui::Frame::popup(ui.style())
                    .corner_radius(kit::RADIUS_MD)
                    .show(ui, |ui| {
                        ui.set_max_width(380.);
                        ui.horizontal_wrapped(|ui| {
                            dismiss = ui
                                .small_button("×")
                                .on_hover_text(l.t("Dismiss notice", "关闭提示"))
                                .clicked();
                            ui.label(message);
                        });
                    });
            });
        if dismiss {
            self.toast = None;
        }
    }

    pub(super) fn handle_file_drop(&mut self, ctx: &egui::Context) {
        let files = ctx.input(|input| input.raw.dropped_files.clone());
        for file in files {
            if let Some(path) = file.path {
                self.tool.handle_dropped_file(&path);
                self.dropped_flash = Some(Instant::now());
            }
        }
    }

    pub(super) fn render_drop_overlay(&mut self, ctx: &egui::Context) {
        let hovered = ctx.input(|input| !input.raw.hovered_files.is_empty());
        if let Some(at) = self.dropped_flash {
            if at.elapsed() > Duration::from_millis(600) {
                self.dropped_flash = None;
            }
        }
        if !hovered {
            return;
        }
        let l = self.tool.language();
        egui::Area::new(egui::Id::new("standalone-drop-overlay"))
            .order(egui::Order::Foreground)
            .fixed_pos(ctx.screen_rect().min)
            .show(ctx, |ui| {
                let rect = ctx.screen_rect().shrink(12.);
                let painter = ui.painter();
                let palette = kit::SemanticPalette::from_visuals(ui.visuals());
                painter.rect_filled(
                    rect,
                    egui::CornerRadius::same(kit::RADIUS_MD),
                    palette.primary.linear_multiply(0.14),
                );
                painter.rect_stroke(
                    rect,
                    egui::CornerRadius::same(kit::RADIUS_MD),
                    egui::Stroke::new(2_f32, palette.primary),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    l.t(
                        "Drop file to load into programmer",
                        "拖放文件以载入烧录路径",
                    ),
                    egui::FontId::proportional(17.),
                    ui.visuals().strong_text_color(),
                );
            });
    }
}
