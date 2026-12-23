// SPDX-License-Identifier: BSD-3-Clause

use super::fixtures::{
    assert_columns_bottom_aligned, collect_overflows, full_hardware, full_probe_info, lang_name,
    render_settled, shape_desc, test_ctx, text_shapes,
};
use super::*;
use probex_core::VoltagePreset;

#[test]
fn about_displays_the_compiled_version_in_both_languages() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.page = Page::About;
    let expected = option_env!("PROBEX_BUNDLE_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
    for language in [Language::English, Language::Chinese] {
        app.prefs.language = language;
        let shapes = render_settled(&mut app, &ctx, [1220., 790.]);
        assert!(text_shapes(&shapes)
            .iter()
            .any(|(text, _, _)| text == expected));
    }
}

fn cortex_selection(app: &App) -> Selection {
    let catalog = app.cortex.catalog.as_ref().unwrap();
    let device = catalog
        .devices
        .iter()
        .find(|d| probex_cortex::catalog::is_cortex_m(&d.core) && !d.banks.is_empty())
        .unwrap();
    serde_json::from_value(serde_json::json!({
        "vendor": device.vendor,
        "label": device.name,
        "board": false,
        "arm": true
    }))
    .unwrap()
}

#[test]
fn debugger_right_column_has_no_overflow_overlap_or_truncation() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.page = Page::Debugger;
    let probe = full_probe_info();
    for (devices, label) in [
        (Vec::new(), "disconnected-empty"),
        (vec![probe.clone()], "disconnected-one-device"),
    ] {
        app.devices = devices;
        for language in [Language::English, Language::Chinese] {
            app.prefs.language = language;
            let shapes = render_settled(&mut app, &ctx, [1220., 790.]);
            let texts = text_shapes(&shapes);
            let conn = language.t("Connection", "连接状态");
            let right_left = texts.iter().find(|(s, _, _)| s == conn).unwrap().1.left() - 12.;
            assert_columns_bottom_aligned(
                &shapes,
                right_left,
                &format!("{label} ({})", lang_name(language)),
            );
        }
    }
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.hardware = Some(full_hardware());
    app.page = Page::Debugger;

    for language in [Language::English, Language::Chinese] {
        let lang = lang_name(language);
        app.prefs.language = language;
        for size in [[1220., 790.], [1100., 760.], [1024., 700.], [936., 476.]] {
            let shapes = render_settled(&mut app, &ctx, size);
            let overflows = collect_overflows(&shapes, size[0]);
            assert!(
                overflows.is_empty(),
                "Debugger overflow ({lang}) at {size:?}:\n{}",
                overflows.join("\n")
            );
            let texts = text_shapes(&shapes);
            let nav_target = language.t("GDB Server", "GDB 服务器");
            let (_, nav_rect, nav_clip) = texts
                .iter()
                .find(|(s, _, _)| s == nav_target)
                .unwrap_or_else(|| panic!("Missing left nav label {nav_target:?} at {size:?}"));
            assert!(
                nav_rect.right() <= nav_clip.right() + 0.5 && nav_rect.right() <= 172.,
                "Left nav {nav_target:?} cramped/clipped at {size:?}: rect={nav_rect:?}, clip={nav_clip:?}"
            );

            if size[0] >= 1100. {
                let right_header = language.t("Connection & firmware", "连接与固件");
                let (_, right_header_rect, _) = texts
                    .iter()
                    .find(|(s, _, _)| s == right_header)
                    .unwrap_or_else(|| panic!("Missing {right_header:?} at {size:?}"));
                // The card frame starts ~12 px left of the header text.
                let right_card_left = right_header_rect.left() - 12.;

                // Left-column interface table labels must never bleed across into the right column.
                for (rendered, rect, _) in &texts {
                    if rect.top() >= right_header_rect.top()
                        && rect.left() >= 172.
                        && rect.left() < right_card_left - 8.
                    {
                        assert!(
                            rect.right() <= right_card_left + 1.0,
                            "Left-column text {rendered:?} bleeds into right column ({lang}) at {size:?}: right={:.1} > right_card_left={:.1}",
                            rect.right(),
                            right_card_left
                        );
                    }
                }

                // Right-column cards at default 1220px must show key fields untruncated.
                if size == [1220., 790.] {
                    assert_columns_bottom_aligned(
                        &shapes,
                        right_card_left,
                        &format!("connected ({lang})"),
                    );
                    let hero_bottoms: Vec<f32> = shapes
                        .iter()
                        .filter_map(|cs| match &cs.shape {
                            egui::Shape::Rect(r)
                                if r.stroke.width > 0.
                                    && r.rect.left() >= 172.
                                    && r.rect.top() >= 80.
                                    && (200. ..=260.).contains(&r.rect.width())
                                    && r.rect.height() < 90. =>
                            {
                                Some(r.rect.bottom())
                            }
                            _ => None,
                        })
                        .collect();
                    assert_eq!(hero_bottoms.len(), 4, "Missing hero tiles ({lang})");
                    assert!(
                        hero_bottoms
                            .iter()
                            .copied()
                            .fold(f32::NEG_INFINITY, f32::max)
                            - hero_bottoms.iter().copied().fold(f32::INFINITY, f32::min)
                            <= 0.5
                    );
                    let allowed_ellipses = [
                        language.t("Pinout…", "引脚分布…"),
                        language.t("Export diagnostics…", "导出诊断包…"),
                        language.t("Enter UF2 Bootloader…", "进入 UF2 Bootloader…"),
                    ];
                    for (rendered, rect, clip) in &texts {
                        if rect.left() >= right_card_left && rect.top() >= right_header_rect.top() {
                            assert!(
                                rect.right() <= clip.right() + 1.5 && rect.right() <= size[0] + 1.5,
                                "Right-column text {rendered:?} clipped ({lang}): rect={rect:?}, clip={clip:?}"
                            );
                            assert!(
                                allowed_ellipses.contains(&rendered.as_str())
                                    || !rendered.contains('…'),
                                "Right-column text unexpectedly truncated ({lang}): {rendered:?}"
                            );
                        }
                    }
                    // Hero telemetry tiles in the 4-column row must align to the exact same top Y.
                    let hero_titles = [
                        language.t("PROBE", "探针型号"),
                        language.t("TARGET VTREF", "目标电平"),
                        language.t("MAX CLOCK", "最高时钟"),
                        language.t("CAPABILITIES", "协议能力"),
                    ];
                    let hero_tops: Vec<f32> = hero_titles
                        .iter()
                        .map(|title| {
                            texts
                                .iter()
                                .find(|(s, _, _)| s == title)
                                .unwrap_or_else(|| panic!("Missing hero tile {title:?} ({lang})"))
                                .1
                                .top()
                        })
                        .collect();
                    let min_top = hero_tops.iter().copied().fold(f32::INFINITY, f32::min);
                    let max_top = hero_tops.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                    assert!(
                        max_top - min_top <= 2.0,
                        "Hero tiles staircased horizontally ({lang}): tops={hero_tops:?}"
                    );
                    let expected = [
                        "PX-HSLINK-20261212-0001",
                        "HSLink Pro",
                        "30000000 Hz",
                        "1.70 V–5.00 V",
                        "25%",
                        language.t("Pinout…", "引脚分布…"),
                        language.t("Target voltage", "目标电压"),
                        language.t("3.30 V · Mismatch", "3.30 V · 电平不匹配"),
                        language.t("Supported", "支持"),
                        language.t("Apply level", "应用电平"),
                        language.t("Status LED", "状态灯"),
                        language.t("Brightness", "亮度"),
                        language.t("Voltage matched", "电压匹配"),
                        language.t("Waiting target", "等待目标"),
                        language.t("USB unconfigured", "USB 未配置"),
                        language.t("Fault", "故障指示"),
                        language.t("Probe maintenance", "探针运维"),
                        language.t("USB Diagnostics", "USB 诊断"),
                        language.t("Export diagnostics…", "导出诊断包…"),
                        language.t("Enter UF2 Bootloader…", "进入 UF2 Bootloader…"),
                    ];
                    for required in expected {
                        let (_, rect, clip) = texts
                            .iter()
                            .find(|(s, _, _)| s.contains(required))
                            .unwrap_or_else(|| {
                                panic!("Missing expected Debugger right-column text {required:?} ({lang})")
                            });
                        assert!(
                            rect.bottom() <= clip.bottom() + 1.5 && rect.bottom() <= size[1] + 1.5,
                            "Debugger right-column text {required:?} clipped vertically ({lang}): rect={rect:?}, clip={clip:?}"
                        );
                    }
                    let palette =
                        helpers_hardware::status_led_palette(ctx.style().visuals.dark_mode);
                    for led_color in [palette.green, palette.amber, palette.red] {
                        assert!(
                            shapes.iter().any(|cs| matches!(&cs.shape, egui::Shape::Circle(c) if c.center.x >= right_card_left && c.radius >= 2.8 && c.fill == led_color)),
                            "Status LED missing colored dot {led_color:?} ({lang})"
                        );
                    }
                    let halo = |c: egui::Color32| {
                        egui::Color32::from_rgba_unmultiplied(
                            c.r(),
                            c.g(),
                            c.b(),
                            if ctx.style().visuals.dark_mode {
                                64
                            } else {
                                52
                            },
                        )
                    };
                    let amber_halo = halo(palette.amber);
                    let (green_halo, red_halo) = (halo(palette.green), halo(palette.red));
                    assert!(shapes.iter().any(|cs| matches!(&cs.shape, egui::Shape::Circle(c) if c.center.x >= right_card_left && c.radius >= 5.0 && c.fill == amber_halo)));
                    assert!(!shapes.iter().any(|cs| matches!(&cs.shape, egui::Shape::Circle(c) if c.center.x >= right_card_left && c.radius >= 5.0 && (c.fill == green_halo || c.fill == red_halo))));
                    for item in [
                        language.t("USB unconfigured", "USB 未配置"),
                        language.t("Waiting target", "等待目标"),
                        language.t("Voltage matched", "电压匹配"),
                        language.t("Fault", "故障指示"),
                    ] {
                        let (_, rect, _) = texts.iter().find(|(s, _, _)| s == item).unwrap();
                        let box_cy = shapes
                            .iter()
                            .find_map(|cs| match &cs.shape {
                                egui::Shape::Text(t) if t.galley.text() == item => {
                                    Some(t.pos.y + t.galley.size().y * 0.5)
                                }
                                _ => None,
                            })
                            .unwrap();
                        let dot_y = shapes
                            .iter()
                            .find_map(|cs| match &cs.shape {
                                egui::Shape::Circle(c)
                                    if c.radius >= 2.8
                                        && c.radius <= 4.2
                                        && c.center.x >= rect.left() - 24.
                                        && c.center.x < rect.left()
                                        && (c.center.y - rect.center().y).abs() <= 10. =>
                                {
                                    Some(c.center.y)
                                }
                                _ => None,
                            })
                            .unwrap_or_else(|| panic!("Missing aligned dot for {item:?} ({lang})"));
                        assert!(
                            (dot_y - box_cy).abs() <= 0.5 && (dot_y - rect.center().y).abs() <= 2.5,
                            "LED dot misaligned with {item:?} ({lang}): dot_y={dot_y:.2}, ink_cy={:.2}, box_cy={box_cy:.2}",
                            rect.center().y
                        );
                    }
                    assert!(!texts.iter().any(|(s, _, _)| matches!(
                        s.as_str(),
                        "Red · Fault" | "红色 · 故障" | "Green" | "Amber" | "绿色" | "琥珀色"
                    )));
                }
            }
        }
    }
}

