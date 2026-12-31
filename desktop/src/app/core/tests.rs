// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use crate::daemon_control::DaemonSession;
use crate::{app::async_ops::Operation, task_manager::TaskKind};
use probex_proto::{BrokerEvent, ProbeEpoch, ProbeKey};
use probex_runtime::RuntimeClient;
use std::sync::Mutex;

fn build_app(ctx: &egui::Context, runtime: RuntimeClient) -> App {
    App::with_daemon(
        ctx,
        Preferences::default(),
        DaemonSession::for_test(runtime),
        None,
    )
}

fn empty_usb() -> RuntimeClient {
    RuntimeClient::with_responder(|_, _| IpcResponse::Probes { probes: vec![] })
}

fn wait_for_discovery(app: &mut App) {
    let timeout = Instant::now() + Duration::from_secs(2);
    while app.discovery_task.is_some() {
        app.poll();
        assert!(Instant::now() < timeout, "discovery did not finish");
        thread::park_timeout(Duration::from_millis(2));
    }
}

fn hardware() -> Hardware {
    Hardware {
        version: "test".into(),
        build: None,
        native_debug: None,
        electrical: None,
        voltage: None,
        led_brightness: None,
        led_state: None,
        spi: None,
        tunnels: vec![],
        status: None,
        support: JtagFrequencySupport {
            maximum_hz: 1_000_000,
            frequency_bitmap: None,
            supports_sub_1mhz: false,
            frequencies_hz: vec![1_000_000],
            cjtag_frequencies_hz: vec![],
            arm_swd: None,
            arm_jtag: None,
            wch_sdi: None,
            wch_rvswd: None,
            arm_memap_dmi: None,
            available_transports: vec![1],
        },
    }
}

#[test]
fn slow_usb_inventory_does_not_block_ui_polling() {
    let (ready, waiting) = mpsc::channel();
    let (resume, release) = mpsc::channel();
    let release = Mutex::new(release);
    let runtime = RuntimeClient::with_responder(move |request, _| {
        assert!(matches!(request, IpcRequest::ListProbes));
        ready.send(()).unwrap();
        release
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_millis(1500))
            .unwrap();
        IpcResponse::Probes { probes: vec![] }
    });
    let ctx = egui::Context::default();
    let mut app = build_app(&ctx, runtime);
    waiting.recv_timeout(Duration::from_secs(1)).unwrap();
    let started = Instant::now();
    for _ in 0..5 {
        app.poll();
        assert!(app.discovery_task.is_some());
    }
    let elapsed = started.elapsed();
    resume.send(()).unwrap();
    wait_for_discovery(&mut app);
    assert!(
        elapsed < Duration::from_millis(60),
        "UI poll took {elapsed:?}"
    );
}

#[test]
fn disconnected_probe_clears_hardware_and_schedules_discovery() {
    let mut app = build_app(&egui::Context::default(), empty_usb());
    wait_for_discovery(&mut app);
    app.selected = "001:009".into();
    app.devices.push(ProbeInfo {
        id: app.selected.clone(),
        label: "ProbeX test".into(),
        vendor_id: 0x34b7,
        product_id: 0x8003,
        bus_id: "001".into(),
        address: 9,
        port_path: vec![6],
        speed: None,
        manufacturer: None,
        product: None,
        serial_number: Some("PX-TEST".into()),
    });
    app.hardware = Some(hardware());
    app.handle_broker_event(BrokerEvent::ProbeDisconnected {
        probe: ProbeKey::Serial("PX-TEST".into()),
        epoch: ProbeEpoch(2),
        at: 3,
    });
    assert!(app.hardware.is_none());
    assert!(app.selected.is_empty());
    assert!(app.rediscover_at.is_some());
    app.rediscover_at = Some(Instant::now());
    app.poll_usb_if_due(true);
    assert!(app.discovery_task.is_some());
}

#[test]
fn only_manual_usb_refresh_sets_pending_and_records_history() {
    let mut app = build_app(&egui::Context::default(), empty_usb());
    wait_for_discovery(&mut app);
    let history = app.mission.tasks.history().count();
    app.next_discovery = Instant::now();
    app.poll_usb_if_due(true);
    assert!(app.discovery_task.is_some());
    assert!(!app.pending && !app.manual_refresh_pending());
    wait_for_discovery(&mut app);
    assert!(!app.pending);
    assert_eq!(app.mission.tasks.history().count(), history);

    app.next_discovery = Instant::now();
    app.poll_usb_if_due(true);
    app.refresh(); // Promote the running scan instead of launching a second scan.
    assert!(app.pending && app.manual_refresh_pending());
    wait_for_discovery(&mut app);
    assert!(!app.pending);
    assert_eq!(app.mission.tasks.history().count(), history + 1);
}

