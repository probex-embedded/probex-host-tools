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
    let owner = crate::app::flash_owner::FlashOwners::default().scope(
        "probe".into(),
        None,
        Language::English,
    );
    let err = riscv_operation(
        &runtime,
        "probe",
        config,
        TargetAction::Identify,
        &work,
        &owner,
    )
    .unwrap_err();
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
    let result = stage_readback(&output, READ_BATCH * 2, &work, |_, size| {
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
    let file = stage_readback(&output, length, &work, |offset, size| {
        let marker = (offset / READ_BATCH) as u8;
        Ok(vec![marker; size as usize])
    })
    .unwrap();
    assert!(!output.exists());
    let note = save_readback(file, &output, &work).unwrap();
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

#[test]
fn readback_validation_clamps_to_bank_size_and_skips_hardware_on_error() {
    let catalog = Arc::new(Catalog::bundled());
    let (index, bank_index) = catalog
        .devices
        .iter()
        .enumerate()
        .find_map(|(di, device)| {
            device.banks.iter().enumerate().find_map(|(bi, bank)| {
                let size = bank.size?;
                let loader = catalog.loader(bank).ok()?;
                (!loader.external_flash && size < loader.flash.size).then_some((di, bi))
            })
        })
        .expect("bundled catalog device with bank smaller than shared FLM");
    let bank = &catalog.devices[index].banks[bank_index];
    let bank_size = bank.size.unwrap();
    let loader = catalog.loader(bank).unwrap();
    let mut form = CortexForm {
        catalog: Some(catalog.clone()),
        ..Default::default()
    };
    form.select(index, Some(bank_index)).unwrap();
    form.loader = Some(loader);
    // Clearing Work RAM must still allow internal-flash readback validation.
    form.ram_start.clear();
    form.ram_size.clear();

    assert!(validate_readback_range(&form, Range::new(bank.start, 4).unwrap()).is_ok());
    assert!(
        validate_readback_range(&form, Range::new(bank.start + bank_size, 4).unwrap()).is_err()
    );
    assert!(validate_readback_range(&form, Range::new(bank.start + 2, 4).unwrap()).is_err());

    // Fast path must reject invalid ranges before opening a target session.
    let runtime = RuntimeClient::with_responder(|_, _| {
        panic!("readback validation must fail before touching the probe runtime");
    });
    let (_, cancel) = crate::task_manager::ProbeTaskManager::default()
        .begin_probe("probe", TaskKind::TargetAction, "Readback", true)
        .unwrap();
    let (tx, _rx) = mpsc::channel();
    let work = Work {
        cancel: &cancel,
        tx: &tx,
        task: 3,
        language: Language::English,
    };
    let folder = tempfile::tempdir().unwrap();
    let output = folder.path().join("oob.bin");
    let err = cortex_operation(
        &runtime,
        "probe",
        &form,
        1_000_000,
        TargetAction::Readback(
            Range::new(bank.start + bank_size, 4).unwrap(),
            output.clone(),
        ),
        &work,
    )
    .unwrap_err();
    assert!(err.contains("within the selected flash region"), "{err}");
    assert!(!output.exists());
}

#[test]
fn psoc6_readback_uses_memory_ap_and_preserves_previous_file_on_detach_failure() {
    use serde_json::json;
    let catalog = Arc::new(Catalog::psoc6());
    let mut form = CortexForm {
        catalog: Some(catalog.clone()),
        ..Default::default()
    };
    let bank = form.select(1, Some(0)).unwrap().unwrap();
    form.loader = Some(catalog.loader(&bank).unwrap());
    assert_eq!(form.ap, 2);
    form.clock_hz = 500_000;
    form.stack = programmer::default_stack(form.loader.as_ref().unwrap(), bank.ram);
    let runtime = RuntimeClient::with_responder(|req, _| match req {
        IpcRequest::AttachArmSwd { .. } => IpcResponse::Json {
            value: json!({"session":9, "clock_hz":500000, "ack":1, "dpidr":1}),
        },
        IpcRequest::DaemonRpc { operation, payload } if operation == "arm_mem_read" => {
            assert_eq!(payload["ap"], 0);
            assert_eq!(payload["address"], 0x1000_0000);
            IpcResponse::Json {
                value: json!([1, 2, 3, 4]),
            }
        }
        IpcRequest::Detach { .. } => IpcResponse::Error {
            error: probex_proto::DaemonError::TransportLost {
                message: "detach failed".into(),
            },
        },
        IpcRequest::DaemonRpc { operation, .. } if operation == "arm_dfp_capabilities" => {
            IpcResponse::Json {
                value: serde_json::Value::Null,
            }
        }
        other => panic!("{other:?}"),
    });
    let (_, cancel) = crate::task_manager::ProbeTaskManager::default()
        .begin_probe("probe", TaskKind::TargetAction, "Readback", true)
        .unwrap();
    let (tx, _rx) = mpsc::channel();
    let work = Work {
        cancel: &cancel,
        tx: &tx,
        task: 4,
        language: Language::English,
    };
    let folder = tempfile::tempdir().unwrap();
    let output = folder.path().join("readback.bin");
    std::fs::write(&output, b"previous").unwrap();
    let outside = Range::new(bank.start + bank.size.unwrap(), 4).unwrap();
    let err = cortex_erase(&runtime, "probe", &form, Some(outside), &work).unwrap_err();
    assert!(err.contains("outside the selected Flash bank"), "{err}");
    let err = cortex_operation(
        &runtime,
        "probe",
        &form,
        500_000,
        TargetAction::Readback(Range::new(bank.start, 4).unwrap(), output.clone()),
        &work,
    )
    .unwrap_err();
    assert!(err.contains("detach failed"), "{err}");
    assert_eq!(std::fs::read(output).unwrap(), b"previous");
    assert_eq!(folder.path().read_dir().unwrap().count(), 1);
}