#[test]
fn status_led_modes_highlight_single_active_state_and_align() {
    use probex_core::StatusLedState;
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    let probe = full_probe_info();
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.page = Page::Debugger;

    let size = [1220., 790.];
    let dark = ctx.style().visuals.dark_mode;
    let palette = helpers_hardware::status_led_palette(dark);
    let halo = |c: egui::Color32| {
        egui::Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), if dark { 64 } else { 52 })
    };
    let (amber_h, green_h, red_h) = (halo(palette.amber), halo(palette.green), halo(palette.red));

    for (state, expected_halo) in [
        (StatusLedState::Off, None),
        (StatusLedState::WaitingForTarget, Some(amber_h)),
        (StatusLedState::Ready, Some(green_h)),
        (StatusLedState::Error, Some(red_h)),
    ] {
        let mut hw = full_hardware();
        hw.led_state = Some(state);
        app.hardware = Some(hw);
        let shapes = render_settled(&mut app, &ctx, size);
        let halos: Vec<_> = shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Circle(c)
                    if c.radius >= 5.0 && [amber_h, green_h, red_h].contains(&c.fill) =>
                {
                    Some(c.fill)
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            halos,
            expected_halo.into_iter().collect::<Vec<_>>(),
            "state={state:?}"
        );
    }

    let mut plus = full_hardware();
    plus.build.as_mut().unwrap().profile_name = "probex_plus";
    plus.led_state = None;
    plus.led_brightness = None;
    app.hardware = Some(plus);
    app.prefs.language = Language::Chinese;
    let shapes = render_settled(&mut app, &ctx, size);
    for color in [palette.blue, palette.green, palette.red] {
        assert!(shapes.iter().any(
            |cs| matches!(&cs.shape, egui::Shape::Circle(c) if c.radius >= 2.8 && c.fill == color)
        ));
    }
    assert!(!shapes.iter().any(|cs| matches!(&cs.shape, egui::Shape::Circle(c) if c.radius >= 5.0 && [halo(palette.blue), green_h, red_h].contains(&c.fill))));
    for item in ["等待目标", "就绪", "故障"] {
        let (box_cy, left) = shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Text(t) if t.galley.text() == item => {
                    Some((t.pos.y + t.galley.size().y * 0.5, t.pos.x))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing probex_plus label {item}"));
        let dot_y = shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Circle(c)
                    if c.radius >= 2.8
                        && c.radius <= 4.0
                        && c.center.x >= left - 24.
                        && c.center.x < left
                        && (c.center.y - box_cy).abs() <= 10. =>
                {
                    Some(c.center.y)
                }
                _ => None,
            })
            .unwrap();
        assert!((dot_y - box_cy).abs() <= 0.5);
    }
}

