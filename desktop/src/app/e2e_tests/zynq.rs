// SPDX-License-Identifier: BSD-3-Clause

use super::fixtures::{
    collect_overflows, full_hardware, full_probe_info, render_settled, test_ctx, text_shapes,
};
use super::*;
use probex_devices::zynq::{PsClock, DEVICES};

fn selection(name: &str) -> Selection {
    serde_json::from_value(serde_json::json!({
        "vendor":"AMD / Xilinx", "label":name, "board":false, "arm":true
    }))
    .unwrap()
}

#[test]
fn cleared_bin_base_stays_disabled_after_switching_targets() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    let target = selection("XC7Z010");
    app.sync_target_selection(Some(target.clone())).unwrap();
    app.selected = "mock".into();
    app.hardware = Some(full_hardware());
    app.zynq.image = "partition.bin".into();
    assert!(app.can_program_image());
    app.zynq.address.clear();
    assert!(!app.can_program_image());
    app.sync_target_selection(Some(hpm_selection())).unwrap();
    app.sync_target_selection(Some(target)).unwrap();
    assert_eq!(app.current_program_image(), "partition.bin");
    assert!(app.zynq.address.is_empty());
    assert!(!app.can_program_image());
}

#[test]
fn zynq_fixed_tck_is_preserved_when_probe_lacks_that_rate() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.sync_target_selection(Some(selection("XC7Z010")))
        .unwrap();
    app.page = Page::Programmer;
    let probe = full_probe_info();
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.hardware = Some(full_hardware());
    app.zynq.image = "app.bin".into();
    app.zynq.tck = 500_000;
    assert!(!app.can_program_image());
    render_settled(&mut app, &ctx, [1220., 790.]);
    assert_eq!(app.zynq.tck, 500_000);
    assert!(!app.can_program_image());
    app.zynq.tck = 0;
    assert!(app.can_program_image());
    app.prefs.language = Language::English;
    let shapes = render_settled(&mut app, &ctx, [1220., 790.]);
    assert!(text_shapes(&shapes)
        .iter()
        .any(|(text, _, _)| text == "Auto · 1 MHz"));
    app.zynq.tck = 100_000;
    assert!(app.can_program_image());
}

#[test]
fn zynq_switch_to_debug_only_core_reenables_direct_watch() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.sync_target_selection(Some(selection("XC7Z010")))
        .unwrap();
    let debug_core = serde_json::from_value(serde_json::json!({
        "vendor": "Infineon (Cypress)", "board": true, "arm": true,
        "label": "CY8CEVAL-062S2 · CY8C624ABZI-S2D44 · Cortex-M4",
        "core_ap": ["Cortex-M4", 2]
    }))
    .unwrap();
    app.sync_target_selection(Some(debug_core)).unwrap();
    assert!(app.gdb_target.target().is_some());
    assert!(app.program_target.target().is_none());
    assert!(!app.program_mode.programming_only());
    assert!(!app.can_program_image());
}

#[test]
fn zynq_blocks_old_image_during_import_and_drops_during_transfer() {
    use crate::app::async_ops::Operation;
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |a| !a.pending);
    app.sync_target_selection(Some(selection("XC7Z010")))
        .unwrap();
    app.page = Page::Programmer;
    app.selected = "mock".into();
    app.hardware = Some(full_hardware());
    app.zynq.image = "old.bin".into();
    assert!(app.can_program_image());
    for job in [
        Operation::ProjectOpen,
        Operation::PackImport,
        Operation::DfpImport,
    ] {
        assert!(app.run_async(job, || Ok(()), |_, _| {}));
        assert!(!app.can_program_image());
        app.program_image();
        assert!(app.transfer.is_none());
        await_frame(&mut app, &ctx, |a| !a.async_ops.in_flight(job));
    }
    for running in [true, false] {
        app.transfer = Some(Transfer {
            running,
            ..Default::default()
        });
        frame(
            &mut app,
            &ctx,
            egui::RawInput {
                dropped_files: vec![egui::DroppedFile {
                    path: Some("other.bin".into()),
                    ..Default::default()
                }],
                ..Default::default()
            },
            [1220., 790.],
        );
        assert_eq!(app.current_program_image(), "old.bin");
    }
}

