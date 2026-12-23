// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;

impl App {
    pub(crate) fn settings(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let (old_language, old_theme) = (l, self.prefs.theme);
        let old_native = self.prefs.use_native_decorations;
        kit::page_title(ui, l.t("Settings", "设置"), "");
        kit::card(ui, l.t("Project", "项目"), |ui| {
            ui.horizontal_wrapped(|ui| {
                self.project_buttons(ui);
                if ui
                    .add_enabled(
                        !self
                            .async_ops
                            .in_flight(crate::app::async_ops::Operation::DiagnosticExport),
                        egui::Button::new(l.t("Export diagnostics…", "导出诊断包…")),
                    )
                    .on_hover_text(l.t(
                        "Save sanitized probe info, active target summary and recent errors as JSON.",
                        "将脱敏后的探针信息、当前目标摘要与最近错误记录导出为 JSON。",
                    ))
                    .clicked()
                {
                    self.export_diagnostics();
                }
            });
        });
        kit::card(ui, l.t("Language", "界面语言"), |ui| {
            ui.horizontal_wrapped(|ui| {
                if self.cjk {
                    kit::segmented(
                        ui,
                        &mut self.prefs.language,
                        &[
                            (Language::English, "English"),
                            (Language::Chinese, "简体中文"),
                        ],
                    );
                } else {
                    kit::segmented(
                        ui,
                        &mut self.prefs.language,
                        &[(Language::English, "English")],
                    );
                    ui.add_enabled(false, egui::Button::new("简体中文"));
                }
            });
            if !self.cjk {
                ui.weak("Install a system CJK font or set PROBEX_CJK_FONT to enable Chinese.");
            }
        });
        kit::card(ui, l.t("Appearance", "外观"), |ui| {
            crate::shared::prefs::draw_appearance_controls(
                ui,
                l,
                &mut self.prefs.theme,
                &mut self.prefs.use_native_decorations,
                crate::shared::prefs::desktop_sidebar_colors,
            );
        });
        if old_native != self.prefs.use_native_decorations {
            crate::shared::prefs::apply_window_decorations(
                ui.ctx(),
                self.prefs.use_native_decorations,
            );
            self.save_prefs();
        }
        if old_theme != self.prefs.theme || old_language != self.prefs.language {
            kit::configure(ui.ctx(), self.prefs.theme.visuals());
            self.save_prefs();
        }
    }
}