#[test]
fn all_pages_do_not_overflow_right_edge() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    let probe = full_probe_info();
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.hardware = Some(full_hardware());

    let cortex = cortex_selection(&app);
    let hpm = hpm_selection();
    for language in [Language::English, Language::Chinese] {
        let lang = lang_name(language);
        app.prefs.language = language;
        for size in [[1220., 790.], [1100., 760.], [1024., 700.], [936., 476.]] {
            app.sync_target_selection(Some(cortex.clone())).unwrap();
            for jtag in [false, true] {
                app.cortex.jtag = jtag;
                app.page = Page::Programmer;
                let shapes = render_settled(&mut app, &ctx, size);
                let overflows = collect_overflows(&shapes, size[0]);
                assert!(
                    overflows.is_empty(),
                    "Cortex Programmer (jtag={jtag}, {lang}) overflow at {size:?}:\n{}",
                    overflows.join("\n")
                );
            }
            app.page = Page::Gdb;
            let shapes = render_settled(&mut app, &ctx, size);
            let overflows = collect_overflows(&shapes, size[0]);
            assert!(
                overflows.is_empty(),
                "Cortex GDB ({lang}) overflow at {size:?}:\n{}",
                overflows.join("\n")
            );

            app.sync_target_selection(Some(hpm.clone())).unwrap();
            for custom in [false, true] {
                app.page = Page::Programmer;
                app.hpm_params = custom.then(|| {
                    [
                        "0x80000000".into(),
                        "0xf00e0000".into(),
                        "0xfcf90002".into(),
                        "0x00000005".into(),
                        "0x00001000".into(),
                    ]
                });
                let shapes = render_settled(&mut app, &ctx, size);
                let overflows = collect_overflows(&shapes, size[0]);
                assert!(
                    overflows.is_empty(),
                    "HPM Programmer (custom={custom}, {lang}) overflow at {size:?}:\n{}",
                    overflows.join("\n")
                );
            }
            app.hpm_params = None;
            // Also check multi-bank HPM board (XPI0 + XPI0_HYBRID).
            app.sync_target_selection(Some(hpm_board("hpm5e00evk")))
                .unwrap();
            app.page = Page::Programmer;
            let shapes = render_settled(&mut app, &ctx, size);
            let overflows = collect_overflows(&shapes, size[0]);
            assert!(
                overflows.is_empty(),
                "HPM5E00 multi-bank Programmer ({lang}) overflow at {size:?}:\n{}",
                overflows.join("\n")
            );
            app.sync_target_selection(Some(hpm.clone())).unwrap();
            for page in [
                Page::Gdb,
                Page::Rtt,
                Page::View,
                Page::Inspector,
                Page::MissionControl,
                Page::Settings,
                Page::Help,
                Page::About,
            ] {
                app.page = page;
                let shapes = render_settled(&mut app, &ctx, size);
                let overflows = collect_overflows(&shapes, size[0]);
                assert!(
                    overflows.is_empty(),
                    "Page {} ({lang}) overflow at {size:?}:\n{}",
                    page.title(Language::English),
                    overflows.join("\n")
                );
            }
            // Also check CDC-UART Console (both Log and Terminal modes + PTY/Bridge column).
            app.page = Page::Rtt;
            app.prefs.show_uart = true;
            for terminal in [false, true] {
                app.uart.test_set_terminal(terminal);
                let shapes = render_settled(&mut app, &ctx, size);
                let overflows = collect_overflows(&shapes, size[0]);
                assert!(
                    overflows.is_empty(),
                    "UART Console (terminal={terminal}, {lang}) overflow at {size:?}:\n{}",
                    overflows.join("\n")
                );
            }
            app.prefs.show_uart = false;
            app.uart.test_set_terminal(false);
        }
    }
    app.hardware = None;
    app.devices.clear();
    app.selected.clear();
    for language in [Language::English, Language::Chinese] {
        let lang = lang_name(language);
        app.prefs.language = language;
        for size in [[1220., 790.], [1100., 760.], [1024., 700.], [936., 476.]] {
            let shapes = render_settled(&mut app, &ctx, size);
            let overflows = collect_overflows(&shapes, size[0]);
            assert!(
                overflows.is_empty(),
                "Debugger disconnected ({lang}) overflow at {size:?}:\n{}",
                overflows.join("\n")
            );
        }
    }
}