#[test]
fn vtref_polling_does_not_start_a_foreground_task() {
    let mut app = build_app(&egui::Context::default(), empty_usb());
    wait_for_discovery(&mut app);
    app.page = Page::Debugger;
    app.selected = "probe".into();
    app.hardware = Some(Hardware {
        electrical: Some(probex_core::ElectricalCapabilities {
            version: 1,
            flags: 0,
            default_preset: 0,
            preset_mask: 0,
            supported_presets: vec![],
            min_vref_mv: 0,
            max_vref_mv: 5000,
            supports_measurement: true,
            supports_loss_detection: false,
            supports_status_read: true,
            supports_preset_config: false,
        }),
        ..hardware()
    });
    app.next_vtref = Instant::now();
    let history = app.mission.tasks.history().count();
    app.poll_vtref_if_due();
    assert!(app.async_ops.in_flight(Operation::VoltageRead));
    assert!(!app.mission.tasks.is_any_probe_busy());
    assert!(!app.pending);
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.async_ops.in_flight(Operation::VoltageRead) {
        app.poll();
        assert!(Instant::now() < deadline);
        thread::park_timeout(Duration::from_millis(2));
    }
    assert_eq!(app.mission.tasks.history().count(), history);
}

#[test]
fn switching_to_a_busy_probe_keeps_its_hardware_until_disconnect() {
    let mut app = build_app(&egui::Context::default(), empty_usb());
    wait_for_discovery(&mut app);
    for address in [9, 10] {
        app.devices.push(ProbeInfo {
            id: format!("001:{address:03}"),
            label: "ProbeX test".into(),
            vendor_id: 0x34b7,
            product_id: 0x8003,
            bus_id: "001".into(),
            address,
            port_path: vec![address],
            speed: None,
            manufacturer: None,
            product: None,
            serial_number: Some(format!("PX-{address}")),
        });
    }
    let a = app.devices[0].id.clone();
    let b = app.devices[1].id.clone();
    let tasks = [&a, &b].map(|id| {
        app.mission
            .tasks
            .begin_probe(id.as_str(), TaskKind::GdbServer, "GDB", true)
            .unwrap()
            .0
    });
    app.selected.clone_from(&a);
    app.hardware = Some(hardware());
    app.select_probe(b);
    assert!(app.hardware.is_none());
    app.select_probe(a.clone());
    assert!(app.hardware.is_some());
    assert!(app.inspection_task.is_none());
    app.probe_disappeared(&a);
    assert!(app.hardware.is_none());
    assert!(!app.hardware_cache.contains_key(&a));
    for id in tasks {
        app.finish_task(Some(id), Ok(()));
    }
}

#[test]
fn window_close_is_cancelled_until_the_transfer_finishes() {
    let ctx = egui::Context::default();
    let mut app = build_app(&ctx, empty_usb());
    for running in [true, false] {
        app.transfer = Some(Transfer {
            running,
            ..Default::default()
        });
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let output = ctx.run(input, |ctx| app.guard_window_close(ctx));
        assert_eq!(app.window_close_allowed(), !running);
        assert_eq!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .any(|cmd| matches!(cmd, egui::ViewportCommand::CancelClose)),
            running
        );
    }
}

#[test]
fn gdb_flash_elapsed_is_final_even_when_both_events_arrive_in_one_frame() {
    let mut app = build_app(&egui::Context::default(), empty_usb());
    app.gdb_task = Some(7);
    for end in ["flash-loader-done", "flash-loader-failed"] {
        for category in ["flash-loader-start", end] {
            app.tx
                .send(Message::Gdb(Event::Activity {
                    level: "info".into(),
                    category: category.into(),
                    message: category.into(),
                    hart: 0,
                }))
                .unwrap();
        }
        app.poll();
        let job = app.transfer.as_ref().unwrap();
        assert!(!job.running && job.elapsed.is_some());
        assert_eq!(
            job.outcome.as_ref().unwrap().is_ok(),
            end == "flash-loader-done"
        );
    }
}

