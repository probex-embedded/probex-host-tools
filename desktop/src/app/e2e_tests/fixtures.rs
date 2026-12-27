// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use probex_core::{
    ElectricalCapabilities, ElectricalStatus, FirmwareBuildInfo, JtagFrequencySupport, ProbeInfo,
    StatusLedState, TransportStatus, VoltagePreset,
};
use probex_proto::{
    ArmDebugFeature, ArmTransportCapabilities, NativeDebugCapabilities, NativeDebugOperation,
    NativeDebugProfile, NativeDebugTransport, WchRvswdCapabilities, WchSdiCapabilities,
};

pub(super) fn full_probe_info() -> ProbeInfo {
    ProbeInfo {
        id: "001:008".into(),
        label: "ProbeX HSLink Pro".into(),
        vendor_id: 0x34b7,
        product_id: 0x8003,
        bus_id: "1".into(),
        address: 8,
        port_path: vec![1, 2],
        speed: Some("High".into()),
        manufacturer: Some("ProbeX".into()),
        product: Some("ProbeX HSLink Pro".into()),
        serial_number: Some("PX-HSLINK-20261212-0001".into()),
    }
}

pub(super) fn full_hardware() -> Hardware {
    Hardware {
        version: "2.0".into(),
        build: Some(FirmwareBuildInfo {
            format: 1,
            profile_id: 3,
            profile_name: "hslink_pro_v121",
            version: "v1.2.3-g4a5b6c7".into(),
            git_sha: "4a5b6c7".into(),
            build_utc: "2026-12-12T00:00:00Z".into(),
            hardware_version: Some("v1.2.1".into()),
        }),
        support: JtagFrequencySupport {
            maximum_hz: 30_000_000,
            frequency_bitmap: None,
            supports_sub_1mhz: true,
            frequencies_hz: vec![100_000, 1_000_000, 10_000_000, 30_000_000],
            cjtag_frequencies_hz: vec![100_000, 1_000_000, 10_000_000, 30_000_000],
            arm_swd: Some(ArmTransportCapabilities {
                frequencies_hz: vec![100_000, 1_000_000, 10_000_000, 30_000_000],
                features: vec![
                    ArmDebugFeature::DapRegisters,
                    ArmDebugFeature::MemAp,
                    ArmDebugFeature::SeggerRtt,
                    ArmDebugFeature::TargetReset,
                ],
            }),
            arm_jtag: Some(ArmTransportCapabilities {
                frequencies_hz: vec![100_000, 1_000_000, 10_000_000, 30_000_000],
                features: vec![
                    ArmDebugFeature::DapRegisters,
                    ArmDebugFeature::MemAp,
                    ArmDebugFeature::SeggerRtt,
                    ArmDebugFeature::TargetReset,
                ],
            }),
            wch_sdi: Some(WchSdiCapabilities {
                recommended_hz: Some(8_000_000),
                reference_clocks_hz: vec![1_000_000, 8_000_000],
                interface_register_access: true,
            }),
            wch_rvswd: Some(WchRvswdCapabilities {
                recommended_hz: Some(8_000_000),
                clocks_hz: vec![1_000_000, 8_000_000],
                short_frame: true,
                long_frame: true,
            }),
            available_transports: vec![1, 2, 3, 4, 5, 6],
        },
        native_debug: Some(NativeDebugCapabilities {
            cortex_m: Some(NativeDebugProfile {
                transports: vec![NativeDebugTransport::ArmSwd, NativeDebugTransport::ArmJtag],
                operations: NativeDebugOperation::cortex_m(0x3fe),
            }),
            rv32: Some(NativeDebugProfile {
                transports: vec![
                    NativeDebugTransport::RiscvJtag,
                    NativeDebugTransport::RiscvCjtagOscan1,
                    NativeDebugTransport::WchSdi,
                    NativeDebugTransport::WchRvswd,
                ],
                operations: NativeDebugOperation::rv32(0xffff),
            }),
        }),
        electrical: Some(ElectricalCapabilities {
            version: 1,
            flags: 0,
            default_preset: 0,
            preset_mask: 0x1f,
            supported_presets: vec![
                VoltagePreset::Auto,
                VoltagePreset::V1_8,
                VoltagePreset::V3_3,
            ],
            min_vref_mv: 1700,
            max_vref_mv: 5000,
            supports_measurement: true,
            supports_loss_detection: true,
            supports_status_read: true,
            supports_preset_config: true,
        }),
        voltage: Some(ElectricalStatus {
            preset: 0,
            preset_label: "Auto",
            flags: 0,
            vref_valid: true,
            voltage_matched: false,
            port_enabled: true,
            vref_mv: 3300,
            io_mv: 3300,
        }),
        led_brightness: Some(LedBrightness {
            current: 25,
            requested: 25,
        }),
        led_state: Some(StatusLedState::WaitingForTarget),
        spi: None,
        tunnels: vec![
            (0x00, 2, 0),
            (0x01, 1, 31),
            (0x02, 1, 4),
            (0x03, 1, 2),
            (0x04, 1, 0),
            (0x05, 1, 1),
            (0x11, 1, 3),
            (0x12, 1, 0),
        ],
        status: Some(TransportStatus {
            configured: true,
            transport: 1,
            flags: 0,
            generation: 1,
            clock_hz: 30_000_000,
        }),
    }
}

