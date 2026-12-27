// SPDX-License-Identifier: BSD-3-Clause
//! Raspberry Pi Pico, component side. Physical pins follow the Pico R3 pinout.
//! Signal assignments match probex-firmware boards/pico1 and ports/rp2040.
use super::{
    vec2, Align2, Color32, FontId, Language, Location, Mode, Pin, Rect, Sense, Stroke, StrokeKind,
    Ui, CANVAS, MINT, TEXT, UART_LABEL,
};

// Start at GP0, go down the left header and back up the right one.
const HEADER: [&str; 40] = [
    "GP0", "GP1", "GND", "GP2", "GP3", "GP4", "GP5", "GND", "GP6", "GP7", "GP8", "GP9", "GND",
    "GP10", "GP11", "GP12", "GP13", "GND", "GP14", "GP15", "GP16", "GP17", "GND", "GP18", "GP19",
    "GP20", "GP21", "GND", "GP22", "RUN", "GP26", "GP27", "AGND", "GP28", "ADC_VREF", "3V3(OUT)",
    "3V3_EN", "GND", "VSYS", "VBUS",
];

pub(super) fn pins(mode: Mode) -> Vec<Pin> {
    let pin = |signal, n: u8| Pin {
        signal,
        pad: HEADER[usize::from(n - 1)],
        location: Location::Pico(n),
    };
    let mut pins = match mode {
        Mode::Jtag => vec![
            pin("TDI →", 4),
            pin("TMS →", 5),
            pin("TCK →", 6),
            pin("TDO ←", 7),
        ],
        Mode::Cjtag => vec![pin("TMSC ↔", 5), pin("TCKC →", 6)],
        Mode::Swd | Mode::Rvswd => vec![pin("SWDIO ↔", 5), pin("SWCLK →", 6)],
        Mode::Sdi => vec![pin("SWIO ↔", 5)],
        Mode::Uart => vec![pin("TXD →", 1), pin("RXD ←", 2)],
        Mode::Controls => {
            return vec![
                Pin {
                    signal: "LED",
                    pad: "GP25",
                    location: Location::Other("LED"),
                },
                Pin {
                    signal: "BOOTSEL",
                    pad: "QSPI_CS",
                    location: Location::Other("BOOTSEL"),
                },
                pin("RUN", 30),
            ]
        }
        Mode::Spi | Mode::Gpio | Mode::Power => return Vec::new(),
    };
    if mode != Mode::Uart {
        pins.push(pin("nRESET →", 9));
    }
    pins.push(pin("GND", 3));
    pins
}

pub(super) fn notes(ui: &mut Ui, l: Language, mode: Mode) {
    ui.add_space(6.);
    if mode == Mode::Controls {
        ui.label(l.t("Hold BOOTSEL while connecting USB to open the RPI-RP2 drive. The LED lights when USB is configured.",
            "按住 BOOTSEL 接入 USB 即可打开 RPI-RP2 盘。USB 配置完成后 LED 常亮。"));
        ui.label(l.t(
            "RUN resets the Pico itself. Use GP6 to reset the target.",
            "RUN 复位 Pico 自身。复位目标板请用 GP6。",
        ));
    } else {
        ui.strong(l.t("3.3 V logic only", "仅支持 3.3 V 电平"));
        ui.label(l.t("Power the target separately. Connect any blue GND pin to target ground. No VTref sensing or level shifting.",
            "目标板独立供电，任选一个蓝色 GND 脚共地。无 VTref 检测或电平转换。"));
        if mode == Mode::Uart {
            ui.label(l.t("UART0 TXD goes to target RXD. Connect RXD to target TXD. Enable DTR for reception.",
                "UART0 的 TXD 接目标 RXD，RXD 接目标 TXD。接收时请开启 DTR。"));
        } else {
            ui.label(l.t(
                "GP6 is an optional open-drain reset. A pull-up on the target is required.",
                "GP6 为可选的开漏复位输出。使用时需在目标板上拉。",
            ));
            if mode == Mode::Sdi {
                ui.label(l.t(
                    "SWIO is open-drain. Provide a pull-up to 3.3 V.",
                    "SWIO 为开漏信号，需上拉至 3.3 V。",
                ));
            }
        }
    }
    ui.weak(l.t(
        "The three DEBUG pads at the bottom are for debugging the Pico itself.",
        "底部三针 DEBUG 接口用于调试 Pico 自身。",
    ));
}

const GOLD: Color32 = Color32::from_rgb(255, 193, 100);
const METAL: Color32 = Color32::from_rgb(196, 210, 216);
const DIM: Color32 = Color32::from_rgb(154, 175, 194);
const INK: Color32 = Color32::from_rgb(14, 29, 37);