#[test]
fn flash_cleanup_failure_keeps_last_sample_and_never_becomes_a_success() {
    use crate::shared::prefs::Language;
    use probex_core::FlashPhase;
    let mut app = build_app(&egui::Context::default(), empty_usb());
    wait_for_discovery(&mut app);
    app.transfer = Some(Transfer {
        running: true,
        ..Default::default()
    });
    report_flash_progress(&app.tx, FlashPhase::Verify, 256, 1024);
    report_flash_progress(&app.tx, FlashPhase::Cleanup, 0, 1024);
    app.tx
        .send(Message::ProgramDone(Err("RAM verification failed".into())))
        .unwrap();
    app.poll();
    let job = app.transfer.as_ref().unwrap();
    let outcome = job.outcome.as_ref().unwrap();
    assert!(matches!(outcome, Err(error) if error == "RAM verification failed"));
    assert!(!job.running);
    assert_eq!(job.step_label(Language::Chinese), "恢复目标 RAM 和寄存器");
    assert_eq!((job.done, job.total), (0, 0)); // no fake byte counter for cleanup
    assert_eq!(job.last_flash_work, Some(("Verify", 256, 1024)));
    let log = job.report(Language::English, outcome);
    assert!(log.contains("Verify 256/1024 (25%)") && log.contains("RAM verification failed"));
}

#[test]
fn hpm_rate_counts_image_bytes_once_across_segments_and_padded_sectors() {
    use probex_core::FlashPhase::*;
    let mut app = build_app(&egui::Context::default(), empty_usb());
    wait_for_discovery(&mut app);
    app.transfer = Some(Transfer::new(TransferKind::Programmer, 1, "Attach"));
    report_segment_progress(&app.tx, Program, 4096, 4096, 0, 512);
    report_segment_progress(&app.tx, Verify, 4096, 4096, 0, 512);
    report_segment_progress(&app.tx, Done, 512, 512, 0, 512);
    report_segment_progress(&app.tx, Done, 128, 128, 512, 128);
    app.poll();
    assert_eq!(app.transfer.as_ref().unwrap().bytes, Some(640));
}

#[test]
fn flash_cleanup_does_not_reuse_a_previous_segments_progress() {
    use probex_core::FlashPhase;
    let mut app = build_app(&egui::Context::default(), empty_usb());
    wait_for_discovery(&mut app);
    app.transfer = Some(Transfer {
        running: true,
        ..Default::default()
    });
    for (phase, done, total) in [
        (FlashPhase::Program, 512, 512),
        (FlashPhase::Cleanup, 0, 512),
        (FlashPhase::Done, 512, 512),
        (FlashPhase::LoaderSetup, 0, 128),
        (FlashPhase::Cleanup, 0, 128),
    ] {
        report_flash_progress(&app.tx, phase, done, total);
    }
    app.poll();
    let job = app.transfer.as_ref().unwrap();
    assert_eq!(job.step, "Cleanup");
    assert_eq!(job.last_flash_work, None);
    assert!(job.running && job.outcome.is_none());
}

#[test]
fn byte_progress_accumulates_only_for_its_transfer() {
    let mut app = build_app(&egui::Context::default(), empty_usb());
    app.transfer = Some(Transfer {
        task_id: Some(5),
        ..Default::default()
    });
    app.apply_progress(Some(5), programmer::Progress::TransferredBytes(128));
    app.apply_progress(Some(8), programmer::Progress::TransferredBytes(1000));
    app.apply_progress(Some(5), programmer::Progress::TransferredBytes(256));
    assert_eq!(app.transfer.as_ref().unwrap().bytes, Some(384));
}

#[test]
fn desktop_chrome_stays_within_the_height_budget_at_both_widths() {
    let ctx = egui::Context::default();
    let mut app = build_app(&ctx, empty_usb());
    app.page = Page::Programmer;
    for width in [1280., 760.] {
        for native in [true, false] {
            app.prefs.use_native_decorations = native;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 800.),
                    )),
                    ..Default::default()
                },
                |context| {
                    app.connection_header(context);
                    let spent = context.available_rect().top();
                    assert!(spent <= 48., "{width}px, native title={native}: {spent}px");
                },
            );
        }
    }
}
