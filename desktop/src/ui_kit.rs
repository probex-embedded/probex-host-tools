// SPDX-License-Identifier: BSD-3-Clause

use eframe::egui::{
    self, vec2, Align, Button, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect,
    RichText, Sense, Stroke, StrokeKind, TextStyle, Ui,
};

mod chrome;
mod helpers;
pub mod icons;
mod tokens;
pub use chrome::{handle_window_drag, window_controls};
pub use helpers::{clock_range, clock_selector, copy_button, selected_clock};
pub use tokens::{SemanticPalette, RADIUS_LG, RADIUS_MD, RADIUS_SM};

pub const CONTROL_HEIGHT: f32 = 26.;

pub fn fit_window_to_display(ctx: &egui::Context, previous: &mut Option<(egui::Vec2, f32)>) {
    let monitor = ctx.input(|input| {
        let window = input.viewport();
        if [window.maximized, window.fullscreen, window.minimized].contains(&Some(true)) {
            None
        } else {
            window.monitor_size
        }
    });
    let Some(monitor) = monitor else {
        return;
    };
    let display = (monitor, ctx.pixels_per_point());
    if *previous == Some(display) {
        return;
    }
    *previous = Some(display);

    // The backend reports the whole display in points. Leave space for the desktop chrome.
    let limit = (monitor - vec2(24., 64.))
        .floor()
        .max(egui::Vec2::splat(1.));
    let min = vec2(720., 460.).min((limit * 0.85).floor().max(egui::Vec2::splat(1.)));
    ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(min));
    let size = ctx.screen_rect().size();
    let fitted = size.min(limit).max(min);
    if fitted != size {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(fitted));
    }
}

pub fn window_radius(ctx: &egui::Context) -> u8 {
    ctx.input(|input| {
        let window = input.viewport();
        if window.maximized == Some(true) || window.fullscreen == Some(true) {
            0
        } else {
            RADIUS_LG
        }
    })
}

pub fn resize_window(ctx: &egui::Context) {
    use egui::{CursorIcon, ResizeDirection, ViewportCommand};

    let Some(pointer) = ctx.pointer_hover_pos() else {
        return;
    };
    let bounds = ctx.screen_rect();
    if !bounds.contains(pointer) {
        return;
    }
    let axis = |near, far, threshold| {
        if near < threshold {
            -1
        } else if far < threshold {
            1
        } else {
            0
        }
    };
    let edges_x = (pointer.x - bounds.left(), bounds.right() - pointer.x);
    let edges_y = (pointer.y - bounds.top(), bounds.bottom() - pointer.y);
    let x = axis(edges_x.0, edges_x.1, 8.);
    let y = axis(edges_y.0, edges_y.1, 8.);
    let direction = match (x, y) {
        (0, 0) => return,
        (0, _) => (axis(edges_x.0, edges_x.1, 15.), y),
        (_, 0) => (x, axis(edges_y.0, edges_y.1, 15.)),
        _ => (x, y),
    };
    let (edge, cursor) = match direction {
        (-1, -1) => (ResizeDirection::NorthWest, CursorIcon::ResizeNwSe),
        (1, -1) => (ResizeDirection::NorthEast, CursorIcon::ResizeNeSw),
        (-1, 1) => (ResizeDirection::SouthWest, CursorIcon::ResizeNeSw),
        (1, 1) => (ResizeDirection::SouthEast, CursorIcon::ResizeNwSe),
        (-1, 0) => (ResizeDirection::West, CursorIcon::ResizeHorizontal),
        (1, 0) => (ResizeDirection::East, CursorIcon::ResizeHorizontal),
        (0, -1) => (ResizeDirection::North, CursorIcon::ResizeVertical),
        (0, 1) => (ResizeDirection::South, CursorIcon::ResizeVertical),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|input| input.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(edge));
    }
}

pub fn window_modal(ctx: &egui::Context, id: &str) -> egui::Modal {
    let modal = egui::Modal::new(egui::Id::new(id));
    ctx.layer_painter(modal.area.layer()).rect_filled(
        ctx.screen_rect(),
        CornerRadius::same(window_radius(ctx)),
        modal.backdrop_color,
    );
    modal.backdrop_color(Color32::TRANSPARENT)
}

