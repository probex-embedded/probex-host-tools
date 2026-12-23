// SPDX-License-Identifier: BSD-3-Clause

use super::*;

impl App {
    pub(crate) fn voltage_modal(&mut self, ctx: &egui::Context) {
        let Some((probe, preset)) = self.voltage_confirmation.clone() else {
            return;
        };
        let l = self.prefs.language;
        let mut confirm = false;
        let mut cancel = false;
        kit::window_modal(ctx, "confirm-fixed-voltage").show(ctx, |ui| {
            ui.set_max_width(440.);
            ui.heading(l.t("Confirm fixed signal level", "确认固定信号电平"));
            ui.strong(format!("{probe} · {}", preset.label()));
            ui.label(l.t(
                "Confirm that this level matches the target I/O voltage. A mismatch may damage the target.",
                "请确认所选电平与目标板 I/O 电压一致。电平失配可能损坏目标板。",
            ));
            ui.horizontal(|ui| {
                confirm = ui.button(l.t("Apply fixed level", "应用固定电平")).clicked();
                cancel = ui.button(l.t("Cancel", "取消")).clicked();
            });
        });
        if confirm || cancel || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.voltage_confirmation = None;
        }
        if confirm && self.selected == probe {
            self.apply_electrical_preset(probe, preset);
        }
    }

    pub(super) fn apply_electrical_preset(&mut self, probe: String, preset: VoltagePreset) {
        let Some(task_id) = self.begin_task(
            crate::task_manager::TaskKind::VoltageWrite,
            "Set probe signal level",
            false,
        ) else {
            return;
        };
        let runtime = self.runtime.clone();
        let target = probe.clone();
        self.run_async(
            crate::app::async_ops::Operation::VoltageWrite,
            move || {
                runtime
                    .set_electrical_preset(&target, preset)
                    .map_err(format_error)
            },
            move |app, result| {
                app.finish_task(
                    Some(task_id),
                    result.as_ref().map(|_| ()).map_err(Clone::clone),
                );
                if app.selected != probe {
                    return;
                }
                match result {
                    Ok(result) => {
                        app.inspect();
                        app.note =
                            electrical_preset_note(app.prefs.language, result.reconnect_required);
                    }
                    Err(error) => app.error = Some(error),
                }
            },
        );
    }
}

fn electrical_preset_note(l: Language, reconnect: bool) -> String {
    if reconnect {
        l.t(
            "Level applied. Reconnect the target.",
            "电平已应用（需重新连接目标）。",
        )
    } else {
        l.t("Level applied.", "电平已应用。")
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn electrical_preset_note_explains_when_to_reconnect() {
        assert_eq!(
            electrical_preset_note(Language::Chinese, true),
            "电平已应用（需重新连接目标）。"
        );
        assert_eq!(
            electrical_preset_note(Language::English, false),
            "Level applied."
        );
    }
}
