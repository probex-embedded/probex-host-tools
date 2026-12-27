// SPDX-License-Identifier: BSD-3-Clause

//! Borderless sections shared by the XPI editor and standalone programmers.

use super::{vec2, ColumnStyle, RichText, Sense, Ui};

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

pub fn section<T>(ui: &mut Ui, title: &str, draw: impl FnOnce(&mut Ui) -> T) -> T {
    section_to_bottom(ui, title, None, draw).0
}

pub fn section_to_bottom<T>(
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

pub fn columns(ui: &mut Ui, left_fraction: f32, minimum: f32, draw: impl FnMut(usize, &mut Ui)) {
    super::columns_styled(ColumnStyle::Sections, ui, left_fraction, minimum, draw);
}

pub fn balanced_columns(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    left_fraction: f32,
    minimum: f32,
    draw: impl FnMut(usize, Option<f32>, &mut Ui) -> f32,
) {
    super::balanced_columns_styled(
        ColumnStyle::Sections,
        ui,
        id_salt,
        left_fraction,
        minimum,
        draw,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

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
                                            section_to_bottom(ui, "Title", target, |ui| {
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
}