pub fn configure(ctx: &egui::Context, visuals: egui::Visuals) {
    let mut style = (*ctx.style()).clone();
    style.visuals = visuals;
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(11.)),
        (TextStyle::Body, FontId::proportional(12.5)),
        (TextStyle::Button, FontId::proportional(12.5)),
        (TextStyle::Heading, FontId::proportional(15.)),
        (TextStyle::Monospace, FontId::monospace(12.)),
    ]
    .into();
    style.spacing.item_spacing = vec2(8., 6.);
    style.spacing.button_padding = vec2(9., 4.);
    style.spacing.interact_size = vec2(44., CONTROL_HEIGHT);
    style.spacing.menu_margin = Margin::same(5);
    style.spacing.combo_width = 160.;
    style.spacing.slider_width = 128.;
    ctx.set_style(style);
}

pub fn align_controls(ctx: &egui::Context) {
    let style = ctx.style();
    let font = TextStyle::Button.resolve(&style);
    let text_height = ctx.fonts(|fonts| fonts.row_height(&font));
    let content_height = text_height.max(style.spacing.icon_width);
    // The combo box lays out its content from the top padding before drawing its frame.
    let padding = ((CONTROL_HEIGHT - content_height) / 2.).max(0.);
    if style.spacing.button_padding.y != padding {
        ctx.style_mut(|style| style.spacing.button_padding.y = padding);
    }
}

pub fn heading(ui: &mut Ui, title: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().interact_size.y = 18.;
        ui.spacing_mut().item_spacing.x = 6.;
        let (bar, _) = ui.allocate_exact_size(vec2(3., 14.), Sense::hover());
        ui.painter()
            .rect_filled(bar, 1., ui.visuals().hyperlink_color);
        ui.label(
            RichText::new(title)
                .size(13.5)
                .strong()
                .color(ui.visuals().strong_text_color()),
        );
    });
}

pub fn card<T>(ui: &mut Ui, title: &str, draw: impl FnOnce(&mut Ui) -> T) -> T {
    card_to_bottom(ui, title, None, draw).0
}

pub fn card_to_bottom<T>(
    ui: &mut Ui,
    title: &str,
    target_bottom: Option<f32>,
    draw: impl FnOnce(&mut Ui) -> T,
) -> (T, f32) {
    ui.vertical(|ui| {
        ui.set_width(ui.available_width());
        if !title.is_empty() {
            heading(ui, title);
            ui.painter().hline(
                ui.max_rect().x_range(),
                ui.min_rect().bottom() + 2.,
                ui.visuals().window_stroke,
            );
            ui.add_space(3.);
        }
        let value = draw(ui);
        ui.add_space(2.);
        let bottom = ui.min_rect().bottom();
        if let Some(target) = target_bottom.filter(|&target| target > bottom) {
            ui.expand_to_include_y(target);
        }
        (value, bottom)
    })
    .inner
}

pub fn tile_grid(
    ui: &mut Ui,
    cols: usize,
    gap: f32,
    count: usize,
    mut draw: impl FnMut(usize, &mut Ui),
) {
    let cols = cols.max(1);
    let available = ui.available_width();
    let tile_w = ((available - gap * (cols - 1) as f32) / cols as f32)
        .floor()
        .max(80.);
    let mut index = 0;
    while index < count {
        let row_count = (count - index).min(cols);
        let top_left = ui.cursor().min;
        let max_bottom = ui.max_rect().bottom().max(top_left.y);
        let mut row_height = 0_f32;
        for c in 0..row_count {
            let offset = c as f32 * (tile_w + gap);
            let rect = Rect::from_min_max(
                top_left + vec2(offset, 0.),
                egui::pos2(top_left.x + offset + tile_w, max_bottom),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(Layout::top_down(Align::Min)),
            );
            child.set_width(tile_w);
            child.set_max_width(tile_w);
            draw(index + c, &mut child);
            row_height = row_height.max(child.min_rect().height());
        }
        ui.advance_cursor_after_rect(Rect::from_min_size(top_left, vec2(available, row_height)));
        index += row_count;
    }
}

