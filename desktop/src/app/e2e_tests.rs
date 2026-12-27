// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use crate::daemon_control::DaemonSession;
use probex_runtime::RuntimeClient;

mod fixtures;
mod layout;
mod safety;
pub(crate) mod tcp;

pub(super) fn mock_app(ctx: &egui::Context) -> App {
    mock_app_with_settings(ctx, None)
}

fn mock_app_with_settings(ctx: &egui::Context, settings: Option<PathBuf>) -> App {
    App::with_daemon(
        ctx,
        Preferences::default(),
        DaemonSession::for_test(RuntimeClient::with_responder(|request, _| match request {
            IpcRequest::ListProbes => IpcResponse::Probes { probes: vec![] },
            _ => IpcResponse::Ok,
        })),
        settings,
    )
}

fn frame(app: &mut App, ctx: &egui::Context, mut input: egui::RawInput, size: [f32; 2]) -> f32 {
    input.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into()));
    let mut remaining_height = 0.;
    let _ = ctx.run(input, |ctx| {
        app.update_frame(ctx);
        remaining_height = ctx.available_rect().height();
    });
    remaining_height
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn run_events(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) {
    frame(
        app,
        ctx,
        egui::RawInput {
            events,
            ..Default::default()
        },
        [1280., 800.],
    );
}

fn await_frame(app: &mut App, ctx: &egui::Context, until: impl Fn(&App) -> bool) {
    await_frame_with_progress(app, ctx, || 0, until);
}

fn await_frame_with_progress(
    app: &mut App,
    ctx: &egui::Context,
    progress: impl Fn() -> usize,
    until: impl Fn(&App) -> bool,
) {
    let mut last = progress();
    let mut advanced = Instant::now();
    while !until(app) {
        run_events(app, ctx, Vec::new());
        let current = progress();
        if current > last {
            last = current;
            advanced = Instant::now();
        }
        assert!(
            advanced.elapsed() < Duration::from_secs(5),
            "Worker or UI stalled after {last} completed items"
        );
        thread::park_timeout(Duration::from_millis(12));
    }
}

fn hpm_selection() -> Selection {
    hpm_board("hpm5100evk")
}

fn hpm_board(name: &str) -> Selection {
    serde_json::from_value(serde_json::json!({
        "vendor":"HPMicro", "label":format!("{name} · {}", Boards::bundled().identity(name).unwrap().part_number), "board":true, "arm":false
    }))
    .unwrap()
}

#[test]
fn explicit_image_check_refreshes_map_after_same_path_rebuild() {
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    app.sync_target_selection(Some(hpm_selection())).unwrap();
    app.page = Page::Programmer;
    let file = tempfile::NamedTempFile::with_suffix(".bin").unwrap();
    std::fs::write(file.path(), [0x11; 64]).unwrap();
    app.hpm_image = file.path().display().to_string();
    app.hpm_address = "0x80000000".into();

    await_frame(&mut app, &ctx, |app| {
        app.workbench
            .inspected()
            .is_some_and(|info| info.total_bytes == 64)
    });
    std::fs::write(file.path(), [0x22; 128]).unwrap();
    assert!(app.can_validate_program_image());
    app.validate_program_image();
    await_frame(&mut app, &ctx, |app| {
        app.workbench
            .inspected()
            .is_some_and(|info| info.total_bytes == 128)
    });
    let info = app.workbench.inspected().unwrap();
    assert_eq!(info.crc32, crc32fast::hash(&[0x22; 128]));
}

#[test]
fn target_picker_keeps_the_connection_header_on_one_row() {
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    app.sync_target_selection(Some(hpm_selection())).unwrap();
    let mut header_height = |page: Page| {
        app.page = page;
        let mut height = 0.;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1220., 790.),
            )),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            app.connection_header(ctx);
            height = ctx.available_rect().top();
        });
        height
    };
    let baseline = header_height(Page::Debugger);
    let with_picker = header_height(Page::Programmer);
    assert!(
        (baseline - with_picker).abs() <= 1.,
        "{baseline} vs {with_picker}"
    );
}

