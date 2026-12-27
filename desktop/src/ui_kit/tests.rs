// SPDX-License-Identifier: BSD-3-Clause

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
                                    let (_, natural) = card_to_bottom(ui, "Title", target, |ui| {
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