pub fn metric_tile(
    ui: &mut Ui,
    label: &str,
    value: &str,
    detail: &str,
    accent: Color32,
    monospace: bool,
    bar: Option<f32>,
) {
    let visuals = ui.visuals().clone();
    let frame = Frame::new()
        .fill(visuals.window_fill)
        .corner_radius(CornerRadius::same(RADIUS_SM))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(38.);
            ui.spacing_mut().item_spacing.y = 2.;
            ui.spacing_mut().interact_size.y = 0.;
            ui.horizontal(|ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(label)
                            .size(10.)
                            .strong()
                            .color(visuals.weak_text_color()),
                    )
                    .truncate(),
                );
                if !detail.is_empty() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(detail)
                                    .size(10.5)
                                    .color(tokens::soft_tint_text(accent, visuals.dark_mode)),
                            )
                            .truncate(),
                        );
                    });
                }
            });
            let headline_h = ui
                .fonts(|f| f.row_height(&FontId::proportional(14.)))
                .ceil();
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), headline_h),
                Layout::left_to_right(Align::Center),
                |ui| {
                    let mut main = RichText::new(value)
                        .size(13.5)
                        .strong()
                        .color(visuals.strong_text_color());
                    if monospace {
                        main = main.monospace();
                    }
                    ui.add(egui::Label::new(main).truncate());
                },
            );
            if let Some(fraction) = bar {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 2.5), Sense::hover());
                let painter = ui.painter();
                painter.rect_filled(rect, 1., visuals.faint_bg_color);
                let fill_w = (rect.width() * fraction.clamp(0., 1.)).max(2.);
                painter.rect_filled(
                    Rect::from_min_size(rect.min, vec2(fill_w, rect.height())),
                    1.,
                    accent,
                );
            } else {
                ui.allocate_exact_size(vec2(ui.available_width().max(1.), 2.5), Sense::hover());
            }
        });
    ui.painter().rect_stroke(
        frame.response.rect,
        CornerRadius::same(RADIUS_SM),
        visuals.window_stroke,
        StrokeKind::Inside,
    );
}

pub fn page_title(ui: &mut Ui, title: &str, _description: &str) {
    let visuals = ui.visuals().clone();
    let header = ui.horizontal(|ui| {
        ui.set_min_height(CONTROL_HEIGHT);
        ui.label(
            RichText::new(title)
                .size(13.5)
                .strong()
                .color(visuals.strong_text_color()),
        );
    });
    let rect = header.response.rect;
    ui.painter().hline(
        rect.left()..=ui.max_rect().right(),
        rect.bottom() + 4.,
        visuals.window_stroke,
    );
    ui.add_space(8.);
}

pub fn page_header(ui: &mut Ui, title: &str, _description: &str, actions: impl FnOnce(&mut Ui)) {
    let visuals = ui.visuals().clone();
    let header = ui.horizontal_wrapped(|ui| {
        ui.set_min_height(CONTROL_HEIGHT);
        ui.label(
            RichText::new(title)
                .size(13.5)
                .strong()
                .color(visuals.strong_text_color()),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            actions(ui);
        });
    });
    let rect = header.response.rect;
    ui.painter().hline(
        rect.left()..=ui.max_rect().right(),
        rect.bottom() + 4.,
        visuals.window_stroke,
    );
    ui.add_space(8.);
}

pub fn segmented<T: Copy + PartialEq>(ui: &mut Ui, current: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    let visuals = ui.visuals().clone();
    Frame::new()
        .fill(visuals.faint_bg_color)
        .stroke(visuals.window_stroke)
        .corner_radius(CornerRadius::same(RADIUS_SM + 2))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            ui.spacing_mut().interact_size.y = CONTROL_HEIGHT - 5.;
            ui.horizontal(|ui| {
                for &(value, label) in options {
                    let selected = *current == value;
                    let text = if selected {
                        RichText::new(label)
                            .strong()
                            .color(visuals.strong_text_color())
                    } else {
                        RichText::new(label).color(visuals.weak_text_color())
                    };
                    let mut button = Button::new(text)
                        .corner_radius(CornerRadius::same(RADIUS_SM))
                        .min_size(vec2(0., CONTROL_HEIGHT - 5.));
                    if selected {
                        button = button
                            .fill(visuals.window_fill)
                            .stroke(visuals.window_stroke);
                    } else {
                        button = button.fill(Color32::TRANSPARENT).stroke(Stroke::NONE);
                    }
                    if ui.add(button).clicked() && !selected {
                        *current = value;
                        changed = true;
                    }
                }
            });
        });
    changed
}