#[test]
fn ai_activity_right_drawer_keeps_emergency_stop_visible_and_bounded() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    let probe = full_probe_info();
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.hardware = Some(full_hardware());
    app.mission.drawer_open = true;
    for index in 0..30 {
        app.mission
            .activity
            .push_back(crate::mission_control::MissionActivity {
                at: Instant::now(),
                kind: "tool".into(),
                tool: format!("probe_read_memory_{index}"),
                summary: format!("Read 4096 bytes from 0x2000_{index:04x} successfully"),
                ok: true,
            });
    }
    for page in [Page::Debugger, Page::Programmer, Page::About] {
        app.page = page;
        for size in [[1220., 790.], [936., 476.]] {
            let shapes = render_settled(&mut app, &ctx, size);
            let overflows = collect_overflows(&shapes, size[0]);
            assert!(
                overflows.is_empty(),
                "AI drawer on {} overflow at {size:?}:\n{}",
                page.title(Language::English),
                overflows.join("\n")
            );
            let texts = text_shapes(&shapes);
            let (_, drawer_header_rect, _) = texts
                .iter()
                .find(|(s, _, _)| s == "AI activity")
                .unwrap_or_else(|| {
                    panic!(
                        "AI activity drawer header missing on {} at {size:?}",
                        page.title(Language::English)
                    )
                });
            // Drawer panel frame starts slightly left of its heading text.
            let drawer_left = drawer_header_rect.left() - 12.;
            let central_overflows: Vec<String> = shapes
                .iter()
                .filter_map(|clipped| {
                    let bounds = clipped.shape.visual_bounding_rect();
                    if bounds.is_positive()
                        && clipped.clip_rect.right() <= drawer_left + 4.
                        && clipped.clip_rect.left() >= 168.
                        && bounds.right() > clipped.clip_rect.right() + 1.5
                    {
                        Some(format!(
                            "{} right={:.1} > central_right={:.1}",
                            shape_desc(&clipped.shape),
                            bounds.right(),
                            clipped.clip_rect.right()
                        ))
                    } else {
                        None
                    }
                })
                .collect();
            assert!(
                central_overflows.is_empty(),
                "CentralPanel overflows behind AI drawer on {} at {size:?}:\n{}",
                page.title(Language::English),
                central_overflows.join("\n")
            );
            let stop = texts
                .iter()
                .find_map(|(s, rect, clip)| (s == "Emergency stop").then_some((*rect, *clip)));
            let Some((rect, clip)) = stop else {
                panic!(
                    "Emergency stop button missing in AI activity drawer on {} at {size:?}",
                    page.title(Language::English)
                );
            };
            assert!(
                rect.bottom() <= clip.bottom() + 1.5 && rect.bottom() <= size[1] + 1.5,
                "Emergency stop pushed off-screen on {} at {size:?}: rect={rect:?}, clip={clip:?}",
                page.title(Language::English)
            );
        }
    }
}

