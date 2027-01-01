// SPDX-License-Identifier: BSD-3-Clause

use super::*;

#[test]
fn zynq_project_keeps_ps_clock_separate_from_tck() {
    let ctx = egui::Context::default();
    let mut app = crate::app::e2e_tests::mock_app(&ctx);
    let target = serde_json::from_value(serde_json::json!({
        "vendor":"AMD / Xilinx", "label":"XC7Z020", "board":false, "arm":true
    }))
    .unwrap();
    app.sync_target_selection(Some(target)).unwrap();
    app.zynq.ps_clock = probex_devices::zynq::PsClock::Mhz33;
    app.zynq.tck = 2_000_000;
    app.zynq.address = "0xFC000800".into();
    app.zynq.image = "app.bin".into();
    let project = app.project_snapshot().unwrap();
    assert_eq!(project.programmer.link, Some(Link::ArmJtag));
    let saved = serde_json::to_string(&project).unwrap();
    app.set_target_action_range(0xfc30_0000, 0x100000);
    app.zynq.image = "old-project.bin".into();
    app.zynq.ps_clock = probex_devices::zynq::PsClock::Mhz50;
    app.pending = false;
    app.transfer = Some(Transfer {
        running: false,
        outcome: Some(Ok(())),
        ..Default::default()
    });
    assert!(app.apply_project(project, vec![]).is_err());
    assert_eq!(app.current_program_image(), "old-project.bin");
    app.transfer = None;
    app.apply_project(serde_json::from_str(&saved).unwrap(), vec![])
        .unwrap();
    assert!(app.current_action_range().is_none());
    assert_eq!(app.zynq.ps_clock, probex_devices::zynq::PsClock::Mhz33);
    assert_eq!(app.zynq.tck, 2_000_000);
    assert_eq!(app.zynq.address, "0xFC000800");
    assert_eq!(app.current_program_image(), "app.bin");
    app.zynq.address.clear();
    let project = app.project_snapshot().unwrap();
    app.zynq.address = "0xFC000000".into();
    app.apply_project(project, vec![]).unwrap();
    assert!(app.zynq.address.is_empty());
}

#[test]
fn zynq_project_ignores_debug_files_on_import_and_export() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("test.probex-project.json");
    std::fs::write(dir.path().join("image.hex"), b"fixture").unwrap();
    let json = serde_json::json!({
        "schema_version": 1,
        "target": {"vendor":"AMD / Xilinx", "label":"XC7Z010", "board":false,"arm":true},
        "programmer": {"image":"image.hex", "script":"unused.hpscript", "ps_clock":"Mhz50"},
        "gdb": {"script":"unused.gdb", "svd":"unused.svd"},
        "rtt": {"elf":"unused-rtt.elf"},
        "direct_watch": {"elf":"unused-watch.elf"}
    });
    std::fs::write(&file, json.to_string()).unwrap();
    let (project, missing) = Project::read(&file).unwrap();
    assert!(missing.is_empty());
    assert!(project.programmer.image.is_some() && project.programmer.script.is_none());
    assert!(project.gdb.svd.is_none() && project.gdb.script.is_none());
    assert!(project.rtt.elf.is_none() && project.direct_watch.elf.is_none());
    let ctx = egui::Context::default();
    let mut app = crate::app::e2e_tests::mock_app(&ctx);
    app.pending = false;
    app.apply_project(project, missing).unwrap();
    assert!(!app.async_ops.in_flight(Operation::WatchSymbols));
    assert!(!app.async_ops.in_flight(Operation::InspectorSvd));
    app.svd = "other.svd".into();
    app.gdb_script = "other.gdb".into();
    app.cortex.script_path = "other.hpscript".into();
    let snapshot = app.project_snapshot().unwrap();
    assert!(snapshot.gdb.svd.is_none() && snapshot.gdb.script.is_none());
    assert!(snapshot.programmer.script.is_none());
    assert_eq!(
        snapshot.programmer.ps_clock,
        Some(probex_devices::zynq::PsClock::Mhz50)
    );
}

#[test]
fn nested_project_paths_use_forward_slashes() {
    let root = tempfile::tempdir().unwrap();
    let from = root.path().join("project");
    let nested = root.path().join("images").join("debug").join("app.bin");
    assert_eq!(
        relative_path(&from, &nested).unwrap().as_os_str(),
        "../images/debug/app.bin"
    );
}

#[test]
fn project_roundtrip_uses_portable_relative_paths_and_reports_missing_files() {
    let folder = tempfile::tempdir().unwrap();
    let original = folder.path().join("original");
    let moved = folder.path().join("moved");
    std::fs::create_dir_all(original.join("images")).unwrap();
    std::fs::write(original.join("images/app.bin"), [1, 2]).unwrap();
    let project = Project {
        schema_version: 1,
        target: serde_json::from_value(
            serde_json::json!({"vendor":"Test","label":"Part","board":false,"arm":true}),
        )
        .unwrap(),
        programmer: Programmer {
            image: Some(original.join("images/app.bin")),
            ..Default::default()
        },
        gdb: Gdb {
            svd: Some(original.join("missing.svd")),
            ..Default::default()
        },
        rtt: Default::default(),
        direct_watch: Default::default(),
        console_macros: vec![],
    };
    let file = original.join(".probex-project.json");
    project.clone().write(&file).unwrap();
    let original_contents = std::fs::read(&file).unwrap();
    let mut too_large = project;
    too_large.programmer.base_address = "0".repeat(MAX_PROJECT_BYTES);
    assert!(too_large.write(&file).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), original_contents);
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .contains("images/app.bin"));
    std::fs::rename(original, &moved).unwrap();
    let moved_project = moved.join(".probex-project.json");
    let (loaded, missing) = Project::read(&moved_project).unwrap();
    let image = moved.join("images/app.bin").canonicalize().unwrap();
    assert_eq!(loaded.programmer.image.as_ref(), Some(&image));
    assert!(loaded.gdb.svd.is_none());
    assert_eq!(missing.len(), 1);
    let mut legacy: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&moved_project).unwrap()).unwrap();
    legacy["programmer"]["image"] = serde_json::json!(r"images\app.bin");
    std::fs::write(&moved_project, legacy.to_string()).unwrap();
    let (legacy, missing) = Project::read(&moved_project).unwrap();
    assert_eq!(legacy.programmer.image, Some(image));
    assert_eq!(missing.len(), 1);
}
