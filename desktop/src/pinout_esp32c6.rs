// SPDX-License-Identifier: BSD-3-Clause
//! ESP32-C6-DevKitC-1 v1.2, component side. J1/J3 follow Espressif's
//! user guide. Signal assignments follow probex-firmware-esp defaults.
use super::{egui, Language, Location, Mode, Pin, Ui, CANVAS, MINT, TEXT, UART_LABEL};
use egui::{vec2, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind};

// Silkscreen, numbered from the antenna toward the two USB-C connectors.
const J1: [&str; 16] = [
    "3V3", "RST", "4", "5", "6", "7", "0", "1", "8", "10", "11", "2", "3", "5V", "G", "NC",
];
const J3: [&str; 16] = [
    "G", "TX", "RX", "15", "23", "22", "21", "20", "19", "18", "9", "G", "13", "12", "G", "NC",
];

pub(super) fn pins(mode: Mode) -> Vec<Pin> {
    use Location::{J1, J3};
    let pin = |signal, pad, location| Pin {
        signal,
        pad,
        location,
    };
    let clk = |signal| pin(signal, "GPIO6", J1(5));
    let data = |signal| pin(signal, "GPIO7", J1(6));
    let rst = pin("nRST →", "GPIO10", J1(10));
    let mut pins = match mode {
        Mode::Jtag => vec![
            clk("TCK →"),
            data("TMS →"),
            pin("TDI →", "GPIO18", J3(10)),
            pin("TDO ←", "GPIO2", J1(12)),
            rst,
            pin("nTRST →", "GPIO11", J1(11)),
        ],
        Mode::Cjtag => vec![clk("TCKC →"), data("TMSC ↔"), rst],
        Mode::Swd | Mode::Rvswd => vec![clk("SWCLK →"), data("SWDIO ↔"), rst],
        Mode::Sdi => vec![data("SDI ↔"), rst],
        Mode::Spi => vec![
            clk("SCLK →"),
            data("MOSI / IO0"),
            pin("MISO / IO1", "GPIO2", J1(12)),
            pin("CS# →", "GPIO18", J3(10)),
        ],
        Mode::Gpio => vec![
            pin("IO0", "GPIO20", J3(8)),
            pin("IO1", "GPIO21", J3(7)),
            pin("IO2", "GPIO22", J3(6)),
            pin("IO3", "GPIO23", J3(5)),
            pin("IO4", "GPIO19", J3(9)),
            pin("IO5", "GPIO3", J1(13)),
        ],
        Mode::Controls => {
            return vec![
                pin("RST", "CHIP_PU", J1(2)),
                pin("RGB", "GPIO8", J1(9)),
                pin("BOOT", "GPIO9", J3(11)),
                pin("USB D+", "GPIO13", J3(13)),
                pin("USB D−", "GPIO12", J3(14)),
                pin("UART TX", "GPIO16", J3(2)),
                pin("UART RX", "GPIO17", J3(3)),
            ]
        }
        Mode::Uart | Mode::Power => return Vec::new(),
    };
    // One common return is enough. Highlight all four equivalent pads.
    pins.push(pin("GND", "G", J1(15)));
    pins
}

pub(super) fn notes(ui: &mut Ui, l: Language, mode: Mode) {
    ui.add_space(9.);
    ui.strong(l.t("Default wiring · 3.3 V", "默认接线 · 3.3 V"));
    if mode == Mode::Controls {
        ui.label(l.t("Use USB for the firmware console. RST resets the probe. Holding BOOT for 3 seconds clears saved Wi-Fi settings.",
            "USB 口用于固件控制台。RST 复位探针，长按 BOOT 3 秒会清除已保存的 Wi-Fi 配置。"));
        return;
    }
    ui.label(l.t(
        "Connect any blue G pin to target ground. Use 3.3 V logic only. The probe does not sense VTref.",
        "任选蓝色 G 脚共地。仅支持 3.3 V，无 VTref 检测。",
    ));
    match mode {
        Mode::Spi => {
            ui.label(l.t(
                "SPI2 uses IO0 and IO1 for dual data. CS# is active low.",
                "SPI2 双线数据使用 IO0 和 IO1，CS# 低电平有效。",
            ));
        }
        Mode::Gpio => {
            ui.label(l.t(
                "IO0–IO5 are logical GPIO names. Use the GPIO numbers in the table.",
                "IO0–IO5 是逻辑通道名，接线请看表中的 GPIO 编号。",
            ));
        }
        _ => {
            ui.label(l.t(
                "→ To target    ← From target    ↔ Bidirectional",
                "→ 输出到目标板    ← 从目标板输入    ↔ 双向",
            ));
            ui.label(l.t(
                "Amber pins are optional target resets. J1-2 (RST) resets the probe itself.",
                "黄色为可选的目标复位线。J1-2 的 RST 用于复位探针。",
            ));
            if mode == Mode::Sdi {
                ui.label(l.t(
                    "SDI is open-drain. Use an external pull-up for high speeds.",
                    "SDI 为开漏信号，高速时建议外接上拉电阻。",
                ));
            }
        }
    }
}

