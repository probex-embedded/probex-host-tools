// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use eframe::egui::{self, ComboBox};
use std::collections::BTreeSet;

pub(super) fn keyboard_row(current: Option<usize>, movement: i8, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match current {
        Some(row) => row
            .saturating_add_signed(isize::from(movement))
            .min(len - 1),
        None if movement < 0 => len - 1,
        None => 0,
    })
}

impl Link {
    pub(crate) fn clock_selector(
        self,
        ui: &mut egui::Ui,
        l: Language,
        selector: ComboBox,
        setting: &mut u32,
        clocks: &[u32],
    ) {
        if *setting != 0 && !clock_choices(clocks).any(|hz| hz == *setting) {
            if self.is_wch() {
                ui.label(l.t(
                    "Unsupported clock. Choose Auto or a listed rate.",
                    "不支持此频率，请选择自动或列表中的频率。",
                ));
            } else {
                *setting = 0;
            }
        }
        let automatic = l.t("Automatic", "自动");
        let auto = self.recommended(clocks).map_or_else(
            || automatic.to_owned(),
            |hz| format!("{automatic} · {}", clock_label(hz)),
        );
        ui.add_enabled_ui(!clocks.is_empty(), |ui| {
            selector
                .height(265.)
                .selected_text(if *setting == 0 {
                    auto.clone()
                } else {
                    clock_label(*setting)
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(setting, 0, auto);
                    for hz in clock_choices(clocks) {
                        ui.selectable_value(setting, hz, clock_label(hz));
                    }
                });
        });
    }
}

