// SPDX-License-Identifier: BSD-3-Clause

use probex_core::{ElectricalStatus, FirmwareBuildInfo, JtagFrequencySupport, ProbeInfo};
use probex_proto::IpcResponse;

use super::*;
use crate::shared::{
    probe_host::ProbeHardware,
    standalone::test_support::{
        assert_section_columns, collect_overflows, cycle_themes, render_settled, test_ctx,
    },
    standalone::UtilitySheet,
};

fn mock_fpga_hardware() -> ProbeHardware {
    ProbeHardware {
        version: "2.0".into(),
        build: Some(FirmwareBuildInfo {
            format: 1,
            profile_id: 3,
            profile_name: "hslink_pro_v121",
            version: "v2.0.0".into(),
            git_sha: "abc1234".into(),
            build_utc: "2026-12-14T00:00:00Z".into(),
            hardware_version: Some("v1.2.1".into()),
        }),
        support: JtagFrequencySupport {
            maximum_hz: 30_000_000,
            frequency_bitmap: None,
            supports_sub_1mhz: true,
            frequencies_hz: vec![100_000, 1_000_000, 10_000_000, 30_000_000],
            cjtag_frequencies_hz: vec![],
            arm_swd: None,
            arm_jtag: None,
            wch_sdi: None,
            wch_rvswd: None,
            arm_memap_dmi: None,
            available_transports: vec![1],
        },
        tunnels: vec![(probex_core::TUNNEL_JTAG, 1, 0), (0x11, 1, 3)],
        voltage: Some(ElectricalStatus {
            preset: 0,
            preset_label: "Auto",
            flags: 0,
            vref_valid: true,
            voltage_matched: true,
            port_enabled: true,
            vref_mv: 3300,
            io_mv: 3300,
        }),
        spi: None,
    }
}

fn mock_probe() -> ProbeInfo {
    ProbeInfo {
        id: "001:008".into(),
        label: "ProbeX HSLink Pro".into(),
        vendor_id: 0x34b7,
        product_id: 0x8003,
        bus_id: "1".into(),
        address: 8,
        port_path: vec![1, 8],
        speed: Some("High".into()),
        manufacturer: Some("ProbeX".into()),
        product: Some("ProbeX HSLink Pro".into()),
        serial_number: Some("PROBEXPRO12345678".into()),
    }
}

fn empty_runtime() -> RuntimeClient {
    RuntimeClient::with_responder(|_, _| IpcResponse::Probes { probes: vec![] })
}

#[test]
fn fpga_preferences_seed_from_desktop_json_when_missing() {
    let dir = tempfile::tempdir().unwrap();
    let desktop_path = dir.path().join("desktop.json");
    let fpga_path = dir.path().join("fpga-programmer.json");
    std::fs::write(
        &desktop_path,
        r#"{
  "language": "Chinese",
  "theme": "Forest",
  "use_native_decorations": true,
  "target_profiles": {
    "artix": {
      "fpga_image": "/tmp/top.bit",
      "fpga_clock": 10000000
    }
  }
}"#,
    )
    .unwrap();

    let seeded = FpgaPreferences::load_or_seed(Some(&fpga_path), Some(&desktop_path));
    assert_eq!(seeded.language, Language::Chinese);
    assert_eq!(seeded.theme, Theme::Forest);
    assert!(seeded.use_native_decorations);
    assert_eq!(seeded.image_path, "/tmp/top.bit");
    assert_eq!(seeded.clock_hz, 10_000_000);
}

#[test]
fn fpga_drop_file_loads_supported_bitstreams_and_switches_to_boards() {
    let ctx = test_ctx();
    let prefs = FpgaPreferences {
        tab: FpgaTab::Xvc,
        ..Default::default()
    };
    let mut app = FpgaApp::for_test(&ctx, empty_runtime(), prefs);
    app.handle_dropped_file(Path::new("/tmp/top.bit"));
    assert_eq!(app.prefs.image_path, "/tmp/top.bit");
    assert_eq!(app.prefs.tab, FpgaTab::Boards);
    assert!(app.host.error.is_none());

    app.handle_dropped_file(Path::new("/tmp/notes.txt"));
    assert!(app.host.error.is_some());
}

#[test]
fn fpga_layout_has_zero_overflow_on_boards_and_xvc_across_languages_and_sizes() {
    let ctx = test_ctx();
    let mut app = FpgaApp::for_test(&ctx, empty_runtime(), FpgaPreferences::default());
    app.host.devices = vec![mock_probe()];
    app.host.selected = "001:008".into();
    app.host.hardware = Some(mock_fpga_hardware());
    let mut shell = StandaloneShell::new(&ctx, app, Arc::new(Mutex::new(None)));

    for tab in [FpgaTab::Boards, FpgaTab::Xvc] {
        shell.tool.prefs.tab = tab;
        for language in [Language::English, Language::Chinese] {
            shell.tool.prefs.language = language;
            for &size in &[[1220., 790.], [1040., 700.], [936., 476.], [640., 460.]] {
                let shapes = render_settled(&mut shell, &ctx, size);
                let violations = collect_overflows(&shapes, size[0]);
                assert!(
                    violations.is_empty(),
                    "FPGA overflow ({tab:?}, {language:?}, {size:?}):\n{}",
                    violations.join("\n")
                );
                if size[0] >= 1040. {
                    let divider_x = size[0] * 0.57;
                    assert_section_columns(
                        &shapes,
                        divider_x,
                        &format!("fpga-{tab:?}-{language:?}-{}x{}", size[0], size[1]),
                    );
                }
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
            "FPGA modal overflow:\n{}",
            violations.join("\n")
        );
    }
    shell.sheet = None;

    shell.pinout = Some(crate::pinout::Mode::Jtag);
    let shapes = render_settled(&mut shell, &ctx, [1040., 700.]);
    let violations = collect_overflows(&shapes, 1040.);
    assert!(
        violations.is_empty(),
        "FPGA pinout modal overflow:\n{}",
        violations.join("\n")
    );
    shell.pinout = None;

    let (approve, _rx) = std::sync::mpsc::channel();
    let mut job = crate::shared::transfer_ui::Transfer::new(
        crate::shared::transfer_ui::TransferKind::Fpga,
        2,
        "Confirm",
    );
    job.fpga_confirmation = Some((
        [
            "Target · W25Q128JV".into(),
            "Image range · [0x00000000, 0x00020000)".into(),
            "Verification · Readback".into(),
        ],
        approve,
    ));
    shell.tool.transfer = Some(job);
    let shapes = render_settled(&mut shell, &ctx, [1040., 700.]);
    let violations = collect_overflows(&shapes, 1040.);
    assert!(
        violations.is_empty(),
        "FPGA confirmation modal overflow:\n{}",
        violations.join("\n")
    );
    shell.tool.transfer = None;

    for theme in cycle_themes() {
        shell.tool.prefs.theme = theme;
        kit::configure(&ctx, theme.visuals());
        let shapes = render_settled(&mut shell, &ctx, [1040., 700.]);
        let errors = collect_overflows(&shapes, 1040.);
        assert!(errors.is_empty(), "{theme:?}: {errors:?}");
        assert_section_columns(&shapes, 1040. * 0.57, &format!("{theme:?}"));
    }
}