const GOLD: Color32 = Color32::from_rgb(224, 182, 106);
const DIM: Color32 = Color32::from_rgb(151, 171, 193);
const BOARD: Color32 = Color32::from_rgb(38, 48, 59);
const INK: Color32 = Color32::from_rgb(13, 21, 30);
const METAL: Color32 = Color32::from_rgb(191, 201, 210);

pub(super) fn signal_color(pin: &Pin, dark: bool) -> Color32 {
    match (pin.signal, dark) {
        ("GND", true) => UART_LABEL,
        ("GND", false) => Color32::from_rgb(32, 93, 155),
        ("nRST →" | "nTRST →", true) => GOLD,
        ("nRST →" | "nTRST →", false) => Color32::from_rgb(145, 83, 0),
        (_, true) => MINT,
        (_, false) => Color32::from_rgb(0, 106, 91),
    }
}

pub(super) fn draw(ui: &mut Ui, l: Language, pins: &[Pin], max_height: f32) {
    let w = ui
        .available_width()
        .min(max_height * 432. / 460.)
        .clamp(320., 490.);
    let s = w / 432.;
    let (response, painter) =
        ui.allocate_painter(vec2(ui.available_width().max(w), 460. * s), Sense::hover());
    let area = Rect::from_center_size(response.rect.center(), vec2(w, 460. * s));
    let p = |x: f32, y: f32| area.min + vec2(x, y) * s;
    let rect = |x, y, w, h| Rect::from_center_size(p(x, y), vec2(w, h) * s);
    let block = |x, y, w, h, r, color| {
        painter.rect_filled(rect(x, y, w, h), r, color);
    };
    let text = |x, y, label: &str, size, color| {
        painter.text(
            p(x, y),
            Align2::CENTER_CENTER,
            label,
            FontId::monospace(size * s),
            color,
        );
    };
    let line = |a: Pos2, b: Pos2, width, color| {
        painter.line_segment([a, b], Stroke::new(width * s, color));
    };
    painter.rect_filled(area, 10., CANVAS);
    text(76., 24., l.t("FRONT", "正面"), 12., TEXT);
    text(356., 24., l.t("ANTENNA ↑", "天线 ↑"), 12., TEXT);

    // Board outline, antenna trace and the shield can.
    let pcb = rect(216., 239., 202., 378.);
    painter.rect(
        pcb,
        8.,
        BOARD,
        Stroke::new(1.0_f32, DIM),
        StrokeKind::Inside,
    );
    block(216., 41., 104., 48., 3., Color32::from_rgb(46, 83, 75));
    let mut trace = p(170., 54.);
    for x in [170., 192., 214., 236., 258.] {
        for next in [p(x, 28.), p(x + 11., 28.), p(x + 11., 47.), p(x + 22., 47.)] {
            if next.x <= p(268., 0.).x {
                line(trace, next, 2.3, GOLD);
                trace = next;
            }
        }
    }
    for i in 0..14 {
        for x in [164., 268.] {
            block(x, 74. + 8. * i as f32, 5., 4., 1., GOLD);
        }
    }
    block(216., 126., 102., 132., 5., DIM);
    block(216., 124., 98., 128., 4., METAL);
    block(216., 124., 90., 120., 3., Color32::from_rgb(206, 215, 221));
    text(216., 108., "ESP32-C6", 15., INK);
    text(216., 127., "WROOM-1", 12., BOARD);
    text(216., 161., "2.4 GHz", 10., BOARD);

    // Current jumper, RGB LED, USB bridge, regulators and decoupling.
    for x in [171., 187.] {
        block(x, 237., 16., 18., 1., INK);
        block(x, 237., 6., 6., 1., GOLD);
    }
    text(179., 217., "J5", 10., DIM);
    block(216., 286., 27., 27., 4., METAL);
    painter.circle_filled(p(216., 286.), 9. * s, MINT);
    text(216., 311., "RGB", 10., DIM);
    for (x, y) in [(181., 308.), (253., 234.), (253., 313.)] {
        for i in -3..=3 {
            for dx in [-14., 14.] {
                block(x + dx, y + 4. * i as f32, 6., 2., 0., METAL);
            }
        }
        block(x, y, 26., 32., 2., INK);
        painter.circle_filled(p(x - 8., y - 10.), 1.8 * s, DIM);
    }
    for (x, y) in [(181., 269.), (253., 271.), (216., 235.)] {
        for i in -1..=1 {
            let y = y + 9. * i as f32;
            block(x, y, 15., 5., 1., METAL);
            block(x, y, 9., 5., 0., GOLD);
        }
    }
    for (x, key, port) in [(184., "RST", "UART"), (248., "BOOT", "USB")] {
        text(x, 345., key, 11., TEXT);
        block(x, 366., 30., 23., 3., METAL);
        painter.circle_filled(p(x, 366.), 8. * s, INK);
        text(x, 394., port, 11., TEXT);
        block(x, 421., 46., 32., 4., METAL);
        block(x, 430., 41., 10., 4., INK);
        block(x, 430., 30., 3., 1., DIM);
    }

    // One row per physical pin. Inactive silk stays visible for orientation.
    let mut hovered = None;
    for (side, header, silk) in [(-1.0_f32, "J1", J1), (1., "J3", J3)] {
        let x = |offset: f32| 216. + side * offset;
        text(x(90.), 58., header, 12., TEXT);
        for (i, label) in silk.iter().enumerate() {
            let n = (i + 1) as u8;
            let y = 78. + i as f32 * 20.;
            let location = if side < 0. {
                Location::J1(n)
            } else {
                Location::J3(n)
            };
            let pin = pins
                .iter()
                .find(|pin| pin.location == location || (*label == "G" && pin.signal == "GND"));
            let color = pin.map_or(DIM, |pin| signal_color(pin, true));
            let row = rect(x(134.), y, 152., 19.);
            if response.hover_pos().is_some_and(|pos| row.contains(pos)) {
                painter.rect_filled(row, 3., Color32::from_white_alpha(21));
                let desc = pin
                    .map(|pin| format!("{}  {}", pin.pad, pin.signal))
                    .unwrap_or_else(|| {
                        if label.parse::<u8>().is_ok() {
                            format!("GPIO{label}")
                        } else {
                            label.to_string()
                        }
                    });
                hovered = Some(format!("{header}-{n}   {desc}"));
            }
            if let Some(pin) = pin {
                line(p(x(88.), y), p(x(126.), y), 1.4, color);
                block(x(167.), y, 82., 18., 4., color.gamma_multiply(0.19));
                text(x(167.), y, pin.signal, 12., color);
            }
            block(x(113.), y, 20., 17., 2., CANVAS);
            text(x(113.), y, &format!("{n:02}"), 11., color);
            block(x(89.), y, 16., 18., 2., INK);
            painter.circle_filled(
                p(x(89.), y),
                5.7 * s,
                if pin.is_some() {
                    color
                } else {
                    GOLD.gamma_multiply(0.65)
                },
            );
            block(x(89.), y, 5., 5., 0., INK);
            text(
                x(70.),
                y,
                label,
                11.,
                if pin.is_some() { color } else { TEXT },
            );
        }
    }
    if let Some(hovered) = hovered {
        response.on_hover_text(hovered);
    }
}