#[test]
fn zynq_flash_map_tracks_connection_and_probe_switch_clears_the_range() {
    use crate::app::pages::programmer_map::FlashBankGeometry;
    use probex_devices::zynq::BASE;
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.sync_target_selection(Some(selection("XC7Z010")))
        .unwrap();
    app.page = Page::Programmer;
    let probe = full_probe_info();
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.hardware = Some(full_hardware());
    let bank = FlashBankGeometry::uniform("PS QSPI".into(), BASE, 4 << 20, 65536, Some(256));
    let key = app.identify_key();
    app.finish_identify_with_bank(key, Ok("Test NOR".into()), Some(bank.clone()));
    app.zynq.image = "sample.bin".into();
    app.zynq.address = "0xFC400000".into();
    assert!(!app.can_program_image());
    app.zynq.address = "0xFC3FFFFF".into();
    assert!(app.can_program_image());
    for lang in [Language::English, Language::Chinese] {
        app.prefs.language = lang;
        for size in [[1220., 790.], [936., 476.]] {
            let shapes = render_settled(&mut app, &ctx, size);
            let overflows = collect_overflows(&shapes, size[0]);
            assert!(overflows.is_empty(), "{overflows:?}");
            let labels = text_shapes(&shapes);
            assert!(labels.iter().any(|(s, _, _)| s.contains("4 MiB")));
            if size[0] > 1000. {
                assert!(labels.iter().any(|(s, _, _)| s.contains("64 × 64 KiB")));
            }
        }
    }
    app.zynq.ps_clock = PsClock::Mhz50;
    assert!(app.active_flash_geometry().is_none());
    app.finish_identify_with_bank(key, Ok("old".into()), Some(bank.clone()));
    assert!(app.active_flash_geometry().is_none());
    app.finish_identify_with_bank(app.identify_key(), Ok("new".into()), Some(bank.clone()));
    app.zynq.tck = 0;
    assert!(app.active_flash_geometry().is_none());
    app.finish_identify_with_bank(app.identify_key(), Ok("new".into()), Some(bank));
    app.set_target_action_range(BASE, 65536);
    app.workbench.record_transfer(&Transfer::default(), &Ok(()));
    assert!(app.active_flash_geometry().is_some() && app.workbench.last_transfer.is_some());
    app.select_probe(String::new());
    assert!(app.current_action_range().is_none());
    assert!(app.workbench.last_identify.is_none() && app.workbench.last_transfer.is_none());
}

#[test]
fn zynq_bad_image_preserves_geometry_but_failed_attach_invalidates_it() {
    use crate::app::pages::programmer_map::FlashBankGeometry;
    use probex_devices::zynq::BASE;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.hex");
    std::fs::write(&path, ":0100000001FF\n:00000001FF\n").unwrap(); // bad checksum
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.sync_target_selection(Some(selection("XC7Z010")))
        .unwrap();
    app.page = Page::Programmer;
    let probe = full_probe_info();
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.hardware = Some(full_hardware());
    app.zynq.image = path.display().to_string();
    let bank = FlashBankGeometry::uniform("PS QSPI".into(), BASE, 4 << 20, 65536, Some(256));
    app.finish_identify_with_bank(app.identify_key(), Ok("Test NOR".into()), Some(bank));
    app.program_image();
    assert!(app.active_flash_geometry().is_some());
    await_frame(&mut app, &ctx, |a| {
        a.transfer.as_ref().is_some_and(|job| !job.running)
    });
    let job = app.transfer.take().unwrap();
    assert_eq!(job.step, "Prepare");
    assert!(job.outcome.unwrap().is_err());
    assert_eq!(
        app.active_flash_geometry().unwrap().groups[0].sector_size,
        65536
    );

    // A valid image reaches the mock probe, which cannot open a JTAG port.
    std::fs::write(&path, ":0100000001FE\n:00000001FF\n").unwrap();
    app.program_image();
    await_frame(&mut app, &ctx, |a| {
        a.transfer.as_ref().is_some_and(|job| !job.running)
    });
    let job = app.transfer.take().unwrap();
    assert_eq!(job.step, "Attach");
    assert!(job.outcome.unwrap().is_err());
    assert!(app.active_flash_geometry().is_none());
}

