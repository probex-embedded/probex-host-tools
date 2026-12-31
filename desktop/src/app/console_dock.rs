// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use crate::{rtt_ui::Presentation, task_manager::TaskKind};

fn height_range(screen: f32, available: f32) -> std::ops::RangeInclusive<f32> {
    let max = (available - (screen * 0.42).max(260.))
        .max(54.)
        .min((screen * 0.48).max(160.));
    150_f32.min(max)..=max
}

impl App {
    pub(crate) fn toggle_console_dock(&mut self) {
        if self.page == Page::Rtt {
            self.page = Page::Programmer;
            self.prefs.console_dock_open = true;
        } else {
            self.prefs.console_dock_open = !self.prefs.console_dock_open;
        }
        self.save_prefs();
    }

    pub(crate) fn console_dock(&mut self, ctx: &egui::Context, corners: egui::CornerRadius) {
        let range = height_range(ctx.screen_rect().height(), ctx.available_rect().height());
        let preferred = if self.prefs.console_dock_height > 0. {
            self.prefs.console_dock_height
        } else {
            234.
        };
        let height = preferred.clamp(*range.start(), *range.end());
        let l = self.prefs.language;
        let mut did_resize = false;
        let panel = egui::TopBottomPanel::bottom("console-dock")
            .frame(egui::Frame::side_top_panel(&ctx.style()).corner_radius(corners))
            .resizable(true)
            .default_height(height)
            .height_range(range)
            .show(ctx, |ui| {
                let screen_height = ui.available_height();
                let mut open_full = false;
                let mut close = false;
                ui.horizontal_wrapped(|ui| {
                    self.console_tabs(ui);
                    self.console_macro_bar(ui);
                    let status = if self.prefs.show_uart {
                        self.uart.connection_label()
                    } else {
                        self.rtt
                            .connected()
                            .then(|| l.t("RTT active", "RTT 已连接").to_owned())
                    };
                    if let Some(status) = status {
                        kit::status(
                            ui,
                            &status,
                            kit::SemanticPalette::from_visuals(ui.visuals()).success,
                        );
                    }
                    open_full = ui
                        .button(l.t("Open console page", "打开控制台页面"))
                        .clicked();
                    close = ui
                        .button("×")
                        .on_hover_text(l.t("Hide dock", "收起控制台"))
                        .clicked();
                });
                if open_full {
                    self.page = Page::Rtt;
                    return;
                }
                if close {
                    self.toggle_console_dock();
                    return;
                }
                did_resize = ui.input(|input| input.pointer.primary_down());
                let log_height =
                    (screen_height - if self.prefs.show_uart { 154. } else { 102. }).max(28.);
                egui::ScrollArea::vertical()
                    .id_salt("dock-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.console_body(ui, Some(log_height));
                    });
            });
        // Persist the panel's user-adjusted content height without treating a smaller window as a resize.
        let new_height = panel.response.rect.height();
        if did_resize && (height - new_height).abs() >= 3. && (preferred - new_height).abs() >= 3. {
            self.prefs.console_dock_height = new_height;
            self.save_prefs();
        }
    }

    fn console_tabs(&mut self, ui: &mut egui::Ui) {
        if kit::segmented(
            ui,
            &mut self.prefs.show_uart,
            &[(false, "SEGGER RTT"), (true, "UART (CDC)")],
        ) {
            self.save_prefs();
        }
    }

    pub(crate) fn console_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            self.console_tabs(ui);
            self.console_macro_bar(ui);
        });
        self.console_body(ui, None);
    }

    fn console_macro_bar(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let uart = self.prefs.show_uart;
        let can_send = if uart {
            self.uart.can_send()
        } else {
            self.rtt.can_send()
        };
        let action =
            crate::rtt_ui::terminal::macros(ui, &mut self.prefs.console_macros, l, can_send);
        if action.changed {
            self.save_prefs();
        }
        match action.send {
            Some(Ok(bytes)) if uart => self.uart.send_macro(bytes),
            Some(Ok(bytes)) => self.rtt.send_macro(bytes),
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
    }

    fn console_body(&mut self, ui: &mut egui::Ui, dock_height: Option<f32>) {
        let l = self.prefs.language;
        if self.prefs.show_uart {
            let probe = self.selected_debugger().cloned();
            self.uart.show(ui, probe.as_ref(), l, dock_height);
            return;
        }
        if dock_height.is_none() && !self.rtt_ready() && !self.rtt.active() {
            self.target_empty(ui);
            return;
        }
        let held = self.pending || self.busy() || !self.rtt_ready();
        let tasks = &mut self.mission.tasks;
        let selected = &self.selected;
        let task = &mut self.rtt_task;
        self.rtt.ui(
            ui,
            selected,
            self.hardware.as_ref().map(|hardware| &hardware.support),
            held,
            Presentation {
                chinese: l == Language::Chinese,
                trustzone_disabled: self.cortex.trustzone_disabled,
                dock_height,
            },
            || {
                let (id, cancel) = tasks
                    .begin_probe(selected, TaskKind::RttCapture, "SEGGER RTT capture", true)
                    .map_err(|active| {
                        format!("{} · {}", l.t("Probe is busy", "探针正忙"), active.label)
                    })?;
                *task = Some(id);
                let selector = JtagUi::new(
                    &self.tx,
                    self.hardware.as_ref(),
                    selected,
                    &self.rtt_target,
                    self.cortex.catalog.as_deref(),
                    &self.boards,
                );
                Ok((cancel, selector))
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docked_console_clamps_height_and_preserves_main_workspace() {
        for screen in [650., 800.] {
            let available = screen - 120.;
            let range = height_range(screen, available);
            assert!(available - range.end() >= 260.);
            assert!(available - range.end() >= screen * 0.42);
            assert!(*range.start() >= 150.);
        }
    }
}
