// SPDX-License-Identifier: BSD-3-Clause

use super::async_ops::Operation;
use super::*;
mod lan;

const PREFIX: &str = "tcp://";

fn endpoint(input: &str) -> Option<ProbeInfo> {
    let input = input.trim();
    let addr = input.strip_prefix(PREFIX).unwrap_or(input);
    let (host, port) = addr.rsplit_once(':').unwrap_or((addr, "7799"));
    if !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port = port.parse::<u16>().ok()?;
    if port == 0 || !addr.is_ascii() || host.len() > 253 {
        return None;
    }
    // Permit DNS names and dotted IPv4. Never resolve a name on the UI thread.
    if host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        host.parse::<std::net::Ipv4Addr>().ok()?;
    } else if !host.split('.').all(|s| {
        (1..=63).contains(&s.len())
            && !s.starts_with('-')
            && !s.ends_with('-')
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }) {
        return None;
    }
    let uri = format!("tcp://{}:{port}", host.to_ascii_lowercase());
    let mut probe = probex_transport_native::resolve_proxy_probe(&uri)?.description();
    probe.label = "ProbeX Ethernet".into();
    Some(probe)
}

pub(crate) fn label(probe: &ProbeInfo) -> String {
    match probe.id.strip_prefix(PREFIX) {
        Some(addr) => format!("TCP · {addr}"),
        None => format!("{} · {}", probe.label, probe.id),
    }
}

impl App {
    pub(super) fn usb_selection(&self) -> Option<String> {
        let mut usb = self.devices.iter().filter(|p| !p.id.starts_with(PREFIX));
        if let Some(previous) = usb.clone().find(|p| p.id == self.last_usb) {
            return Some(previous.id.clone());
        }
        let first = usb.next()?;
        usb.next().is_none().then(|| first.id.clone())
    }

    pub(super) fn switch_transport(&mut self, tcp: bool) {
        self.focus_tcp = tcp;
        if self.tcp_mode == tcp {
            return;
        }
        self.tcp_mode = tcp;
        self.error = None;
        let id = if tcp {
            String::new()
        } else {
            self.usb_selection().unwrap_or_default()
        };
        self.select_probe(id);
    }

    pub(super) fn scan_lan(&mut self) {
        self.lan_results = None;
        self.run_async(Operation::LanDiscovery, lan::discover, |app, result| {
            app.lan_results = Some(result);
        });
    }

