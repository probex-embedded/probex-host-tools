// SPDX-License-Identifier: BSD-3-Clause

use eframe::egui::{
    self, vec2, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui,
};
use probex_core::{FirmwareBuildInfo, JtagFrequencySupport};

use crate::{shared::prefs::Language, ui_kit as kit};

#[path = "pinout_akalink.rs"]
mod akalink;
#[path = "pinout_esp32c6.rs"]
mod esp32c6;
#[path = "pinout_hpm_evk.rs"]
mod hpm_evk;
#[path = "pinout_hslink.rs"]
mod hslink;
#[path = "pinout_mcu_link.rs"]
mod mcu_link;
#[path = "pinout_pico1.rs"]
mod pico1;

// The ESP firmware advertises logical GPIO through P5, separate from 0x12.
pub const ESP32C6_GPIO_TUNNEL: u8 = 0x80;

#[derive(Clone, Copy)]
pub struct Capabilities<'a> {
    pub build: Option<&'a FirmwareBuildInfo>,
    pub support: &'a JtagFrequencySupport,
    pub spi: Option<crate::spi::Capabilities>,
    pub tunnels: &'a [(u8, u8, u8)],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Board {
    McuLinkPa6,
    Pico1,
    Esp32C6,
    Lite,
    Evk,
    Plus,
    Pro,
    AkaLink,
    Onboard,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Jtag,
    Cjtag,
    Swd,
    Sdi,
    Rvswd,
    Uart,
    Spi,
    Gpio,
    Power,
    Controls,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Location {
    J1(u8),
    J103(u8),
    J6(u8),
    J7(u8),
    J2(u8),
    J4(u8),
    J5(u8),
    J3(u8),
    P1(u8),
    P5(u8),
    Pico(u8),
    Other(&'static str),
}

#[derive(Clone, Copy)]
struct Pin {
    signal: &'static str,
    pad: &'static str,
    location: Location,
}

impl Location {
    fn label(self) -> String {
        match self {
            Self::J6(n) => format!("J6 · {n}"),
            Self::J7(n) => format!("J7 · {n}"),
            Self::J103(n) => format!("J103 · {n}"),
            Self::J1(n) => format!("J1 · {n}"),
            Self::J2(n) => format!("J2 · {n}"),
            Self::J4(n) => format!("J4 · {n}"),
            Self::J5(n) => format!("J5 · {n}"),
            Self::J3(n) => format!("J3 · {n}"),
            Self::P1(n) => format!("P1 · {n}"),
            Self::Pico(n) => format!("#{n}"),
            Self::P5(n) => format!("P5 · {n}"),
            Self::Other(label) => label.to_owned(),
        }
    }
}

impl Mode {
    fn label(self, l: Language) -> &'static str {
        match self {
            Self::Jtag => "JTAG",
            Self::Cjtag => "cJTAG",
            Self::Swd => "SWD",
            Self::Sdi => "WCH SDI",
            Self::Rvswd => "WCH RVSWD",
            Self::Uart => "UART",
            Self::Spi => "SPI",
            Self::Gpio => "GPIO",
            Self::Power => l.t("Target power", "目标电源"),
            Self::Controls => l.t("Board controls", "板载器件"),
        }
    }
}

impl Board {
    pub fn from_firmware(build: &FirmwareBuildInfo) -> Option<Self> {
        // Older backends report the new RP2040 profile as "unknown".
        match build.profile_name {
            "mcu_link_pa6" => Some(Self::McuLinkPa6),
            "pico1" => Some(Self::Pico1),
            "unknown" if build.profile_id == 8 => Some(Self::Pico1),
            "esp32c6-wifi" => Some(Self::Esp32C6),
            "hpm5301evklite" => Some(Self::Lite),
            "hpm5300evk" => Some(Self::Evk),
            "probex_plus" => Some(Self::Plus),
            "akalink_lite" => Some(Self::AkaLink),
            "hslink_pro_v121" => Some(Self::Pro),
            "probex_ob" => Some(Self::Onboard),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::McuLinkPa6 => "MCU-Link PA6",
            Self::Pico1 => "Raspberry Pi Pico 1 (RP2040)",
            Self::Esp32C6 => probex_runtime::ESP32C6_BOARD_NAME,
            Self::Lite => "HPM5301EVK Lite",
            Self::Evk => "HPM5300EVK",
            Self::Plus => "ProbeX PLUS",
            Self::Pro => "HSLink Pro",
            Self::AkaLink => "akaLink Lite",
            Self::Onboard => "HPM5100EVK Rev B",
        }
    }

