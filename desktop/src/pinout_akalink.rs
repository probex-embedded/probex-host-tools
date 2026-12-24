// SPDX-License-Identifier: BSD-3-Clause
use super::{egui, Language, Location, Mode, Pin, Ui};

pub(super) fn pins(mode: Mode, l: Language) -> Vec<Pin> {
    use Location::{Other, J103};
    let pin = |signal, pad, location| Pin {
        signal,
        pad,
        location,
    };
    let mut pins = match mode {
        Mode::Jtag => vec![
            pin("TCK →", "PA27", J103(9)),
            pin("TMS →", "PA28", J103(7)),
            pin("TDI →", "PA08", J103(5)),
            pin("TDO ←", "PA09", J103(13)),
        ],
        Mode::Cjtag => vec![
            pin("TCKC →", "PA27", J103(9)),
            pin("TMSC ↔", "PA28", J103(7)),
        ],
        Mode::Swd | Mode::Rvswd => vec![
            pin("SWCLK →", "PA27", J103(9)),
            pin("SWDIO ↔", "PA28", J103(7)),
        ],
        Mode::Sdi => vec![pin("SWIO ↔", "PA28", J103(7))],
        Mode::Uart => vec![
            pin("TXD →", "PA08", J103(5)),
            pin("RXD ←", "PA09", J103(13)),
        ],
        Mode::Controls => {
            return vec![
                pin(l.t("Blue LED", "蓝灯"), "PB11", Other("LED1")),
                pin(l.t("Yellow LED", "黄灯"), "PB12", Other("LED2")),
            ]
        }
        Mode::Power | Mode::Spi | Mode::Gpio => return vec![],
    };
    if matches!(mode, Mode::Jtag | Mode::Swd) {
        pins.push(pin("nRESET →", "PA26", J103(15)));
    }
    pins.push(pin("VTref ←", "PB10", J103(1)));
    pins.push(pin("GND", "—", Other("J103 · 4, 6, 8, 10, 12")));
    pins
}

use super::{CANVAS, MINT, TEXT, UART_LABEL};
use egui::{vec2, Align2, Color32, FontId, Rect, Sense, Stroke};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum View {
    Top,
    Underside,
    Angled,
}

impl View {
    fn texture(self, ctx: &egui::Context) -> egui::TextureHandle {
        let key = egui::Id::new(("akalink-render", self));
        if let Some(texture) = ctx.data(|d| d.get_temp(key)) {
            return texture;
        }
        let png: &[u8] = match self {
            Self::Top => include_bytes!("../assets/akalink/top.png"),
            Self::Underside => include_bytes!("../assets/akalink/underside.png"),
            Self::Angled => include_bytes!("../assets/akalink/angled.png"),
        };
        let data = eframe::icon_data::from_png_bytes(png).expect("embedded akaLink PNG");
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [data.width as usize, data.height as usize],
            &data.rgba,
        );
        let texture = ctx.load_texture("akaLink Lite", image, egui::TextureOptions::LINEAR);
        ctx.data_mut(|d| d.insert_temp(key, texture.clone()));
        texture
    }

    // The square pad marks pin 1. USB-C stays on the right in both flat views.
    fn odd(self, row: u8) -> u8 {
        if self == Self::Underside {
            1 + 2 * row
        } else {
            19 - 2 * row
        }
    }

    fn pad(self, row: u8, even: bool) -> Option<egui::Vec2> {
        let (x, y) = match self {
            Self::Top => (254., 201.),
            Self::Underside => (240., 202.),
            Self::Angled => return None,
        };
        Some(vec2(
            if even { x - 42. } else { x },
            y + 41.75 * f32::from(row),
        ))
    }
}

pub(super) fn draw(ui: &mut Ui, l: Language, pins: &[Pin]) {
    let controls = !pins.iter().any(|p| matches!(p.location, Location::J103(_)));
    let key = ui.id().with(("akalink-view", controls));
    let mut view =
        ui.data(|d| d.get_temp(key))
            .unwrap_or(if controls { View::Angled } else { View::Top });
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut view, View::Top, l.t("Top", "正面"));
        ui.selectable_value(&mut view, View::Underside, l.t("Underside", "背面"));
        ui.selectable_value(&mut view, View::Angled, l.t("Angled", "斜视"));
    });
    ui.data_mut(|d| d.insert_temp(key, view));
    let texture = view.texture(ui.ctx());
    let width = ui.available_width().min(540.);
    let scale = width / 428.;
    let (area, painter) = ui.allocate_painter(vec2(width, 284. * scale), Sense::hover());
    let p = |x, y| area.rect.min + vec2(x, y) * scale;
    painter.rect_filled(area.rect, 6., CANVAS);
    let bounds = Rect::from_min_max(p(10., 10.), p(if controls { 418. } else { 247. }, 274.));
    let size = texture.size_vec2();
    let ratio = (bounds.width() / size.x).min(bounds.height() / size.y);
    let rect = Rect::from_center_size(bounds.center(), size * ratio);
    painter.image(
        texture.id(),
        rect,
        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        Color32::WHITE,
    );
    if controls {
        return;
    }
    let label = |x, y, text: &str, color| {
        painter.text(
            p(x, y),
            Align2::LEFT_CENTER,
            text,
            FontId::proportional(12. * scale),
            color,
        );
    };
    label(
        260.,
        18.,
        if view == View::Underside {
            l.t("J103 · Underside", "J103 · 背面")
        } else {
            l.t("J103 · Top view", "J103 · 正面俯视")
        },
        TEXT,
    );
    let muted = Color32::from_rgb(68, 83, 105);
    for row in 0..10 {
        let odd = view.odd(row);
        let y = 45. + 23. * f32::from(row);
        for even in [true, false] {
            let n = odd + u8::from(even);
            let ground = matches!(n, 4 | 6 | 8 | 10 | 12);
            let signal = pins.iter().find(|p| p.location == Location::J103(n));
            let color = match (n, ground, signal) {
                (1, _, _) => Color32::from_rgb(255, 207, 106),
                (_, true, _) => UART_LABEL,
                (_, _, Some(_)) => MINT,
                _ => muted,
            };
            let center = p(if even { 306. } else { 338. }, y);
            let badge = Rect::from_center_size(center, vec2(27., 19.) * scale);
            painter.rect_filled(badge, 3., color);
            painter.text(
                center,
                Align2::CENTER_CENTER,
                format!("{n:02}"),
                FontId::monospace(12. * scale),
                if color == muted { TEXT } else { CANVAS },
            );
            if ground {
                label(257., y, "GND", color);
            }
            if let Some(pin) = signal {
                label(357., y, pin.signal, color);
            }
            if let Some(offset) = view.pad(row, even).filter(|_| color != muted) {
                let center = rect.min + offset * ratio;
                painter.circle_filled(center, 6. * scale, CANVAS);
                painter.circle_stroke(center, 4. * scale, Stroke::new(2.5 * scale, color));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_match_j103_orientation() {
        let ctx = egui::Context::default();
        for (view, size) in [
            (View::Top, [865, 781]),
            (View::Underside, [834, 787]),
            (View::Angled, [929, 847]),
        ] {
            assert_eq!(view.texture(&ctx).size(), size);
        }
        for row in 0..10 {
            assert_eq!(View::Top.odd(row), View::Underside.odd(9 - row));
        }
        assert_eq!(View::Top.odd(9), 1);
        assert_eq!(View::Underside.odd(0), 1);
        assert_eq!(View::Underside.pad(0, false), Some(vec2(240., 202.)));
        assert!(View::Angled.pad(0, false).is_none());
    }
}
