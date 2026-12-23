// SPDX-License-Identifier: BSD-3-Clause

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2};

#[derive(Clone, Copy)]
pub enum Icon {
    Probe,
    Programmer,
    Gdb,
    Console,
    LiveView,
    AiControl,
    SpiNor,
    Fpga,
    Inspector,
    Settings,
    Help,
    About,
    Dock,
    Refresh,
}

impl Icon {
    pub fn paint(self, painter: &egui::Painter, rect: Rect, color: Color32) {
        let size = rect.width().min(rect.height());
        let scale = size / 16.;
        let origin = rect.center() - Vec2::splat(size / 2.);
        let point = |x: f32, y: f32| origin + egui::vec2(x, y) * scale;
        let stroke = Stroke::new(1.4 * scale, color);
        let soft = color.linear_multiply(0.16);
        let line = |points: &[(f32, f32)]| {
            painter.add(egui::Shape::line(
                points.iter().map(|&(x, y)| point(x, y)).collect(),
                stroke,
            ));
        };
        let box_at = |x, y, right, bottom, r: f32, fill: bool| {
            let r_rect = Rect::from_min_max(point(x, y), point(right, bottom));
            if fill {
                painter.rect_filled(r_rect, r * scale, soft);
            }
            painter.rect_stroke(r_rect, r * scale, stroke, egui::StrokeKind::Middle);
        };
        let circle = |cx, cy, r: f32, fill: bool| {
            if fill {
                painter.circle_filled(point(cx, cy), r * scale, soft);
            }
            painter.circle_stroke(point(cx, cy), r * scale, stroke);
        };
        let arc = |cx: f32, cy: f32, r: f32, start_deg: f32, end_deg: f32, steps: usize| {
            let pts: Vec<Pos2> = (0..=steps)
                .map(|i| {
                    let t = i as f32 / steps as f32;
                    let rad = (start_deg + (end_deg - start_deg) * t).to_radians();
                    point(cx + r * rad.cos(), cy + r * rad.sin())
                })
                .collect();
            painter.add(egui::Shape::line(pts, stroke));
        };
        match self {
            Self::Probe => {
                box_at(4.2, 4.2, 11.8, 11.8, 2.0, true);
                painter.rect_filled(
                    Rect::from_min_max(point(6.5, 6.5), point(9.5, 9.5)),
                    0.8 * scale,
                    color,
                );
                for n in [6.0, 10.0] {
                    line(&[(n, 1.8), (n, 4.2)]);
                    line(&[(n, 11.8), (n, 14.2)]);
                    line(&[(1.8, n), (4.2, n)]);
                    line(&[(11.8, n), (14.2, n)]);
                }
            }
            Self::Programmer => {
                box_at(2.4, 9.6, 13.6, 13.8, 1.8, true);
                painter.circle_filled(point(11.3, 11.7), 0.9 * scale, color);
                line(&[(8.0, 2.0), (8.0, 8.2)]);
                line(&[(5.4, 5.8), (8.0, 8.4), (10.6, 5.8)]);
            }
            Self::Gdb => {
                circle(8.0, 8.0, 4.5, true);
                painter.circle_filled(point(8.0, 8.0), 1.5 * scale, color);
                line(&[(8.0, 1.7), (8.0, 3.5)]);
                line(&[(8.0, 12.5), (8.0, 14.3)]);
                line(&[(1.7, 8.0), (3.5, 8.0)]);
                line(&[(12.5, 8.0), (14.3, 8.0)]);
            }
            Self::Console => {
                box_at(1.8, 2.6, 14.2, 13.4, 2.2, true);
                line(&[(4.4, 6.0), (6.8, 8.0), (4.4, 10.0)]);
                line(&[(8.4, 10.2), (11.8, 10.2)]);
            }
            Self::LiveView => {
                box_at(1.8, 2.4, 14.2, 13.6, 2.2, true);
                line(&[
                    (3.2, 8.8),
                    (5.0, 8.8),
                    (6.6, 4.8),
                    (8.8, 11.2),
                    (10.6, 7.4),
                    (12.8, 7.4),
                ]);
            }
            Self::AiControl => {
                let shield = vec![
                    point(8.0, 1.8),
                    point(13.2, 3.8),
                    point(12.8, 9.2),
                    point(8.0, 14.2),
                    point(3.2, 9.2),
                    point(2.8, 3.8),
                ];
                painter.add(egui::Shape::convex_polygon(shield.clone(), soft, stroke));
                line(&[(5.6, 7.8), (7.3, 9.6), (10.6, 6.0)]);
            }
            Self::SpiNor => {
                box_at(4.0, 2.4, 12.0, 13.6, 1.6, true);
                painter.circle_filled(point(6.0, 4.6), 0.9 * scale, color);
                line(&[(5.8, 7.8), (10.2, 7.8)]);
                line(&[(5.8, 10.4), (10.2, 10.4)]);
                for y in [4.2, 6.8, 9.4, 12.0] {
                    line(&[(1.8, y), (4.0, y)]);
                    line(&[(12.0, y), (14.2, y)]);
                }
            }
            Self::Fpga => {
                box_at(2.2, 2.2, 13.8, 13.8, 2.0, false);
                painter.rect_filled(
                    Rect::from_min_max(point(3.5, 3.5), point(7.2, 7.2)),
                    1.0 * scale,
                    soft,
                );
                painter.rect_filled(
                    Rect::from_min_max(point(8.8, 8.8), point(12.5, 12.5)),
                    1.0 * scale,
                    soft,
                );
                line(&[(8.0, 2.2), (8.0, 13.8)]);
                line(&[(2.2, 8.0), (13.8, 8.0)]);
                painter.circle_filled(point(8.0, 8.0), 1.3 * scale, color);
            }
            Self::Inspector => {
                circle(6.8, 6.8, 4.4, true);
                line(&[(10.0, 10.0), (13.8, 13.8)]);
                line(&[(4.9, 5.8), (8.7, 5.8)]);
                line(&[(4.9, 7.9), (7.6, 7.9)]);
            }
            Self::Settings => {
                circle(8.0, 8.0, 4.4, true);
                circle(8.0, 8.0, 1.8, false);
                for n in 0..8 {
                    let angle = n as f32 * std::f32::consts::FRAC_PI_4;
                    let (s, c) = angle.sin_cos();
                    line(&[
                        (8.0 + c * 4.5, 8.0 + s * 4.5),
                        (8.0 + c * 6.3, 8.0 + s * 6.3),
                    ]);
                }
            }
            Self::Help => {
                circle(8.0, 8.0, 6.0, true);
                arc(8.0, 6.3, 1.7, 195., 45., 10);
                line(&[(8.0, 7.9), (8.0, 9.2)]);
                painter.circle_filled(point(8.0, 11.4), 0.9 * scale, color);
            }
            Self::About => {
                circle(8.0, 8.0, 6.0, true);
                painter.circle_filled(point(8.0, 5.0), 0.9 * scale, color);
                line(&[(8.0, 7.2), (8.0, 11.2)]);
            }
            Self::Dock => {
                box_at(1.8, 2.4, 14.2, 13.6, 2.2, false);
                painter.rect_filled(
                    Rect::from_min_max(point(2.5, 9.2), point(13.5, 13.0)),
                    1.2 * scale,
                    soft,
                );
                line(&[(1.8, 9.2), (14.2, 9.2)]);
                line(&[(5.5, 11.2), (10.5, 11.2)]);
            }
            Self::Refresh => {
                arc(8.0, 8.0, 5.2, -35., 265., 18);
                line(&[(12.4, 2.4), (12.6, 5.5), (9.5, 5.4)]);
            }
        }
    }
}

