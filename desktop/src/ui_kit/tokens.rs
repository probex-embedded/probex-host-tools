// SPDX-License-Identifier: BSD-3-Clause

use super::*;

pub const RADIUS_SM: u8 = 3;
pub const RADIUS_MD: u8 = 5;
pub const RADIUS_LG: u8 = 8;

#[derive(Clone, Copy)]
pub struct SemanticPalette {
    pub primary: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
}

impl SemanticPalette {
    pub fn from_visuals(visuals: &egui::Visuals) -> Self {
        if visuals.dark_mode {
            Self {
                primary: visuals.hyperlink_color,
                success: Color32::from_rgb(63, 185, 122),
                warning: Color32::from_rgb(224, 159, 62),
                danger: Color32::from_rgb(229, 107, 115),
            }
        } else {
            Self {
                primary: visuals.hyperlink_color,
                success: Color32::from_rgb(27, 122, 73),
                warning: Color32::from_rgb(154, 86, 12),
                danger: Color32::from_rgb(172, 42, 52),
            }
        }
    }
}

pub(super) fn semantic_button(text: &str, background: Color32) -> Button<'static> {
    Button::new(
        RichText::new(text.to_owned())
            .strong()
            .color(best_text_color(background)),
    )
    .fill(background)
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(RADIUS_SM))
}

fn blend_srgb(base: Color32, tint: Color32, weight: f32) -> Color32 {
    let mix = |a: u8, b: u8| ((f32::from(a) * (1. - weight) + f32::from(b) * weight).round()) as u8;
    Color32::from_rgb(
        mix(base.r(), tint.r()),
        mix(base.g(), tint.g()),
        mix(base.b(), tint.b()),
    )
}

pub(super) fn soft_tint_fill(surface: Color32, accent: Color32, dark: bool) -> Color32 {
    blend_srgb(surface, accent, if dark { 0.11 } else { 0.06 })
}

pub(super) fn soft_tint_stroke(surface: Color32, accent: Color32, dark: bool) -> Stroke {
    Stroke::new(
        1_f32,
        blend_srgb(surface, accent, if dark { 0.34 } else { 0.28 }),
    )
}

pub(super) fn soft_tint_text(accent: Color32, dark: bool) -> Color32 {
    if dark {
        blend_srgb(accent, Color32::WHITE, 0.16)
    } else {
        blend_srgb(accent, Color32::BLACK, 0.22)
    }
}

pub(super) fn soft_semantic_button(
    visuals: &egui::Visuals,
    text: &str,
    accent: Color32,
) -> Button<'static> {
    let fill = soft_tint_fill(visuals.window_fill, accent, visuals.dark_mode);
    let stroke = soft_tint_stroke(visuals.window_fill, accent, visuals.dark_mode);
    let fg = soft_tint_text(accent, visuals.dark_mode);
    Button::new(RichText::new(text.to_owned()).strong().color(fg))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(RADIUS_SM))
}

pub(super) fn best_text_color(background: Color32) -> Color32 {
    if contrast_ratio(background, Color32::BLACK) >= contrast_ratio(background, Color32::WHITE) {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

fn contrast_ratio(a: Color32, b: Color32) -> f64 {
    fn luminance(color: Color32) -> f64 {
        let linear = |channel| {
            let s = f64::from(channel) / 255.;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
    }
    let a = luminance(a);
    let b = luminance(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::prefs::{Language, Theme};

    #[test]
    fn reference_contrast_ratios_and_blue_button_ink() {
        assert!((contrast_ratio(Color32::BLACK, Color32::WHITE) - 21.).abs() < 1e-6);
        assert!((contrast_ratio(Color32::BLACK, Color32::BLUE) - 2.444).abs() < 1e-6);
        assert_eq!(best_text_color(Color32::BLUE), Color32::WHITE);
    }

    #[test]
    fn all_themes_semantic_buttons_meet_wcag_aa_contrast() {
        for theme in [
            Theme::Warm,
            Theme::Graphite,
            Theme::Navy,
            Theme::Forest,
            Theme::Contrast,
        ] {
            let visuals = theme.visuals();
            for background in [visuals.panel_fill, visuals.window_fill] {
                assert!(
                    contrast_ratio(background, visuals.strong_text_color()) >= 4.5,
                    "{theme:?}: heading text"
                );
                assert!(
                    contrast_ratio(background, visuals.hyperlink_color) >= 3.,
                    "{theme:?}: heading accent"
                );
            }
            let colors = SemanticPalette::from_visuals(&visuals);
            for fill in [
                colors.primary,
                colors.success,
                colors.warning,
                colors.danger,
            ] {
                assert!(contrast_ratio(fill, best_text_color(fill)) >= 4.5);
                let soft_bg = soft_tint_fill(visuals.window_fill, fill, visuals.dark_mode);
                let soft_fg = soft_tint_text(fill, visuals.dark_mode);
                assert!(
                    contrast_ratio(soft_bg, soft_fg) >= 4.5,
                    "Soft semantic button failed WCAG AA on theme {:?}: ratio={:.2}",
                    theme.name(Language::English),
                    contrast_ratio(soft_bg, soft_fg)
                );
            }
        }
    }
}
