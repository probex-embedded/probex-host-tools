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
fn discovered_probe_is_listed_without_a_previous_connection() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.page = Page::Debugger;
    app.tcp_mode = true;
    let scan = Arc::new(crate::app::tcp::lan::Scan::default());
    scan.found
        .lock()
        .unwrap()
        .push("192.0.2.7".parse().unwrap());
    app.lan.scan = Some(scan);
    let shapes = render_settled(&mut app, &ctx, [1024., 768.]);
    let texts = text_shapes(&shapes);
    assert!(texts
        .iter()
        .any(|(text, _, _)| text == "tcp://192.0.2.7:7799"));
    assert!(app.selected.is_empty());
    assert!(app.devices.is_empty());
    app.select_probe("tcp://192.0.2.7:7799".into());
    assert!(app.discovered_probes().is_empty());
    assert_eq!(app.selected_debugger().unwrap().id, app.selected);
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
    assert!(app.lan.scan.is_some());
    await_frame(&mut app, &ctx, |app| {
        !app.async_ops
            .in_flight(crate::app::async_ops::Operation::LanDiscovery)
    });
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
