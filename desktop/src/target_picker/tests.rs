// SPDX-License-Identifier: BSD-3-Clause

use super::*;

#[test]
fn psoc6_core_selection_is_staged_and_survives_catalog_reordering() {
    let mut catalog = Catalog::psoc6();
    let boards = Boards::bundled();
    let mut picker = Picker::default();
    picker.rebuild(&catalog, &boards, false);
    let cpu = |core: &str| {
        picker
            .entries
            .iter()
            .position(|entry| entry.model == "CY8C624ABZI-S2D44" && entry.core_label() == core)
            .unwrap()
    };
    let cm0 = cpu("Cortex-M0+");
    let cm4 = cpu("Cortex-M4");
    assert_eq!(picker.entries[cm0].group(), picker.entries[cm4].group());

    picker.select(cm0);
    let mut draft = picker.draft();
    draft.select(cm4);
    assert_eq!(picker.label(), Some("CY8C624ABZI-S2D44 · CM0+"));
    let saved = draft.selection().unwrap();
    catalog.devices.reverse();
    picker.rebuild(&catalog, &boards, false);
    picker.restore(Some(&saved));
    let Some(Target::Catalog { device, .. }) = picker.target() else {
        panic!("missing core")
    };
    assert_eq!(catalog.devices[*device].ap, 2);
}

#[test]
fn psoc62s2_development_boards_use_the_builtin_loader_and_both_debug_cores() {
    let catalog = Catalog::bundled();
    let boards = Boards::bundled();
    let mut programmer = Picker::default();
    programmer.rebuild(&catalog, &boards, true);
    let mut debug = Picker::default();
    debug.rebuild(&catalog, &boards, false);
    let kits = development_boards::supported()
        .iter()
        .filter(|board| board.part == "CY8C624ABZI-S2D44")
        .collect::<Vec<_>>();
    assert_eq!(kits.len(), 13);
    for kit in kits {
        let profiles = |picker: &Picker| {
            let mut matched = picker
                .entries
                .iter()
                .filter_map(|entry| {
                    if entry.development_board?.name != kit.name {
                        return None;
                    }
                    let Target::Catalog { device, bank } = entry.target else {
                        return None;
                    };
                    Some((catalog.devices[device].ap, bank))
                })
                .collect::<Vec<_>>();
            matched.sort_unstable();
            matched
        };
        assert_eq!(profiles(&programmer), [(1, Some(0))], "{}", kit.name);
        assert_eq!(profiles(&debug), [(1, Some(0)), (2, None)], "{}", kit.name);
    }
}

#[test]
fn nordic_development_boards_bind_each_physical_target_and_main_flash() {
    let catalog = Catalog::bundled();
    let boards = Boards::bundled();
    let mut picker = Picker::default();
    for programming in [true, false] {
        picker.rebuild(&catalog, &boards, programming);
        let entries = picker
            .entries
            .iter()
            .filter(|entry| {
                entry
                    .development_board
                    .is_some_and(|board| board.vendor == "Nordic Semiconductor")
            })
            .collect::<Vec<_>>();
        assert_eq!(entries.len(), 19);
        for entry in entries {
            let board = entry.development_board.unwrap();
            let alias = board
                .aliases
                .split(';')
                .next()
                .unwrap()
                .to_ascii_lowercase();
            assert!(entry.search.contains(&alias));
            let Target::Catalog {
                device,
                bank: Some(index),
            } = entry.target
            else {
                panic!("missing Flash bank for {}", board.name);
            };
            let device = &catalog.devices[device];
            assert!(board.matches(device));
            assert_eq!(links_for_device(device), [Link::ArmSwd]);
            let bank = &device.banks[index];
            assert_eq!(bank.source(), "Nordic DFP 8.32.1");
            let (start, size, sector, ram) = match (device.name.as_str(), device.ap) {
                ("nRF51422_xxAC", 0) => (0, 256 << 10, 1024, 0x2000_0000),
                ("nRF52832_xxAA" | "nRF52833_xxAA", 0) => (0, 512 << 10, 4096, 0x2000_0000),
                ("nRF52840_xxAA" | "nRF9160_xxAA" | "nRF5340_xxAA", 0) => {
                    (0, 1024 << 10, 4096, 0x2000_0000)
                }
                ("nRF5340_xxAA", 1) => {
                    assert_eq!(device.processor.as_deref(), Some("Network"));
                    assert!(device.default_script().unwrap().unwrap().has("SetupTarget"));
                    (0x0100_0000, 256 << 10, 2048, 0x2100_0000)
                }
                profile => panic!("unexpected Nordic profile {profile:?}"),
            };
            let loader = catalog.loader(bank).unwrap();
            assert_eq!(
                (bank.start, bank.size, loader.sector(start).unwrap().size),
                (start, Some(size), sector)
            );
            assert_eq!(device.rtt_ram().unwrap().start, ram);
        }
    }
}

