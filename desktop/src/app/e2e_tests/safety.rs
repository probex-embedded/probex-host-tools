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