    pub fn modes(self, hardware: Capabilities<'_>) -> impl Iterator<Item = Mode> + '_ {
        use Mode::*;
        let supported = |kind| !hardware.support.transport_clocks(kind).is_empty();
        [
            (Jtag, supported(1) || supported(4)),
            (Cjtag, supported(2)),
            (Swd, supported(3)),
            (Sdi, self != Self::McuLinkPa6 && supported(5)),
            (Rvswd, self != Self::McuLinkPa6 && supported(6)),
            (Uart, self != Self::Esp32C6),
            (
                Spi,
                matches!(
                    self,
                    Self::Lite | Self::Evk | Self::Pro | Self::Plus | Self::Esp32C6
                ) && hardware.spi.is_some()
                    && probex_core::SpiCapabilities::negotiated_minor(hardware.tunnels).is_some(),
            ),
            (
                Gpio,
                self == Self::Esp32C6
                    && hardware.tunnels.iter().any(|t| t.0 == ESP32C6_GPIO_TUNNEL),
            ),
            (Power, self == Self::Pro),
            (
                Controls,
                matches!(
                    self,
                    Self::Lite
                        | Self::Pro
                        | Self::AkaLink
                        | Self::Esp32C6
                        | Self::Pico1
                        | Self::McuLinkPa6
                ),
            ),
        ]
        .into_iter()
        .filter_map(|(mode, available)| available.then_some(mode))
    }

    fn plus_pins(self, mode: Mode, l: Language) -> Vec<Pin> {
        use Location::{J4, P5};
        let pin = |signal, pad, location| Pin {
            signal,
            pad,
            location,
        };
        let ground = || pin("GND", "—", P5(6));
        let mut pins = match mode {
            Mode::Jtag => vec![
                pin("TCK →", "PF26", P5(23)),
                pin("TMS →", "PF11", P5(29)),
                pin("TDI →", "PF29", P5(19)),
                pin("TDO ←", "PF28", P5(21)),
                pin("nTRST →", "PF21", P5(32)),
            ],
            Mode::Cjtag => vec![pin("TCKC →", "PF26", P5(23)), pin("TMSC ↔", "PF11", P5(29))],
            Mode::Swd | Mode::Rvswd => {
                vec![
                    pin("SWCLK →", "PF26", P5(23)),
                    pin("SWDIO ↔", "PF11", P5(29)),
                ]
            }
            Mode::Sdi => vec![pin("SWIO ↔", "PF11", P5(29))],
            Mode::Uart => vec![pin("TXD →", "PY07", P5(5)), pin("RXD ←", "PY06", P5(3))],
            Mode::Spi => vec![
                pin("SCK →", "PE10", J4(9)),
                pin("CS# →", "PE11", J4(10)),
                pin("MISO ←", "PE12", J4(11)),
                pin("MOSI →", "PE13", J4(12)),
                pin("CFG RESET# →", "PE08", J4(7)),
                pin("CDONE ←", "PE09", J4(8)),
            ],
            Mode::Power | Mode::Controls | Mode::Gpio => Vec::new(),
        };
        if mode != Mode::Controls {
            pins.push(ground());
        }
        let _ = l;
        pins
    }

    fn pins(self, mode: Mode, l: Language, hardware_version: Option<&str>) -> Vec<Pin> {
        if self == Self::McuLinkPa6 {
            return mcu_link::pins(mode, l);
        }
        if self == Self::Pico1 {
            return pico1::pins(mode);
        }
        if self == Self::Esp32C6 {
            return esp32c6::pins(mode);
        }
        if self == Self::AkaLink {
            return akalink::pins(mode, l);
        }
        if self == Self::Plus {
            return self.plus_pins(mode, l);
        }
        use Location::{Other, J1, J2, J3, J5, P1};
        // Physical J5 numbers and direction: ProbeX-Protocol.md §4.1.
        // Pads and UART connectors: firmware/boards/*/board_pins*.h.
        let evk_pads = matches!(self, Self::Lite | Self::Evk);
        let debug = |signal, evk, other, number, onboard_net| Pin {
            signal,
            pad: if evk_pads { evk } else { other },
            location: match self {
                Self::Lite => J5(number),
                Self::Evk => J2(number),
                Self::Pro => J1(number),
                Self::Plus | Self::AkaLink | Self::Esp32C6 | Self::Pico1 | Self::McuLinkPa6 => {
                    unreachable!()
                }
                Self::Onboard => Other(onboard_net),
            },
        };
        let clock = |signal| debug(signal, "PA06", "PB11", 9, "D_TCK");
        let data = |signal| debug(signal, "PA07", "PA29", 7, "D_TMS");
        let pin = |signal, pad, location| Pin {
            signal,
            pad,
            location,
        };
        let ground = |location| pin("GND", "—", location);
        let mut pins = match mode {
            Mode::Jtag => vec![
                clock("TCK →"),
                data("TMS →"),
                debug("TDI →", "PA05", "PB13", 5, "D_TDI"),
                debug("TDO ←", "PA04", "PB12", 13, "D_TDO"),
            ],
            Mode::Cjtag => vec![clock("TCKC →"), data("TMSC ↔")],
            Mode::Swd | Mode::Rvswd => vec![clock("SWCLK →"), data("SWDIO ↔")],
            Mode::Sdi => vec![data("SWIO ↔")],
            Mode::Uart => {
                let (tx, rx, tx_loc, rx_loc) = match self {
                    Self::Lite => ("PB15", "PB14", J3(8), J3(10)),
                    Self::Evk => ("PB15", "PB14", P1(7), P1(33)),
                    Self::Pro => ("PA08", "PA09", J1(18), J1(20)),
                    Self::Plus | Self::AkaLink | Self::Esp32C6 | Self::Pico1 | Self::McuLinkPa6 => {
                        unreachable!()
                    }
                    Self::Onboard => ("PA08", "PA09", Other("MCU_RX"), Other("MCU_TX")),
                };
                vec![pin("TXD →", tx, tx_loc), pin("RXD ←", rx, rx_loc)]
            }
            Mode::Spi if self == Self::Pro => vec![
                pin("SCK →", "PB11", J1(9)),
                pin("MOSI →", "PB13", J1(5)),
                pin("MISO ←", "PB12", J1(13)),
                pin("CS# →", "PA29", J1(7)),
                pin("VTref ←", "PB08", J1(1)),
            ],
            Mode::Spi if self == Self::Evk => vec![
                pin("SCK →", "PA05", J2(5)),
                pin("MOSI →", "PA07", J2(7)),
                pin("MISO ←", "PA06", J2(9)),
                pin("CS# →", "PA04", J2(13)),
            ],
            Mode::Spi => vec![
                pin("SCK →", "PA05", J5(5)),
                pin("MOSI →", "PA07", J5(7)),
                pin("MISO ←", "PA06", J5(9)),
                pin("CS# →", "PA04", J5(13)),
                pin("CFG RESET# →", "PA31", J3(11)),
                pin("CDONE ←", "PB11", J3(13)),
            ],
            Mode::Power => vec![
                pin("VTref ←", "PB08", J1(1)),
                pin("TVCC →", "—", J1(2)),
                pin("+5V OUT →", "—", J1(19)),
            ],
            Mode::Gpio => return Vec::new(),
            Mode::Controls if self == Self::Lite => vec![
                pin(l.t("User LED", "用户 LED"), "PA10", Other("LED2")),
                pin("RESET", "—", Other("SW1")),
                pin("KEY&BOOT", "PA03", Other("SW2")),
            ],
            Mode::Controls => {
                let rgb_pad = match hardware_version {
                    Some(version) if version.starts_with("1.0.") || version.starts_with("1.1.") => {
                        "PA02"
                    }
                    Some(_) => "PA07",
                    None => "—",
                };
                vec![
                    pin(l.t("Status RGB", "RGB 状态灯"), rgb_pad, Other("D1")),
                    pin(l.t("Boot button", "启动按键"), "BOOT1", Other("SW1 · BL")),
                    pin("nRESET →", "PB15", J1(15)),
                    pin("3V3", "—", J3(1)),
                    pin("ISP TXD →", "PA00", J3(2)),
                    pin("ISP RXD ←", "PA01", J3(3)),
                    ground(J3(4)),
                ]
            }
        };
        if mode != Mode::Controls {
            match self {
                Self::Lite => pins.push(ground(if mode == Mode::Uart { J3(9) } else { J5(4) })),
                Self::Evk => pins.push(ground(if mode == Mode::Uart { P1(9) } else { J2(4) })),
                Self::Pro => {
                    if matches!(mode, Mode::Jtag | Mode::Swd) {
                        pins.push(pin("nRESET →", "PB15", J1(15)));
                    }
                    pins.push(ground(J1(4)));
                }
                _ => {}
            }
        }
        pins
    }

    fn note(self, mode: Mode, l: Language) -> Option<&'static str> {
        match (self, mode) {
            (Self::AkaLink, Mode::Controls) => Some(l.t("Blue indicates readiness. Yellow flashes during scans and stays on for a voltage fault.", "蓝灯指示就绪状态。黄灯在扫描时闪烁，电压故障时常亮。")),
            (Self::AkaLink, _) => Some(l.t("Connect VTref and GND. UART2 requires DTR and an active SWD, cJTAG, SDI or RVSWD session. Cross TXD and RXD.", "连接 VTref 并共地。UART2 仅在 SWD、cJTAG、SDI 或 RVSWD 会话中且 DTR 置位时启用。TXD、RXD 交叉连接。")),
            (Self::Pro, Mode::Spi) => Some(l.t("SPI2 shares J1 with JTAG. TMS is active-low CS. Connect VTref and GND.", "SPI2 与 JTAG 共用 J1。TMS 作低有效片选，请连接 VTref 和地线。")),
            (Self::Onboard, Mode::Uart) => Some(l.t(
                "USB CDC uses U12 UART2 and the board traces MCU_RX / MCU_TX to the target MCU.",
                "USB CDC 通过 U12 的 UART2 和 MCU_RX / MCU_TX 板内走线连接目标 MCU。",
            )),
            (Self::Onboard, _) => Some(l.t(
                "These signals run from U12 to the target through the onboard debug path. J2 is the external debugger input.",
                "这些信号从 U12 经板内调试线路接到目标。J2 是外部调试器入口。",
            )),
            (Self::Evk, Mode::Uart) => Some(l.t(
                "ProbeX UART3 uses 3.3 V I/O. Cross TXD and RXD with the target and share ground.",
                "ProbeX UART3 使用 3.3 V 电平。TXD、RXD 与目标端交叉接线，并共地。",
            )),
            (Self::Evk, _) => Some(l.t(
                "ProbeX uses J2 at 3.3 V. Remove the five debug jumper caps to isolate the onboard FT2232HL. Connect GND.",
                "ProbeX 使用 J2，信号电平为 3.3 V。取下五个调试跳帽以隔离板载 FT2232HL，并连接 GND。",
            )),
            (Self::Plus, Mode::Uart) => Some(l.t(
                "UART1 (3.3 V fixed): PY07 (TXD, P5-5) → target RXD, PY06 (RXD, P5-3) ← target TXD. Connect GND (P5-6).",
                "UART1 固定为 3.3 V。PY07（TXD，P5-5）接目标 RXD，PY06（RXD，P5-3）接目标 TXD。P5-6 接目标地。",
            )),
            (Self::Plus, _) => Some(l.t(
                "HPM6E00EVK PLB debug/control uses P5; J4 remains SPI0/FPGA. Fixed 3.3 V; SWO is not implemented.",
                "HPM6E00EVK 的 PLB 调试/控制使用 P5；J4 保留给 SPI0/FPGA。参考版固定 3.3 V；SWO 未实现。",
            )),
            (Self::Lite, Mode::Sdi) => Some(l.t(
                "Open-drain SWIO requires an external 1 kΩ pull-up to a compatible 3.3 V I/O supply.",
                "SWIO 为开漏信号，需用约 1 kΩ 电阻上拉至兼容的 3.3 V I/O 电源。",
            )),
            (Self::Pro, Mode::Uart) => Some(l.t(
                "Cross TXD and RXD with the target and connect GND. ProbeX keeps J1 pins 14 and 16 (DTR/RTS) inactive.",
                "TXD 与目标 RXD 交叉接线，并连接 GND。ProbeX 固件不启用 J1 的 14、16 脚（DTR/RTS）。",
            )),
            (_, Mode::Uart) => Some(l.t("Connect TXD to target RXD, RXD to target TXD, and share ground.", "将 TXD 接目标 RXD、RXD 接目标 TXD，并共地。")),
            (Self::Pro, Mode::Power) => Some(l.t(
                "VTref senses 1.7–5.0 V. Use external target power with ProbeX firmware, which keeps TVCC and +5V OUT disabled.",
                "VTref 可检测 1.7–5.0 V。ProbeX 固件保持 TVCC 和 +5V OUT 关闭，请给目标板独立供电。",
            )),
            (Self::Pro, Mode::Jtag) => Some(l.t(
                "Connect VTref and GND. Use nRESET for target reset. ProbeX does not assert nTRST on pin 3.",
                "接线时连接 VTref 与 GND。目标复位使用 nRESET。ProbeX 固件未启用 3 脚 nTRST。",
            )),
            (Self::Pro, Mode::Swd | Mode::Cjtag) => Some(l.t(
                "Connect VTref and GND. The debug port enables after the I/O level matches VTref.",
                "接线时连接 VTref 与 GND。调试口在 I/O 电平与 VTref 匹配后启用。",
            )),
            (Self::Lite, Mode::Controls) => Some(l.t("LED2 is active low. ProbeX does not use it for status.", "LED2 低电平点亮，当前固件未将它用于状态指示。")),
            (Self::Lite, Mode::Spi) => Some(l.t("SPI0 shares the J5 debug pins. Use the pin numbers shown for SPI wiring.", "SPI0 复用 J5 调试引脚，按此处标注的脚号接线。")),
            (Self::Lite, _) => Some(l.t("Fixed 3.3 V debug I/O. VTref sensing and target nRESET are unavailable.", "调试 I/O 固定为 3.3 V，固件未提供 VTref 测量和目标 nRESET。")),
            _ => None,
        }
    }
}