#[test]
fn gd32vf103_boards_are_available_for_programming_and_jtag_debugging() {
    let catalog = Catalog::bundled();
    let boards = Boards::bundled();
    let mut picker = Picker::default();
    picker.rebuild(&catalog, &boards, true);
    for (board, part) in [
        ("GD32VF103C-START", "GD32VF103CBT6"),
        ("GD32VF103R-START", "GD32VF103RBT6"),
        ("GD32VF103T-START", "GD32VF103TBU6"),
        ("GD32VF103V-EVAL", "GD32VF103VBT6"),
    ] {
        let entry = picker
            .entries
            .iter()
            .find(|entry| entry.board && entry.label.starts_with(board))
            .unwrap();
        assert!(entry.programmable && !entry.arm);
        let Target::Catalog { device, bank: None } = entry.target else {
            panic!("missing native code flash device")
        };
        assert_eq!(catalog.devices[device].name, part);
        assert_eq!(
            entry.target.riscv_board(&catalog, &boards).as_deref(),
            Some(board)
        );
        assert_eq!(
            links_for_board(&boards, board),
            [Link::Riscv(TransportType::Jtag4Wire)]
        );
    }
}

#[test]
fn lpcxpresso55s06cp_chooses_the_flash_algorithm_for_the_mounted_part() {
    let catalog = Catalog::bundled();
    let boards = Boards::bundled();
    let mut picker = Picker::default();
    for programming in [true, false] {
        picker.rebuild(&catalog, &boards, programming);
        for (part, flm, size) in [
            ("LPC5502JHI48", "LPC550XX_64.FLM", 64 * 1024),
            ("LPC5504JHI48", "LPC550XX_128.FLM", 128 * 1024),
            ("LPC5506JHI48", "LPC550XX_256.FLM", 244 * 1024),
        ] {
            let alias = format!("{}cpxxxx", part.to_ascii_lowercase());
            let entry = picker
                .entries
                .iter()
                .find(|entry| {
                    entry
                        .development_board
                        .is_some_and(|board| board.name == "LPCXpresso55S06CP")
                        && entry.search.contains(&alias)
                })
                .expect("board entry searchable by its SDK part name");
            let Target::Catalog {
                device,
                bank: Some(bank),
            } = entry.target
            else {
                panic!("missing board Flash bank for {part}");
            };
            let device = &catalog.devices[device];
            assert_eq!(
                (device.name.as_str(), device.core.as_str(), device.ap),
                (part, "Cortex-M33", 0)
            );
            assert_eq!(links_for_device(device), [Link::ArmSwd]);
            assert!(device.default_script().unwrap().unwrap().has("SetupTarget"));
            let bank = &device.banks[bank];
            assert!(bank.algorithm_path().unwrap().ends_with(flm));
            let loader = catalog.loader(bank).unwrap();
            assert_eq!(
                (loader.flash.start, loader.flash.size, loader.page),
                (0, size, 512)
            );
            assert_eq!(loader.regions, [(0, 512)]);
        }
    }
}

