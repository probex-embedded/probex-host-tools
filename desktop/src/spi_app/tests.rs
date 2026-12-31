// SPDX-License-Identifier: BSD-3-Clause

use probex_core::{
    ElectricalStatus, FirmwareBuildInfo, JtagFrequencySupport, ProbeInfo, SpiCapabilities,
};
use probex_proto::IpcResponse;

use super::*;
use crate::shared::{
    probe_host::ProbeHardware,
    standalone::test_support::{
        assert_section_columns, collect_overflows, cycle_themes, render_settled, test_ctx,
    },
    standalone::UtilitySheet,
};

fn mock_spi_hardware() -> ProbeHardware {
    ProbeHardware {
        version: "2.0".into(),
        build: Some(FirmwareBuildInfo {
            format: 1,
            profile_id: 5,
            profile_name: "probex_plus",
            version: "v2.0.0".into(),
            git_sha: "abc1234".into(),
            build_utc: "2026-12-14T00:00:00Z".into(),
            hardware_version: Some("v1.0".into()),
        }),
        support: JtagFrequencySupport {
            maximum_hz: 30_000_000,
            frequency_bitmap: None,
            supports_sub_1mhz: true,
            frequencies_hz: vec![1_000_000, 10_000_000],
            cjtag_frequencies_hz: vec![],
            arm_swd: None,
            arm_jtag: None,
            wch_sdi: None,
            wch_rvswd: None,
            arm_memap_dmi: None,
            available_transports: vec![1],
        },
        tunnels: vec![(0x11, 1, 3)],
        voltage: Some(ElectricalStatus {
            preset: 0,
            preset_label: "Auto",
            flags: 0,
            vref_valid: true,
            voltage_matched: true,
            port_enabled: true,
            vref_mv: 3310,
            io_mv: 3300,
        }),
        spi: spi::Capabilities::from_probe(SpiCapabilities {
            minor_version: 3,
            instance: 0,
            instance_mask: 1,
            mode_mask: 0x0f,
            flags: 0x0f,
            min_hz: 250_000,
            max_hz: 12_000_000,
            max_tx: 4096,
            max_rx: 4096,
            phased_read: None,
            phased_write: None,
        }),
    }
}

fn mock_probe() -> ProbeInfo {
    ProbeInfo {
        id: "001:004".into(),
        label: "ProbeX PLUS".into(),
        vendor_id: 0x34b7,
        product_id: 0x8002,
        bus_id: "1".into(),
        address: 4,
        port_path: vec![1, 4],
        speed: Some("High".into()),
        manufacturer: Some("ProbeX".into()),
        product: Some("ProbeX PLUS".into()),
        serial_number: Some("PROBEXPLUS12345678".into()),
    }
}

fn empty_runtime() -> RuntimeClient {
    RuntimeClient::with_responder(|_, _| IpcResponse::Probes { probes: vec![] })
}

#[test]
fn spi_preferences_seed_from_desktop_json_when_missing() {
    let dir = tempfile::tempdir().unwrap();
    let desktop_path = dir.path().join("desktop.json");
    let spi_path = dir.path().join("spi-programmer.json");
    std::fs::write(
        &desktop_path,
        r#"{
  "language": "Chinese",
  "theme": "Navy",
  "use_native_decorations": true,
  "target_profiles": {
    "demo": {
      "spi_image": "/tmp/app.bin",
      "spi_address": "0x1000",
      "spi_clock": 4000000
    }
  }
}"#,
    )
    .unwrap();

    let seeded = SpiPreferences::load_or_seed(Some(&spi_path), Some(&desktop_path));
    assert_eq!(seeded.language, Language::Chinese);
    assert_eq!(seeded.theme, Theme::Navy);
    assert!(seeded.use_native_decorations);
    assert_eq!(seeded.image_path, "/tmp/app.bin");
    assert_eq!(seeded.address, "0x1000");
    assert_eq!(seeded.clock_hz, 4_000_000);

    std::fs::write(
        &spi_path,
        r#"{
  "language": "English",
  "theme": "Graphite",
  "image_path": "/tmp/override.bin",
  "address": "0x2000",
  "clock_hz": 2000000
}"#,
    )
    .unwrap();
    let own = SpiPreferences::load_or_seed(Some(&spi_path), Some(&desktop_path));
    assert_eq!(own.language, Language::English);
    assert_eq!(own.theme, Theme::Graphite);
    assert_eq!(own.image_path, "/tmp/override.bin");
    assert_eq!(own.address, "0x2000");
}

#[test]
fn spi_drop_file_accepts_bin_and_rejects_other_extensions() {
    let ctx = test_ctx();
    let mut app = SpiApp::for_test(&ctx, empty_runtime(), SpiPreferences::default());
    app.handle_dropped_file(Path::new("/tmp/boot.bin"));
    assert_eq!(app.prefs.image_path, "/tmp/boot.bin");
    assert!(app.host.error.is_none());

    app.handle_dropped_file(Path::new("/tmp/bitstream.bit"));
    assert_eq!(app.prefs.image_path, "/tmp/boot.bin");
    assert!(app
        .host
        .error
        .as_ref()
        .is_some_and(|err| err.contains(".bin")));
}

#[test]
fn spi_probe_capability_and_w25q128jv_discovery_populate_state() {
    let ctx = test_ctx();
    let mut app = SpiApp::for_test(&ctx, empty_runtime(), SpiPreferences::default());
    assert!(!app.spi_available());

    app.host.devices = vec![mock_probe()];
    app.host.selected = "001:004".into();
    app.host.hardware = Some(mock_spi_hardware());
    assert!(app.spi_available());
    assert!(!app.spi_clocks().is_empty());

    let idx = spi::chips()
        .iter()
        .position(|chip| chip.has_status_controls())
        .expect("catalog should contain W25Q128JV with status controls");
    app.chip = Some(idx);
    app.sync_chip_to_prefs();
    assert!(app.prefs.chip_model.is_some());

    app.detected = Some(spi::Discovery {
        id: spi::chips()[idx].id.unwrap(),
        sfdp: Ok(None),
    });
    assert!(app.detected.is_some());
}

