// SPDX-License-Identifier: BSD-3-Clause

use super::{egui, kit, Language};
use crate::task_manager::CancelToken;
use probex_runtime::{
    jtag_chain::{parse_ir_lengths, JtagChain},
    JtagAction,
};
use std::sync::mpsc::Sender;

pub(crate) struct JtagDialog {
    chain: JtagChain,
    label: String,
    error: Option<String>,
    expected: Option<u32>,
    answer: Sender<JtagAction>,
    cancel: CancelToken,
    candidates: Vec<String>,
    input: String,
}

fn format_ir(lengths: &[u8]) -> String {
    lengths
        .iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

impl JtagDialog {
    pub(crate) fn new(
        chain: JtagChain,
        label: String,
        error: Option<String>,
        expected: Option<u32>,
        answer: Sender<JtagAction>,
        cancel: CancelToken,
    ) -> Self {
        let mut input = String::new();
        let mut candidates = Vec::new();
        if chain.layout != 1 {
            if chain.layout == 2 {
                input = format_ir(&chain.lengths());
            }
            // Keep alternative splits available after checking a manual layout.
            let mut capture = chain.clone();
            capture.layout = 0;
            candidates = capture.candidates().iter().map(|v| format_ir(v)).collect();
        }
        Self {
            chain,
            label,
            error,
            expected,
            answer,
            cancel,
            candidates,
            input,
        }
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context, l: Language) -> bool {
        if self.cancel.is_cancelled() {
            let _ = self.answer.send(JtagAction::Cancel);
            return true;
        }
        let screen = ctx.screen_rect();
        let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut action = None;
        let modal = kit::window_modal(ctx, "riscv-jtag-chain").show(ctx, |ui| {
            ui.set_width((screen.width() - 42.).clamp(0., 490.));
            ui.heading(if self.chain.layout == 0 {
                l.t("Check JTAG IR lengths", "确认 JTAG 指令寄存器长度")
            } else {
                l.t("Select a RISC-V TAP", "选择 RISC-V TAP")
            });
            ui.add(egui::Label::new(&self.label).truncate())
                .on_hover_text(&self.label);
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt(("tap-list", self.chain.layout))
                .max_height((screen.height() - 150.).clamp(64., 510.))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let colors = kit::SemanticPalette::from_visuals(ui.visuals());
                    ui.horizontal_wrapped(|ui| {
                        ui.strong("TDO → TDI");
                        ui.monospace(format!(
                            "{} TAP · IR {} {}",
                            self.chain.taps.len(),
                            self.chain.ir_bits,
                            l.t("bits", "位")
                        ));
                        match self.chain.layout {
                            0 => kit::badge(ui, l.t("Ambiguous IR", "IR 边界不明"), colors.warning),
                            1 => kit::badge(ui, l.t("Detected", "自动识别"), colors.success),
                            _ => kit::badge(ui, l.t("Manual layout", "手动布局"), colors.primary),
                        }
                    });
                    if let Some(error) = &self.error {
                        let message = match error.as_str() {
                            "The probe rejected this IR layout." => l.t(
                                "The probe rejected this IR layout.",
                                "探针未能验证此 IR 布局。请核对各段长度。",
                            ),
                            message => message,
                        };
                        ui.colored_label(colors.danger, message);
                    }
                    if let Some(id) = self.expected {
                        ui.label(format!(
                            "{}  0x{id:08X}",
                            l.t("Required IDCODE", "目标 IDCODE")
                        ));
                    }
                    let current = self.chain.layout == 1 || self.editor(ui, l, &mut action);
                    self.taps(ui, l, current, &mut action);
                });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if ui.button(l.t("Cancel", "取消")).clicked() {
                    action = Some(JtagAction::Cancel);
                }
                ui.weak(l.t(
                    "Selection applies to this session only.",
                    "选择仅在当前会话内有效。",
                ));
            });
        });
        if modal.should_close() || (escape && modal.is_top_modal) || self.cancel.is_cancelled() {
            action = Some(JtagAction::Cancel);
        }
        if let Some(action) = action {
            let _ = self.answer.send(action);
            return true;
        }
        false
    }

    /// An edited layout cannot use the previous verification results.
    fn editor(&mut self, ui: &mut egui::Ui, l: Language, action: &mut Option<JtagAction>) -> bool {
        let colors = kit::SemanticPalette::from_visuals(ui.visuals());
        kit::heading(
            ui,
            l.t("IR lengths in TAP order", "按 TAP 顺序填写 IR 位数"),
        );
        if self.candidates.is_empty() {
            ui.colored_label(colors.warning, l.t(
                "No candidate layout. Check the TAP order and IR lengths in the device manuals.",
                "没有可用的候选布局。请查阅器件手册，核对 TAP 顺序和 IR 位数。",
            ));
        } else if self.chain.layout == 2 {
            ui.collapsing(l.t("Other possible layouts", "其他候选布局"), |ui| {
                self.show_candidates(ui);
            });
        } else {
            ui.weak(l.t(
                "Choose a possible layout or enter lengths, then verify with the probe.",
                "点选候选布局或输入各段位数，再用探针验证。",
            ));
            self.show_candidates(ui);
        }
        let mut current = false;
        let mut hint = None;
        ui.horizontal_wrapped(|ui| {
            let width = (ui.available_width() - 128.).max(80.);
            ui.add(kit::input(&mut self.input, width).char_limit(96)
                .font(egui::TextStyle::Monospace).hint_text(l.t("e.g. 5,8", "例如 5,8")));
            let lengths = parse_ir_lengths(&self.input).and_then(|lengths| {
                self.chain.validate_lengths(&lengths)?;
                Ok(lengths)
            });
            current = self.chain.layout == 2 && lengths.as_ref().is_ok_and(|v| *v == self.chain.lengths());
            let verify = kit::primary_enabled(ui, lengths.is_ok() && !current, l.t("Verify layout", "验证布局"));
            match lengths {
                Ok(lengths) if verify.clicked() => *action = Some(JtagAction::Verify(lengths)),
                Err(error) if !self.input.trim().is_empty() => {
                    hint = Some(if l == Language::Chinese {
                        format!("按顺序输入 {} 段，共 {} 位。每段至少 2 位且从 01 开始，至少一个带 IDCODE 的 TAP 需达到 5 位。",
                            self.chain.taps.len(), self.chain.ir_bits)
                    } else {
                        error
                    });
                }
                _ => {}
            }
        });
        if let Some(hint) = hint {
            ui.colored_label(colors.warning, hint);
        }
        ui.separator();
        current
    }

    fn show_candidates(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for candidate in &self.candidates {
                let button = egui::Button::new(egui::RichText::new(candidate).monospace())
                    .selected(self.input == *candidate)
                    .wrap_mode(egui::TextWrapMode::Extend);
                if ui.add(button).clicked() {
                    self.input.clone_from(candidate);
                }
            }
        });
    }

    fn taps(&self, ui: &mut egui::Ui, l: Language, current: bool, action: &mut Option<JtagAction>) {
        let colors = kit::SemanticPalette::from_visuals(ui.visuals());
        let mut matches = false;
        egui::ScrollArea::horizontal().show(ui, |ui| {
            egui::Grid::new("riscv-taps")
                .striped(true)
                .spacing([18., 4.])
                .show(ui, |ui| {
                    for heading in ["TAP", "IDCODE", "IR", l.t("Status", "状态"), ""] {
                        kit::caption(ui, heading);
                    }
                    ui.end_row();
                    for (i, tap) in self.chain.taps.iter().enumerate() {
                        let allowed =
                            tap.state == 1 && self.expected.is_none_or(|id| id == tap.idcode);
                        matches |= allowed;
                        ui.monospace(i.to_string());
                        if tap.idcode == 0 {
                            ui.weak("BYPASS");
                        } else {
                            ui.monospace(format!("0x{:08X}", tap.idcode));
                        }
                        ui.monospace(if tap.ir_bits == 0 {
                            "—".into()
                        } else {
                            tap.ir_bits.to_string()
                        });
                        let (text, color) = match tap.state {
                            1 if !allowed => (l.t("ID mismatch", "ID 不匹配"), colors.warning),
                            1 if current => (l.t("Verified DTM", "已验证 DTM"), colors.success),
                            2 | 1 => (l.t("Unverified", "未验证"), colors.warning),
                            _ => (l.t("Excluded", "已排除"), ui.visuals().weak_text_color()),
                        };
                        ui.colored_label(color, text);
                        let use_tap = format!("{} {i}", l.t("Use TAP", "选择 TAP"));
                        if kit::primary_enabled(ui, current && allowed, &use_tap).clicked() {
                            *action = Some(JtagAction::Select(i));
                        }
                        ui.end_row();
                    }
                });
        });
        if self
            .expected
            .is_some_and(|id| !self.chain.taps.iter().any(|tap| tap.idcode == id))
        {
            ui.colored_label(
                colors.warning,
                l.t(
                    "No TAP has the required IDCODE. Check the selected target.",
                    "链上没有匹配的 IDCODE。请核对所选目标。",
                ),
            );
        } else if current && !matches {
            ui.colored_label(
                colors.warning,
                if self.expected.is_some() {
                    l.t(
                        "No verified DTM matches the required IDCODE.",
                        "没有与目标 IDCODE 匹配的已验证 DTM。",
                    )
                } else {
                    l.t(
                        "No DTM verified. Check the target and JTAG layout.",
                        "未验证到 DTM。请检查目标和 JTAG 布局。",
                    )
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task_manager::{ProbeTaskManager, TaskKind};
    use probex_runtime::jtag_chain::JtagTap;

    const ID: u32 = 0x10307A6D;

    fn interact(ambiguous: bool, expected: u32, clicks: &[&str]) -> JtagAction {
        let chain = JtagChain {
            generation: 1,
            ir_bits: 13,
            capture: if ambiguous { 0x25 } else { 0x21 },
            layout: u8::from(!ambiguous),
            taps: [5, 8]
                .into_iter()
                .map(|bits| JtagTap {
                    idcode: ID,
                    ir_bits: if ambiguous { 0 } else { bits },
                    state: if ambiguous { 2 } else { 1 },
                })
                .collect(),
        };
        let (_, cancel) = ProbeTaskManager::default()
            .begin_probe("test", TaskKind::Identify, "JTAG", true)
            .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut dialog = JtagDialog::new(chain, "Test".into(), None, Some(expected), tx, cancel);
        let ctx = egui::Context::default();
        kit::configure(&ctx, egui::Visuals::light());
        let mut closed = false;
        let mut frame = |events| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(720., 560.),
                )),
                events,
                ..Default::default()
            };
            ctx.run(input, |ctx| closed |= dialog.show(ctx, Language::English))
        };
        for &label in clicks {
            assert!(rx.try_recv().is_err(), "Dialog closed before {label}");
            // Let the modal and grid settle before locating the rendered button.
            frame(vec![]);
            frame(vec![]);
            let pos = frame(vec![])
                .shapes
                .into_iter()
                .find_map(|shape| match shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing button {label}"));
            for pressed in [true, false] {
                frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
        }
        assert!(closed);
        let action = rx.try_recv().unwrap();
        assert!(rx.try_recv().is_err());
        action
    }

    #[test]
    fn repeated_idcodes_select_by_tap_index() {
        assert!(matches!(
            interact(false, ID, &["Use TAP 1"]),
            JtagAction::Select(1)
        ));
    }

    #[test]
    fn candidate_requires_explicit_verification() {
        let action = interact(true, ID, &["5,8", "Use TAP 1", "Verify layout"]);
        assert!(matches!(action, JtagAction::Verify(bits) if bits == [5, 8]));
    }

    #[test]
    fn mismatched_id_is_disabled_and_cancel_still_works() {
        let action = interact(false, 0x1000563D, &["Use TAP 1", "Cancel"]);
        assert!(matches!(action, JtagAction::Cancel));
    }
}