#[test]
fn inspector_svd_fields_with_long_enum_stay_within_viewport() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    let svd_xml = r#"
<device>
  <name>LAYOUT_TEST_MCU</name>
  <peripherals>
    <peripheral>
      <name>SYSCTRL</name>
      <baseAddress>0x40000000</baseAddress>
      <registers>
        <register>
          <name>CFG</name>
          <addressOffset>0x0</addressOffset>
          <size>32</size>
          <access>read-write</access>
          <fields>
            <field>
              <name>MODE</name>
              <bitOffset>0</bitOffset>
              <bitWidth>4</bitWidth>
              <access>read-write</access>
              <enumeratedValues>
                <enumeratedValue>
                  <name>VERY_LONG_PERIPHERAL_CONFIGURATION_ENUM_VALUE_NAME_FOR_LAYOUT_TEST</name>
                  <value>0</value>
                </enumeratedValue>
              </enumeratedValues>
            </field>
          </fields>
        </register>
      </registers>
    </peripheral>
  </peripherals>
</device>
"#;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("layout_test.svd");
    std::fs::write(&path, svd_xml).unwrap();
    app.load_inspector_svd(path);
    await_frame(&mut app, &ctx, |app| {
        app.inspector.test_register_is_loaded("SYSCTRL.CFG")
    });
    app.inspector.test_select_register("SYSCTRL.CFG", 0);
    app.page = Page::Inspector;
    for size in [[1220., 790.], [936., 476.]] {
        let shapes = render_settled(&mut app, &ctx, size);
        let overflows = collect_overflows(&shapes, size[0]);
        assert!(
            overflows.is_empty(),
            "Inspector SVD overflow at {size:?}:\n{}",
            overflows.join("\n")
        );
        assert!(
            text_shapes(&shapes)
                .iter()
                .any(|(s, _, _)| s.contains("VERY_LONG_PERIPHERAL")),
            "Expected SVD enum field table to render at {size:?}"
        );
    }

    // Also verify Inspector -> Faults tab with Cortex-M and RISC-V snapshots.
    for snapshot in [
        crate::fault_decode::FaultSnapshot::CortexM(crate::fault_decode::CortexMFaults {
            cfsr: (1 << 15) | (1 << 9),
            hfsr: 1 << 30,
            dfsr: 1,
            mmfar: 0,
            bfar: 0xDEAD_BEE0,
            afsr: 0,
        }),
        crate::fault_decode::FaultSnapshot::Riscv(crate::fault_decode::RiscvFaults {
            xlen: 32,
            mcause: 5,
            mepc: 0x8000_1234,
            mtval: 0x4000_0000,
            mstatus: 0x1880,
            dcsr: 3 << 6,
        }),
    ] {
        app.inspector.test_show_faults(snapshot);
        for size in [[1220., 790.], [936., 476.]] {
            let shapes = render_settled(&mut app, &ctx, size);
            let overflows = collect_overflows(&shapes, size[0]);
            assert!(
                overflows.is_empty(),
                "Inspector Faults overflow at {size:?}:\n{}",
                overflows.join("\n")
            );
        }
    }
}