#[test]
fn target_shortcut_respects_probe_and_inspection_state() {
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    app.page = Page::View;
    let try_open = |app: &mut App| {
        let _ = ctx.run(Default::default(), |ctx| {
            ctx.input_mut(|input| {
                input.events.push(key(
                    egui::Key::T,
                    egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
                ));
            });
            app.handle_shortcuts(ctx);
        });
    };
    app.pending = true;
    try_open(&mut app);
    assert!(app.page == Page::View && app.target_dialog.is_none());
    app.pending = false;
    app.selected = "mock".into();
    let (id, _) = app
        .begin_probe_task(crate::task_manager::TaskKind::GdbServer, "GDB", true)
        .unwrap();
    try_open(&mut app);
    assert!(app.page == Page::View && app.target_dialog.is_none());
    app.finish_task(Some(id), Ok(()));
    try_open(&mut app);
    assert!(app.page == Page::Programmer && app.target_dialog.is_some());
}

#[test]
fn e2e_command_palette_switches_page_and_respects_terminal_focus() {
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    run_events(
        &mut app,
        &ctx,
        vec![key(egui::Key::K, egui::Modifiers::COMMAND)],
    );
    run_events(&mut app, &ctx, vec![egui::Event::Text("live view".into())]);
    run_events(
        &mut app,
        &ctx,
        vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
    );
    assert!(app.page == Page::View);

    let terminal = egui::Id::new("rtt-console");
    // Drive the same initial shortcut pass while a terminal holds keyboard focus.
    let _ = ctx.run(Default::default(), |ctx| {
        ctx.memory_mut(|m| m.request_focus(terminal));
        ctx.input_mut(|input| {
            input.events.push(key(egui::Key::F5, egui::Modifiers::NONE));
            input.events.push(key(egui::Key::C, egui::Modifiers::CTRL));
            input.events.push(key(egui::Key::D, egui::Modifiers::CTRL));
        });
        app.handle_shortcuts(ctx);
        assert_eq!(ctx.input(|input| input.events.len()), 3);
    });
}

#[test]
fn dock_rounds_only_the_exposed_custom_window_edge() {
    for (page, native, drawer) in [
        (Page::View, false, false),
        (Page::View, true, false),
        (Page::View, false, true),
        (Page::Programmer, false, false),
    ] {
        let ctx = egui::Context::default();
        let mut app = mock_app(&ctx);
        app.sync_target_selection(Some(hpm_selection())).unwrap();
        app.prefs.console_dock_open = true;
        app.page = page;
        app.prefs.use_native_decorations = native;
        app.mission.drawer_open = drawer;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280., 800.),
            )),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| app.update_frame(ctx));
        let corners = |id: &'static str| {
            let panel = egui::containers::panel::PanelState::load(&ctx, id.into()).unwrap();
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.rect == panel.rect => Some(rect.corner_radius),
                    _ => None,
                })
                .expect("panel frame")
        };
        let radius = if native { 0 } else { kit::RADIUS_LG };
        let nav = corners("main-navigation");
        assert_eq!((nav.nw, nav.sw), (0, radius));
        let top = corners("devices");
        assert_eq!((top.nw, top.ne), (radius, radius));
        let dock = corners("console-dock");
        assert_eq!((dock.nw, dock.ne, dock.sw), (0, 0, 0));
        if drawer {
            assert_eq!(corners("ai-mission-drawer").se, radius);
            assert_eq!(corners("instrument-status-bar").se, 0);
            assert_eq!(dock.se, 0);
        } else {
            assert_eq!(corners("instrument-status-bar").se, radius);
            assert_eq!(dock.se, 0);
        }
    }
}

#[test]
fn e2e_docked_console_coexists_with_programmer_and_live_view_within_height_budget() {
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    app.sync_target_selection(Some(hpm_selection())).unwrap();
    app.prefs.console_dock_open = true;
    app.prefs.console_dock_height = 900.;
    for size in [[1280., 800.], [900., 650.]] {
        for page in [Page::Programmer, Page::View] {
            app.page = page;
            let height = frame(&mut app, &ctx, Default::default(), size);
            assert!(height >= 260., "workspace lost to dock at {size:?}");
        }
    }
}