#[test]
fn stm32n6_board_selection_binds_the_exact_xspi_loader() {
    let catalog = Catalog::bundled();
    let boards = Boards::bundled();
    let mut picker = Picker::default();
    for programming in [true, false] {
        picker.rebuild(&catalog, &boards, programming);
        for (board, chip, size) in [
            ("NUCLEO-N657X0-Q", "MX25UM51245G", 64 << 20),
            ("STM32N6570-DK", "MX66UW1G45G", 128 << 20),
        ] {
            let entry = picker
                .entries
                .iter()
                .find(|entry| entry.board && entry.label.starts_with(board))
                .expect("STM32N6 board picker entry");
            let Target::Catalog {
                device,
                bank: Some(index),
            } = entry.target
            else {
                panic!("missing XSPI Flash bank for {board}");
            };
            let device = &catalog.devices[device];
            assert_eq!(
                (device.name.as_str(), device.core.as_str(), device.ap),
                ("STM32N657X0HxQ", "Cortex-M55", 1)
            );
            assert!(device.default_script().unwrap().is_some());
            let bank = &device.banks[index];
            assert_eq!(bank.name, format!("{board} · {chip}"));
            assert!(!bank.default);
            let loader = catalog.loader(bank).unwrap();
            assert!(loader.external_flash);
            assert_eq!(
                (loader.flash.start, loader.flash.size, loader.page),
                (0x7000_0000, size, 256)
            );
            assert_eq!(loader.regions, [(0, 64 << 10)]);
            assert_eq!(bank.ram.unwrap().start, 0x3418_0408);
            assert_eq!(
                probex_cortex::programmer::flash_transaction_limit(bank),
                u64::from(size)
            );
        }
    }
}

#[test]
fn chooses_qualified_target_interfaces_and_reported_clocks() {
    let boards = Boards::bundled();
    assert_eq!(
        links_for_board(&boards, "hpm5100evk"),
        [
            Link::Riscv(TransportType::Jtag4Wire),
            Link::Riscv(TransportType::Cjtag2WireOscan1),
        ]
    );
    assert_eq!(
        links_for_board(&boards, "ch32x315"),
        [
            Link::Riscv(TransportType::WchSdi),
            Link::Riscv(TransportType::WchRvswd),
        ]
    );
    assert_eq!(
        links_for_board(&boards, "ch32v407vet6"),
        [
            Link::Riscv(TransportType::WchSdi),
            Link::Riscv(TransportType::WchRvswd)
        ]
    );
    assert_eq!(
        links_for_board(&boards, "ch32h417qeu6"),
        [
            Link::Riscv(TransportType::WchSdi),
            Link::Riscv(TransportType::WchRvswd)
        ]
    );
    assert_eq!(
        links_for_device(&Catalog::psoc6().devices[0]),
        [Link::ArmSwd, Link::ArmJtag]
    );
    let clocks = [100_000, 200_000, 500_000, 1_000_000, 30_000_000, 60_000_000];
    assert_eq!(
        clock_choices(&clocks).collect::<Vec<_>>(),
        [100_000, 200_000, 500_000, 1_000_000, 30_000_000]
    );
    assert_eq!(automatic_clock(&clocks), Some(30_000_000));
}

#[test]
fn hpm5100evk_selection_is_shared_across_programmer_gdb_and_rtt_pickers() {
    let catalog = Catalog::bundled();
    let boards = Boards::bundled();
    let mut programmer = Picker::default();
    programmer.rebuild(&catalog, &boards, true);
    let selected = programmer
        .entries
        .iter()
        .position(|entry| entry.search.contains("hpm5100evk") && entry.board)
        .expect("HPM5100EVK programmer entry");
    programmer.select(selected);
    let selection = programmer.selection().expect("shared HPM5100EVK selection");

    for programming in [false, true] {
        let mut picker = Picker::default();
        picker.rebuild(&catalog, &boards, programming);
        picker.restore(Some(&selection));
        assert!(
            picker
                .label()
                .is_some_and(|label| label.to_ascii_lowercase().contains("hpm5100evk")),
            "programming={programming} restored {:?}",
            picker.label()
        );
        assert!(!picker.target().is_some_and(|target| {
            matches!(target, Target::Catalog { device, .. } if catalog.devices[*device].core.contains("Cortex-M0"))
        }));
    }
}