pub fn badge(ui: &mut Ui, text: &str, color: Color32) {
    let visuals = ui.visuals();
    let fill = visuals.faint_bg_color;
    let stroke = visuals.window_stroke;
    let fg = visuals.strong_text_color();
    let frame = Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(RADIUS_SM))
        .inner_margin(Margin::symmetric(7, 2));
    // A Frame learns its size after painting. Reserve the entire pill before
    // placing it so horizontal_wrapped moves it to the next row as one widget.
    let icon_size = 7.;
    let gap = 5.;
    let decoration = frame.total_margin().sum() + vec2(icon_size + gap, 0.);
    // A zero-width auto-sized toolbar slot grows to its content.
    let width = ui.max_rect().width();
    let max_text = if width > 0. {
        (width - decoration.x).max(0.)
    } else {
        f32::INFINITY
    };
    let label = egui::WidgetText::from(RichText::new(text).small().color(fg)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text,
        TextStyle::Small,
    );
    let size = vec2(label.size().x, label.size().y.max(icon_size)) + decoration;
    ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
        frame.show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.spacing_mut().interact_size.y = 0.;
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(icon_size, icon_size), Sense::hover());
                ui.painter().circle_filled(rect.center(), 2.8, color);
                ui.label(label);
            });
        });
    });
}

pub fn caption(ui: &mut Ui, title: &str) {
    ui.label(
        RichText::new(title)
            .small()
            .strong()
            .color(ui.visuals().weak_text_color()),
    );
}

pub fn input(text: &mut String, width: f32) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text)
        .font(TextStyle::Button)
        .desired_width(width)
        .min_size(vec2(0., CONTROL_HEIGHT))
        .margin(Margin::symmetric(6, 2))
        .vertical_align(Align::Center)
}

pub fn detail(ui: &mut Ui, label: &str, value: impl ToString) {
    caption(ui, label);
    ui.label(RichText::new(value.to_string()).strong());
}

pub fn readout(ui: &mut Ui, max_width: f32, text: impl Into<RichText>) {
    ui.allocate_ui_with_layout(
        vec2(0., CONTROL_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_max_width(max_width);
            ui.add(egui::Label::new(text.into().text_style(TextStyle::Button)).truncate());
        },
    );
}

pub fn row(ui: &mut Ui, label: &str, value: impl ToString) {
    let strong = ui.visuals().strong_text_color();
    row_content(ui, label, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(egui::Label::new(RichText::new(value.to_string()).color(strong)).wrap());
        });
    });
}

pub fn row_content(ui: &mut Ui, label: &str, content: impl FnOnce(&mut Ui)) {
    let label_width = (ui.available_width() * 0.36).clamp(72., 120.);
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            vec2(label_width, 19.),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add(
                    egui::Label::new(RichText::new(label).color(ui.visuals().weak_text_color()))
                        .truncate(),
                );
            },
        );
        content(ui);
    });
}

pub fn kv_pair(ui: &mut Ui, label: &str, value: impl ToString) {
    let strong = ui.visuals().strong_text_color();
    let line = egui::Stroke::new(
        1_f32,
        ui.visuals().window_stroke.color.linear_multiply(0.45),
    );
    let text = value.to_string();
    let rect = ui
        .scope(|ui| {
            ui.spacing_mut().interact_size.y = 0.;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(label)
                        .small()
                        .color(ui.visuals().weak_text_color()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let response = ui.add(
                        egui::Label::new(RichText::new(&text).small().monospace().color(strong))
                            .truncate(),
                    );
                    if !text.is_empty() && text != "—" {
                        response.on_hover_text(&text);
                    }
                });
            })
            .response
            .rect
        })
        .inner;
    ui.painter().hline(
        rect.left()..=ui.max_rect().right(),
        rect.bottom() + 2.,
        line,
    );
}

pub fn status(ui: &mut Ui, text: &str, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(8., 8.), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, color);
    ui.label(RichText::new(text).text_style(TextStyle::Button).strong());
}

pub fn primary(ui: &Ui, text: &str) -> Button<'static> {
    tokens::semantic_button(text, SemanticPalette::from_visuals(ui.visuals()).primary)
}

