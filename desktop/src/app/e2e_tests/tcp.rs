// SPDX-License-Identifier: BSD-3-Clause

use super::fixtures::{render_settled, test_ctx, text_shapes};
use super::*;

#[test]
fn debugger_shows_address_and_lan_discovery_only_in_tcp_mode() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.page = Page::Debugger;
    for language in [Language::English, Language::Chinese] {
        app.prefs.language = language;
        for tcp in [false, true, false] {
            app.switch_transport(tcp);
            let shapes = render_settled(&mut app, &ctx, [1024., 768.]);
            let texts = text_shapes(&shapes);
            for label in ["USB", "TCP"] {
                assert!(texts.iter().any(|(text, _, _)| text == label));
            }
            assert_eq!(
                texts
                    .iter()
                    .any(|(text, _, _)| text == language.t("Interface / subnet", "网卡 / 网段")),
                tcp
            );
            assert_eq!(
                texts
                    .iter()
                    .any(|(text, _, _)| text == language.t("Scan LAN", "扫描局域网")),
                tcp
            );
        }
    }
}

#[test]
fn all_interfaces_lists_both_networks_and_explains_large_subnets() {
    use crate::app::tcp::lan::{adapter, Scan};
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.page = Page::Debugger;
    app.tcp_mode = true;
    app.lan.interfaces = vec![
        adapter("eth0", "10.23.4.20/8"),
        adapter("wlan0", "192.168.100.10/24"),
    ];
    let scan = Arc::new(Scan::default());
    scan.record("10.23.4.30".parse().unwrap(), Some(7));
    scan.record("192.168.100.12".parse().unwrap(), Some(16));
    app.lan.scan = Some(scan);
    for language in [Language::Chinese, Language::English] {
        app.prefs.language = language;
        let page = text_shapes(&render_settled(&mut app, &ctx, [1024., 768.]));
        for label in [
            language.t("All interfaces (2)", "所有网卡 (2)"),
            "ProbeX Ethernet",
            "tcp://10.23.4.30:7799",
            "ProbeX WiFi",
            "tcp://192.168.100.12:7799",
        ] {
            assert!(
                page.iter()
                    .any(|(text, rect, clip)| text == label && clip.intersects(*rect)),
                "{label}"
            );
        }
        assert!(page.iter().any(|(text, _, _)| text.contains("/24")));
        assert!(app.hardware.is_none() && app.selected.is_empty());
    }
}

#[test]
fn discovered_probe_is_listed_without_a_previous_connection() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.page = Page::Debugger;
    app.tcp_mode = true;
    let scan = Arc::new(crate::app::tcp::lan::Scan::default());
    scan.record("192.0.2.7".parse().unwrap(), Some(16));
    scan.record("192.0.2.10".parse().unwrap(), Some(7));
    scan.record("192.0.2.11".parse().unwrap(), None);
    app.lan.scan = Some(scan);
    let shapes = render_settled(&mut app, &ctx, [1024., 768.]);
    let texts = text_shapes(&shapes);
    assert!(texts
        .iter()
        .any(|(text, _, _)| text == "tcp://192.0.2.7:7799"));
    assert!(texts.iter().any(|(text, _, _)| text == "ProbeX WiFi"));
    assert!(texts.iter().any(|(text, _, _)| text == "ProbeX Ethernet"));
    assert!(texts.iter().any(|(text, _, _)| text == "ProbeX TCP"));
    let menu: Vec<_> = app
        .discovered_probes()
        .iter()
        .map(crate::app::tcp::label)
        .collect();
    assert_eq!(
        menu,
        [
            "ProbeX WiFi · 192.0.2.7:7799",
            "ProbeX Ethernet · 192.0.2.10:7799",
            "ProbeX TCP · 192.0.2.11:7799"
        ]
    );
    assert!(app.selected.is_empty());
    assert!(app.devices.is_empty());
    app.select_probe("tcp://192.0.2.7:7799".into());
    assert_eq!(app.discovered_probes().len(), 2);
    assert_eq!(app.selected_debugger().unwrap().id, app.selected);
    assert_eq!(app.selected_debugger().unwrap().label, "ProbeX WiFi");
}