#[test]
fn full_toolbar_and_modals_stay_bounded_without_overlap() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    let probe = full_probe_info();
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.hardware = Some(full_hardware());
    app.sync_target_selection(Some(cortex_selection(&app)))
        .unwrap();
    app.mission.agent_online = true;
    app.mission.pending_approvals.insert(
        7,
        probex_proto::ApprovalRequest {
            req_id: 7,
            tool: "probex_probe_power_set".into(),
            risk: probex_proto::ApprovalRisk::Power,
            summary: "Set signal level to 3.3 V".into(),
            params: serde_json::json!({"millivolts": 3300}),
            timeout_ms: 30_000,
        },
    );

    // 1. Full-load top toolbar across compact/medium/default widths in both languages.
    app.page = Page::Programmer;
    for language in [Language::English, Language::Chinese] {
        let lang = lang_name(language);
        app.prefs.language = language;
        let stop_label = language.t("Stop", "急停");
        for size in [[1220., 790.], [1024., 700.], [936., 476.], [900., 650.]] {
            let shapes = render_settled(&mut app, &ctx, size);
            let overflows = collect_overflows(&shapes, size[0]);
            assert!(
                overflows.is_empty(),
                "Full toolbar overflow ({lang}) at {size:?}:\n{}",
                overflows.join("\n")
            );
            let texts = text_shapes(&shapes);
            let (_, stop_rect, _) = texts
                .iter()
                .find(|(s, rect, _)| s == stop_label && rect.top() < 64.)
                .unwrap_or_else(|| {
                    panic!("Missing toolbar {stop_label:?} button ({lang}) at {size:?}")
                });
            let vtref_rect = texts
                .iter()
                .find(|(s, rect, _)| s.contains("VTref 3.30 V") && rect.top() < 64.)
                .map(|(_, rect, _)| *rect)
                .unwrap_or_else(|| panic!("Missing toolbar VTref status ({lang}) at {size:?}"));
            assert!(
                vtref_rect.right() < stop_rect.left() - 20.,
                "Toolbar left status collided with right controls ({lang}) at {size:?}: vtref={vtref_rect:?}, stop={stop_rect:?}"
            );
        }
    }

    // 2. Pinout modal and fixed-voltage confirmation modal stay within viewport.
    app.mission.pending_approvals.clear();
    app.page = Page::Debugger;
    for language in [Language::English, Language::Chinese] {
        let lang = lang_name(language);
        app.prefs.language = language;
        for mode in [pinout::Mode::Jtag, pinout::Mode::Swd] {
            app.pinout = Some(mode);
            for size in [[1220., 790.], [936., 476.]] {
                let shapes = render_settled(&mut app, &ctx, size);
                let overflows = collect_overflows(&shapes, size[0]);
                assert!(
                    overflows.is_empty(),
                    "Pinout modal overflow ({lang}) at {size:?}:\n{}",
                    overflows.join("\n")
                );
            }
        }
        app.pinout = None;
        app.voltage_confirmation = Some((app.selected.clone(), VoltagePreset::V3_3));
        for size in [[1220., 790.], [936., 476.]] {
            let shapes = render_settled(&mut app, &ctx, size);
            let overflows = collect_overflows(&shapes, size[0]);
            assert!(
                overflows.is_empty(),
                "Voltage modal overflow ({lang}) at {size:?}:\n{}",
                overflows.join("\n")
            );
        }
        app.voltage_confirmation = None;
    }
}

