// SPDX-License-Identifier: BSD-3-Clause

use super::async_ops::Operation;
use super::*;
pub(super) mod lan;

const PREFIX: &str = "tcp://";
const TCP_PRODUCT: &str = "ProbeX TCP";

pub(super) fn endpoint(input: &str) -> Option<ProbeInfo> {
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
    identify(&mut probe, None);
    Some(probe)
}

pub(super) fn identify(probe: &mut ProbeInfo, profile: Option<u8>) {
    // An address can be reused by a different board between inspections.
    let product = match profile {
        Some(16) => probex_runtime::PROBEX_WIFI_PRODUCT,
        Some(7) => "ProbeX Ethernet",
        _ => TCP_PRODUCT,
    };
    probe.label = product.into();
    probe.product = Some(product.into());
}

pub(crate) fn label(probe: &ProbeInfo) -> String {
    let addr = probe.id.strip_prefix(PREFIX).unwrap_or(&probe.id);
    format!("{} · {addr}", probe.label)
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
        if tcp {
            self.refresh_interfaces();
        } else {
            self.lan.cancel();
        }
        self.error = None;
        let id = if tcp {
            String::new()
        } else {
            self.usb_selection().unwrap_or_default()
        };
        self.select_probe(id);
    }

    pub(super) fn refresh_interfaces(&mut self) {
        self.lan.cancel();
        self.run_async(Operation::Interfaces, lan::interfaces, |app, result| {
            app.lan.install(result);
        });
    }

    // Only keep a device in the regular inventory once the user has chosen it.
    pub(super) fn discovered_probes(&self) -> Vec<ProbeInfo> {
        let Some(scan) = self.lan.scan.as_ref().filter(|_| self.tcp_mode) else {
            return Vec::new();
        };
        scan.found
            .lock()
            .unwrap()
            .values()
            .filter(|probe| !self.devices.iter().any(|p| p.id == probe.id))
            .cloned()
            .collect()
    }

    fn scan_lan(&mut self) {
        let adapters = self.lan.adapters().to_vec();
        let scan = Arc::new(lan::Scan::default());
        let job = scan.clone();
        let active = scan.clone();
        if self.run_async(
            Operation::LanDiscovery,
            move || job.run(adapters),
            move |app, result| {
                if app
                    .lan
                    .scan
                    .as_ref()
                    .is_some_and(|s| Arc::ptr_eq(s, &active))
                {
                    active.refresh_known(&mut app.devices);
                    app.lan.error = result.err();
                }
            },
        ) {
            self.lan.error = None;
            self.lan.scan = Some(scan);
        }
    }

    fn lan_controls(&mut self, ui: &mut egui::Ui, enabled: bool) {
        let l = self.prefs.language;
        let loading = self.async_ops.in_flight(Operation::Interfaces);
        let scanning = self.async_ops.in_flight(Operation::LanDiscovery);
        ui.horizontal_wrapped(|ui| {
            ui.label(l.t("Interface / subnet", "网卡 / 网段"));
            ui.add_enabled_ui(!loading && !scanning, |ui| {
                let all = format!(
                    "{} ({})",
                    l.t("All interfaces", "所有网卡"),
                    self.lan.interfaces.len()
                );
                let selected = if loading {
                    l.t("Loading…", "读取中…").to_owned()
                } else if self.lan.interfaces.is_empty() {
                    l.t("No active IPv4 interface", "没有可用的 IPv4 网卡")
                        .to_owned()
                } else {
                    self.lan
                        .selected
                        .as_ref()
                        .map(lan::Interface::label)
                        .unwrap_or_else(|| all.clone())
                };
                ComboBox::from_id_salt("lan-interface")
                    .width(ui.available_width().clamp(150., 370.))
                    .truncate()
                    .selected_text(&selected)
                    .show_ui(ui, |ui| {
                        let mut changed = ui
                            .selectable_value(&mut self.lan.selected, None, all)
                            .changed();
                        for adapter in &self.lan.interfaces {
                            changed |= ui
                                .selectable_value(
                                    &mut self.lan.selected,
                                    Some(adapter.clone()),
                                    adapter.label(),
                                )
                                .changed();
                        }
                        if changed {
                            self.lan.error = None;
                            self.lan.scan = None;
                        }
                    })
                    .response
                    .on_hover_text(selected);
                if ui.button(l.t("Refresh", "刷新")).clicked() {
                    self.refresh_interfaces();
                }
            });
            if scanning {
                ui.spinner();
                if let Some(scan) = &self.lan.scan {
                    ui.label(format!(
                        "{} {}/{}",
                        l.t("Checked", "已检查"),
                        scan.progress(),
                        scan.total()
                    ));
                    ui.ctx().request_repaint_after(Duration::from_millis(120));
                    if ui
                        .add_enabled(!scan.stopped(), egui::Button::new(l.t("Stop", "停止")))
                        .clicked()
                    {
                        scan.stop();
                    }
                }
            } else if ui
                .add_enabled(
                    !loading && !self.lan.interfaces.is_empty(),
                    egui::Button::new(l.t("Scan LAN", "扫描局域网")),
                )
                .clicked()
            {
                self.scan_lan();
            }
        });
        if self
            .lan
            .adapters()
            .iter()
            .any(|i| i.scan_net() != i.local.trunc())
        {
            ui.weak(l.t(
                "On large networks only the local /24 is scanned. Enter other addresses manually.",
                "大网段仅扫描各网卡所在的 /24。其他地址请直接输入 IP 连接。",
            ));
        }
        if let Some(e) = &self.lan.error {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("{} · {e}", l.t("LAN scan incomplete", "局域网扫描未完成")),
            );
        }
        if let Some(scan) = &self.lan.scan {
            if !scanning && scan.stopped() {
                ui.weak(l.t("Scan stopped", "已停止扫描"));
            } else if !scanning && scan.limited() {
                ui.weak(l.t(
                    "Scan limit reached. Select one interface or enter the address manually.",
                    "已达扫描上限，结果可能不完整。请单选网卡或直接输入 IP。",
                ));
            }
            let count = scan.found.lock().unwrap().len();
            if count == 0 {
                if !self.async_ops.in_flight(Operation::LanDiscovery)
                    && self.lan.error.is_none()
                    && !scan.stopped()
                    && !scan.limited()
                {
                    ui.weak(l.t(
                        "No ProbeX replied on port 7799. For a custom port enter host:port above.",
                        "未发现响应 7799 端口的 ProbeX。自定义端口请在上方输入地址和端口。",
                    ));
                }
            } else if self.hardware.is_none() {
                ui.strong(format!(
                    "{} · {}",
                    l.t("ProbeX devices found", "已发现 ProbeX 探针"),
                    count
                ));
            } else {
                let found = scan.found.lock().unwrap().clone();
                ui.horizontal_wrapped(|ui| {
                    ui.label(l.t("LAN probes", "局域网探针"));
                    for (ip, probe) in found {
                        if ui
                            .add_enabled(
                                enabled,
                                egui::Button::new(format!("{} · {ip}", probe.label)),
                            )
                            .clicked()
                        {
                            self.connect_tcp(probe);
                        }
                    }
                });
            }
        }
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
            self.lan_controls(ui, enabled);
        }
        ui.add_space(5.);
    }

    fn connect_tcp(&mut self, probe: ProbeInfo) {
        let id = probe.id.clone();
        if self.selected == id {
            self.inspect();
            return;
        }
        self.select_probe(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tcp_product_follows_the_last_inspection() {
        let mut probe = endpoint("lab.local").unwrap();
        assert_eq!(probe.label, "ProbeX TCP");
        for (id, name) in [
            (Some(16), "ProbeX WiFi"),
            (Some(7), "ProbeX Ethernet"),
            (None, "ProbeX TCP"),
        ] {
            identify(&mut probe, id);
            assert_eq!(probe.label, name);
            assert_eq!(probe.product.as_deref(), Some(name));
            assert_eq!(probe.id, "tcp://lab.local:7799");
        }
    }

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
}
