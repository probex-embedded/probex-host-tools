// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use crate::app::async_ops::Operation;

#[test]
fn erase_confirmation_cannot_follow_a_dropped_or_in_flight_project() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(".probex-project.json");
    let next = hpm_board("hpm5300evk");
    std::fs::write(
        &path,
        serde_json::json!({
            "schema_version":1,"target":next,"programmer":{"base_address":"0x80001000"}
        })
        .to_string(),
    )
    .unwrap();
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.sync_target_selection(Some(hpm_selection())).unwrap();
    app.selected = "mock".into();
    app.page = Page::Programmer;
    app.request_bank_erase();
    frame(
        &mut app,
        &ctx,
        egui::RawInput {
            dropped_files: vec![egui::DroppedFile {
                path: Some(path.clone()),
                ..Default::default()
            }],
            ..Default::default()
        },
        [1280., 800.],
    );
    assert!(!app.async_ops.in_flight(Operation::ProjectOpen));
    assert!(app.target_actions.has_confirmation());
    app.target_actions.invalidate_confirmation();

    // Finish reading the project after the confirmation has appeared.
    app.load_project(path.clone());
    app.request_bank_erase();
    await_frame(&mut app, &ctx, |app| {
        !app.async_ops.in_flight(Operation::ProjectOpen)
    });
    assert_eq!(app.program_target.selection(), Some(hpm_selection()));
    assert!(app.error.is_some());
    app.target_actions.invalidate_confirmation();
    app.load_project(path);
    await_frame(&mut app, &ctx, |app| {
        !app.async_ops.in_flight(Operation::ProjectOpen)
    });
    assert_eq!(app.program_target.selection(), Some(next));
    assert_eq!(app.hpm_address, "0x80001000");
    assert!(!app.target_actions.has_confirmation());
}

#[test]
fn probe_bank_and_target_changes_cancel_pending_erase() {
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.selected = "mock".into();
    app.request_bank_erase();
    app.cortex.bank += 1;
    run_events(&mut app, &ctx, vec![]);
    assert!(!app.target_actions.has_confirmation());
    app.request_bank_erase();
    app.sync_target_selection(Some(hpm_selection())).unwrap();
    assert!(!app.target_actions.has_confirmation());
    app.request_bank_erase();
    app.select_probe(String::new());
    assert!(!app.target_actions.has_confirmation());
}

#[test]
fn escape_dismisses_only_finished_transfers() {
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    let escape = || vec![key(egui::Key::Escape, egui::Modifiers::NONE)];
    for outcome in [Ok(()), Err("failed".to_string())] {
        app.transfer = Some(Transfer {
            running: true,
            ..Default::default()
        });
        run_events(&mut app, &ctx, vec![]);
        run_events(&mut app, &ctx, escape());
        assert!(!app.window_close_allowed());
        app.complete_transfer(outcome);
        run_events(&mut app, &ctx, escape());
        assert!(app.transfer.is_none());
    }
}

#[test]
fn worker_unwind_releases_operation_and_dispatches_latest_file() {
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    let op = Operation::InspectorSvd;
    let panic_worker = || -> Result<(), String> { panic!("injected failure") };
    assert!(app.run_async(op, panic_worker, |app, result| app.error = result.err()));
    await_frame(&mut app, &ctx, |app| !app.async_ops.in_flight(op));
    assert!(app.error.as_deref().unwrap().contains("injected failure"));
    app.read_latest(op, panic_worker, |_, _| panic!("stale callback"));
    let (tx, rx) = mpsc::channel();
    app.read_latest(
        op,
        || Ok("recovered"),
        move |_, result| tx.send(result.unwrap()).unwrap(),
    );
    await_frame(&mut app, &ctx, |app| !app.async_ops.in_flight(op));
    assert_eq!(rx.try_recv().unwrap(), "recovered");
}

#[test]
fn switching_from_sequence_back_to_flm_reloads_the_bank_and_invalidates_erase() {
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    // Model an imported pack offering both methods, using a real bundled FLM.
    let catalog = Arc::make_mut(app.cortex.catalog.as_mut().unwrap());
    let device = catalog
        .devices
        .iter()
        .position(|d| {
            d.banks
                .first()
                .is_some_and(|b| b.board_profile.is_none() && catalog.loader(b).is_ok())
        })
        .unwrap();
    catalog.devices[device].dfp_flash = vec![probex_cortex::catalog::DfpFlashRegion {
        ownership: Default::default(),
        name: "Test sequence".into(),
        region: Range::new(0x1000, 4096).unwrap(),
        page_size: 256,
        blank_value: 255,
        filler: 255,
        program_timeout_ms: 100,
        erase_timeout_ms: 100,
        blocks: vec![],
    }];
    app.select_cortex_device(device, Some(0)).unwrap();
    await_frame(&mut app, &ctx, |app| !app.loader_pending);
    assert!(app.cortex.loader.is_some(), "{:?}", app.error);
    app.request_bank_erase();
    app.select_flash_method(Some(0));
    assert!(app.cortex.sequence_flash().is_some());
    assert!(app.cortex.loader.is_none());
    assert!(!app.target_actions.has_confirmation());
    app.request_bank_erase();
    app.select_flash_method(None);
    assert!(!app.target_actions.has_confirmation());
    assert!(app.loader_pending);
    await_frame(&mut app, &ctx, |app| !app.loader_pending);
    assert!(app.cortex.sequence_flash().is_none());
    assert!(app.cortex.loader.is_some(), "{:?}", app.error);
}