pub fn show(
    ctx: &egui::Context,
    l: Language,
    board: Board,
    hardware: Capabilities<'_>,
    mode: &mut Mode,
) -> bool {
    if !board.modes(hardware).any(|available| available == *mode) {
        let Some(first) = board.modes(hardware).next() else {
            return true;
        };
        *mode = first;
    }
    let screen = ctx.screen_rect();
    let response = kit::window_modal(ctx, "debugger-pinout")
        .frame(egui::Frame::popup(&ctx.style()).inner_margin(egui::Margin::same(17)))
        .show(ctx, |ui| {
            ui.set_width((screen.width() - 64.).clamp(0., 768.));
            let title = l.t("Pinout", "引脚分布");
            if board == Board::Esp32C6 {
                ui.heading(
                    RichText::new(format!("{} · {title}", probex_runtime::PROBEX_WIFI_PRODUCT))
                        .strong(),
                );
                ui.label(board.name());
                ui.add_space(6.);
            } else if matches!(board, Board::Pico1 | Board::McuLinkPa6) {
                kit::page_title(ui, &format!("{} · {title}", board.name()), "");
            } else {
                kit::page_title(ui, title, board.name());
            }
            ui.horizontal_wrapped(|ui| {
                for option in board.modes(hardware) {
                    ui.selectable_value(mode, option, option.label(l));
                }
            });
            ui.separator();
            let hardware_version = hardware
                .build
                .as_ref()
                .and_then(|build| build.hardware_version.as_deref());
            let mut pins = board.pins(*mode, l, hardware_version);
            if *mode == Mode::Spi && !hardware.spi.is_some_and(|caps| caps.has_config_gpio()) {
                pins.retain(|pin| !matches!(pin.signal, "CFG RESET# →" | "CDONE ←"));
            }
            let compact = matches!(board, Board::Esp32C6 | Board::Pico1);
            let max_height = if compact {
                // Leave room for the close button even when the tabs wrap.
                screen.height() - (ui.cursor().top() - ui.min_rect().top()) - 120.
            } else {
                screen.height() - 154.
            };
            egui::ScrollArea::both()
                .max_height(max_height.max(64.))
                .show(ui, |ui| {
                    kit::columns(ui, 0.57, 690., |index, ui| {
                        if index == 0 {
                            match board {
                                Board::McuLinkPa6 => mcu_link::draw(ui, l, &pins),
                                Board::Pico1 => pico1::draw(ui, &pins, max_height),
                                Board::Esp32C6 => esp32c6::draw(ui, l, &pins, max_height),
                                Board::Lite => draw_lite(ui, l, &pins),
                                Board::AkaLink => akalink::draw(ui, l, &pins),
                                Board::Pro => hslink::draw(ui, l, &pins),
                                Board::Plus => {
                                    ui.label(l.t(
                                        "HPM6E00EVK · P5 debug and UART1 · J4 SPI0 and FPGA",
                                        "HPM6E00EVK · P5 调试与 UART1 · J4 SPI0 与 FPGA",
                                    ));
                                }
                                Board::Evk | Board::Onboard => {
                                    hpm_evk::draw(ui, l, board, *mode, &pins)
                                }
                            }
                            return;
                        }
                        ui.add_space(3.);
                        let max_col = ((ui.available_width() - 24.) * 0.45).max(80.);
                        let min_col = if compact {
                            ((ui.available_width() - 30.) / 3.).clamp(64., 120.)
                        } else {
                            64.
                        };
                        egui::Grid::new("pinout-signals")
                            .spacing([12., 4.])
                            .min_col_width(min_col)
                            .max_col_width(max_col)
                            .min_row_height(24.)
                            .striped(true)
                            .show(ui, |ui| {
                                for title in [
                                    l.t("Signal", "信号"),
                                    l.t("MCU pad", "MCU 引脚"),
                                    if board == Board::Pico1 {
                                        l.t("Header pin", "排针脚号")
                                    } else if board == Board::Onboard {
                                        l.t("Board net", "板内网络")
                                    } else {
                                        l.t("Connector · Pin", "接头 · 脚号")
                                    },
                                ] {
                                    if compact {
                                        ui.small(title);
                                    } else {
                                        kit::caption(ui, title);
                                    }
                                }
                                ui.end_row();
                                for pin in &pins {
                                    let mut signal = RichText::new(pin.signal).strong();
                                    if board == Board::Pico1 {
                                        signal = signal.color(pico1::signal_color(
                                            pin,
                                            ui.visuals().dark_mode,
                                        ));
                                    } else if board == Board::Esp32C6 {
                                        signal = signal.color(esp32c6::signal_color(
                                            pin,
                                            ui.visuals().dark_mode,
                                        ));
                                    }
                                    ui.add(egui::Label::new(signal).selectable(true));
                                    ui.monospace(pin.pad);
                                    ui.add(egui::Label::new(pin.location.label()).wrap());
                                    ui.end_row();
                                }
                            });
                        if board == Board::McuLinkPa6 {
                            mcu_link::notes(ui, l, *mode);
                        } else if board == Board::Pico1 {
                            pico1::notes(ui, l, *mode);
                        } else if board == Board::Esp32C6 {
                            esp32c6::notes(ui, l, *mode);
                        } else if let Some(note) = board.note(*mode, l) {
                            ui.add_space(5.);
                            ui.add(egui::Label::new(RichText::new(note).weak()).wrap());
                        }
                    })
                });
            ui.separator();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.button(l.t("Close", "关闭")).clicked()
            })
            .inner
        });
    response.inner || response.should_close()
}