#[test]
fn keyboard_navigation_stays_within_the_filtered_rows() {
    use super::ui::keyboard_row;

    assert_eq!(keyboard_row(None, 1, 0), None);
    assert_eq!(keyboard_row(None, 1, 3), Some(0));
    assert_eq!(keyboard_row(None, -1, 3), Some(2));
    assert_eq!(keyboard_row(Some(0), -1, 3), Some(0));
    assert_eq!(keyboard_row(Some(2), 1, 3), Some(2));
    assert_eq!(keyboard_row(Some(1), 1, 3), Some(2));
}

#[test]
fn recently_used_targets_are_unique_and_limited_to_five() {
    let mut prefs = crate::app::Preferences::default();
    let selection = |index| Selection {
        vendor: "test".into(),
        label: format!("Part {index}"),
        board: false,
        arm: true,
        core_ap: None,
    };
    for index in 0..7 {
        prefs.remember_recent(selection(index));
    }
    prefs.remember_recent(selection(4));
    assert_eq!(prefs.recent_targets, [4, 6, 5, 3, 2].map(selection));
}

#[test]
fn reopening_desktop_restores_the_chosen_targets_workspace() {
    use crate::app::{App, Preferences};
    use crate::daemon_control::DaemonSession;
    use probex_proto::IpcResponse;
    use probex_runtime::RuntimeClient;

    fn fake_daemon() -> DaemonSession {
        DaemonSession::for_test(RuntimeClient::with_responder(|_, _| IpcResponse::Probes {
            probes: vec![],
        }))
    }

    let ctx = eframe::egui::Context::default();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("desktop.json");
    let mut app = App::with_daemon(
        &ctx,
        Preferences::default(),
        fake_daemon(),
        Some(path.clone()),
    );
    let selected = app
        .program_target
        .entries
        .iter()
        .position(|entry| {
            entry.arm && !entry.board && entry.search.contains("stm32f407") && entry.programmable
        })
        .expect("STM32F407 programmer entry");
    app.program_target.select(selected);
    let target = app.program_target.selection();
    app.sync_target_selection(target.clone()).unwrap();
    app.cortex.firmware = "application.bin".into();
    app.cortex.address = "0x08004000".into();
    app.gdb_port = 3391;
    app.svd = "part.svd".into();
    app.rtt.load_elf(dir.path().join("running.elf"));
    app.shutdown();

    let prefs = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let app = App::with_daemon(&ctx, prefs, fake_daemon(), Some(path));
    assert_eq!(app.program_target.selection(), target);
    assert_eq!(app.cortex.firmware, "application.bin");
    assert_eq!(app.cortex.address, "0x08004000");
    assert_eq!(app.gdb_port, 3391);
    assert_eq!(app.svd, "part.svd");
    assert_eq!(
        app.rtt.workspace().elf,
        Some(dir.path().join("running.elf"))
    );
}

#[test]
fn wch_keeps_fractional_rates_and_passes_auto_through() {
    let clocks = [
        100_000, 125_000, 200_000, 250_000, 300_000, 400_000, 500_000, 600_000, 700_000, 750_000,
        800_000, 900_000, 1_000_000, 8_000_000, 10_000_000,
    ];
    assert_eq!(clock_choices(&clocks).collect::<Vec<_>>(), clocks);
    let sdi = Link::Riscv(TransportType::WchSdi);
    assert_eq!(sdi.recommended(&clocks), Some(8_000_000));
    assert_eq!(sdi.selected_clock(0, &clocks), Some(0));
    assert_eq!(sdi.selected_clock(125_000, &clocks), Some(125_000));
    assert_eq!(sdi.selected_clock(126_000, &clocks), None);
    assert_eq!(clock_label(125_000), "125 kHz");
}