#[cfg(unix)]
#[test]
fn switching_between_dock_and_full_console_keeps_active_state() {
    use serialport::SerialPort as _;
    use std::io::Write as _;
    let (mut peer, uart) = serialport::TTYPort::pair().unwrap();
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    app.prefs.console_dock_open = true;
    app.prefs.show_uart = true;
    app.page = Page::Programmer;
    app.uart.test_connect(&ctx, uart.name().unwrap());
    await_frame(&mut app, &ctx, |app| app.uart.active());
    peer.write_all(b"before\n").unwrap();
    await_frame(&mut app, &ctx, |app| app.uart.test_output() == b"before\n");
    app.page = Page::Rtt;
    run_events(&mut app, &ctx, Vec::new());
    app.page = Page::View;
    app.prefs.console_dock_open = false;
    peer.write_all(b"after\n").unwrap();
    await_frame(&mut app, &ctx, |app| {
        app.uart.test_output() == b"before\nafter\n"
    });
    assert!(app.uart.active());
}

const SAMPLE_SVD: &str = r#"<device><name>HIL</name><peripherals><peripheral><name>GPIO</name>
<baseAddress>0x40000000</baseAddress><registers><register><name>STATUS</name><addressOffset>0</addressOffset>
<access>read-write</access><size>32</size><fields><field><name>ID</name><bitOffset>0</bitOffset><bitWidth>2</bitWidth>
<access>read-only</access></field></fields></register></registers></peripheral></peripherals></device>"#;

#[test]
fn e2e_project_file_import_restores_target_watch_and_inspector_paths() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(".probex-project.json");
    std::fs::write(dir.path().join("app.bin"), b"image").unwrap();
    let svd = dir.path().join("chip.svd");
    std::fs::write(&svd, SAMPLE_SVD).unwrap();
    let json = serde_json::json!({
        "schema_version":1, "target":hpm_selection(),
        "programmer":{"image":"app.bin","base_address":"0x80001000"},
        "gdb":{"svd":"chip.svd","port":3339},
        "direct_watch":{"hz":125,"method":"firmware"},
    });
    std::fs::write(&file, json.to_string()).unwrap();
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    frame(
        &mut app,
        &ctx,
        egui::RawInput {
            dropped_files: vec![egui::DroppedFile {
                path: Some(file),
                ..Default::default()
            }],
            ..Default::default()
        },
        [1280., 800.],
    );
    await_frame(&mut app, &ctx, |app| {
        app.inspector.test_register_is_loaded("GPIO.STATUS")
    });
    assert_eq!(app.prefs.shared_target.as_ref(), Some(&hpm_selection()));
    assert_eq!(Path::new(&app.svd), svd.canonicalize().unwrap());
    assert_eq!(app.gdb_port, 3339);
    assert!(serde_json::to_value(app.watch_workspace()).unwrap()["hz"] == 125);
}

#[test]
fn e2e_watch_file_triggers_debounced_notification_without_blocking_ui() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.bin");
    std::fs::write(&path, b"old").unwrap();
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    app.hpm_image = path.display().to_string();
    app.file_watch.enable(path.clone());
    let initial = Instant::now() + Duration::from_millis(850);
    await_frame(&mut app, &ctx, |_| Instant::now() >= initial);
    for bytes in [b"n".as_slice(), b"ne", b"new file"] {
        std::fs::write(&path, bytes).unwrap();
        run_events(&mut app, &ctx, Vec::new());
        assert!(app.file_watch.update_delta().is_none());
        thread::park_timeout(Duration::from_millis(45));
    }
    await_frame(&mut app, &ctx, |app| {
        app.file_watch.update_delta().is_some()
    });
    assert_eq!(app.file_watch.update_delta(), Some(5));
    assert!(app.transfer.is_none());
}