#[test]
fn wifi_pinout_follows_advertised_tunnels() {
    use pinout::Mode::*;
    let mut hw = super::fixtures::full_hardware();
    let fw = hw.build.as_mut().unwrap();
    fw.profile_id = 16;
    fw.profile_name = probex_core::FirmwareBuildInfo::profile_name_for(16);
    let board = pinout::Board::from_firmware(fw).unwrap();
    assert_eq!(board.name(), "esp32c6-devkitc-1 v1.2");
    hw.tunnels = vec![(0x12, 1, 1)];
    assert!(board
        .modes(hw.pinout())
        .eq([Jtag, Cjtag, Swd, Sdi, Rvswd, Controls]));
    hw.tunnels.push((0x80, 2, 0));
    assert!(board
        .modes(hw.pinout())
        .eq([Jtag, Cjtag, Swd, Sdi, Rvswd, Gpio, Controls]));
    assert!(!pinout::Board::Lite.modes(hw.pinout()).any(|m| m == Gpio));
}

pub(crate) fn esp32c6_wifi_pinout_renders_real_probe(runtime: RuntimeClient) {
    use pinout::Mode::*;
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.runtime = runtime;
    app.page = Page::Debugger;
    let endpoint = std::env::var("PROBEX_TCP_HIL").unwrap();
    if let Some(ip) = endpoint
        .trim_start_matches("tcp://")
        .strip_suffix(":7799")
        .and_then(|host| host.parse().ok())
    {
        use socket2::{Domain, Socket, Type};
        let scan = Arc::new(crate::app::tcp::lan::Scan::default());
        scan.check_one(Socket::new(Domain::IPV4, Type::STREAM, None).unwrap(), ip);
        app.lan.scan = Some(scan);
        app.tcp_mode = true;
        let page = text_shapes(&render_settled(&mut app, &ctx, [1280., 800.]));
        assert!(page
            .iter()
            .any(|(t, rect, clip)| t == "ProbeX WiFi" && clip.intersects(*rect)));
        assert!(app.selected.is_empty() && app.hardware.is_none());
    }
    app.select_probe(crate::app::tcp::endpoint(&endpoint).unwrap().id);
    await_frame(&mut app, &ctx, |app| app.inspection_task.is_none());
    let hw = app
        .hardware
        .as_ref()
        .unwrap_or_else(|| panic!("{:?}", app.error));
    let fw = hw.build.as_ref().unwrap();
    assert_eq!((fw.profile_id, fw.profile_name), (16, "esp32c6-wifi"));
    assert_eq!(app.selected_debugger().unwrap().label, "ProbeX WiFi");
    let board = pinout::Board::from_firmware(fw).unwrap();
    let views = [
        (Jtag, "TDO ←"),
        (Cjtag, "TMSC ↔"),
        (Swd, "SWDIO ↔"),
        (Sdi, "SDI ↔"),
        (Rvswd, "SWCLK →"),
        (Spi, "CS# →"),
        (Gpio, "GPIO23"),
        (Controls, "CHIP_PU"),
    ];
    assert!(board.modes(hw.pinout()).eq(views.map(|(mode, _)| mode)));
    for language in [Language::Chinese, Language::English] {
        app.prefs.language = language;
        app.pinout = None;
        let page = text_shapes(&render_settled(&mut app, &ctx, [1280., 800.]));
        for expected in [
            "ProbeX WiFi",
            board.name(),
            language.t("Pinout…", "引脚分布…"),
        ] {
            assert!(
                page.iter().any(|(text, _, _)| text == expected),
                "Missing {expected} on debugger page"
            );
        }
        for (mode, signal) in views {
            app.pinout = Some(mode);
            let texts = text_shapes(&render_settled(&mut app, &ctx, [1220., 790.]));
            assert!(app.pinout == Some(mode));
            for expected in [
                board.name(),
                "J1",
                "J3",
                signal,
                language.t("Close", "关闭"),
            ] {
                assert!(
                    texts
                        .iter()
                        .any(|(t, rect, clip)| t == expected && clip.intersects(*rect)),
                    "Missing {expected} in {signal} view"
                );
            }
            assert_eq!(
                texts.iter().filter(|(t, _, _)| t == "GND").count(),
                if mode == Controls { 0 } else { 5 }
            );
        }
    }
}