pub(super) fn render_settled(
    app: &mut App,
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
        shapes = ctx.run(input, |ctx| app.update_frame(ctx)).shapes;
    }
    shapes
}

pub(super) fn shape_desc(shape: &egui::Shape) -> String {
    match shape {
        egui::Shape::Text(text) => format!("Text({:?})", text.galley.text()),
        egui::Shape::Rect(rect) => format!("Rect({:?})", rect.rect),
        other => format!("{:?}", std::mem::discriminant(other)),
    }
}

pub(super) fn collect_overflows(
    shapes: &[egui::epaint::ClippedShape],
    screen_right: f32,
) -> Vec<String> {
    let mut violations = Vec::new();
    for clipped in shapes {
        // Shapes explicitly clipped inside an internal horizontal ScrollArea are expected to
        // extend past the clip rect; check visible (clipped) right edge when clipped tightly,
        // and raw bounds when clip_rect reaches the screen edge (unclipped overflow).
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
                "{} right={:.1} > screen={:.1} (clip_right={:.1})",
                shape_desc(&clipped.shape),
                bounds.right(),
                screen_right,
                clipped.clip_rect.right()
            ));
        }
    }
    violations
}

pub(super) fn text_shapes(
    shapes: &[egui::epaint::ClippedShape],
) -> Vec<(String, egui::Rect, egui::Rect)> {
    shapes
        .iter()
        .filter_map(|clipped| {
            if let egui::Shape::Text(text) = &clipped.shape {
                let rect = clipped.shape.visual_bounding_rect();
                Some((text.galley.text().to_owned(), rect, clipped.clip_rect))
            } else {
                None
            }
        })
        .collect()
}

pub(super) fn test_ctx() -> egui::Context {
    let ctx = egui::Context::default();
    let _ = add_cjk_font(&ctx);
    ctx
}

pub(super) fn lang_name(language: Language) -> &'static str {
    match language {
        Language::English => "English",
        Language::Chinese => "Chinese",
    }
}

pub(super) fn assert_columns_bottom_aligned(
    shapes: &[egui::epaint::ClippedShape],
    right_col_left: f32,
    label: &str,
) {
    let cards: Vec<_> = shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::Shape::Rect(r)
                if r.stroke.width > 0. && r.rect.width() > 260. && r.rect.left() >= 154. =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .collect();
    let left_bottom = cards
        .iter()
        .filter(|r| r.left() < right_col_left - 2.)
        .map(|r| r.bottom())
        .fold(f32::NEG_INFINITY, f32::max);
    let right_bottom = cards
        .iter()
        .filter(|r| r.left() >= right_col_left - 2.)
        .map(|r| r.bottom())
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        (left_bottom - right_bottom).abs() <= 0.5,
        "{label}: column bottoms misaligned left={left_bottom:.1}, right={right_bottom:.1}"
    );
}