#[test]
fn e2e_svd_inspector_decodes_fields_and_blocks_readonly_writes() {
    use probex_symbols::svd::SvdDevice;
    let dir = tempfile::tempdir().unwrap();
    let svd = dir.path().join("sample.svd");
    std::fs::write(&svd, SAMPLE_SVD).unwrap();
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    frame(
        &mut app,
        &ctx,
        egui::RawInput {
            dropped_files: vec![egui::DroppedFile {
                path: Some(svd),
                ..Default::default()
            }],
            ..Default::default()
        },
        [1280., 800.],
    );
    await_frame(&mut app, &ctx, |app| {
        app.inspector.test_register_is_loaded("GPIO.STATUS")
    });
    assert!(app.page == Page::Inspector);
    let device = SvdDevice::parse(SAMPLE_SVD).unwrap();
    let reg = device.resolve_register("GPIO.STATUS").unwrap();
    assert_eq!(device.decode_value(&reg, 3)[0].raw, 3);
    assert!(device
        .apply_field_writes(&reg, 3, &[("ID".into(), 0)])
        .is_err());
}

#[test]
fn gdb_summary_matches_the_selected_inspector_file_and_clears_on_failed_reload() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gpio.svd");
    std::fs::write(&path, SAMPLE_SVD).unwrap();
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    app.load_inspector_svd(path.clone());
    await_frame(&mut app, &ctx, |app| {
        app.inspector.svd_summary(&app.svd).is_some()
    });
    assert!(app
        .inspector
        .svd_summary(&app.svd)
        .unwrap()
        .contains("GPIO"));
    app.svd = "another.svd".into();
    assert!(app.inspector.svd_summary(&app.svd).is_none());
    std::fs::write(&path, "invalid").unwrap();
    app.load_inspector_svd(path);
    assert!(app.inspector.svd_summary(&app.svd).is_none());
    await_frame(&mut app, &ctx, |app| app.error.is_some());
    assert!(!app.inspector.test_register_is_loaded("GPIO.STATUS"));
    assert!(app.inspector.svd_summary(&app.svd).is_none());
}

#[test]
fn rapid_svd_reselection_and_target_change_cannot_install_stale_registers() {
    use super::async_ops::Operation;
    let dir = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    let path = dir.path().join("latest.svd");
    std::fs::write(&path, SAMPLE_SVD).unwrap();
    // Start all three selections before the UI consumes the first result.
    app.load_inspector_svd(dir.path().join("missing1.svd"));
    app.load_inspector_svd(dir.path().join("missing2.svd"));
    app.load_inspector_svd(path.clone());
    await_frame(&mut app, &ctx, |app| {
        !app.async_ops.in_flight(Operation::InspectorSvd)
    });
    assert!(app.inspector.test_register_is_loaded("GPIO.STATUS"));
    assert!(app.error.is_none());
    app.load_inspector_svd(path);
    app.sync_target_selection(Some(hpm_selection())).unwrap();
    await_frame(&mut app, &ctx, |app| {
        !app.async_ops.in_flight(Operation::InspectorSvd)
    });
    assert!(!app.inspector.test_register_is_loaded("GPIO.STATUS"));
}