pub(crate) fn desktop_lan_discovery_renders_real_probe(runtime: RuntimeClient) {
    let target = std::env::var("PROBEX_TCP_HIL").unwrap();
    let addr: std::net::SocketAddrV4 = target.trim_start_matches("tcp://").parse().unwrap();
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.prefs.language = Language::Chinese;
    app.page = Page::Debugger;
    app.switch_transport(true);
    await_frame(&mut app, &ctx, |app| {
        !app.async_ops
            .in_flight(crate::app::async_ops::Operation::Interfaces)
    });
    app.lan.selected = app
        .lan
        .interfaces
        .iter()
        .find(|i| i.local.contains(addr.ip()))
        .cloned();
    println!("selected {}", app.lan.selected.as_ref().unwrap().label());
    let render = |app: &mut App| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280., 800.),
            )),
            ..Default::default()
        };
        text_shapes(&ctx.run(input, |ctx| app.update_frame(ctx)).shapes)
    };
    let click = |app: &mut App, pos: egui::Pos2| {
        for pressed in [true, false] {
            run_events(
                app,
                &ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    };
    render(&mut app);
    let pos = render(&mut app)
        .into_iter()
        .find(|(s, _, _)| s == "扫描局域网")
        .unwrap()
        .1
        .center();
    click(&mut app, pos);
    // A scan spans multiple waves of connection attempts. Bound inactivity,
    // including UI delivery after the final host, independently of subnet size.
    let scan = app.lan.scan.clone().expect("scan started");
    await_frame_with_progress(
        &mut app,
        &ctx,
        || scan.progress(),
        |app| {
            !app.async_ops
                .in_flight(crate::app::async_ops::Operation::LanDiscovery)
        },
    );
    render(&mut app);
    let labels = render(&mut app);
    let row = labels
        .iter()
        .find(|(text, rect, clip)| text == &target && clip.intersects(*rect))
        .expect("missing probe row")
        .1;
    let button = labels
        .iter()
        .filter(|(s, _, _)| s == "连接")
        .min_by_key(|(_, r, _)| (r.center().y - row.center().y).abs() as u32)
        .unwrap()
        .1;
    app.runtime = runtime;
    click(&mut app, button.center());
    assert_eq!(app.selected, target);
    await_frame(&mut app, &ctx, |app| app.inspection_task.is_none());
    let hw = app
        .hardware
        .as_ref()
        .unwrap_or_else(|| panic!("{:?}", app.error));
    println!("{} {:?}", app.selected, hw.build);
    assert_eq!(hw.build.as_ref().unwrap().profile_name, "hpm5e00evk");
}

pub(crate) fn desktop_tcp_inspect(runtime: RuntimeClient) {
    let id = std::env::var("PROBEX_TCP_HIL").unwrap();
    let ctx = egui::Context::default();
    let mut app = App::with_daemon(
        &ctx,
        Preferences::default(),
        crate::daemon_control::DaemonSession::for_test(runtime),
        None,
    );
    let wait = |app: &mut App| {
        let start = Instant::now();
        while app.discovery_task.is_some() || app.inspection_task.is_some() {
            app.poll();
            assert!(start.elapsed() < Duration::from_secs(12), "desktop timeout");
            thread::park_timeout(Duration::from_millis(2));
        }
    };
    wait(&mut app);
    let probe = crate::app::tcp::endpoint(&id).unwrap();
    app.select_probe(probe.id.clone());
    wait(&mut app);
    for _ in 0..3 {
        let hw = app
            .hardware
            .as_ref()
            .unwrap_or_else(|| panic!("{:?}", app.error));
        let build = hw.build.as_ref().unwrap();
        println!(
            "{} {} {} {} {:?}",
            app.selected, build.profile_name, build.version, build.build_utc, hw.tunnels
        );
        assert_eq!(build.profile_name, "hpm5e00evk");
        assert!(!hw.tunnels.is_empty());
        assert_eq!(app.selected, probe.id);
        assert_eq!(app.devices.iter().filter(|d| d.id == probe.id).count(), 1);
        app.refresh();
        wait(&mut app);
    }
    assert!(app.hardware.is_some(), "{:?}", app.error);
    app.probe_disappeared(&probe.id);
    assert!(app.selected.is_empty() && app.hardware.is_none());
}