#[test]
fn native_groups_wrap_full_profiles_in_both_languages() {
    let caps = full_hardware().native_debug.unwrap();
    let ctx = test_ctx();
    for (profile, extensions) in [(caps.cortex_m.unwrap(), 0), (caps.rv32.unwrap(), 6)] {
        assert_eq!(profile.common_operations().len(), 10);
        assert_eq!(profile.extension_operations().len(), extensions);
        for l in [Language::English, Language::Chinese] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(310., 900.),
                )),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default()
                    .show(ctx, |ui| native_operation_groups(ui, l, &profile));
            });
            assert!(collect_overflows(&output.shapes, 310.).is_empty());
            let texts = text_shapes(&output.shapes);
            for name in [l.t("Common", "公共原语"), l.t("Extensions", "架构扩展")] {
                assert!(texts.iter().any(|(t, _, _)| t == name));
            }
            for op in &profile.operations {
                assert!(texts
                    .iter()
                    .any(|(t, _, _)| t.contains(native_operation_label(l, *op))));
            }
        }
    }
}

#[test]
fn debugger_distinguishes_unsupported_vtref_from_missing_signal() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.page = Page::Debugger;
    let probe = full_probe_info();
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.prefs.language = Language::English;
    for supported in [false, true] {
        let mut hw = full_hardware();
        hw.voltage = None;
        hw.electrical.as_mut().unwrap().supports_measurement = supported;
        app.hardware = Some(hw);
        let texts = text_shapes(&render_settled(&mut app, &ctx, [1220., 790.]));
        assert_eq!(texts.iter().any(|(t, _, _)| t == "No signal"), supported);
        if !supported {
            assert!(texts.iter().any(|(t, _, _)| t == "Unsupported"));
        }
    }
}

#[test]
fn akalink_lite_uses_board_specific_indicators_and_header() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    let mut probe = full_probe_info();
    probe.label = "ProbeX Lite".into();
    probe.product = Some(probe.label.clone());
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.page = Page::Debugger;
    let mut hw = full_hardware();
    let build = hw.build.as_mut().unwrap();
    build.profile_id = 6;
    build.profile_name = FirmwareBuildInfo::profile_name_for(6);
    hw.led_brightness = None;
    hw.led_state = Some(StatusLedState::Ready);
    let cap = hw.electrical.as_mut().unwrap();
    cap.supports_preset_config = false;
    cap.version = 2;
    cap.flags = 7;
    cap.default_preset = VoltagePreset::Auto as u8;
    cap.preset_mask = 0x20;
    cap.supported_presets = vec![VoltagePreset::Auto];
    let voltage = hw.voltage.as_mut().unwrap();
    voltage.preset = VoltagePreset::Auto as u8;
    voltage.preset_label = VoltagePreset::Auto.label();
    voltage.flags = 7;
    voltage.vref_mv = 1800;
    voltage.io_mv = 1800;
    voltage.voltage_matched = true;
    hw.tunnels.retain(|&(id, _, _)| id < 6);
    app.hardware = Some(hw);
    for language in [Language::English, Language::Chinese] {
        app.prefs.language = language;
        app.pinout = None;
        let texts = text_shapes(&render_settled(&mut app, &ctx, [1220., 790.]));
        for expected in [
            "akaLink Lite",
            language.t("Automatic · Read only", "自动跟随 · 只读"),
            language.t("Follows VTref", "跟随 VTref"),
            "1.80 V",
            language.t("Blue on · Ready", "蓝灯常亮 · 调试就绪"),
        ] {
            assert!(
                texts.iter().any(|(t, _, _)| t.contains(expected)),
                "{expected}"
            );
        }
        assert!(!texts
            .iter()
            .any(|(t, _, _)| t.contains("3.30 V") || t == language.t("Apply level", "应用电平")));
        app.pinout = Some(pinout::Mode::Spi);
        let texts = text_shapes(&render_settled(&mut app, &ctx, [860., 680.]));
        assert!(texts.iter().any(|(t, _, _)| t.contains("J103")));
        assert!(app.pinout == Some(pinout::Mode::Jtag));
    }

    // The same descriptor must work without a board ID. A fixed-only
    // descriptor must never gain Auto merely by naming the akaLink board.
    app.pinout = None;
    app.prefs.language = Language::English;
    let build = app.hardware.as_mut().unwrap().build.take();
    let render = |app: &mut App| text_shapes(&render_settled(app, &ctx, [1220., 790.]));
    assert!(render(&mut app)
        .iter()
        .any(|(t, _, _)| t == "Follows VTref"));
    let hw = app.hardware.as_mut().unwrap();
    hw.build = build;
    let cap = hw.electrical.as_mut().unwrap();
    cap.default_preset = 0;
    cap.preset_mask = 1;
    cap.supported_presets = vec![VoltagePreset::V3_3];
    let voltage = hw.voltage.as_mut().unwrap();
    voltage.preset = 0;
    voltage.preset_label = VoltagePreset::V3_3.label();
    voltage.io_mv = 3300;
    let fixed = render(&mut app);
    assert!(fixed.iter().any(|(t, _, _)| t == "3.30 V · Fixed"));
    assert!(!fixed.iter().any(|(t, _, _)| t == "Follows VTref"));
}