#[test]
fn debugger_shows_address_and_lan_discovery_only_in_tcp_mode() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.page = Page::Debugger;
    for language in [Language::English, Language::Chinese] {
        app.prefs.language = language;
        for tcp in [false, true, false] {
            app.switch_transport(tcp);
            let shapes = render_settled(&mut app, &ctx, [1024., 768.]);
            let texts = text_shapes(&shapes);
            for label in ["USB", "TCP"] {
                assert!(texts.iter().any(|(text, _, _)| text == label));
            }
            assert_eq!(
                texts
                    .iter()
                    .any(|(text, _, _)| text == language.t("Interface / subnet", "网卡 / 网段")),
                tcp
            );
            assert_eq!(
                texts
                    .iter()
                    .any(|(text, _, _)| text == language.t("Scan LAN", "扫描局域网")),
                tcp
            );
        }
    }
}

#[test]
fn discovered_probe_is_listed_without_a_previous_connection() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.page = Page::Debugger;
    app.tcp_mode = true;
    let scan = Arc::new(crate::app::tcp::lan::Scan::default());
    scan.found
        .lock()
        .unwrap()
        .push("192.0.2.7".parse().unwrap());
    app.lan.scan = Some(scan);
    let shapes = render_settled(&mut app, &ctx, [1024., 768.]);
    let texts = text_shapes(&shapes);
    assert!(texts
        .iter()
        .any(|(text, _, _)| text == "tcp://192.0.2.7:7799"));
    assert!(app.selected.is_empty());
    assert!(app.devices.is_empty());
    app.select_probe("tcp://192.0.2.7:7799".into());
    assert!(app.discovered_probes().is_empty());
    assert_eq!(app.selected_debugger().unwrap().id, app.selected);
}

