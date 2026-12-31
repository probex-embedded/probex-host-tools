// SPDX-License-Identifier: BSD-3-Clause

use super::fixtures::{full_hardware, full_probe_info, render_settled, test_ctx, text_shapes};
use super::*;
use crate::task_manager::TaskKind;
use probex_proto::{SessionId, SessionOpened};
use probex_runtime::TargetLink;

const SESSION: SessionId = SessionId(8);
const JTAG: TransportType = TransportType::Jtag4Wire;
const VW553: u32 = 0x1030_7a6d;
const BSCAN: u32 = 0x7900_07a3;

fn desktop(ctx: &egui::Context) -> App {
    let mut app = mock_app(ctx);
    await_frame(&mut app, ctx, |app| !app.pending);
    app.prefs.language = Language::English;
    app.devices = vec![full_probe_info()];
    app.selected = app.devices[0].id.clone();
    app.next_discovery = Instant::now() + Duration::from_secs(60);
    app.next_vtref = app.next_discovery;
    let mut info = full_hardware();
    info.tunnels = vec![(1, 1, 32)];
    app.hardware = Some(info);
    app
}

fn scan(layout: u8, ids: [u32; 2]) -> IpcResponse {
    let mut data = vec![0x41, 0, 2, 10, layout, 0];
    data.extend(3u32.to_le_bytes());
    data.extend((if layout == 1 { 0x21u64 } else { 0x25 }).to_le_bytes());
    for id in ids {
        data.extend(id.to_le_bytes());
        if layout == 0 {
            data.extend([0, 2]);
        } else {
            let state = u8::from(id != BSCAN);
            data[5] += state;
            data.extend([5, state]);
        }
    }
    IpcResponse::Data { data }
}

fn selected() -> IpcResponse {
    let mut data = vec![1, 0, 1, 32, 1, 3];
    data.resize(13, 0);
    data.extend(VW553.to_le_bytes());
    data.resize(43, 0);
    IpcResponse::Data { data }
}

#[test]
fn selected_vw553_verifies_ambiguous_ir_before_discovery_and_releases_the_session() {
    let ctx = test_ctx();
    let mut app = desktop(&ctx);
    let device = app
        .cortex
        .catalog
        .as_ref()
        .unwrap()
        .devices
        .iter()
        .position(|d| d.name == "GD32VW553KIQ7")
        .unwrap();
    app.program_target.select_device(device);
    app.sync_target_selection(app.program_target.selection())
        .unwrap();
    assert!(!app.cortex.metadata_only());
    let flash = app.cortex.code_flash().unwrap();
    assert_eq!(flash.geometry(), (2 << 20, 4096, 4096));
    assert_eq!(app.cortex.address, "0x08000000");
    assert_eq!(app.active_flash_geometry().unwrap().end(), 0x0820_0000);
    assert_eq!(
        app.gdb_links(),
        [
            Link::Riscv(JTAG),
            Link::Riscv(TransportType::Cjtag2WireOscan1)
        ]
    );
    assert!(app.has_gdb_profile());
    let board = app.gdb_board().unwrap();
    assert_eq!(app.boards.riscv_code_flash(&board), Some(flash));
    app.page = Page::Programmer;
    let shapes = render_settled(&mut app, &ctx, [1220., 790.]);
    assert!(text_shapes(&shapes)
        .iter()
        .any(|(text, _, _)| text == "Scan RISC-V JTAG chain"));
    let (tx, rx) = mpsc::channel();
    app.runtime = RuntimeClient::with_responder(move |req, data| {
        tx.send(data.to_vec()).unwrap();
        match req {
            IpcRequest::Attach { config, .. }
                if config.defer_discovery && config.transport.0 == JTAG =>
            {
                IpcResponse::Opened {
                    opened: SessionOpened {
                        session: SESSION,
                        clock_hz: 1_000_000,
                        wch: None,
                        transport: JTAG,
                    },
                }
            }
            IpcRequest::TunnelExchange {
                session: SESSION,
                tunnel: 1,
                ..
            } => match data {
                [0x41] => scan(0, [VW553, BSCAN]),
                [0x41, 2, 5, 5] => scan(2, [VW553, BSCAN]),
                [1, 0, 2, 5, 5] => selected(),
                _ => panic!("{data:?}"),
            },
            IpcRequest::CompleteAttach { session: SESSION }
            | IpcRequest::Detach {
                session: SESSION,
                force: false,
            } => IpcResponse::Ok,
            _ => panic!("{req:?}"),
        }
    });
    let (task, cancel) = app
        .begin_probe_task(TaskKind::Inspector, "test", true)
        .unwrap();
    let runtime = app.jtag_runtime(&app.gdb_target, &cancel);
    let worker = thread::spawn(move || {
        runtime
            .open_target(
                "probe",
                TargetLink::Riscv {
                    transport: JTAG,
                    hart: 0,
                },
                1_000_000,
            )
            .map(drop)
    });
    await_frame(&mut app, &ctx, |app| {
        worker.is_finished() || !app.jtag_queries.is_empty()
    });
    assert!(app.jtag_queries.is_empty(), "expected automatic connection");
    worker.join().unwrap().unwrap();
    app.finish_task(Some(task), Ok(()));
    assert_eq!(
        rx.try_iter().collect::<Vec<_>>(),
        [
            vec![],
            vec![0x41],
            vec![0x41, 2, 5, 5],
            vec![1, 0, 2, 5, 5],
            vec![],
            vec![]
        ]
    );
}

#[test]
fn standalone_scan_shows_duplicate_dtms_and_cancels_without_selecting() {
    let ctx = test_ctx();
    let mut app = desktop(&ctx);
    let (tx, rx) = mpsc::channel();
    app.runtime = RuntimeClient::with_responder(move |req, data| match req {
        IpcRequest::AttachRaw {
            transport: JTAG,
            clock_hz: 1_000_000,
            ..
        } => IpcResponse::Json {
            value: serde_json::json!({
                "session":SESSION,"transport":JTAG,"clock_hz":1_000_000,
                "jtag_info":{"major":1,"minor":4,"max_cycles":32768,"capabilities":1,
                    "jtag_freq_bitmap":[0,0,0,0],"cjtag_freq_bitmap":[0,0,0,0]}
            }),
        },
        IpcRequest::TunnelExchange {
            session: SESSION,
            tunnel: 1,
            ..
        } if data == [0x41] => scan(1, [VW553, VW553]),
        IpcRequest::Detach {
            session: SESSION,
            force: false,
        } => {
            tx.send(()).unwrap();
            IpcResponse::Ok
        }
        _ => panic!("{req:?} {data:?}"),
    });
    app.start_jtag_scan();
    await_frame(&mut app, &ctx, |app| {
        !app.jtag_queries.is_empty() || app.jtag_result.is_some()
    });
    let shapes = render_settled(&mut app, &ctx, [1220., 790.]);
    for button in ["Use TAP 0", "Use TAP 1"] {
        assert!(
            text_shapes(&shapes)
                .iter()
                .any(|(text, _, _)| text == button),
            "{button} {:?}",
            app.jtag_result
        );
    }
    run_events(
        &mut app,
        &ctx,
        vec![key(egui::Key::Escape, Default::default())],
    );
    await_frame(&mut app, &ctx, |app| app.jtag_result.is_some());
    assert!(app.jtag_result.as_ref().unwrap().1.is_err());
    assert!(app.jtag_queries.is_empty() && !app.busy());
    assert_eq!(rx.try_iter().count(), 1);
}