#[test]
#[ignore = "requires an akaLink Lite with valid VTref and PROBEX_HIL_PROBE serial"]
fn akalink_vtref_usb_hil() {
    let serial = std::env::var("PROBEX_HIL_PROBE").unwrap();
    assert!(!serial.is_empty());
    let mut session = DaemonSession::open();
    let runtime = &mut session.client;
    let probes: Vec<_> = runtime
        .list_probes()
        .unwrap()
        .into_iter()
        .filter(|p| p.serial_number.as_deref() == Some(serial.as_str()))
        .collect();
    assert_eq!(probes.len(), 1);
    let hw = inspect(runtime, &serial).unwrap();
    assert_eq!(hw.build.as_ref().unwrap().profile_id, 6);
    let caps = hw.electrical.as_ref().unwrap();
    assert_eq!(caps.supported_presets, [VoltagePreset::Auto]);
    assert!(!caps.supports_preset_config);
    let status = hw.voltage.as_ref().unwrap();
    assert_eq!(status.preset, VoltagePreset::Auto as u8);
    assert!(status.vref_valid && status.voltage_matched && status.port_enabled);
    assert_eq!(status.vref_mv, status.io_mv);
    let volts = format!("{:.2} V", f32::from(status.vref_mv) / 1000.);
    println!("{serial} VTref = I/O = {} mV", status.vref_mv);

    // Keep the UI shell isolated from other probes. All displayed data came from USB.
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.selected = probes[0].id.clone();
    app.devices = probes;
    app.hardware = Some(hw);
    app.page = Page::Debugger;
    for language in [Language::English, Language::Chinese] {
        app.prefs.language = language;
        let texts = text_shapes(&render_settled(&mut app, &ctx, [1220., 790.]));
        for expected in [
            "akaLink Lite",
            language.t("Automatic · Read only", "自动跟随 · 只读"),
            language.t("Follows VTref", "跟随 VTref"),
            &volts,
        ] {
            assert!(
                texts.iter().any(|(t, _, _)| t.contains(expected)),
                "{expected}"
            );
            println!("{expected}");
        }
        assert!(!texts
            .iter()
            .any(|(t, _, _)| t == language.t("Apply level", "应用电平")));
    }
}

#[test]
fn wch_clock_details_follow_reported_rates_without_target_claims() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.page = Page::Debugger;
    let probe = full_probe_info();
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    ctx.memory_mut(|m| m.set_everything_is_visible(true));
    for language in [Language::English, Language::Chinese] {
        app.prefs.language = language;
        for hz in [500_000, 2_000_000] {
            let mut hw = full_hardware();
            let cap = hw.support.wch_sdi.as_mut().unwrap();
            cap.reference_clocks_hz = vec![hz];
            cap.recommended_hz = Some(hz);
            app.hardware = Some(hw);
            let texts = text_shapes(&render_settled(&mut app, &ctx, [1220., 1100.]));
            let clock = target_picker::clock_label(hz);
            assert!(texts
                .iter()
                .any(|(s, _, _)| s.starts_with("WCH SDI ·") && s.ends_with(&clock)));
            assert!(texts.iter().any(|(s, _, _)| s == &clock));
            assert!(!texts
                .iter()
                .any(|(s, _, _)| s.contains("CH32X315") || s.contains("5–10 MHz")));
        }
    }
}