#[test]
fn same_named_cores_keep_the_selected_access_port_after_reordering() {
    let mut catalog = Catalog::psoc6();
    catalog.devices.truncate(1);
    let mut second = catalog.devices[0].clone();
    second.ap = 5;
    catalog.devices.push(second);
    let boards = Boards::bundled();
    let mut picker = Picker::default();
    picker.rebuild(&catalog, &boards, false);
    picker.select_device(1);
    catalog.devices.reverse();
    picker.rebuild(&catalog, &boards, false);
    assert!(matches!(
        picker.target(),
        Some(Target::Catalog { device: 0, .. })
    ));
}

#[test]
fn pack_board_alias_selects_only_the_declared_core_and_bank() {
    let mut catalog = Catalog::psoc6();
    catalog.pack_boards.push(
        serde_json::from_value(serde_json::json!({
            "id": "local-eval", "name": "Test Board", "vendor": "Infineon (Cypress)",
            "part_refs": ["CY8C624ABZI-S2D44"], "program_core": "Cortex-M4",
            "aliases": ["AcmeKit"], "allowed_banks": ["bank-0"]
        }))
        .unwrap(),
    );
    let mut picker = Picker::default();
    picker.rebuild(&catalog, &Boards::bundled(), true);
    let mut hits = picker
        .entries
        .iter()
        .filter(|entry| entry.search.contains("acmekit"));
    let entry = hits.next().unwrap();
    assert_eq!(entry.pack_board, Some(0));
    assert_eq!(
        entry.target,
        Target::Catalog {
            device: 1,
            bank: Some(0)
        }
    );
    assert!(hits.next().is_none());
}

#[test]
fn same_named_pack_boards_keep_the_selected_id_across_reordering() {
    let mut catalog = Catalog::psoc6();
    for id in ["a", "b"] {
        catalog.pack_boards.push(
            serde_json::from_value(serde_json::json!({
                "id":id,"name":"Kit","vendor":"Infineon (Cypress)",
                "part_refs":["CY8C624ABZI-S2D44"],"program_core":"Cortex-M4"
            }))
            .unwrap(),
        );
    }
    let mut picker = Picker::default();
    let boards = Boards::bundled();
    picker.rebuild(&catalog, &boards, true);
    let row = |id| {
        picker
            .entries
            .iter()
            .position(|e| e.pack_board == Some(id))
            .unwrap()
    };
    let selected = row(1);
    assert_ne!(
        picker.entries[row(0)].group(),
        picker.entries[selected].group()
    );
    picker.select(selected);
    catalog.pack_boards.reverse();
    picker.rebuild(&catalog, &boards, true);
    assert_eq!(picker.pack_board(), Some(0));
}

#[test]
fn vw553_board_selection_keeps_the_same_density_for_programming_and_gdb() {
    let catalog = Catalog::bundled_shared();
    let boards = Boards::bundled();
    let mut programmer = Picker::default();
    let mut debugger = Picker::default();
    programmer.rebuild(&catalog, &boards, true);
    debugger.rebuild(&catalog, &boards, false);
    for (board, part) in [
        ("GD32VW553H-EVAL", "GD32VW553HMQ7"),
        ("GD32VW553K-START", "GD32VW553KMQ7"),
    ] {
        let index = programmer
            .entries
            .iter()
            .position(|entry| entry.board && entry.programmable && entry.label.starts_with(board))
            .unwrap();
        programmer.select(index);
        debugger.restore(programmer.selection().as_ref());
        assert_eq!(debugger.target(), Some(&Target::Board(board.into())));
        let Target::Catalog { device, .. } = programmer.target().unwrap() else {
            panic!("missing Flash target")
        };
        assert_eq!(catalog.devices[*device].name, part);
        let profile = boards.riscv_code_flash(board).unwrap();
        assert_eq!(profile, RiscvCodeFlash::for_part(part).unwrap());
        assert_eq!(profile.geometry(), (4 << 20, 4096, 4096));
        assert_eq!(
            profile.transports(),
            [TransportType::Jtag4Wire, TransportType::Cjtag2WireOscan1]
        );
    }
}