const CANVAS: Color32 = Color32::from_rgb(19, 27, 42);
const TEXT: Color32 = Color32::from_rgb(209, 222, 238);
const MINT: Color32 = Color32::from_rgb(116, 240, 207);
const UART_LABEL: Color32 = Color32::from_rgb(162, 205, 255);

fn draw_lite(ui: &mut Ui, l: Language, pins: &[Pin]) {
    // Board geometry is drawn natively from dimensions relative to the top-view layout
    // in the HPM5301EVKLite user guide, figure 1. No image assets are required.
    let width = ui.available_width();
    let scale = width / 428.;
    let (area, painter) = ui.allocate_painter(vec2(width, 290. * scale), Sense::hover());
    let p = |x: f32, y: f32| area.rect.min + vec2(x, y) * scale;
    let r = |x, y, w, h| Rect::from_min_max(p(x, y), p(x + w, y + h));
    let text = |x, y, label, size, color| {
        painter.text(
            p(x, y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(size * scale),
            color,
        );
    };
    painter.rect_filled(area.rect, 5., CANVAS);
    for x in (8..428).step_by(12) {
        for y in (7..290).step_by(12) {
            painter.circle_filled(p(x as f32, y as f32), 0.65, Color32::from_rgb(42, 55, 74));
        }
    }
    text(
        270.,
        22.,
        l.t("TOP VIEW  /  REV B", "正面俯视  /  REV B"),
        12.,
        TEXT,
    );

    let pcb = r(16., 43., 392., 209.);
    let pad = Color32::from_rgb(197, 166, 111);
    let silk = Color32::from_rgb(224, 211, 241);
    let mask = Color32::from_rgb(30, 25, 43);
    painter.rect_filled(
        pcb.translate(vec2(0., 4. * scale)),
        8.,
        Color32::from_rgb(11, 14, 26),
    );
    painter.rect(
        pcb,
        7.,
        Color32::from_rgb(72, 46, 101),
        Stroke::new(1.2_f32, Color32::from_rgb(139, 104, 171)),
        StrokeKind::Inside,
    );

    // Subdued traces and packages preserve the recognizable board layout at small sizes.
    let trace = Color32::from_rgb(105, 74, 133);
    for i in 0..11 {
        let dy = i as f32 * 3.1;
        painter.add(egui::Shape::line(
            vec![
                p(183., 115. + dy),
                p(218. + dy, 115. + dy),
                p(246. + dy, 87. + dy),
                p(313., 87. + dy),
            ],
            Stroke::new(0.9_f32, trace),
        ));
        painter.add(egui::Shape::line(
            vec![p(102. + dy, 184.), p(129. + dy, 157.), p(177., 157. - dy)],
            Stroke::new(0.8_f32, trace),
        ));
    }
    for (x, y) in [(37., 63.), (386., 63.), (37., 231.), (386., 231.)] {
        painter.circle_filled(p(x, y), 11. * scale, pad);
        painter.circle_filled(p(x, y), 7. * scale, CANVAS);
    }

    for i in 0..10 {
        let step = i as f32 * 3.6;
        for (x, y, w, h) in [
            (143. + step, 113., 1.75, 7.),
            (143. + step, 155., 1.75, 7.),
            (136., 120. + step, 7., 1.75),
            (177., 120. + step, 7., 1.75),
        ] {
            painter.rect_filled(r(x, y, w, h), 0., pad);
        }
    }
    painter.rect_filled(r(141., 118., 39., 39.), 2., mask);
    painter.circle_filled(p(145., 122.), 1.2 * scale, TEXT);
    text(145., 139., "5301", 11., TEXT);
    for (x, y, w, h) in [
        (114., 163., 12., 14.),
        (268., 134., 19., 22.),
        (298., 152., 13., 15.),
        (334., 195., 16., 10.),
    ] {
        painter.rect_filled(r(x, y, w, h), 2., mask);
    }
    for (y, connector, label, purpose) in [
        (93., "J2", "J2 · USB-C", l.t("Power input only", "仅供电")),
        (
            157.,
            "J1",
            "J1 · USB-C",
            l.t("ProbeX USB / ISP", "ProbeX USB / ISP"),
        ),
    ] {
        text(274., y + 12., label, 12., silk);
        text(274., y + 29., purpose, 10.5, silk);
        painter.rect(
            r(371., y, 39., 43.),
            4.,
            Color32::from_rgb(151, 160, 179),
            Stroke::new(1_f32, TEXT),
            StrokeKind::Inside,
        );
        painter.rect_filled(r(399., y + 8., 11., 27.), 3., Color32::from_rgb(63, 72, 93));
        text(376., y + 22., connector, 12., CANVAS);
    }

    for (y, name) in [(112., "RESET"), (165., "KEY&BOOT")] {
        painter.rect_filled(
            r(33., y - 11., 25., 25.),
            3.,
            Color32::from_rgb(133, 138, 150),
        );
        painter.circle_filled(p(45.5, y + 1.5), 8. * scale, mask);
        text(28., y + 24., name, 8.8, silk);
    }
    painter.rect_filled(r(70., 94., 11., 5.), 1., Color32::from_rgb(214, 225, 150));
    text(85., 96., "LED2", 8.5, silk);
    text(199., 144., "HPM5301EVK Lite", 15.5, silk);
    text(199., 166., "3.3 V I/O", 11., silk);

    let j3_pos = |n: u8| {
        p(
            62. + f32::from((n - 1) / 2) * 15.,
            if n.is_multiple_of(2) { 54. } else { 68. },
        )
    };
    let j5_pos = |n: u8| {
        p(
            83. + f32::from((n - 1) / 2) * 17.,
            if n.is_multiple_of(2) { 219. } else { 234. },
        )
    };
    for (body, count, contact) in [
        (r(53., 47., 307., 29.), 40, &j3_pos as &dyn Fn(u8) -> Pos2),
        (r(68., 210., 185., 37.), 20, &j5_pos as &dyn Fn(u8) -> Pos2),
    ] {
        painter.rect_filled(body, 3., mask);
        for n in 1..=count {
            painter.circle_filled(contact(n), 2.2 * scale, pad);
        }
        painter.rect_stroke(
            Rect::from_center_size(contact(1), vec2(7., 7.) * scale),
            0.,
            Stroke::new(1_f32, silk),
            StrokeKind::Outside,
        );
    }
    painter.rect_filled(r(149., 244., 22., 4.), 1., Color32::from_rgb(72, 46, 101));
    text(313., 87., "J3 · UART3", 11.5, UART_LABEL);
    text(261., 229., "J5", 11.5, silk);

    let uart = Board::Lite.pins(Mode::Uart, l, None);
    // Bring the densely spaced J3 contacts out to readable labels.
    let callouts = [
        (p(49., 22.), p(107., 39.), p(94., 31.)),
        (p(137., 22.), p(122., 42.), p(144., 31.)),
        (p(144., 93.), p(122., 82.), p(138., 93.)),
    ];
    for (pin, (label, bend, end)) in uart.iter().zip(callouts) {
        let Location::J3(number) = pin.location else {
            continue;
        };
        let at = j3_pos(number);
        let color = if pins.iter().any(|active| active.location == pin.location) {
            MINT
        } else {
            UART_LABEL
        };
        painter.add(egui::Shape::line(
            vec![at, bend, end],
            Stroke::new(1_f32, color),
        ));
        painter.circle_filled(at, 2.9 * scale, color);
        let signal = pin.signal.split_whitespace().next().unwrap_or(pin.signal);
        painter.text(
            label,
            Align2::LEFT_CENTER,
            format!("{signal} · {number}"),
            FontId::proportional(11.5 * scale),
            color,
        );
    }

    for pin in pins {
        let location = pin.location;
        let at = match location {
            Location::J5(n) => j5_pos(n),
            Location::J3(n) => j3_pos(n),
            Location::Other("LED2") => p(75.5, 96.5),
            Location::Other("SW1") => p(45.5, 113.5),
            Location::Other("SW2") => p(45.5, 166.5),
            _ => continue,
        };
        painter.circle_stroke(at, 5.6 * scale, Stroke::new(1.5_f32, MINT));
        painter.circle_filled(at, 2.7 * scale, MINT);
        ui.interact(
            Rect::from_center_size(at, vec2(13., 13.) * scale),
            ui.id().with(pin.signal),
            Sense::hover(),
        )
        .on_hover_text(format!(
            "{}   {}   {}",
            pin.signal,
            pin.pad,
            location.label()
        ));
    }
    painter.circle_filled(p(22., 271.), 3.8 * scale, MINT);
    text(
        32.,
        271.,
        l.t(
            "Selected function pins     □  Pin 1",
            "当前功能引脚     □  1 号脚",
        ),
        11.5,
        TEXT,
    );
}

#[cfg(test)]
#[path = "pinout_tests.rs"]
mod tests;
