// SPDX-License-Identifier: BSD-3-Clause

use super::*;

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
