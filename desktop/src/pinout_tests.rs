// SPDX-License-Identifier: BSD-3-Clause
use super::*;

#[test]
fn esp32c6_devkitc_v12_uses_the_default_firmware_wiring() {
    use Mode::*;
    let mapping = |mode| {
        Board::Esp32C6
            .pins(mode, Language::English, None)
            .into_iter()
            .map(|pin| (pin.signal, pin.pad, pin.location.label()))
            .collect::<Vec<_>>()
    };
    let rst = ("nRST →", "GPIO10", "J1 · 10".to_owned());
    let gnd = ("GND", "G", "J1 · 15".to_owned());
    assert_eq!(
        mapping(Jtag),
        [
            ("TCK →", "GPIO6", "J1 · 5".into()),
            ("TMS →", "GPIO7", "J1 · 6".into()),
            ("TDI →", "GPIO18", "J3 · 10".into()),
            ("TDO ←", "GPIO2", "J1 · 12".into()),
            rst.clone(),
            ("nTRST →", "GPIO11", "J1 · 11".into()),
            gnd.clone(),
        ]
    );
    for (mode, clock, data) in [
        (Cjtag, "TCKC →", "TMSC ↔"),
        (Swd, "SWCLK →", "SWDIO ↔"),
        (Rvswd, "SWCLK →", "SWDIO ↔"),
    ] {
        assert_eq!(
            mapping(mode),
            [
                (clock, "GPIO6", "J1 · 5".into()),
                (data, "GPIO7", "J1 · 6".into()),
                rst.clone(),
                gnd.clone(),
            ]
        );
    }
    assert_eq!(
        mapping(Sdi),
        [("SDI ↔", "GPIO7", "J1 · 6".into()), rst, gnd.clone()]
    );
    assert_eq!(
        mapping(Spi),
        [
            ("SCLK →", "GPIO6", "J1 · 5".into()),
            ("MOSI / IO0", "GPIO7", "J1 · 6".into()),
            ("MISO / IO1", "GPIO2", "J1 · 12".into()),
            ("CS# →", "GPIO18", "J3 · 10".into()),
            gnd.clone(),
        ]
    );
    assert_eq!(
        mapping(Gpio),
        [
            ("IO0", "GPIO20", "J3 · 8".into()),
            ("IO1", "GPIO21", "J3 · 7".into()),
            ("IO2", "GPIO22", "J3 · 6".into()),
            ("IO3", "GPIO23", "J3 · 5".into()),
            ("IO4", "GPIO19", "J3 · 9".into()),
            ("IO5", "GPIO3", "J1 · 13".into()),
            gnd,
        ]
    );
    assert_eq!(
        mapping(Controls),
        [
            ("RST", "CHIP_PU", "J1 · 2".into()),
            ("RGB", "GPIO8", "J1 · 9".into()),
            ("BOOT", "GPIO9", "J3 · 11".into()),
            ("USB D+", "GPIO13", "J3 · 13".into()),
            ("USB D−", "GPIO12", "J3 · 14".into()),
            ("UART TX", "GPIO16", "J3 · 2".into()),
            ("UART RX", "GPIO17", "J3 · 3".into()),
        ]
    );
}