    pub(crate) fn tcp_controls(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let enabled = !self.pending && !self.busy();
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(l.t("Debugger", "调试器"))
                    .heading()
                    .strong(),
            );
            ui.separator();
            let mut tcp = self.tcp_mode;
            if ui
                .add_enabled_ui(enabled, |ui| {
                    kit::segmented(ui, &mut tcp, &[(false, "USB"), (true, "TCP")])
                })
                .inner
            {
                self.switch_transport(tcp);
            }
            if !tcp {
                return;
            }
            let active = self.selected.starts_with(PREFIX);
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.tcp_address)
                    .hint_text(l.t("IP or host:7799", "IP 或主机名:7799"))
                    .char_limit(266)
                    .desired_width(280.0_f32.min((ui.available_width() - 12.).max(90.))),
            );
            if std::mem::take(&mut self.focus_tcp) {
                edit.request_focus();
            }
            let submit = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let candidate = endpoint(&self.tcp_address);
            let same = candidate.as_ref().is_some_and(|p| p.id == self.selected);
            let text = if same {
                l.t("Reconnect", "重新连接")
            } else {
                l.t("Connect", "连接")
            };
            let clicked = kit::primary_enabled(ui, enabled && candidate.is_some(), text).clicked();
            if enabled && (submit || clicked) {
                if let Some(probe) = candidate.as_ref() {
                    self.connect_tcp(probe.clone());
                }
            }
            let scanning = self.async_ops.in_flight(Operation::LanDiscovery);
            if ui
                .add_enabled(!scanning, egui::Button::new(l.t("Scan LAN", "扫描局域网")))
                .clicked()
            {
                self.scan_lan();
            }
            if scanning {
                ui.spinner();
            }
            if active
                && ui
                    .add_enabled(enabled, egui::Button::new(l.t("Disconnect", "断开")))
                    .clicked()
            {
                let id = self.selected.clone();
                self.probe_disappeared(&id);
                self.error = None;
            }
            if !self.tcp_address.trim().is_empty() && candidate.is_none() {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    l.t(
                        "Check host and port (1–65535)",
                        "请检查主机地址和端口（1–65535）",
                    ),
                );
            } else if !active {
                ui.weak(l.t("Default port 7799", "默认端口 7799"));
            }
        });
        if self.tcp_mode {
            let mut choice = None;
            match &self.lan_results {
                Some(Ok(results)) if results.is_empty() => {
                    ui.weak(l.t(
                        "No matching DHCP names found. Enter the probe IP directly.",
                        "未找到匹配的 DHCP 主机名，请直接输入探针 IP。",
                    ));
                }
                Some(Ok(results)) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(l.t("LAN probes", "局域网探针"));
                        for (ip, name) in results {
                            if ui
                                .add_enabled(enabled, egui::Button::new(format!("{name} · {ip}")))
                                .clicked()
                            {
                                choice = endpoint(&ip.to_string());
                            }
                        }
                    });
                }
                Some(Err(e)) => {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        format!("{} · {e}", l.t("LAN discovery failed", "局域网发现失败")),
                    );
                }
                None => {}
            }
            if let Some(probe) = choice {
                self.connect_tcp(probe);
            }
        }
        ui.add_space(5.);
    }

    fn connect_tcp(&mut self, probe: ProbeInfo) {
        let id = probe.id.clone();
        if self.selected == id {
            self.inspect();
            return;
        }
        if !self.devices.iter().any(|p| p.id == id) {
            self.devices.push(probe);
        }
        self.select_probe(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_probe_endpoints_only() {
        assert_eq!(
            endpoint(" 192.168.11.30 ").unwrap().id,
            "tcp://192.168.11.30:7799"
        );
        assert_eq!(
            endpoint("tcp://Probe-X.local:1234").unwrap().id,
            "tcp://probe-x.local:1234"
        );
        for bad in [
            "",
            "unix:///tmp/demo",
            "http://example",
            "a:0",
            "a:+1234",
            "a:65536",
            "a:b",
            "192.168.1.999",
            "host/path",
            "a b",
            ":7799",
        ] {
            assert!(endpoint(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn usb_is_default_and_scan_does_not_override_tcp_mode() {
        let ctx = egui::Context::default();
        let mut app = crate::app::e2e_tests::mock_app(&ctx);
        assert!(!app.tcp_mode);
        let mut usb = endpoint("lab.local").unwrap();
        usb.id = "USB-test".into();
        app.switch_transport(true);
        app.discovery_task = Some(Default::default());
        app.apply_probe_inventory(Ok(vec![usb.clone()]));
        assert!(app.selected.is_empty() && app.tcp_mode);
        app.switch_transport(false);
        assert_eq!(app.selected, usb.id);
        app.switch_transport(true);
        assert!(app.selected.is_empty());
        usb.id = "USB-second".into();
        app.devices.push(usb);
        app.switch_transport(false);
        assert_eq!(app.selected, "USB-test");
    }

    #[test]
    fn usb_refresh_keeps_tcp_until_disconnect() {
        let ctx = egui::Context::default();
        let mut app = crate::app::e2e_tests::mock_app(&ctx);
        let probe = endpoint("lab.local").unwrap();
        app.switch_transport(true);
        app.selected = probe.id.clone();
        app.devices = vec![probe.clone()];
        for _ in 0..2 {
            app.discovery_task = Some(Default::default());
            app.apply_probe_inventory(Ok(vec![]));
            assert_eq!(app.devices.len(), 1);
            assert_eq!(app.selected, probe.id);
            assert!(app.inspection_task.is_none());
        }
        app.probe_disappeared(&probe.id);
        assert!(app.devices.is_empty());
        assert!(app.selected.is_empty());
    }

    #[test]
    #[ignore = "requires PROBEX_TCP_HIL and a connected ProbeX Ethernet"]
    fn desktop_tcp_inspect() {
        let id = std::env::var("PROBEX_TCP_HIL").unwrap();
        let ctx = egui::Context::default();
        let mut app = App::with_daemon(
            &ctx,
            Preferences::default(),
            crate::daemon_control::DaemonSession::for_test(probex_runtime::RuntimeClient::open()),
            None,
        );
        let wait = |app: &mut App| {
            let start = Instant::now();
            while app.discovery_task.is_some() || app.inspection_task.is_some() {
                app.poll();
                assert!(start.elapsed() < Duration::from_secs(12), "desktop timeout");
                thread::sleep(Duration::from_millis(2));
            }
        };
        wait(&mut app);
        let probe = endpoint(&id).unwrap();
        app.connect_tcp(probe.clone());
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
}