#[test]
fn e2e_riscv_direct_watch_captures_and_measures_with_dual_cursors() {
    use probex_core::{RegionFrame, RegionSet};
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    let transport = TransportType::Cjtag2WireOscan1;
    let runtime = RuntimeClient::with_responder(move |request, _| match request {
        IpcRequest::Attach {
            target: 1, config, ..
        } if config.transport.0 == transport => IpcResponse::Opened {
            opened: probex_proto::SessionOpened {
                wch: None,
                session: probex_proto::SessionId(10),
                transport,
                clock_hz: 1_000_000,
            },
        },
        IpcRequest::DaemonRpc { operation, .. } if operation == "sample_regions" => {
            IpcResponse::Json {
                value: serde_json::to_value(vec![RegionFrame {
                    sequence: 1,
                    next_sample: 2,
                    probe_cpu_hz: 1000,
                    region_count: 1,
                    late: false,
                    sample_bytes: 4,
                    sets: vec![
                        RegionSet {
                            cycles: 1,
                            bytes: 2u32.to_le_bytes().to_vec(),
                        },
                        RegionSet {
                            cycles: 11,
                            bytes: 7u32.to_le_bytes().to_vec(),
                        },
                    ],
                }])
                .unwrap(),
            }
        }
        IpcRequest::Detach { .. } => IpcResponse::Ok,
        _ => panic!("Unexpected simulated RISC-V capture request"),
    });
    app.page = Page::View;
    app.direct_watch.show_local = true;
    pages::live_view_setup::test_riscv_capture(&mut app, runtime);
    let mut render = |events| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280., 1400.),
            )),
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| app.update_frame(ctx))
            .shapes
            .into_iter()
            .filter_map(|shape| {
                if let egui::Shape::Text(text) = shape.shape {
                    let center = text.pos + text.galley.size() * 0.5;
                    return Some((text.galley.text().to_owned(), center));
                }
                None
            })
            .collect::<Vec<_>>()
    };
    render(vec![]);
    let labels = render(vec![]);
    let label = |name: &str| {
        labels
            .iter()
            .find(|(s, _)| s == name)
            .unwrap_or_else(|| panic!("Missing {name} in {labels:?}"))
            .1
    };
    let toggle = label("Cursors");
    let first = label("0 ms");
    let last = label("10 ms");
    let mut click = |pos, button| {
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        render(vec![egui::Event::PointerMoved(pos), pointer(true)]);
        render(vec![pointer(false)])
    };
    click(toggle, egui::PointerButton::Primary);
    let at = |fraction| egui::pos2(first.x + fraction * (last.x - first.x), first.y - 50.);
    click(at(0.25), egui::PointerButton::Primary);
    let labels = click(at(0.75), egui::PointerButton::Secondary);
    let reading = |prefix: &str| {
        labels
            .iter()
            .find_map(|(s, _)| s.strip_prefix(prefix))
            .unwrap_or_else(|| panic!("Missing {prefix} in {labels:?}"))
    };
    let dt: f64 = reading("Δt ").trim_end_matches(" ms").parse().unwrap();
    let frequency: f64 = reading("f ").trim_end_matches(" Hz").parse().unwrap();
    let values = reading("sample · A ");
    let (_, delta) = values.rsplit_once("Δy ").unwrap();
    assert!((dt - 5.).abs() < 0.02 && (frequency - 200.).abs() < 1.);
    assert!((delta.parse::<f64>().unwrap() - 2.5).abs() < 0.02);
}

#[test]
fn e2e_programmer_workbench_auto_inspects_image_and_renders_memory_map() {
    let dir = tempfile::tempdir().unwrap();
    let hex_path = dir.path().join("hpm_app.hex");
    // Two segments at 0x80000000 (4 B) and 0x80000100 (4 B)
    let hex = ":0200000480007A\n:040000001122334452\n:04010000AABBCCDDED\n:00000001FF\n";
    std::fs::write(&hex_path, hex).unwrap();

    let ctx = fixtures::test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    let probe = fixtures::full_probe_info();
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.hardware = Some(fixtures::full_hardware());
    app.sync_target_selection(Some(hpm_selection())).unwrap();
    app.page = Page::Programmer;
    app.hpm_image = hex_path.display().to_string();

    await_frame(&mut app, &ctx, |app| app.workbench.inspected().is_some());
    let inspected = app.workbench.inspected().unwrap();
    assert_eq!(inspected.segments.len(), 2);
    assert_eq!(inspected.total_bytes, 8);
    let crc_tag = format!("CRC32 {:08X}", inspected.crc32);

    for size in [[1220., 790.], [936., 476.]] {
        let shapes = fixtures::render_settled(&mut app, &ctx, size);
        let overflows = fixtures::collect_overflows(&shapes, size[0]);
        assert!(
            overflows.is_empty(),
            "HPM Programmer workbench overflow at {size:?}:\n{}",
            overflows.join("\n")
        );
        let texts = fixtures::text_shapes(&shapes);
        assert!(
            texts.iter().any(|(s, _, _)| s.contains(&crc_tag)),
            "Missing {crc_tag} badge in HPM Programmer workbench at {size:?}"
        );
    }

    // Also verify Cortex-M mode with a .bin image
    let bin_path = dir.path().join("cortex_app.bin");
    std::fs::write(&bin_path, [0xAAu8; 512]).unwrap();
    let cortex = {
        let catalog = app.cortex.catalog.as_ref().unwrap();
        let device = catalog
            .devices
            .iter()
            .find(|d| probex_cortex::catalog::is_cortex_m(&d.core) && !d.banks.is_empty())
            .unwrap();
        serde_json::from_value::<Selection>(serde_json::json!({
            "vendor": device.vendor,
            "label": device.name,
            "board": false,
            "arm": true
        }))
        .unwrap()
    };
    app.sync_target_selection(Some(cortex)).unwrap();
    await_frame(&mut app, &ctx, |app| !app.loader_pending);
    app.cortex.firmware = bin_path.display().to_string();
    await_frame(&mut app, &ctx, |app| {
        app.workbench
            .inspected()
            .is_some_and(|info| info.total_bytes == 512)
    });
    for size in [[1220., 790.], [936., 476.]] {
        let shapes = fixtures::render_settled(&mut app, &ctx, size);
        let overflows = fixtures::collect_overflows(&shapes, size[0]);
        assert!(
            overflows.is_empty(),
            "Cortex Programmer workbench overflow at {size:?}:\n{}",
            overflows.join("\n")
        );
    }
}

