// SPDX-License-Identifier: BSD-3-Clause
// MCU-Link Base PA6: firmware/boards/mcu_link_pa6/board_pins.h and
// firmware/ports/lpc55s69/README.md (connector numbering and direction).
use super::*;
use Location::{Other, J6, J7};

pub(super) fn pins(mode: Mode, l: Language) -> Vec<Pin> {
    let pin = |signal, pad, location| Pin {
        signal,
        pad,
        location,
    };
    let reference = pin("VTref ←", "P0_31", J6(1));
    let mut pins = match mode {
        Mode::Jtag => vec![
            pin("TMS →", "P0_2", J6(2)),
            pin("TCK →", "P0_0", J6(4)),
            pin("TDO ←", "P0_3", J6(6)),
            pin("TDI →", "P0_1", J6(8)),
        ],
        Mode::Cjtag => vec![pin("TMSC ↔", "P0_2", J6(2)), pin("TCKC →", "P0_0", J6(4))],
        Mode::Swd => vec![
            pin("SWDIO ↔", "P0_2", J6(2)),
            pin("SWCLK →", "P0_0", J6(4)),
            pin("SWO ←", "P0_3", J6(6)),
        ],
        Mode::Uart => {
            return vec![
                pin("RXD ←", "P0_24", J7(1)),
                pin("TXD →", "P0_25", J7(2)),
                pin("GND", "—", J7(3)),
                reference,
            ]
        }
        Mode::Controls => {
            return vec![
                pin("ISP / LED1", "P0_5", Other("J3")),
                pin(l.t("Disable UART", "禁用串口"), "P0_18", Other("J4")),
                pin(l.t("Disable debug", "禁用调试"), "P0_27", Other("J5")),
                pin(l.t("Target ISP", "目标 ISP"), "P0_14", J6(7)),
                pin(l.t("Detect", "检测"), "P0_22", J6(9)),
            ]
        }
        _ => return vec![],
    };
    pins.extend([
        pin("nRESET →", "P0_19", J6(10)),
        reference,
        pin("GND", "—", J6(3)),
        pin("GND", "—", J6(5)),
    ]);
    pins
}

pub(super) fn notes(ui: &mut Ui, l: Language, mode: Mode) {
    ui.add_space(6.);
    if mode != Mode::Controls {
        ui.label(l.t("Power the probe first. Use a self-powered target, common ground and target I/O voltage on J6-1, even for UART alone.",
            "先给探针上电。目标板需自供电、共地，并将目标 I/O 参考电压接到 J6-1。仅用串口时也要接。"));
    }
    ui.label(match mode {
        Mode::Controls => l.t("Leave J3 open for normal boot. Close it for ROM ISP. J4 and J5 are sampled at startup. J5 disables debug and reset but leaves clock and TDI driven. Disconnect J6 before sharing the bus.",
            "正常启动断开 J3，短接进入 ROM ISP。J4、J5 在启动时采样。短接 J5 禁用调试与复位，但时钟和 TDI 仍有驱动。共用总线前请断开 J6。"),
        Mode::Uart => l.t("Target TX → J7-1, target RX ← J7-2. Open J4 before boot and assert DTR.",
            "目标 TX 接 J7-1，目标 RX 接 J7-2。上电前断开 J4，主机需置位 DTR。"),
        Mode::Swd => l.t("SWO is optional on J6-6. Leave J6-7 open.", "J6-6 可选接 SWO。J6-7 保持悬空。"),
        _ => l.t("Stop SWO before using JTAG or cJTAG. Leave J6-7 open.", "使用 JTAG 或 cJTAG 前先停止 SWO。J6-7 保持悬空。"),
    });
}

// NXP UM11931 rev 1.1, p. 2. Component side, J1 to the left.
// Both the PCB and the detail views use this same physical ordering.
const J6_ROWS: [[u8; 2]; 5] = [[10, 9], [8, 7], [6, 5], [4, 3], [2, 1]];
const RIGHT_EDGE: [Location; 6] = [Other("J5"), Other("J4"), Other("J3"), J7(3), J7(2), J7(1)];