pub fn success_button(ui: &Ui, text: &str) -> Button<'static> {
    tokens::semantic_button(text, SemanticPalette::from_visuals(ui.visuals()).success)
}

pub fn warning_button(ui: &Ui, text: &str) -> Button<'static> {
    soft_warning_button(ui, text)
}

pub fn danger_button(ui: &Ui, text: &str) -> Button<'static> {
    soft_danger_button(ui, text)
}

pub fn soft_warning_button(ui: &Ui, text: &str) -> Button<'static> {
    let color = SemanticPalette::from_visuals(ui.visuals()).warning;
    tokens::soft_semantic_button(ui.visuals(), text, color)
}

pub fn soft_danger_button(ui: &Ui, text: &str) -> Button<'static> {
    let color = SemanticPalette::from_visuals(ui.visuals()).danger;
    tokens::soft_semantic_button(ui.visuals(), text, color)
}

pub fn primary_enabled(ui: &mut Ui, enabled: bool, text: &str) -> egui::Response {
    if enabled {
        ui.add(primary(ui, text))
    } else {
        let button =
            Button::new(RichText::new(text.to_owned()).color(ui.visuals().weak_text_color()))
                .fill(ui.visuals().faint_bg_color)
                .stroke(ui.visuals().window_stroke);
        ui.add_enabled(false, button)
    }
}

fn columns_inner(
    ui: &mut Ui,
    left_fraction: f32,
    minimum: f32,
    target_height: Option<f32>,
    mut draw: impl FnMut(usize, Option<f32>, &mut Ui) -> f32,
) -> Option<f32> {
    let available = ui.available_width();
    if available < minimum {
        draw(0, None, ui);
        ui.add_space(6.);
        draw(1, None, ui);
        return None;
    }
    let gap = 22.;
    let room = (available - gap).max(0.);
    let left = (room * left_fraction).round();
    let right = (room - left).max(0.);
    let top_left = ui.cursor().min;
    let max_bottom = ui.max_rect().bottom().max(top_left.y);
    let target_bottom = target_height.map(|h| top_left.y + h);
    let mut max_height = 0_f32;
    let mut natural_max_height = 0_f32;
    for (index, (offset, width)) in [(0., left), (left + gap, right)].into_iter().enumerate() {
        let rect = Rect::from_min_max(
            top_left + vec2(offset, 0.),
            egui::pos2(top_left.x + offset + width, max_bottom),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_width(width);
        child.set_max_width(width);
        let nat_bottom = draw(index, target_bottom, &mut child);
        natural_max_height = natural_max_height.max((nat_bottom - top_left.y).max(0.));
        max_height = max_height.max(child.min_rect().height());
    }
    if max_height > 4. {
        let divider_x = top_left.x + left + (gap * 0.5).floor();
        ui.painter().vline(
            divider_x,
            top_left.y..=(top_left.y + max_height),
            ui.visuals().window_stroke,
        );
    }
    ui.advance_cursor_after_rect(Rect::from_min_size(top_left, vec2(available, max_height)));
    Some(natural_max_height)
}

pub fn columns(
    ui: &mut Ui,
    left_fraction: f32,
    minimum: f32,
    mut draw: impl FnMut(usize, &mut Ui),
) {
    let _ = columns_inner(ui, left_fraction, minimum, None, |index, _, ui| {
        draw(index, ui);
        0.
    });
}

pub fn balanced_columns(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    left_fraction: f32,
    minimum: f32,
    draw: impl FnMut(usize, Option<f32>, &mut Ui) -> f32,
) {
    let key = ui.make_persistent_id(("balanced_cols", id_salt));
    let prev_target = ui.data(|data| data.get_temp::<f32>(key));
    if let Some(natural_max) = columns_inner(ui, left_fraction, minimum, prev_target, draw) {
        ui.data_mut(|data| data.insert_temp(key, natural_max));
        if prev_target.is_none_or(|prev| (prev - natural_max).abs() > 0.5) {
            ui.ctx().request_repaint();
        }
    }
}

pub fn code(ui: &mut Ui, text: &str) {
    Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(ui.visuals().window_stroke)
        .corner_radius(CornerRadius::same(RADIUS_SM))
        .inner_margin(Margin::symmetric(9, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(text).monospace()).wrap());
        });
}