fn x315_app(ctx: &egui::Context) -> App {
    let mut app = mock_app(ctx);
    await_frame(&mut app, ctx, |app| !app.pending);
    let device = app
        .cortex
        .catalog
        .as_ref()
        .unwrap()
        .devices
        .iter()
        .position(|part| part.name.starts_with("CH32X315"))
        .unwrap();
    app.gdb_target.select_device(device);
    let selection = app.gdb_target.selection().unwrap();
    app.sync_target_selection(Some(selection)).unwrap();
    assert_eq!(app.gdb_board().as_deref(), Some("ch32x315"));
    app
}

#[test]
fn wch_clock_selection_reaches_gdb_and_inspector() {
    let ctx = fixtures::test_ctx();
    let mut app = x315_app(&ctx);
    app.hardware = Some(fixtures::full_hardware());
    for wire in [TransportType::WchSdi, TransportType::WchRvswd] {
        let link = Link::Riscv(wire);
        app.gdb_link = Some(link);
        for hz in [0, 8_000_000] {
            app.gdb_hz = hz;
            assert_eq!(app.gdb_connection(), Some((link, hz)));
        }
        app.gdb_hz = 7_500_000;
        assert_eq!(app.gdb_connection(), None);
    }
}

pub(crate) fn plus_wch_hil(mut runtime: RuntimeClient) {
    let probe = std::env::var("PROBEX_PLUS_HANDLE").expect("explicit BUS:ADDR required");
    assert!(runtime
        .list_probes()
        .unwrap()
        .iter()
        .any(|p| p.id == probe && p.product.as_deref() == Some("ProbeX PLUS")));
    let ctx = fixtures::test_ctx();
    let mut app = x315_app(&ctx);
    let hardware = inspect(&runtime, &probe).unwrap();
    assert_eq!(hardware.support.transport_clocks(5).len(), 22);
    assert_eq!(hardware.support.transport_clocks(6).len(), 27);
    app.hardware = Some(hardware);
    for (wire, expected) in [
        (TransportType::WchSdi, 8_000_000),
        (TransportType::WchRvswd, 30_000_000),
        (TransportType::WchSdi, 8_000_000),
    ] {
        app.gdb_link = Some(Link::Riscv(wire));
        app.gdb_hz = 0;
        let (link, hz) = app.gdb_connection().unwrap();
        let session = runtime
            .open_target_checked(
                &probe,
                link.target_link(0, 0, 0),
                hz,
                Some(probex_proto::WchTarget::CH32X315),
            )
            .unwrap();
        let actual = session.clock_hz();
        let wch = session.wch_link().unwrap();
        session.finish().unwrap();
        println!("{} {actual} Hz · {wch}", link.label());
        assert_eq!(actual, expected);
        assert_eq!(wch.chip_id, Some(0x3150_0010));
    }
}