impl Picker {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        l: Language,
        programming: bool,
        recent: &[Selection],
    ) -> bool {
        let search_id = ui.make_persistent_id("target-search");
        let focused = ui.memory(|memory| memory.has_focus(search_id));
        let (movement, enter) = if focused {
            ui.input_mut(|input| {
                let down = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
                let up = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
                (
                    i8::from(down) - i8::from(up),
                    input.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
                )
            })
        } else {
            (0, false)
        };
        let mut recent_choice = None;
        let mut recent = recent
            .iter()
            .filter(|s| programming || !s.programming_only())
            .take(5)
            .peekable();
        if recent.peek().is_some() {
            ui.horizontal_wrapped(|ui| {
                ui.label(l.t("Recent", "最近目标"));
                for selection in recent {
                    if ui.small_button(selection.label()).clicked() {
                        recent_choice = Some(selection);
                    }
                }
            });
        }
        if let Some(selection) = recent_choice {
            let before = self.selection();
            self.restore(Some(selection));
            if self.selected.is_some() {
                return true;
            }
            self.restore(before.as_ref());
        }
        let input = ui.add(
            kit::input(&mut self.search, ui.available_width())
                .id(search_id)
                .hint_text(l.t(
                    "Search model, manufacturer, series or board",
                    "搜索型号、厂商、系列或板卡",
                )),
        );
        if std::mem::take(&mut self.focus_search) {
            input.request_focus();
        }
        let old_scope = (self.architecture, self.board);
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(
                &mut self.architecture,
                None,
                l.t("All architectures", "全部架构"),
            );
            ui.selectable_value(&mut self.architecture, Some("RISC-V"), "RISC-V");
            ui.selectable_value(&mut self.architecture, Some("Cortex-M"), "Cortex-M");
            if programming {
                ui.selectable_value(&mut self.architecture, Some("Cortex-A"), "Cortex-A");
            }
            ui.separator();
            ui.selectable_value(&mut self.board, None, l.t("All targets", "全部目标"));
            ui.selectable_value(&mut self.board, Some(false), "MCU / SoC");
            ui.selectable_value(
                &mut self.board,
                Some(true),
                l.t("Development board", "开发板"),
            );
        });
        if old_scope != (self.architecture, self.board) {
            self.vendor = None;
            self.series = None;
        }
        let scope = || {
            self.entries.iter().filter(|entry| {
                self.architecture
                    .is_none_or(|arch| entry.architecture() == arch)
                    && self.board.is_none_or(|board| entry.board == board)
            })
        };
        kit::columns(ui, 0.52, 412., |column, ui| {
            if column == 0 {
                let vendors = scope().map(Entry::manufacturer).collect();
                let all = l.t("Any manufacturer", "全部厂商");
                if manufacturer_select(ui, "target-vendor", l, vendors, &mut self.vendor, all) {
                    self.series = None;
                }
            } else {
                let series: BTreeSet<_> = scope()
                    .filter(|entry| {
                        self.vendor
                            .as_ref()
                            .is_none_or(|vendor| entry.manufacturer() == vendor)
                    })
                    .map(|entry| entry.series.as_str())
                    .collect();
                let all = l.t("Any series", "全部系列");
                kit::caption(ui, l.t("Series", "系列"));
                ui.add_enabled_ui(self.vendor.is_some(), |ui| {
                    ComboBox::from_id_salt("target-series")
                        .width(ui.available_width())
                        .height(260.)
                        .truncate()
                        .selected_text(self.series.as_deref().unwrap_or(all))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.series, None, all);
                            for name in series {
                                ui.selectable_value(&mut self.series, Some(name.to_owned()), name);
                            }
                        });
                });
            }
        });
        let query = self.search.trim().to_lowercase();
        let mut groups = BTreeSet::new();
        let hits: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                self.architecture
                    .is_none_or(|arch| e.architecture() == arch)
                    && self.board.is_none_or(|board| e.board == board)
                    && self.vendor.as_ref().is_none_or(|v| e.manufacturer() == v)
                    && self.series.as_ref().is_none_or(|s| e.series == *s)
                    && query
                        .split_whitespace()
                        .all(|token| e.search.contains(token))
            })
            .filter(|(_, entry)| groups.insert(entry.group()))
            .collect();
        let current = self.model.and_then(|model| {
            hits.iter()
                .position(|(_, entry)| self.entries[model].group() == entry.group())
        });
        let moved = (movement != 0)
            .then(|| keyboard_row(current, movement, hits.len()))
            .flatten();
        if let Some(row) =
            moved.or_else(|| (enter && current.is_none() && !hits.is_empty()).then_some(0))
        {
            self.model = Some(hits[row].0);
            self.selected = None;
        }
        kit::caption(ui, l.t("Matching targets", "匹配目标"));
        let mut model = None;
        if hits.is_empty() {
            ui.label(l.t("No matching targets", "没有匹配的目标"));
        } else {
            let row_height = ui.spacing().interact_size.y;
            let height = (ui.ctx().screen_rect().height() * 0.33).clamp(88., 260.);
            let mut scroll = egui::ScrollArea::vertical()
                .id_salt((
                    "target-matches",
                    &query,
                    self.architecture,
                    self.board,
                    &self.vendor,
                    &self.series,
                ))
                .max_height(height);
            if let Some(row) = moved {
                let row_size = row_height + ui.spacing().item_spacing.y;
                scroll =
                    scroll.vertical_scroll_offset((row_size * row as f32 - height * 0.5).max(0.));
            }
            scroll.show_rows(ui, row_height, hits.len(), |ui, rows| {
                for row in rows {
                    let (index, entry) = hits[row];
                    let selected = self
                        .model
                        .is_some_and(|model| self.entries[model].group() == entry.group());
                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), row_height),
                        egui::Sense::click(),
                    );
                    if selected {
                        ui.painter().rect_filled(
                            rect,
                            egui::CornerRadius::same(2),
                            ui.visuals().selection.bg_fill,
                        );
                    } else if response.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            egui::CornerRadius::same(2),
                            ui.visuals().faint_bg_color,
                        );
                    }
                    ui.painter().hline(
                        rect.x_range(),
                        rect.bottom(),
                        egui::Stroke::new(0.5_f32, ui.visuals().window_stroke.color),
                    );
                    let mut row_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(rect.shrink2(egui::vec2(8., 0.)))
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    // The whole row owns the click, including the model and vendor labels.
                    row_ui.style_mut().interaction.selectable_labels = false;
                    row_ui.allocate_ui_with_layout(
                        egui::vec2(178., row_height),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(egui::RichText::new(&entry.model).strong())
                                    .truncate(),
                            );
                        },
                    );
                    row_ui.add(
                        egui::Label::new(
                            egui::RichText::new(manufacturer_label(l, entry.manufacturer())).weak(),
                        )
                        .truncate(),
                    );
                    row_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (badge_text, badge_color, dot_color) = if entry.pack_board.is_some() {
                            (
                                l.t("Pack board", "设备包板卡"),
                                ui.visuals().hyperlink_color,
                                None,
                            )
                        } else if entry.builtin {
                            (
                                l.t("Built-in", "内置算法"),
                                ui.visuals().hyperlink_color,
                                Some(ui.visuals().hyperlink_color),
                            )
                        } else if entry.arm {
                            (
                                l.t("Needs DFP", "需导入 DFP"),
                                ui.visuals().weak_text_color(),
                                None,
                            )
                        } else {
                            (
                                l.t("Info only", "仅信息"),
                                ui.visuals().weak_text_color(),
                                None,
                            )
                        };
                        egui::Frame::new()
                            .fill(ui.visuals().faint_bg_color)
                            .corner_radius(egui::CornerRadius::same(8))
                            .inner_margin(egui::Margin::symmetric(7, 1))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.;
                                    if let Some(dot) = dot_color {
                                        let (dot_rect, _) = ui.allocate_exact_size(
                                            egui::vec2(6., 6.),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().circle_filled(dot_rect.center(), 3., dot);
                                    }
                                    ui.label(
                                        egui::RichText::new(badge_text).small().color(badge_color),
                                    );
                                });
                            });
                        ui.label(egui::RichText::new(entry.architecture()).small().weak());
                    });
                    if response
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        model = Some(index);
                    }
                }
            });
        }
        if let Some(index) = model {
            self.model = Some(index);
            self.selected = None;
        }
        if enter && hits.is_empty() {
            return false;
        }
        let Some(model) = self.model else {
            return false;
        };
        let entry = &self.entries[model];
        let only_programmable = programming
            && self
                .entries
                .iter()
                .any(|candidate| candidate.group() == entry.group() && candidate.programmable);
        let mut processors = BTreeSet::new();
        let cores: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, candidate)| candidate.group() == entry.group())
            .filter(|(_, candidate)| !only_programmable || candidate.programmable)
            .filter(|(_, candidate)| {
                processors.insert((candidate.processor.as_deref(), candidate.core_ap.as_ref()))
            })
            .collect();
        if cores.len() == 1 {
            self.selected = Some(cores[0].0);
        } else {
            kit::caption(
                ui,
                if programming {
                    l.t("Flashloader core", "Flashloader 执行核")
                } else {
                    l.t("Target core", "目标核")
                },
            );
            let mut core = self.selected;
            let label = |entry: &Entry| match &entry.core_ap {
                Some((_, ap)) => format!("{} · AP{ap}", entry.core_label()),
                None => entry.core_label().to_owned(),
            };
            let picker = ComboBox::from_id_salt("target-processor")
                .width(ui.available_width())
                .selected_text(
                    core.map(|i| label(&self.entries[i]))
                        .unwrap_or_else(|| l.t("Select a core", "选择核").to_owned()),
                )
                .show_ui(ui, |ui| {
                    for (index, entry) in cores {
                        ui.selectable_value(&mut core, Some(index), label(entry));
                    }
                });
            self.selected = core;
            if enter && self.selected.is_none() {
                picker.response.request_focus();
            }
        }
        enter && self.selected.is_some()
    }
}