#[test]
fn cancelled_attach_invalidates_only_the_current_probe_task() {
    use crate::app::pages::programmer_map::FlashBankGeometry;
    use crate::task_manager::TaskKind;
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |a| !a.pending);
    app.sync_target_selection(Some(selection("XC7Z010")))
        .unwrap();
    app.selected = "mock".into();
    let bank = FlashBankGeometry::uniform(
        "PS QSPI".into(),
        probex_devices::zynq::BASE,
        4 << 20,
        65536,
        Some(256),
    );
    app.finish_identify_with_bank(app.identify_key(), Ok("Test NOR".into()), Some(bank));
    let (id, _) = app
        .begin_probe_task(TaskKind::TargetAction, "test", true)
        .unwrap();
    app.transfer = Some(Transfer::new(TransferKind::Programmer, id, "Prepare"));
    let attach = |task| Message::TaskProgress(task, programmer::Progress::Stage("Attach", 0, 0));
    app.tx.send(attach(id + 1)).unwrap();
    app.poll();
    assert!(app.active_flash_geometry().is_some());
    app.tx.send(attach(id)).unwrap();
    app.cancel_probe_task(id);
    assert!(app.mission.tasks.cancel_requested(id));
    app.poll();
    assert!(app.active_flash_geometry().is_none());
    assert_eq!(app.transfer.as_ref().unwrap().step, "Prepare");
    app.complete_transfer(Err("cancelled".into()));
}

#[test]
fn detection_blocks_close_until_worker_cleanup() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |a| !a.pending);
    app.sync_target_selection(Some(selection("XC7Z010")))
        .unwrap();
    app.page = Page::Programmer;
    app.prefs.language = Language::English;
    let probe = full_probe_info();
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.hardware = Some(full_hardware());
    let size = [1220., 790.];
    click_text(&mut app, &ctx, size, "Detect Flash");
    let task = app.transfer.as_ref().unwrap().task_id.unwrap();
    assert!(!app.window_close_allowed());
    app.cancel_probe_task(task);
    assert!(app.mission.tasks.cancel_requested(task));
    assert!(!app.window_close_allowed());
    await_frame(&mut app, &ctx, |a| a.transfer.is_none());
    assert!(app.window_close_allowed() && !app.mission.tasks.is_any_probe_busy());
}

fn click_text(app: &mut App, ctx: &egui::Context, size: [f32; 2], label: &str) {
    let shapes = render_settled(app, ctx, size);
    let pos = text_shapes(&shapes)
        .into_iter()
        .find(|(s, _, _)| s == label)
        .unwrap_or_else(|| panic!("Missing control: {label}"))
        .1
        .center();
    for pressed in [true, false] {
        frame(
            app,
            ctx,
            egui::RawInput {
                events: vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
                ..Default::default()
            },
            size,
        );
    }
}

#[test]
fn zynq_detection_failure_uses_the_detect_label() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.sync_target_selection(Some(selection("XC7Z010")))
        .unwrap();
    app.prefs.language = Language::English;
    app.page = Page::Programmer;
    let probe = full_probe_info();
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.hardware = Some(full_hardware());
    app.finish_identify(app.identify_key(), Err("No response".into()));
    let shapes = render_settled(&mut app, &ctx, [1220., 790.]);
    let labels = text_shapes(&shapes);
    assert!(labels.iter().any(|(text, _, _)| text == "Detect failed"));
    assert!(!labels.iter().any(|(text, _, _)| text == "Read ID failed"));
}

#[test]
fn zynq_targets_use_only_the_ps_programmer_and_keep_separate_settings() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    for &device in DEVICES {
        app.sync_target_selection(Some(selection(device.name)))
            .unwrap();
        assert_eq!(app.program_target.target(), Some(&Target::Zynq(device)));
        assert!(app.gdb_target.target().is_none() && app.rtt_target.target().is_none());
        assert!(app.program_mode == ProgrammerMode::Zynq);
        assert!(!app.loader_pending && app.cortex.loader.is_none());
        assert_eq!(app.zynq.address, "0xFC000000");
        assert_eq!(app.zynq.ps_clock, PsClock::Mhz33);
    }
    app.sync_target_selection(Some(selection("XC7Z020")))
        .unwrap();
    app.zynq.ps_clock = PsClock::Mhz50;
    app.zynq.image = "arbitrary.BIN".into();
    app.zynq.address = "0xFC010000".into();
    app.sync_target_selection(Some(hpm_selection())).unwrap();
    assert!(app.program_mode == ProgrammerMode::Hpm);
    assert!(app.zynq.image.is_empty());
    app.sync_target_selection(Some(selection("XC7Z020")))
        .unwrap();
    assert_eq!(app.zynq.ps_clock, PsClock::Mhz50);
    assert_eq!(app.current_program_image(), "arbitrary.BIN");
    assert_eq!(app.zynq.address, "0xFC010000");
    assert!(!app.can_validate_program_image());
    assert!(!app.can_program_image());
    app.selected = "mock".into();
    app.hardware = Some(full_hardware());
    assert!(app.can_program_image());
    app.hardware.as_mut().unwrap().tunnels.clear();
    assert!(!app.can_program_image());
}