pub fn draw_chip(ui: &Ui, center: Pos2, color: Color32) {
    let painter = ui.painter();
    let p = |x: f32, y: f32| center + vec2(x, y);
    let stroke = Stroke::new(1.45_f32, color);
    let body = Rect::from_min_max(p(-6., -6.), p(6., 6.));
    painter.rect_filled(body, 2.5, color.linear_multiply(0.18));
    painter.rect_stroke(body, 2.5, stroke, StrokeKind::Middle);
    painter.rect_filled(Rect::from_min_max(p(-2.2, -2.2), p(2.2, 2.2)), 1., color);
    for n in [-3., 0., 3.] {
        painter.line_segment([p(n, -9.), p(n, -6.)], stroke);
        painter.line_segment([p(n, 6.), p(n, 9.)], stroke);
        painter.line_segment([p(-9., n), p(-6., n)], stroke);
        painter.line_segment([p(6., n), p(9., n)], stroke);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{RawInput, ViewportCommand, ViewportId};

    #[test]
    fn divider_spans_balanced_sections_and_disappears_when_stacked() {
        let ctx = egui::Context::default();
        for width in [680., 320., 680.] {
            let mut bounds = [egui::Rect::NOTHING; 2];
            let mut shapes = Vec::new();
            for _ in 0..3 {
                shapes = ctx
                    .run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                vec2(width, 600.),
                            )),
                            ..Default::default()
                        },
                        |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                ui.vertical(|ui| {
                                    balanced_columns(ui, "test", 0.5, 420., |i, target, ui| {
                                        let (_, natural) =
                                            card_to_bottom(ui, "Title", target, |ui| {
                                                ui.allocate_space(vec2(70., [60., 130.][i]));
                                            });
                                        bounds[i] = ui.min_rect();
                                        natural
                                    });
                                });
                            });
                        },
                    )
                    .shapes;
            }
            let divider = shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::LineSegment { points: [a, b], .. } if a.x == b.x => Some((*a, *b)),
                _ => None,
            });
            let [left, right] = bounds;
            if width < 420. {
                assert!(divider.is_none());
                assert!(right.bottom() > left.bottom());
                assert_eq!(left.left(), right.left());
            } else {
                let (a, b) = divider.unwrap();
                assert_eq!(left.bottom(), right.bottom());
                assert_eq!(a.y, left.top());
                assert_eq!(b.y, left.bottom());
                assert_eq!(a.x - left.right(), 11.);
                assert_eq!(right.left() - a.x, 11.);
            }
        }
    }

    #[test]
    fn auto_sized_toolbar_badge_keeps_connection_text() {
        let ctx = egui::Context::default();
        let output = ctx.run(RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        vec2(0., CONTROL_HEIGHT),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            badge(ui, "Connected", Color32::GREEN);
                        },
                    );
                });
            });
        });
        assert!(output.shapes.iter().any(|s| matches!(&s.shape,
            egui::Shape::Text(t) if t.galley.job.text == "Connected" && !t.galley.elided)));
    }

    #[test]
    fn window_fits_after_a_dpi_change_and_keeps_manual_resizes() {
        let ctx = egui::Context::default();
        let mut previous = None;
        let mut frame = |scale, monitor, size| {
            let mut input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            };
            let viewport = input.viewports.get_mut(&ViewportId::ROOT).unwrap();
            viewport.native_pixels_per_point = Some(scale);
            viewport.monitor_size = Some(monitor);
            ctx.run(input, |ctx| fit_window_to_display(ctx, &mut previous))
                .viewport_output
                .remove(&ViewportId::ROOT)
                .unwrap()
                .commands
        };
        let initial = vec2(1220., 790.);
        assert_eq!(
            frame(1., vec2(1920., 1080.), initial),
            vec![ViewportCommand::MinInnerSize(vec2(720., 460.))]
        );
        let monitor = vec2(960., 540.);
        assert_eq!(
            frame(2., monitor, initial),
            vec![
                ViewportCommand::MinInnerSize(vec2(720., 404.)),
                ViewportCommand::InnerSize(vec2(936., 476.)),
            ]
        );
        assert!(frame(2., monitor, vec2(820., 440.)).is_empty());
    }
}