#[test]
fn spi_layout_has_zero_overflow_across_viewports_languages_and_modals() {
    let ctx = test_ctx();
    let runtime = empty_runtime();
    let mut app = SpiApp::for_test(&ctx, runtime, SpiPreferences::default());
    app.host.devices = vec![mock_probe()];
    app.host.selected = "001:004".into();
    app.host.hardware = Some(mock_spi_hardware());
    let mut shell = StandaloneShell::new(&ctx, app, Arc::new(Mutex::new(None)));

    for language in [Language::English, Language::Chinese] {
        shell.tool.prefs.language = language;
        for &size in &[[1220., 790.], [1040., 700.], [936., 476.], [640., 460.]] {
            let shapes = render_settled(&mut shell, &ctx, size);
            let violations = collect_overflows(&shapes, size[0]);
            assert!(
                violations.is_empty(),
                "SPI overflow ({language:?}, {size:?}):\n{}",
                violations.join("\n")
            );
            if size[0] >= 1040. {
                let divider_x = size[0] * 0.55;
                assert_section_columns(
                    &shapes,
                    divider_x,
                    &format!("spi-{language:?}-{}x{}", size[0], size[1]),
                );
            }
        }
    }

    for sheet in [
        UtilitySheet::Settings,
        UtilitySheet::Help,
        UtilitySheet::About,
    ] {
        shell.sheet = Some(sheet);
        let shapes = render_settled(&mut shell, &ctx, [1040., 700.]);
        let violations = collect_overflows(&shapes, 1040.);
        assert!(
            violations.is_empty(),
            "SPI modal overflow:\n{}",
            violations.join("\n")
        );
    }
    shell.sheet = None;

    shell.pinout = Some(crate::pinout::Mode::Spi);
    let shapes = render_settled(&mut shell, &ctx, [1040., 700.]);
    let violations = collect_overflows(&shapes, 1040.);
    assert!(
        violations.is_empty(),
        "SPI pinout modal overflow:\n{}",
        violations.join("\n")
    );
    shell.pinout = None;

    shell.tool.transfer = Some(crate::shared::transfer_ui::Transfer::new(
        crate::shared::transfer_ui::TransferKind::SpiNor,
        1,
        "Program",
    ));
    let shapes = render_settled(&mut shell, &ctx, [1040., 700.]);
    let violations = collect_overflows(&shapes, 1040.);
    assert!(
        violations.is_empty(),
        "SPI transfer modal overflow:\n{}",
        violations.join("\n")
    );
    shell.tool.transfer = None;

    for theme in cycle_themes() {
        shell.tool.prefs.theme = theme;
        kit::configure(&ctx, theme.visuals());
        let shapes = render_settled(&mut shell, &ctx, [1040., 700.]);
        let errors = collect_overflows(&shapes, 1040.);
        assert!(errors.is_empty(), "{theme:?}: {errors:?}");
        assert_section_columns(&shapes, 1040. * 0.55, &format!("{theme:?}"));
    }
}

#[test]
fn lite_product_name_never_grants_spi_or_configuration_gpio() {
    use crate::pinout::{Board, Mode};
    let mut app = SpiApp::for_test(&test_ctx(), empty_runtime(), SpiPreferences::default());
    let mut probe = mock_probe();
    probe.label = "ProbeX Lite".into();
    probe.product = Some(probe.label.clone());
    probe.product_id = 0x8003;
    probe.serial_number = Some("PXLITE-12345678".into());
    app.host.selected = probe.id.clone();
    app.host.devices = vec![probe.clone()];
    let raw = SpiCapabilities {
        minor_version: 3,
        instance: 0,
        instance_mask: 1,
        mode_mask: 15,
        flags: 0x37,
        min_hz: 50000,
        max_hz: 80000000,
        max_tx: 8176,
        max_rx: 8180,
        phased_read: None,
        phased_write: None,
    };
    let caps = spi::Capabilities::from_probe(raw).unwrap();
    assert!(!caps.has_config_gpio());
    assert!(caps.clocks(spi::Mode::Configuration0).is_none());
    assert!(spi::Capabilities::from_probe(SpiCapabilities {
        instance: 1,
        instance_mask: 3,
        ..raw
    })
    .is_none());
    for (profile, name, tunnel, reported, enabled) in [
        (3, "HSLink Pro", Some((0x11, 1, 3)), Some(caps), true),
        (3, "HSLink Pro", None, Some(caps), false),
        (3, "HSLink Pro", Some((0x11, 1, 2)), Some(caps), false),
        (3, "HSLink Pro", Some((0x11, 1, 3)), None, false),
        (6, "akaLink Lite", None, None, false),
    ] {
        let mut hardware = mock_spi_hardware();
        let build = hardware.build.as_mut().unwrap();
        build.profile_id = profile;
        build.profile_name = FirmwareBuildInfo::profile_name_for(profile);
        let board = Board::from_firmware(build).unwrap();
        hardware.tunnels = tunnel.into_iter().collect();
        hardware.spi = reported;
        assert_eq!(
            board.modes(hardware.pinout()).any(|m| m == Mode::Spi),
            enabled
        );
        app.host.hardware = Some(hardware);
        assert!(app
            .host
            .probe_label(&probe, Language::English)
            .starts_with(name));
        assert_eq!(app.spi_available(), enabled);
        assert_eq!(!app.spi_clocks().is_empty(), enabled);
    }
}