/// Navigation accent, independent of the operational status dot.
#[derive(Clone, Copy)]
pub struct NavInk {
    pub glyph: Color32,
    pub label: Color32,
    pub marker: Color32,
}

pub fn nav_button(
    ui: &mut egui::Ui,
    icon: Icon,
    text: &str,
    compact: bool,
    selected: bool,
    badge: Option<Color32>,
    ink: NavInk,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            text,
        )
    });
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&response, selected);
        let painter = ui.painter();
        let surface = ui.visuals().window_fill;
        let focused = response.has_focus();
        let over = response.hovered();
        if selected {
            let fill = surface.lerp_to_gamma(ink.glyph, if over { 0.23 } else { 0.16 });
            painter.rect_filled(rect, 6., fill);
            painter.rect_stroke(
                rect,
                6.,
                Stroke::new(1_f32, surface.lerp_to_gamma(ink.glyph, 0.35)),
                egui::StrokeKind::Inside,
            );
            painter.rect_filled(
                Rect::from_min_size(
                    rect.left_top() + egui::vec2(1., 6.),
                    egui::vec2(3., rect.height() - 12.),
                ),
                1.5,
                ink.marker,
            );
        } else if over || focused {
            painter.rect_filled(rect, 6., visuals.weak_bg_fill);
        }
        if focused {
            painter.rect_stroke(
                rect,
                6.,
                Stroke::new(1_f32, ink.glyph),
                egui::StrokeKind::Inside,
            );
        }
        let center = if compact {
            rect.center()
        } else {
            Pos2::new(rect.left() + 17., rect.center().y)
        };
        let icon_color = if selected || over || focused {
            ink.glyph.lerp_to_gamma(ui.visuals().text_color(), 0.22)
        } else {
            ink.glyph
        };
        let text_color = if selected || over || focused {
            ui.visuals().text_color()
        } else {
            ink.label
        };
        icon.paint(
            painter,
            Rect::from_center_size(center, Vec2::splat(16.)),
            icon_color,
        );
        if !compact {
            painter.text(
                rect.left_center() + egui::vec2(32., 0.),
                egui::Align2::LEFT_CENTER,
                text,
                egui::TextStyle::Button.resolve(ui.style()),
                text_color,
            );
        }
        if let Some(color) = badge {
            let dot = rect.right_center() + egui::vec2(-10., 0.);
            painter.circle_filled(dot, 4.6, color.linear_multiply(0.25));
            painter.circle_filled(dot, 2.8, color);
        }
    }
    response.on_hover_text(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_nav_icons_render_within_bounds_across_dpi_scales() {
        let icons = [
            Icon::Probe,
            Icon::Programmer,
            Icon::Gdb,
            Icon::Console,
            Icon::LiveView,
            Icon::AiControl,
            Icon::SpiNor,
            Icon::Fpga,
            Icon::Inspector,
            Icon::Settings,
            Icon::Help,
            Icon::About,
            Icon::Dock,
            Icon::Refresh,
        ];
        for scale in [1., 1.5, 2.] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(scale);
            let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(16.));
            let mut times = Vec::new();
            for frame in 0..21 {
                let output = ctx.run(egui::RawInput::default(), |ctx| {
                    let painter = ctx.layer_painter(egui::LayerId::background());
                    let start = std::time::Instant::now();
                    for icon in icons {
                        icon.paint(&painter, rect, Color32::WHITE);
                    }
                    if frame != 0 {
                        times.push(start.elapsed());
                    }
                });
                assert!(output.shapes.len() >= icons.len());
                assert!(output
                    .shapes
                    .iter()
                    .all(|shape| rect.contains_rect(shape.shape.visual_bounding_rect())));
            }
            times.sort_unstable();
            eprintln!(
                "Navigation icons {scale}× · median {:?} · p95 {:?}",
                times[10], times[18]
            );
            if std::env::var_os("PROBEX_PERF_STRICT").is_some() {
                assert!(
                    times[18] < std::time::Duration::from_micros(300),
                    "Navigation icons {scale}× p95 {:?} exceeded 0.3 ms budget",
                    times[18]
                );
            }
        }
    }
}