pub(super) fn signal_color(pin: &Pin, dark: bool) -> Color32 {
    match (pin.location, dark) {
        (Location::Pico(3), true) => UART_LABEL,
        (Location::Pico(3), false) => Color32::from_rgb(32, 93, 155),
        (Location::Pico(9), true) => GOLD,
        (Location::Pico(9), false) => Color32::from_rgb(145, 83, 0),
        (_, true) => MINT,
        (_, false) => Color32::from_rgb(0, 106, 91),
    }
}

pub(super) fn draw(ui: &mut Ui, pins: &[Pin], max_height: f32) {
    let width = ui
        .available_width()
        .min(max_height * 432. / 504.)
        .clamp(300., 480.);
    let scale = width / 432.;
    let (response, painter) = ui.allocate_painter(
        vec2(ui.available_width().max(width), 504. * scale),
        Sense::hover(),
    );
    let area = Rect::from_center_size(response.rect.center(), vec2(width, 504. * scale));
    let p = |x, y| area.min + vec2(x, y) * scale;
    let rect = |x, y, w, h| Rect::from_center_size(p(x, y), vec2(w, h) * scale);
    let block = |x, y, w, h, r, color| {
        painter.rect_filled(rect(x, y, w, h), r, color);
    };
    let label = |x, y, text: &str, size, color| {
        painter.text(
            p(x, y),
            Align2::CENTER_CENTER,
            text,
            FontId::monospace(size * scale),
            color,
        );
    };
    let hole = |x, y, radius, color| {
        painter.circle_filled(p(x, y), radius * scale, color);
        painter.circle_filled(p(x, y), (radius - 2.5) * scale, CANVAS);
    };

    painter.rect_filled(response.rect, 9., CANVAS);
    painter.rect(
        rect(216., 255., 184., 446.),
        7.,
        Color32::from_rgb(24, 104, 84),
        Stroke::new(1.0_f32, Color32::from_rgb(91, 172, 146)),
        StrokeKind::Inside,
    );
    for x in [164., 268.] {
        for y in [50., 456.] {
            hole(x, y, 10., METAL);
        }
    }
    block(216., 41., 68., 48., 4., METAL);
    block(216., 23., 54., 7., 2., INK);
    label(216., 46., "USB", 14., INK);
    let controls = pins.iter().any(|pin| pin.location == Location::Pico(30));
    let silk = if controls { MINT } else { TEXT };
    block(161., 81., 22., 10., 1., if controls { MINT } else { METAL });
    label(191., 81., "LED", 11., silk);
    block(180., 130., 42., 36., 4., METAL);
    painter.circle_filled(p(180., 130.), 12. * scale, INK);
    label(180., 163., "BOOTSEL", 11., silk);
    for (x, y) in [(250., 94.), (261., 136.), (178., 354.), (249., 398.)] {
        block(x, y, 24., 26., 2., INK);
        for dy in [-9., -3., 3., 9.] {
            for dx in [-14., 14.] {
                block(x + dx, y + dy, 5., 3., 0., METAL);
            }
        }
    }
    for i in 0..14 {
        let t = 5. * i as f32 - 32.5;
        for d in [-45., 45.] {
            block(216. + t, 251. + d, 2., 8., 0., METAL);
            block(216. + d, 251. + t, 8., 2., 0., METAL);
        }
    }
    block(216., 251., 84., 84., 4., INK);
    painter.circle_filled(p(182., 217.), 2.5 * scale, DIM);
    label(216., 251., "RP2040", 15., TEXT);
    block(249., 338., 35., 25., 3., METAL);
    label(249., 338., "12", 11., INK);
    label(216., 431., "PICO", 16., TEXT);
    label(216., 450., "DEBUG", 10., TEXT);
    for x in [194., 216., 238.] {
        hole(x, 468., 6., METAL);
    }

    for (index, pad) in HEADER.iter().enumerate() {
        let number = index as u8 + 1;
        let left = number <= 20;
        let row = if left { number - 1 } else { 40 - number };
        let y = 46. + f32::from(row) * 22.;
        let x = if left { 135. } else { 297. };
        let pin = pins
            .iter()
            .find(|pin| pin.location == Location::Pico(if *pad == "GND" { 3 } else { number }));
        let color = pin.map(|pin| signal_color(pin, true));
        if let Some(color) = color {
            block(
                if left { 66. } else { 366. },
                y,
                122.,
                19.,
                3.,
                color.gamma_multiply(0.18),
            );
        }
        let ink = color.unwrap_or(DIM);
        let ring = color.unwrap_or(METAL);
        if *pad == "GND" {
            block(x, y, 14., 14., 2., ring);
        }
        hole(x, y, 7., ring);
        label(
            if left { 112. } else { 320. },
            y,
            &number.to_string(),
            13.,
            ink,
        );
        if let Some(pin) = pin.filter(|p| p.signal != *pad) {
            label(35., y, pin.signal, 12., ink);
            label(81., y, pad, 12., ink);
        } else {
            label(if left { 71. } else { 374. }, y, pad, 13., ink);
        }
    }
}