pub(super) fn draw(ui: &mut Ui, l: Language, pins: &[Pin]) {
    let w = ui.available_width().min(500.);
    let s = w / 440.;
    let (area, p) = ui.allocate_painter(vec2(w, 340. * s), Sense::hover());
    let pt = |x, y| area.rect.min + vec2(x, y) * s;
    let block = |x, y, w, h, c| {
        p.rect_filled(Rect::from_min_size(pt(x, y), vec2(w, h) * s), 2., c);
    };
    let text = |x, y, t: &str, size, c| {
        p.text(
            pt(x, y),
            Align2::CENTER_CENTER,
            t,
            FontId::proportional(size * s),
            c,
        );
    };
    let rgb = Color32::from_rgb;
    let black = rgb(12, 19, 29);
    let gold = rgb(248, 192, 96);
    let steel = rgb(179, 196, 211);
    let dim = rgb(136, 155, 178);
    let active = |loc| pins.iter().find(|pin| pin.location == loc);
    let color = |loc| {
        if active(loc).is_none() {
            dim
        } else {
            match loc {
                J6(1) => gold,
                J6(3 | 5) | J7(3) => TEXT,
                J7(_) => UART_LABEL,
                Other(_) => gold,
                _ => MINT,
            }
        }
    };
    p.rect_filled(area.rect, 8., CANVAS);
    text(
        132.,
        18.,
        l.t("Component side  ·  USB left", "元件面  ·  USB 朝左"),
        14.,
        TEXT,
    );
    block(22., 35., 230., 175., rgb(12, 75, 125));
    for (x, y) in [(36., 48.), (39., 192.), (186., 188.)] {
        p.circle_filled(pt(x, y), 6. * s, rgb(7, 46, 84));
        p.circle_filled(pt(x, y), 3. * s, gold);
    }
    // LPC55S69 package, oscillator, level shifters and Micro USB receptacle.
    for i in 0..16 {
        let d = i as f32 * 3.4;
        block(97., 121. + d, 74., 1.6, steel);
        block(108. + d, 110., 1.6, 74., steel);
    }
    block(105., 118., 58., 58., rgb(29, 34, 44));
    p.circle_filled(pt(157., 124.), 2. * s, dim);
    text(134., 141., "NXP", 15., TEXT);
    text(134., 157., "LPC55S69", 10., steel);
    block(72., 88., 25., 16., steel);
    block(75., 91., 19., 10., dim);
    for (x, y) in [
        (38., 69.),
        (136., 68.),
        (171., 86.),
        (172., 114.),
        (172., 144.),
        (57., 129.),
        (56., 151.),
        (65., 175.),
    ] {
        for i in 0..3 {
            block(x - 3., y + 2. + i as f32 * 4., 22., 2., steel);
        }
        block(x, y, 16., 14., black);
    }
    for (x, y) in [
        (51., 45.),
        (83., 46.),
        (116., 45.),
        (194., 73.),
        (76., 120.),
        (37., 158.),
    ] {
        for i in 0..3 {
            let y = y + i as f32 * 7.;
            block(x, y, 12., 4., steel);
            block(x + 3., y, 6., 4., rgb(159, 134, 101));
        }
    }
    block(14., 114., 36., 44., steel);
    block(14., 118., 5., 36., black);
    text(34., 136., "J1", 12., black);
    text(133., 92., "MCU-Link", 12., TEXT);
    for i in 0..4 {
        p.circle_filled(pt(111. + i as f32 * 8., 198.), 2.5 * s, gold);
    }
    text(151., 198., "J2", 10., TEXT);
    block(195., 42., 7., 14., color(Other("J3")));
    text(175., 49., "LED1", 10., TEXT);
    block(212., 38., 32., 75., black);
    block(216., 43., 24., 65., rgb(34, 44, 57));
    text(201., 97., "J6", 11., TEXT);
    text(235., 105., "1", 10., gold);
    text(
        349.,
        18.,
        l.t("J6  ·  Target", "J6  ·  目标调试"),
        14.,
        TEXT,
    );
    block(264., 35., 170., 175., black);
    let contact = |loc, x, y, cx, cy, id: &str, idle: &str, side: f32| {
        let pin = active(loc);
        let c = color(loc);
        let small = Rect::from_center_size(pt(x, y), vec2(6., 6.) * s);
        let big = Rect::from_center_size(pt(cx, cy), vec2(24., 23.) * s);
        let hovered = area
            .hover_pos()
            .is_some_and(|pos| small.contains(pos) || big.contains(pos));
        let fill = if hovered {
            Color32::WHITE
        } else if pin.is_some() {
            c
        } else {
            rgb(46, 61, 79)
        };
        p.rect_filled(
            small,
            1.,
            if pin.is_some() || hovered {
                fill
            } else {
                rgb(110, 108, 97)
            },
        );
        p.rect_filled(big, if id == "1" { 2. } else { 7. }, fill);
        text(
            cx,
            cy,
            id,
            13.,
            if pin.is_some() || hovered {
                black
            } else {
                TEXT
            },
        );
        let signal = pin.map_or(idle, |pin| pin.signal);
        let align = if side < 0. {
            Align2::RIGHT_CENTER
        } else {
            Align2::LEFT_CENTER
        };
        p.text(
            pt(cx + side * 16., cy),
            align,
            signal,
            FontId::proportional(11.5 * s),
            c,
        );
        if hovered {
            area.clone().on_hover_text(format!(
                "{}   {}   {}",
                loc.label(),
                signal,
                pin.map_or("—", |pin| pin.pad)
            ));
        }
    };
    for (row, pair) in J6_ROWS.iter().enumerate() {
        for (col, &n) in pair.iter().enumerate() {
            let side = if col == 0 { -1. } else { 1. };
            let idle = [
                "VTref", "DIO", "GND", "CLK", "GND", "TDO", "ISP", "TDI", "DET", "RST",
            ];
            contact(
                J6(n),
                228. + side * 4.,
                59. + row as f32 * 8.,
                352. + side * 14.,
                57. + row as f32 * 33.,
                &n.to_string(),
                idle[n as usize - 1],
                side,
            );
        }
    }
    text(113., 234., l.t("Boot jumpers", "启动跳线"), 14., TEXT);
    text(333., 234., "J7  ·  VCOM", 14., TEXT);
    block(22., 249., 185., 83., black);
    block(232., 249., 197., 83., black);
    for (i, loc) in RIGHT_EDGE.into_iter().enumerate() {
        let y = 121. + i as f32 * 15.;
        let cy = 264. + (i % 3) as f32 * 26.;
        block(218., y - 6., 37., 13., black);
        block(
            225.,
            y - 1.,
            37.,
            2.,
            if active(loc).is_some() {
                color(loc)
            } else {
                rgb(155, 126, 78)
            },
        );
        match loc {
            Other(id) => {
                block(232., y - 6., 13., 13., rgb(44, 48, 56));
                text(204., y, id, 11., TEXT);
                contact(
                    loc,
                    225.,
                    y,
                    51.,
                    cy,
                    id,
                    ["DBG OFF", "UART OFF", "ISP"][i],
                    1.,
                );
            }
            J7(n) => {
                if n == 2 {
                    text(204., y, "J7", 11., TEXT);
                }
                contact(
                    loc,
                    225.,
                    y,
                    264.,
                    cy,
                    &n.to_string(),
                    ["RXD", "TXD", "GND"][n as usize - 1],
                    1.,
                );
            }
            _ => unreachable!(),
        }
    }
}
