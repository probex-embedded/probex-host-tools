// SPDX-License-Identifier: BSD-3-Clause

use super::*;

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shutdown();
    }
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        if self.prefs.use_native_decorations {
            egui::Rgba::from(visuals.panel_fill).to_array()
        } else {
            [0.; 4]
        }
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.update_frame(ctx);
    }
}

impl App {
    pub(crate) fn update_frame(&mut self, ctx: &egui::Context) {
        self.poll();
        self.handle_shortcuts(ctx);
        self.mission.tick(Instant::now());
        self.remember_workspace_if_due();
        self.sync_context_if_due();
        self.poll_usb_if_due(ctx.input(|input| input.focused));
        kit::fit_window_to_display(ctx, &mut self.window_display);
        kit::align_controls(ctx);
        ctx.request_repaint_after(Duration::from_millis(
            if self.pending || self.mission.tasks.is_any_probe_busy() {
                50
            } else {
                250
            },
        ));
        let radius = if self.prefs.use_native_decorations {
            0
        } else {
            kit::window_radius(ctx)
        };
        if radius != 0 {
            kit::resize_window(ctx);
        }
        self.connection_header(ctx);
        self.navigation(ctx, radius);
        self.status_feedback(ctx);
        self.file_watch_notice(ctx);
        self.mission_drawer(ctx, radius);
        // Navigation owns the left corner. The drawer can cover the right even mid-animation.
        let mut bottom_corners = egui::CornerRadius::ZERO;
        if ctx.available_rect().right() >= ctx.screen_rect().right() {
            bottom_corners.se = radius;
        }
        self.status_bar(ctx, std::mem::take(&mut bottom_corners));
        if self.page == Page::Programmer && self.program_target.target().is_some() {
            self.programmer_actions(ctx, std::mem::take(&mut bottom_corners));
        }
        if self.prefs.console_dock_open && self.page != Page::Rtt {
            self.console_dock(ctx, std::mem::take(&mut bottom_corners));
        }
        let frame = egui::Frame::new()
            .fill(ctx.style().visuals.panel_fill)
            .corner_radius(bottom_corners)
            .inner_margin(egui::Margin::symmetric(16, 8));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let compact = ui.available_width() < 620.;
            egui::ScrollArea::new([compact, true])
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if let Some(status) = self.selected_flash_loan() {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            super::flash_owner::description(self.prefs.language, &status),
                        );
                    }
                    if !self.target_ready()
                        && !matches!(
                            self.page,
                            Page::MissionControl
                                | Page::View
                                | Page::Rtt
                                | Page::Inspector
                                | Page::DfpPacks
                        )
                    {
                        self.target_empty(ui);
                        return;
                    }
                    match self.page {
                        Page::MissionControl => self.mission_control(ui),
                        Page::View => self.view(ui),
                        Page::Inspector => self.inspector(ui),
                        Page::Debugger => self.debugger(ui),
                        Page::Programmer => self.programmer(ui),
                        Page::DfpPacks => self.dfp_packs(ui),
                        Page::Gdb => self.gdb(ui),
                        Page::Rtt => self.console_ui(ui),
                        Page::Settings => self.settings(ui),
                        Page::Help => self.help(ui),
                        Page::About => self.about(ui),
                    }
                });
        });
        self.command_palette(ctx);
        self.show_target_dialog(ctx);
        self.transfer_modal(ctx);
        self.dfp_query_modal(ctx);
        self.voltage_modal(ctx);
        self.bootloader_modal(ctx);
        self.target_action_modal(ctx);
        self.inspector_confirmation(ctx);
        self.approval_modal(ctx);
        if self
            .jtag_queries
            .front_mut()
            .is_some_and(|dialog| dialog.show(ctx, self.prefs.language))
        {
            self.jtag_queries.pop_front();
        }
        self.handle_file_drop(ctx);
        self.write_led_brightness();
        self.poll_vtref_if_due();
        self.poll_file_watch(ctx);
        self.guard_window_close(ctx);
    }
}

impl App {
    pub(crate) fn window_close_allowed(&self) -> bool {
        self.transfer.as_ref().is_none_or(|job| !job.running)
    }

    pub(crate) fn guard_window_close(&mut self, ctx: &egui::Context) {
        if !self.window_close_allowed() && ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.note = self
                .prefs
                .language
                .t(
                    "Cancel the running operation before closing.",
                    "请先取消正在运行的操作，再关闭窗口。",
                )
                .into();
        }
    }
}
