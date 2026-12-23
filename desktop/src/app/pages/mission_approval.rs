// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;

impl App {
    pub(crate) fn approval_modal(&mut self, ctx: &egui::Context) {
        let Some((request, remaining)) = self.mission.approval_for_modal() else {
            return;
        };
        let request = request.clone();
        ctx.request_repaint_after(Duration::from_millis(100).min(remaining));
        let l = self.prefs.language;
        let submitting = self
            .async_ops
            .in_flight(crate::app::async_ops::Operation::Approval);
        let mut choice = None;
        kit::window_modal(ctx, "agent-approval").show(ctx, |ui| {
            ui.set_max_width(560.0);
            ui.heading(l.t("Approval required", "需要人工审批"));
            ui.label(egui::RichText::new(&request.summary).size(18.).strong());
            ui.add_space(6.);
            ui.horizontal_wrapped(|ui| {
                kit::status(
                    ui,
                    &format!("{:?}", request.risk),
                    kit::SemanticPalette::from_visuals(ui.visuals()).warning,
                );
                ui.monospace(&request.tool);
                ui.label(format!("#{}", request.req_id));
            });
            let fraction = approval_progress(remaining, request.timeout_ms);
            ui.add(egui::ProgressBar::new(fraction).text(format!(
                "{} {:.1} s",
                l.t("Time remaining", "剩余"),
                remaining.as_secs_f32()
            )));
            egui::CollapsingHeader::new(l.t("Raw parameters (JSON)", "查看原始参数 (JSON)"))
                .default_open(false)
                .show(ui, |ui| kit::code(ui, &request.params.to_string()));
            ui.add_space(8.);
            choice = approval_buttons(ui, l, submitting, request.risk);
        });
        if let Some((decision, remember)) = choice {
            self.submit_approval_choice(request.req_id, request.risk, decision, remember);
        }
    }
}

fn approval_progress(remaining: Duration, timeout_ms: u64) -> f32 {
    (remaining.as_secs_f32() / Duration::from_millis(timeout_ms.max(1)).as_secs_f32())
        .clamp(0.0, 1.0)
}

pub(super) fn approval_buttons(
    ui: &mut egui::Ui,
    l: Language,
    submitting: bool,
    risk: ApprovalRisk,
) -> Option<(ApprovalDecision, bool)> {
    ui.horizontal_wrapped(|ui| {
        let allow = ui.add_enabled(
            !submitting,
            kit::success_button(ui, l.t("Allow once", "允许一次")),
        );
        let remember = matches!(
            risk,
            ApprovalRisk::EraseChip | ApprovalRisk::Power | ApprovalRisk::Bootloader
        ) && ui
            .add_enabled(
                !submitting,
                egui::Button::new(l.t("Allow while daemon runs", "守护进程运行期间允许同类")),
            )
            .clicked();
        let deny = ui.add_enabled(!submitting, kit::danger_button(ui, l.t("Deny", "拒绝")));
        if submitting {
            ui.spinner();
            ui.label(l.t("Submitting decision…", "正在提交审批决定…"));
        }
        if allow.clicked() {
            Some((ApprovalDecision::Allow, false))
        } else if remember {
            Some((ApprovalDecision::Allow, true))
        } else if deny.clicked() {
            Some((
                ApprovalDecision::Deny {
                    reason: l
                        .t("Denied by Desktop operator", "桌面端操作员已拒绝")
                        .into(),
                },
                false,
            ))
        } else {
            None
        }
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_progress_is_finite_and_bounded() {
        assert_eq!(approval_progress(Duration::ZERO, 0), 0.0);
        assert_eq!(approval_progress(Duration::from_millis(500), 1000), 0.5);
        assert_eq!(approval_progress(Duration::from_secs(2), 1000), 1.0);
    }
}
