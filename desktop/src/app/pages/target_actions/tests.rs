// SPDX-License-Identifier: BSD-3-Clause

use super::*;

#[test]
fn identify_cjtag_uses_only_raw_scan_and_releases_on_error() {
    use probex_proto::SessionId;
    use serde_json::json;
    let (sent, calls) = mpsc::channel();
    let runtime = RuntimeClient::with_responder(move |req, _| {
        sent.send(()).unwrap();
        match req {
            IpcRequest::AttachRaw {
                transport: TransportType::Cjtag2WireOscan1,
                clock_hz: 1_000_000,
                ..
            } => IpcResponse::Json {
                value: json!({
                    "session": 6, "clock_hz": 1_000_000,
                    "transport": TransportType::Cjtag2WireOscan1,
                    "jtag_info": { "major":1, "minor":4, "max_cycles":32768,
                    "capabilities":1, "jtag_freq_bitmap":[0,0,0,0], "cjtag_freq_bitmap":[0,0,0,0] }
                }),
            },
            IpcRequest::DaemonRpc { operation, payload } if operation == "jtag_scan_idcodes" => {
                assert_eq!(*payload, json!({"session":6,"max_devices":16}));
                IpcResponse::Error {
                    error: probex_proto::DaemonError::TransportLost {
                        message: "scan failed".into(),
                    },
                }
            }
            IpcRequest::Detach {
                session: SessionId(6),
                force: false,
            } => IpcResponse::Ok,
            other => panic!("{other:?}"),
        }
    });
    let (_, cancel) = crate::task_manager::ProbeTaskManager::default()
        .begin_probe("probe", TaskKind::TargetAction, "Identify", false)
        .unwrap();
    let (tx, _rx) = mpsc::channel();
    let work = Work {
        cancel: &cancel,
        tx: &tx,
        task: 1,
        language: Language::English,
    };
    let config = RiscvBackend {
        transport: TransportType::Cjtag2WireOscan1,
        clock: 1_000_000,
        hart: 0,
        flash: RiscvFlash::Xpi {
            board: String::new(),
            address: String::new(),
            parameters: None,
        },
    };
    let err =
        riscv_operation(&runtime, "probe", config, TargetAction::Identify, &work).unwrap_err();
    assert!(err.contains("scan failed"));
    assert_eq!(calls.try_iter().count(), 3);
}

#[test]
fn readback_stops_before_the_next_chunk_after_cancellation() {
    let (_, cancel) = crate::task_manager::ProbeTaskManager::default()
        .begin_probe("probe", TaskKind::TargetAction, "Readback", true)
        .unwrap();
    let (tx, _rx) = mpsc::channel();
    let work = Work {
        cancel: &cancel,
        tx: &tx,
        task: 1,
        language: Language::English,
    };
    let mut calls = 0;
    let folder = tempfile::tempdir().unwrap();
    let output = folder.path().join("readback.bin");
    std::fs::write(&output, b"previous readback").unwrap();
    let result = readback_to_file(&output, READ_BATCH * 2, &work, |_, size| {
        calls += 1;
        cancel.request_cancel();
        Ok(vec![0; size as usize])
    });
    assert!(result.is_err());
    assert_eq!(calls, 1);
    assert_eq!(std::fs::read(&output).unwrap(), b"previous readback");
}

#[test]
fn readback_streams_images_larger_than_one_mib() {
    let (_, cancel) = crate::task_manager::ProbeTaskManager::default()
        .begin_probe("probe", TaskKind::TargetAction, "Readback", true)
        .unwrap();
    let (tx, _rx) = mpsc::channel();
    let work = Work {
        cancel: &cancel,
        tx: &tx,
        task: 2,
        language: Language::English,
    };
    let length = 1024 * 1024 + READ_BATCH * 4;
    let folder = tempfile::tempdir().unwrap();
    let output = folder.path().join("large_readback.bin");
    let note = readback_to_file(&output, length, &work, |offset, size| {
        let marker = (offset / READ_BATCH) as u8;
        Ok(vec![marker; size as usize])
    })
    .unwrap();
    assert!(note.contains("Saved readback"));
    let written = std::fs::read(&output).unwrap();
    assert_eq!(written.len(), length as usize);
    assert_eq!(written[0], 0);
    assert_eq!(
        written[written.len() - 1],
        ((length / READ_BATCH) - 1) as u8
    );
}

#[test]
fn pending_loader_rejects_readback_and_erase_actions() {
    use crate::app::async_ops::Operation;

    let ctx = egui::Context::default();
    let mut app = crate::app::e2e_tests::mock_app(&ctx);
    let folder = tempfile::tempdir().unwrap();
    let output = folder.path().join("readback.bin");
    app.loader_pending = true;
    app.run_target_action(TargetAction::Readback(
        Range::new(0, 4).unwrap(),
        output.clone(),
    ));
    assert!(app
        .error
        .as_deref()
        .is_some_and(|error| error.contains("Flashloader")));
    assert!(!app.async_ops.in_flight(Operation::TargetAction));
    assert!(app.transfer.is_none());
    assert!(!output.exists());

    app.error = None;
    app.run_target_action(TargetAction::Erase(None));
    assert!(app
        .error
        .as_deref()
        .is_some_and(|error| error.contains("Flashloader")));
    assert!(!app.async_ops.in_flight(Operation::TargetAction));
    assert!(app.transfer.is_none());
}

#[test]
fn swd_only_stm32_targets_reject_jtag_and_reset_transport() {
    let catalog = Arc::new(Catalog::bundled());
    let index = catalog
        .devices
        .iter()
        .position(|device| device.name == "STM32WL43CCVx")
        .expect("STM32WL43CCVx in bundled catalog");
    let mut form = CortexForm {
        catalog: Some(catalog),
        jtag: true,
        ..Default::default()
    };
    form.select(index, None).unwrap();
    assert!(!form.jtag);
    assert!(!form.supports_jtag());

    form.jtag = true;
    let err = form.settings("probe".into()).err().unwrap();
    assert!(err.contains("SWD"));
}