#[test]
#[ignore = "requires PROBEX_TCP_HIL on a connected ProbeX lab LAN"]
fn desktop_lan_discovery_renders_real_probe() {
    let target = std::env::var("PROBEX_TCP_HIL").unwrap();
    let addr: std::net::SocketAddrV4 = target.trim_start_matches("tcp://").parse().unwrap();
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.prefs.language = Language::Chinese;
    app.page = Page::Debugger;
    app.switch_transport(true);
    await_frame(&mut app, &ctx, |app| {
        !app.async_ops
            .in_flight(crate::app::async_ops::Operation::Interfaces)
    });
    app.lan.selected = app
        .lan
        .interfaces
        .iter()
        .find(|i| i.local.contains(addr.ip()))
        .cloned();
    println!("selected {}", app.lan.selected.as_ref().unwrap().label());
    let render = |app: &mut App| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280., 800.),
            )),
            ..Default::default()
        };
        text_shapes(&ctx.run(input, |ctx| app.update_frame(ctx)).shapes)
    };
    let click = |app: &mut App, pos: egui::Pos2| {
        for pressed in [true, false] {
            run_events(
                app,
                &ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    };
    render(&mut app);
    let pos = render(&mut app)
        .into_iter()
        .find(|(s, _, _)| s == "扫描局域网")
        .unwrap()
        .1
        .center();
    click(&mut app, pos);
    assert!(app.lan.scan.is_some());
    await_frame(&mut app, &ctx, |app| {
        !app.async_ops
            .in_flight(crate::app::async_ops::Operation::LanDiscovery)
    });
    render(&mut app);
    let labels = render(&mut app);
    let row = labels
        .iter()
        .find(|(text, rect, clip)| text == &target && clip.intersects(*rect))
        .expect("missing probe row")
        .1;
    let button = labels
        .iter()
        .filter(|(s, _, _)| s == "连接")
        .min_by_key(|(_, r, _)| (r.center().y - row.center().y).abs() as u32)
        .unwrap()
        .1;
    app.runtime = RuntimeClient::open();
    click(&mut app, button.center());
    assert_eq!(app.selected, target);
    await_frame(&mut app, &ctx, |app| app.inspection_task.is_none());
    let hw = app
        .hardware
        .as_ref()
        .unwrap_or_else(|| panic!("{:?}", app.error));
    println!("{} {:?}", app.selected, hw.build);
    assert_eq!(hw.build.as_ref().unwrap().profile_name, "hpm5e00evk");
}
