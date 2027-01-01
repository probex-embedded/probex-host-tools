// SPDX-License-Identifier: BSD-3-Clause

use super::*;

impl App {
    pub(crate) fn dfp_query_modal(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let active_transfer = self.transfer.as_ref().and_then(|job| job.task_id);
        let active_gdb = self.gdb_task;
        self.dfp_queries.retain(|(task_id, query, _)| {
            query.deadline > now
                && task_id.is_none_or(|id| {
                    Some(id) == active_transfer
                        || Some(id) == active_gdb
                        || self.mission.tasks.probe_tasks().any(|t| t.id == id)
                })
        });
        let Some((_, query, entry)) = self.dfp_queries.front_mut() else {
            return;
        };
        let lang = self.prefs.language;
        let mut answer = None;
        let dialog_width = (ctx.screen_rect().width() - 36.).clamp(0., 420.);
        kit::window_modal(ctx, "dfp-query").show(ctx, |ui| {
            ui.set_width(dialog_width);
            ui.heading(lang.t("Target script", "目标脚本"));
            ui.label(&query.message);
            if matches!(query.kind, programmer::QueryKind::Value(_)) {
                ui.text_edit_singleline(entry);
            }
            ui.horizontal_wrapped(|ui| match query.kind {
                programmer::QueryKind::Choices(choices) => {
                    for &choice in choices {
                        let label = match choice {
                            1 => lang.t("OK", "确定"),
                            2 => lang.t("Cancel", "取消"),
                            3 => lang.t("Yes", "是"),
                            4 => lang.t("No", "否"),
                            _ => continue,
                        };
                        if ui.button(label).clicked() {
                            answer = Some(choice);
                        }
                    }
                }
                programmer::QueryKind::Value(default) => {
                    let input = entry.trim();
                    let parsed = input
                        .strip_prefix("0x")
                        .or_else(|| input.strip_prefix("0X"))
                        .map_or_else(|| input.parse(), |hex| u64::from_str_radix(hex, 16));
                    if ui
                        .add_enabled(parsed.is_ok(), egui::Button::new(lang.t("OK", "确定")))
                        .clicked()
                    {
                        answer = parsed.ok();
                    }
                    if ui.button(lang.t("Cancel", "取消")).clicked() {
                        answer = Some(default);
                    }
                }
            });
        });
        if let Some(answer) = answer {
            if let Some((_, query, _)) = self.dfp_queries.pop_front() {
                let _ = query.answer.send(answer);
            }
        }
    }

    pub(crate) fn transfer_modal(&mut self, ctx: &egui::Context) {
        let l = self.prefs.language;
        let inline_gdb = self
            .transfer
            .as_ref()
            .and_then(|job| job.task_id)
            .is_some_and(|id| Some(id) == self.gdb_task);
        let page = self.page;
        let mut next_page = None;
        let mut dock_console = None;
        let mut reset = false;
        let outcome = {
            let Some(job) = &mut self.transfer else {
                return;
            };
            crate::shared::transfer_ui::draw_transfer_modal(
                ctx,
                l,
                job,
                &self.mission.tasks,
                |ui, result, kind, should_close| {
                    if result.is_ok()
                        && kind == TransferKind::Programmer
                        && !self.program_mode.programming_only()
                        && !inline_gdb
                        && page == Page::Programmer
                    {
                        reset = ui.button(l.t("Reset & Run", "复位并运行")).clicked();
                        for (uart, label) in [
                            (false, l.t("Dock RTT", "停靠 RTT")),
                            (true, l.t("Dock UART", "停靠 UART")),
                        ] {
                            if ui.button(label).clicked() {
                                dock_console = Some(uart);
                            }
                        }
                        if ui.button(l.t("Open GDB", "打开 GDB")).clicked() {
                            next_page = Some(Page::Gdb);
                        }
                        if reset || dock_console.is_some() || next_page.is_some() {
                            *should_close = true;
                        }
                    }
                },
            )
        };
        if let Some(uart) = dock_console {
            self.prefs.show_uart = uart;
            self.prefs.console_dock_open = true;
            self.save_prefs();
        }
        if outcome.close || next_page.is_some() || reset {
            self.transfer = None;
        }
        if let Some(id) = outcome.cancel_task {
            self.cancel_probe_task(id);
        }
        if let Some(page) = next_page {
            self.page = page;
        }
        if reset {
            self.request_target_reset();
        }
    }
}
