// SPDX-License-Identifier: BSD-3-Clause

use eframe::egui;

use super::*;
use crate::shared::prefs::{add_cjk_font, Theme};

pub fn test_ctx() -> egui::Context {
    let ctx = egui::Context::default();
    let _ = add_cjk_font(&ctx);
    ctx
}

pub fn render_settled<T: StandaloneTool>(
    shell: &mut StandaloneShell<T>,
    ctx: &egui::Context,
    size: [f32; 2],
) -> Vec<egui::epaint::ClippedShape> {
    let mut shapes = Vec::new();
    for step in 0..4 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
            time: Some(f64::from(step + 1)),
            ..Default::default()
        };
        shapes = ctx.run(input, |ctx| shell.update_frame(ctx)).shapes;
    }
    shapes
}

pub fn collect_overflows(shapes: &[egui::epaint::ClippedShape], screen_right: f32) -> Vec<String> {
    let mut violations = Vec::new();
    for clipped in shapes {
        let bounds = clipped.shape.visual_bounding_rect();
        if !bounds.is_positive() {
            continue;
        }
        let clipped_by_inner = clipped.clip_rect.right() < screen_right - 12.;
        let effective_right = if clipped_by_inner {
            bounds.right().min(clipped.clip_rect.right())
        } else {
            bounds.right()
        };
        if effective_right > screen_right + 1.5 {
            violations.push(format!(
                "rect={:?} right={:.1} > screen={:.1} (clip_right={:.1})",
                bounds,
                bounds.right(),
                screen_right,
                clipped.clip_rect.right()
            ));
        }
    }
    violations
}

pub fn assert_section_columns(shapes: &[egui::epaint::ClippedShape], expected_x: f32, label: &str) {
    let [top, bottom] = shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::LineSegment {
                points: [a, b],
                stroke,
            } if a.x == b.x
                && (a.x - expected_x).abs() < 18.
                && b.y - a.y > 100.
                && stroke.width > 0. =>
            {
                Some([*a, *b])
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{label}: missing column divider near {expected_x}"));
    let mut sides = [false; 2];
    for cs in shapes {
        if let egui::Shape::Rect(r) = &cs.shape {
            if r.rect.size() == egui::vec2(3., 14.) && r.rect.top() >= top.y {
                assert!(
                    r.rect.bottom() <= bottom.y,
                    "{label}: divider ends before group heading"
                );
                sides[usize::from(r.rect.left() > top.x)] = true;
            }
        }
    }
    assert_eq!(sides, [true, true], "{label}: missing group headings");
}

pub fn cycle_themes() -> [Theme; 5] {
    [
        Theme::Warm,
        Theme::Graphite,
        Theme::Navy,
        Theme::Forest,
        Theme::Contrast,
    ]
}