#[test]
fn hpm_evk_views_use_their_own_connectors_and_board_nets() {
    let locations = |board: Board, mode| {
        board
            .pins(mode, Language::English, None)
            .into_iter()
            .map(|pin| (pin.pad, pin.location.label()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        locations(Board::Evk, Mode::Jtag),
        [
            ("PA06", "J2 · 9".into()),
            ("PA07", "J2 · 7".into()),
            ("PA05", "J2 · 5".into()),
            ("PA04", "J2 · 13".into()),
            ("—", "J2 · 4".into()),
        ],
    );
    assert_eq!(
        locations(Board::Evk, Mode::Uart),
        [
            ("PB15", "P1 · 7".into()),
            ("PB14", "P1 · 33".into()),
            ("—", "P1 · 9".into())
        ],
    );
    assert_eq!(
        locations(Board::Onboard, Mode::Cjtag),
        [("PB11", "D_TCK".into()), ("PA29", "D_TMS".into())],
    );
    assert_eq!(
        locations(Board::Onboard, Mode::Uart),
        [("PA08", "MCU_RX".into()), ("PA09", "MCU_TX".into())],
    );
}

#[test]
fn hslink_modes_use_the_v121_target_connector() {
    let mapping = |mode| {
        Board::Pro
            .pins(mode, Language::English, Some("1.2.1"))
            .into_iter()
            .map(|pin| (pin.signal, pin.pad, pin.location.label()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        mapping(Mode::Jtag),
        [
            ("TCK →", "PB11", "J1 · 9".into()),
            ("TMS →", "PA29", "J1 · 7".into()),
            ("TDI →", "PB13", "J1 · 5".into()),
            ("TDO ←", "PB12", "J1 · 13".into()),
            ("nRESET →", "PB15", "J1 · 15".into()),
            ("GND", "—", "J1 · 4".into()),
        ]
    );
    assert_eq!(
        mapping(Mode::Uart),
        [
            ("TXD →", "PA08", "J1 · 18".into()),
            ("RXD ←", "PA09", "J1 · 20".into()),
            ("GND", "—", "J1 · 4".into()),
        ]
    );
    assert_eq!(
        mapping(Mode::Power),
        [
            ("VTref ←", "PB08", "J1 · 1".into()),
            ("TVCC →", "—", "J1 · 2".into()),
            ("+5V OUT →", "—", "J1 · 19".into()),
            ("GND", "—", "J1 · 4".into()),
        ]
    );
}

#[test]
fn hslink_status_led_pin_matches_the_hardware_revision() {
    for (version, pad) in [
        (Some("1.0.0"), "PA02"),
        (Some("1.1.0"), "PA02"),
        (Some("1.2.0"), "PA07"),
        (Some("1.2.1"), "PA07"),
        (None, "—"),
    ] {
        let pins = Board::Pro.pins(Mode::Controls, Language::English, version);
        let rgb = pins
            .iter()
            .find(|pin| pin.location == Location::Other("D1"))
            .unwrap();
        assert_eq!(rgb.pad, pad);
    }
}

#[test]
fn lite_spi_lists_j5_spi0_and_j3_configuration_pins() {
    let pins = Board::Lite.pins(Mode::Spi, Language::English, None);
    let mapping: Vec<_> = pins
        .iter()
        .map(|pin| (pin.signal, pin.pad, pin.location.label()))
        .collect();
    assert_eq!(
        mapping,
        [
            ("SCK →", "PA05", "J5 · 5".to_owned()),
            ("MOSI →", "PA07", "J5 · 7".to_owned()),
            ("MISO ←", "PA06", "J5 · 9".to_owned()),
            ("CS# →", "PA04", "J5 · 13".to_owned()),
            ("CFG RESET# →", "PA31", "J3 · 11".to_owned()),
            ("CDONE ←", "PB11", "J3 · 13".to_owned()),
            ("GND", "—", "J5 · 4".to_owned()),
        ]
    );
}

#[test]
fn lite_boards_have_distinct_debug_and_spi_wiring() {
    let pins = |board: Board, mode| {
        board
            .pins(mode, Language::English, None)
            .into_iter()
            .map(|pin| (pin.pad, pin.location.label()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        pins(Board::Pro, Mode::Spi),
        [
            ("PB11", "J1 · 9".into()),
            ("PB13", "J1 · 5".into()),
            ("PB12", "J1 · 13".into()),
            ("PA29", "J1 · 7".into()),
            ("PB08", "J1 · 1".into()),
            ("—", "J1 · 4".into())
        ]
    );
    assert!(pins(Board::AkaLink, Mode::Spi).is_empty());
    assert!(pins(Board::AkaLink, Mode::Jtag).contains(&("PA27", "J103 · 9".into())));
    assert!(pins(Board::AkaLink, Mode::Uart).contains(&("PA08", "J103 · 5".into())));
}

#[test]
fn pico1_recognizes_firmware_and_older_backend_profile_8() {
    let mut build = FirmwareBuildInfo {
        format: 1,
        profile_id: 8,
        profile_name: "unknown",
        version: "0.5.6".into(),
        git_sha: "964dce2".into(),
        build_utc: String::new(),
        hardware_version: None,
    };
    for profile in ["unknown", "pico1"] {
        build.profile_name = profile;
        assert!(Board::from_firmware(&build) == Some(Board::Pico1));
    }
    build.profile_id = 7;
    build.profile_name = "unknown";
    assert!(Board::from_firmware(&build).is_none());
}

#[test]
fn pico1_uses_main_headers_and_keeps_run_separate_from_target_reset() {
    use Mode::*;
    let mapping = |mode| {
        Board::Pico1
            .pins(mode, Language::English, None)
            .into_iter()
            .map(|pin| (pin.signal, pin.pad, pin.location.label()))
            .collect::<Vec<_>>()
    };
    let rst = || ("nRESET →", "GP6", "#9".into());
    let gnd = || ("GND", "GND", "#3".into());
    assert_eq!(
        mapping(Jtag),
        [
            ("TDI →", "GP2", "#4".into()),
            ("TMS →", "GP3", "#5".into()),
            ("TCK →", "GP4", "#6".into()),
            ("TDO ←", "GP5", "#7".into()),
            rst(),
            gnd()
        ]
    );
    assert_eq!(
        mapping(Cjtag),
        [
            ("TMSC ↔", "GP3", "#5".into()),
            ("TCKC →", "GP4", "#6".into()),
            rst(),
            gnd()
        ]
    );
    for mode in [Swd, Rvswd] {
        assert_eq!(
            mapping(mode),
            [
                ("SWDIO ↔", "GP3", "#5".into()),
                ("SWCLK →", "GP4", "#6".into()),
                rst(),
                gnd()
            ]
        );
    }
    assert_eq!(mapping(Sdi), [("SWIO ↔", "GP3", "#5".into()), rst(), gnd()]);
    assert_eq!(
        mapping(Uart),
        [
            ("TXD →", "GP0", "#1".into()),
            ("RXD ←", "GP1", "#2".into()),
            gnd()
        ]
    );
    assert!(mapping(Controls).contains(&("RUN", "RUN", "#30".into())));
    for unsupported in [Power, Spi, Gpio] {
        assert!(mapping(unsupported).is_empty());
    }
}

#[test]
fn plus_debug_and_uart_use_p5_and_spi_signals_use_j4() {
    for mode in [Mode::Jtag, Mode::Cjtag, Mode::Swd, Mode::Uart, Mode::Spi] {
        let pins = Board::Plus.pins(mode, Language::English, None);
        assert!(pins.len() > 1);
        for pin in pins {
            if mode == Mode::Spi && pin.signal != "GND" {
                assert!(matches!(pin.location, Location::J4(_)));
            } else {
                assert!(matches!(pin.location, Location::P5(_)));
            }
        }
    }
}

#[test]
fn plus_uart_note_matches_probe_direction_and_header() {
    for language in [Language::English, Language::Chinese] {
        let pins = Board::Plus.pins(Mode::Uart, language, None);
        let note = Board::Plus.note(Mode::Uart, language).unwrap();
        assert!(note.contains("3.3 V"));
        for (signal, pad, number) in [("TXD →", "PY07", 5), ("RXD ←", "PY06", 3), ("GND", "—", 6)]
        {
            assert!(pins.iter().any(|pin| pin.signal == signal
                && pin.pad == pad
                && matches!(pin.location, Location::P5(n) if n == number)));
            assert!(note.contains(&format!("P5-{number}")));
        }
        for mapping in [
            language.t(
                "PY07 (TXD, P5-5) → target RXD",
                "PY07（TXD，P5-5）接目标 RXD",
            ),
            language.t(
                "PY06 (RXD, P5-3) ← target TXD",
                "PY06（RXD，P5-3）接目标 TXD",
            ),
        ] {
            assert!(note.contains(mapping));
        }
    }
}

#[test]
fn mcu_link_pa6_routes_debug_trace_and_vcom() {
    use Location::{Other, J6, J7};
    use Mode::*;
    let at = |mode, loc| {
        Board::McuLinkPa6
            .pins(mode, Language::English, None)
            .into_iter()
            .find(|pin| pin.location == loc)
            .map(|pin| (pin.signal, pin.pad))
    };
    for mode in [Swd, Jtag, Cjtag, Uart] {
        assert_eq!(at(mode, J6(1)), Some(("VTref ←", "P0_31")));
    }
    for mode in [Swd, Jtag, Cjtag] {
        assert_eq!(at(mode, J6(10)), Some(("nRESET →", "P0_19")));
        assert_eq!(at(mode, J6(3)), Some(("GND", "—")));
        assert_eq!(at(mode, J6(5)), Some(("GND", "—")));
        assert_eq!(at(mode, J6(7)), None);
    }
    assert_eq!(at(Swd, J6(2)), Some(("SWDIO ↔", "P0_2")));
    assert_eq!(at(Swd, J6(4)), Some(("SWCLK →", "P0_0")));
    assert_eq!(at(Swd, J6(6)), Some(("SWO ←", "P0_3")));
    assert_eq!(at(Jtag, J6(6)), Some(("TDO ←", "P0_3")));
    assert_eq!(at(Jtag, J6(8)), Some(("TDI →", "P0_1")));
    assert_eq!(at(Cjtag, J6(6)), None);
    assert_eq!(at(Cjtag, J6(2)), Some(("TMSC ↔", "P0_2")));
    assert_eq!(at(Uart, J7(1)), Some(("RXD ←", "P0_24")));
    assert_eq!(at(Uart, J7(2)), Some(("TXD →", "P0_25")));
    assert_eq!(at(Uart, J7(3)), Some(("GND", "—")));
    assert_eq!(at(Controls, Other("J5")), Some(("Disable debug", "P0_27")));
}