#[test]
fn psoc6_kit_offers_the_builtin_gdb_loader_on_both_debug_cores() {
    let mut app = mock_app(&egui::Context::default());
    let kit = probex_cortex::development_boards::supported()
        .iter()
        .find(|board| board.name == "CY8CKIT-062S2-43012")
        .unwrap();
    let catalog = app.cortex.catalog.as_ref().unwrap();
    for ap in [1, 2] {
        let index = catalog
            .devices
            .iter()
            .position(|d| kit.matches(d) && d.ap == ap && d.banks.iter().any(|b| b.is_psoc6()))
            .unwrap();
        app.gdb_target.select_board_device(kit, index);
        assert_eq!(app.gdb_device().unwrap().1.ap, ap);
        assert!(app.gdb_flash_choices(Link::ArmSwd) == [GdbFlashChoice::Flm(0)]);
    }
}

#[test]
fn reimporting_a_board_pack_updates_programmer_and_gdb_together() {
    let ctx = egui::Context::default();
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("desktop.json");
    let mut app = mock_app_with_settings(&ctx, Some(settings.clone()));
    await_frame(&mut app, &ctx, |a| a.can_select_target());
    let catalog = Catalog::bundled_shared();
    let d = catalog
        .devices
        .iter()
        .find(|d| d.name == "MKE14Z128VLH7" && d.banks.len() == 2)
        .unwrap();
    let manifest = dir.path().join("pack.json");
    std::fs::write(
        &manifest,
        r#"{"id":"test","version":"1.0","vendor":"NXP","boards":"boards.json"}"#,
    )
    .unwrap();
    let selection: Selection = serde_json::from_value(serde_json::json!({
        "vendor": d.vendor, "label": format!("Test Board · {}", device_label(d)),
        "arm": true, "board": true, "core_ap": [d.core, d.ap]
    }))
    .unwrap();
    for bank in [0, 1] {
        let boards = serde_json::json!([{
            "id": "test", "name": "Test Board", "vendor": d.vendor, "part_refs": [d.name],
            "boot_bases": [d.banks[bank].start]
        }]);
        std::fs::write(dir.path().join("boards.json"), boards.to_string()).unwrap();
        app.load_cortex_pack(&manifest, None);
        await_frame(&mut app, &ctx, |a| {
            !a.async_ops.in_flight(async_ops::Operation::PackImport)
        });
        assert!(app.error.is_none(), "{:?}", app.error);
        if bank == 0 {
            app.sync_target_selection(Some(selection.clone())).unwrap();
        }
        await_frame(&mut app, &ctx, |a| !a.loader_pending);
        assert!(app.cortex.loader.is_some(), "{:?}", app.error);
        assert_eq!(app.cortex.bank, bank);
        assert!(app.gdb_flash_choices(Link::ArmSwd) == [GdbFlashChoice::Flm(bank)]);
        assert_eq!(app.prefs.device_packs.len(), 1);
    }
    std::fs::write(dir.path().join("boards.json"), "[]").unwrap();
    app.load_cortex_pack(&manifest, None);
    await_frame(&mut app, &ctx, |a| {
        !a.async_ops.in_flight(async_ops::Operation::PackImport)
    });
    assert!(app.program_target.target().is_none());
    assert!(app.gdb_target.target().is_none());
    assert!(app.cortex.loader.is_none() && app.cortex.pack_board.is_none());
    app.prefs_writer.finish();
    let saved: Preferences = serde_json::from_slice(&std::fs::read(settings).unwrap()).unwrap();
    assert_eq!(saved.device_packs, app.prefs.device_packs);
}

#[test]
fn dfp_browser_filters_devices_without_changing_the_programming_target() {
    let ctx = fixtures::test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.sync_target_selection(None).unwrap();
    app.page = Page::DfpPacks;
    app.dfp_inspector.query = "no-such-device".into();
    let shapes = fixtures::render_settled(&mut app, &ctx, [1180., 760.]);
    assert!(fixtures::text_shapes(&shapes)
        .iter()
        .any(|(s, _, _)| s == "No devices match the current filter."));
    app.dfp_inspector.query = "stm32".into();
    app.dfp_inspector.selected = usize::MAX;
    fixtures::render_settled(&mut app, &ctx, [1180., 760.]);
    let device = &app.cortex.catalog.as_ref().unwrap().devices[app.dfp_inspector.selected];
    assert!(
        device.name.to_ascii_lowercase().contains("stm32")
            || device.family.to_ascii_lowercase().contains("stm32")
    );
    assert!(app.program_target.target().is_none());
}