#[test]
fn zynq_dropped_images_use_embedded_addresses_without_automatic_inspection() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.sync_target_selection(Some(selection("XC7Z010")))
        .unwrap();
    let probe = full_probe_info();
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.hardware = Some(full_hardware());
    app.page = Page::Programmer;
    app.prefs.language = Language::English;
    app.zynq.address = "invalid".into();
    for name in [
        "test.HEX",
        "test.ihex",
        "test.McS",
        "test.elf",
        "test.AXF",
        "test.bin",
    ] {
        let size = [936., 476.];
        frame(
            &mut app,
            &ctx,
            egui::RawInput {
                dropped_files: vec![egui::DroppedFile {
                    path: Some(name.into()),
                    ..Default::default()
                }],
                ..Default::default()
            },
            size,
        );
        let shapes = render_settled(&mut app, &ctx, size);
        assert_eq!(app.current_program_image(), name);
        assert_eq!(app.can_program_image(), name != "test.bin");
        assert_eq!(
            text_shapes(&shapes)
                .iter()
                .any(|(s, _, _)| s.contains("BIN base address")),
            name == "test.bin"
        );
        assert!(collect_overflows(&shapes, size[0]).is_empty());
        assert!(app.workbench.inspection.is_none());
        assert!(!app
            .async_ops
            .in_flight(crate::app::async_ops::Operation::InspectImage));
    }
}

#[test]
fn zynq_raw_bin_page_has_no_image_inspection_or_cortex_m_actions() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.sync_target_selection(Some(selection("XC7Z020")))
        .unwrap();
    let probe = full_probe_info();
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.hardware = Some(full_hardware());
    app.page = Page::Programmer;
    frame(
        &mut app,
        &ctx,
        egui::RawInput {
            dropped_files: vec![egui::DroppedFile {
                path: Some("raw.bin".into()),
                ..Default::default()
            }],
            ..Default::default()
        },
        [1220., 790.],
    );
    assert_eq!(app.current_program_image(), "raw.bin");
    for language in [Language::English, Language::Chinese] {
        app.prefs.language = language;
        for size in [[1220., 790.], [936., 476.]] {
            let shapes = render_settled(&mut app, &ctx, size);
            let overflows = collect_overflows(&shapes, size[0]);
            assert!(overflows.is_empty(), "{}", overflows.join("\n"));
            let labels = text_shapes(&shapes);
            let has = |needle: &str| labels.iter().any(|(s, _, _)| s.contains(needle));
            assert!(
                has("PS_CLK")
                    && labels.iter().any(|(text, _, _)| text == "Default")
                    && !labels.iter().any(|(text, _, _)| text == "50M")
                    && !labels.iter().any(|(text, _, _)| text == "NoPLLInit"),
                "Expected a closed PS clock dropdown at {size:?}: {:?}",
                labels.iter().map(|(text, _, _)| text).collect::<Vec<_>>()
            );
            assert!(has(language.t("Detect Flash", "探测 Flash")));
            assert!(has(language.t("Verify only", "仅校验")));
            if size[0] > 1000. {
                assert!(has(
                    language.t("Flash geometry unconfirmed", "尚未确认 Flash 布局")
                ));
            }
            assert!(!has(language.t("Check image", "检查镜像")));
            assert!(!has(language.t("Reset & Run", "复位并运行")));
            assert!(app.workbench.inspection.is_none());
            assert!(!app
                .async_ops
                .in_flight(crate::app::async_ops::Operation::InspectImage));
        }
    }
    let size = [1220., 790.];
    click_text(&mut app, &ctx, size, "Default");
    let shapes = render_settled(&mut app, &ctx, size);
    let labels = text_shapes(&shapes);
    for name in ["Default", "50M", "NoPLLInit"] {
        assert!(labels.iter().any(|(text, _, _)| text == name));
    }
    click_text(&mut app, &ctx, size, "50M");
    assert_eq!(app.zynq.ps_clock, PsClock::Mhz50);
    let shapes = render_settled(&mut app, &ctx, size);
    let labels = text_shapes(&shapes);
    assert!(labels.iter().any(|(text, _, _)| text == "50M"));
    assert!(!labels.iter().any(|(text, _, _)| text == "NoPLLInit"));
}