#[test]
fn retained_flash_owner_allows_next_clock_and_local_image_check_not_target_io() {
    use super::fixtures::{full_hardware, text_shapes};
    let ctx = egui::Context::default();
    let mut app = mock_app(&ctx);
    app.prefs.language = Language::English;
    app.sync_target_selection(Some(hpm_selection())).unwrap();
    app.selected = "mock held probe".into();
    app.hardware = Some(full_hardware());
    app.pending = false;
    app.hpm_clock = 1_000_000;
    let fixture = tempfile::NamedTempFile::with_suffix(".bin").unwrap();
    std::fs::write(fixture.path(), [0x5A; 64]).unwrap();
    app.hpm_image = fixture.path().display().to_string();
    app.hpm_address = "0x80000000".into();
    app.flash_owners.1 = Some((
        app.selected.clone(),
        probex_proto::LoaderLoanStatus {
            owner_hart: 0,
            borrowed_base: 0,
            borrowed_length: 4096,
            backup_session_only: true,
            failure_phase: Some(probex_proto::LoaderLoanPhase::RamRestore),
            last_observed_target_may_be_running: Some(false),
        },
    ));
    assert!(app.can_edit_programmer() && app.can_validate_program_image());
    assert!(app.transfer_busy() && !app.can_program_image());
    let draw = |app: &mut App, events| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1300., 900.),
            )),
            events,
            ..Default::default()
        };
        text_shapes(
            &ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    app.hpm(ui, None);
                });
            })
            .shapes,
        )
    };
    let button = |pos, pressed| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ]
    };
    let find = |shapes: &[(String, egui::Rect, egui::Rect)], label: &str| {
        shapes
            .iter()
            .find(|(s, _, _)| s == label)
            .unwrap_or_else(|| panic!("missing {label}: {shapes:?}"))
            .1
            .center()
    };
    draw(&mut app, vec![]);
    let frame = draw(&mut app, vec![]);
    let open = find(&frame, "1 MHz");
    draw(&mut app, button(open, true));
    draw(&mut app, button(open, false));
    let menu = draw(&mut app, vec![]);
    let next = find(&menu, "30 MHz");
    draw(&mut app, button(next, true));
    draw(&mut app, button(next, false));
    assert_eq!(app.hpm_clock, 30_000_000);
    // The stored session remains bound to the original hart. No new target task can begin.
    assert_eq!(app.selected_flash_loan().unwrap().owner_hart, 0);
    assert!(app
        .begin_probe_task(
            crate::task_manager::TaskKind::HpmFlash,
            "must not run",
            true
        )
        .is_none());
    assert!(!app.can_program_image() && !app.mission.tasks.is_probe_busy(&app.selected));
    app.validate_program_image();
    let deadline = Instant::now() + Duration::from_secs(3);
    while app.async_ops.in_flight(Operation::ValidateImage) {
        app.poll();
        assert!(Instant::now() < deadline, "local check timed out");
        thread::yield_now();
    }
    let checked = draw(&mut app, vec![]);
    assert!(checked.iter().any(|(s, _, _)| s == "Valid"), "{checked:?}");
}

#[test]
fn fault_inspector_adapts_to_selected_target_architecture() {
    let ctx = fixtures::test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.page = Page::Inspector;
    app.inspector
        .test_show_faults(crate::fault_decode::FaultSnapshot::CortexM(
            crate::fault_decode::CortexMFaults::default(),
        ));

    let labels = |app: &mut App| -> Vec<String> {
        let shapes = fixtures::render_settled(app, &ctx, [1180., 760.]);
        fixtures::text_shapes(&shapes)
            .into_iter()
            .map(|(text, _, _)| text)
            .collect()
    };

    // 1. No target selected: offline mode offers both architectures.
    app.sync_target_selection(None).unwrap();
    let offline = labels(&mut app);
    assert!(offline.iter().any(|s| s == "Arm Cortex-M (SCB)"));
    assert!(offline.iter().any(|s| s == "RISC-V (CSR)"));

    // 2. Arm Cortex-M target selected: only Cortex-M (SCB) is shown.
    let cortex_idx = app
        .cortex
        .catalog
        .as_ref()
        .unwrap()
        .devices
        .iter()
        .position(|part| part.name.starts_with("STM32"))
        .unwrap();
    app.gdb_target.select_device(cortex_idx);
    let sel = app.gdb_target.selection().unwrap();
    app.sync_target_selection(Some(sel)).unwrap();
    let arm_labels = labels(&mut app);
    assert!(arm_labels.iter().any(|s| s == "Arm Cortex-M (SCB)"));
    assert!(arm_labels.iter().any(|s| s == "CFSR"));
    assert!(!arm_labels.iter().any(|s| s == "RISC-V (CSR)"));
    assert!(!arm_labels.iter().any(|s| s == "mcause"));

    // 3. RISC-V target selected: only RISC-V (CSR) is shown.
    let riscv_idx = app
        .cortex
        .catalog
        .as_ref()
        .unwrap()
        .devices
        .iter()
        .position(|part| part.name.starts_with("CH32X315"))
        .unwrap();
    app.gdb_target.select_device(riscv_idx);
    let sel = app.gdb_target.selection().unwrap();
    app.sync_target_selection(Some(sel)).unwrap();
    let rv_labels = labels(&mut app);
    assert!(rv_labels.iter().any(|s| s == "RISC-V (CSR)"));
    assert!(rv_labels.iter().any(|s| s == "mcause"));
    assert!(!rv_labels.iter().any(|s| s == "Arm Cortex-M (SCB)"));
    assert!(!rv_labels.iter().any(|s| s == "CFSR"));
}
