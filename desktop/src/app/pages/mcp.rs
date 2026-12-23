// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;
use crate::mission_control::McpPanel;

// Render the same reported catalog data for both frontends. An older external
// binary can pass its handshake without having reported its build profile.
fn mcp_capability_line(ui: &mut egui::Ui, l: Language, profile: &serde_json::Value) {
    let features = [
        (
            "analysis",
            "probex_symbol_inspect",
            l.t("ELF symbols", "ELF 符号"),
        ),
        (
            "analysis",
            "probex_peripheral_read",
            l.t("SVD registers", "SVD 寄存器"),
        ),
        (
            "analysis",
            "probex_diagnose_fault",
            l.t("Fault analysis", "故障分析"),
        ),
        ("monitoring", "probex_rtt", "RTT"),
        (
            "monitoring",
            "probex_cpu_monitor",
            l.t("CPU monitor", "CPU 监视"),
        ),
        ("monitoring", "probex_view", l.t("Views", "视图")),
    ];
    let names: Vec<_> = features
        .iter()
        .filter_map(|(group, tool, label)| {
            profile[*group]
                .as_array()?
                .iter()
                .any(|item| item.as_str() == Some(*tool))
                .then_some(*label)
        })
        .collect();
    if !names.is_empty() {
        ui.weak(names.join(" · ")).on_hover_text(l.t(
            "Analysis and monitoring tools in this catalog, not a probe or target check.",
            "当前目录中的分析与监视工具，不代表已验证探针或目标板。",
        ));
    }
}

impl App {
    pub(crate) fn mcp_connection_card(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        kit::card(
            ui,
            l.t("Connect an AI assistant (MCP)", "接入 AI 助手（MCP）"),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(
                        &mut self.mission.mcp_panel,
                        McpPanel::Stdio,
                        l.t("stdio (Recommended)", "stdio（推荐）"),
                    );
                    ui.selectable_value(
                        &mut self.mission.mcp_panel,
                        McpPanel::EmbeddedHttp,
                        l.t("Embedded HTTP (Optional)", "内嵌 HTTP（可选）"),
                    );
                });
                ui.separator();
                match self.mission.mcp_panel {
                    McpPanel::Stdio => self.mcp_stdio_panel(ui),
                    McpPanel::EmbeddedHttp => self.mcp_embedded_panel(ui),
                }
            },
        );
    }

    pub(crate) fn stdio_check_key(&self) -> egui::Id {
        egui::Id::new((
            self.mcp_path.trim(),
            &self.selected,
            self.probe_selection_revision,
        ))
    }

    fn mcp_stdio_panel(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        file_field(
            ui,
            l,
            l.t("Executable", "可执行程序"),
            &mut self.mcp_path,
            "probex-mcp",
            &[],
        );
        let key = self.stdio_check_key();
        if self.mcp_check_key.is_some_and(|old| old != key) {
            self.mcp_check_key = None;
            self.mcp_test = None;
        }
        let probe = if self.selected.is_empty() {
            "any".to_owned()
        } else {
            self.selected.clone()
        };
        let config = serde_json::json!({
            "mcpServers": {
                "probex": {
                    "command": self.mcp_path.trim(),
                    "args": ["--probe", probe]
                }
            }
        });
        let config = serde_json::to_string_pretty(&config).unwrap_or_default();
        kit::caption(ui, l.t("Configuration preview", "配置预览"));
        kit::code(ui, &config);
        ui.horizontal_wrapped(|ui| {
            kit::copy_button(
                ui,
                "mcp-stdio-config",
                l.t("Copy configuration", "一键复制配置"),
                crate::app::i18n::copied(l),
                &config,
            );
            if ui
                .add_enabled(
                    !self.mcp_checking && !self.mcp_path.trim().is_empty(),
                    egui::Button::new(l.t("Test connection", "测试连接")),
                )
                .clicked()
            {
                let Some(task_id) = self.begin_task(
                    crate::task_manager::TaskKind::McpCheck,
                    "MCP stdio handshake",
                    false,
                ) else {
                    return;
                };
                self.mcp_check_key = Some(key);
                self.mcp_checking = true;
                self.mcp_task = Some(task_id);
                self.mcp_test = None;
                let tx = self.tx.clone();
                let program = self.mcp_path.trim().to_owned();
                let probe = probe;
                thread::spawn(move || {
                    let _ = tx.send(Message::McpDone(crate::mcp::check(&program, &probe)));
                });
            }
            if self.mcp_checking {
                ui.spinner();
            }
        });
        if let Some(result) = &self.mcp_test {
            match result {
                Ok(catalog) => {
                    let count = catalog.count;
                    kit::status(
                        ui,
                        &format!(
                            "{} · {count} {}",
                            l.t("Handshake passed", "握手通过"),
                            l.t("tools", "个工具")
                        ),
                        kit::SemanticPalette::from_visuals(ui.visuals()).success,
                    );
                    if let Some(profile) = &catalog.profile {
                        mcp_capability_line(ui, l, profile);
                        if let Some(compiled) =
                            profile["cortex_m_flash_programming_compiled"].as_bool()
                        {
                            ui.weak(if compiled {
                                l.t(
                                    "Cortex-M Flash programming: included.",
                                    "此可执行程序包含 Cortex-M Flash 烧录。",
                                )
                            } else {
                                l.t(
                                    "Cortex-M Flash programming: not included.",
                                    "此可执行程序不包含 Cortex-M Flash 烧录。",
                                )
                            });
                        }
                    } else {
                        ui.weak(l.t(
                            "This executable did not report its build capabilities.",
                            "此可执行程序未报告编译能力。",
                        ));
                    }
                }
                Err(error) => {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            }
        }
        ui.label(l.t(
            "The MCP client starts this process and connects over stdio.",
            "MCP 客户端会启动此进程，并通过 stdio 连接。",
        ));
    }

    fn mcp_embedded_panel(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        #[cfg(feature = "embedded-mcp-http")]
        {
            ui.label(l.t(
                "Connect an MCP client to this Desktop over HTTP.",
                "通过 HTTP 将 MCP 客户端接入此 Desktop。",
            ));
            static PROFILE: std::sync::LazyLock<serde_json::Value> =
                std::sync::LazyLock::new(|| {
                    probex_mcp::tools::surface_profile(crate::embedded_mcp::INITIAL_TOOLSET)
                });
            kit::caption(ui, l.t("Default catalog", "默认工具目录"));
            mcp_capability_line(ui, l, &PROFILE);
            if PROFILE["cortex_m_flash_programming_compiled"] == false {
                ui.horizontal_wrapped(|ui| {
                    ui.weak(l.t(
                        "Cortex-M Flash programming is not included in this embedded MCP build.",
                        "此版本的内嵌 MCP 不支持 Cortex-M Flash 烧录。",
                    ));
                    if ui.link(l.t("Open Programmer", "打开烧录器")).clicked() {
                        self.page = Page::Programmer;
                    }
                });
            }
            if let Some(reason) = &self.mission.embedded_mcp_error {
                ui.colored_label(ui.visuals().error_fg_color, reason);
            }
            if let Some(server) = &self.embedded_mcp {
                if !server.daemon_backed {
                    ui.label(l.t(
                        "Direct mode: activity and views are not sent to Desktop.",
                        "直连模式：活动和视图不会同步到 Desktop。",
                    ));
                }
                ui.label(format!("Endpoint: {}", self.mission.embedded_mcp_url));
                let has_token = !self.mission.embedded_mcp_token.is_empty();
                if has_token {
                    ui.label(format!("Bearer token: {}", self.mission.embedded_mcp_token));
                } else {
                    ui.weak(l.t(
                        "Loopback open mode (no Bearer token required on 127.0.0.1).",
                        "本机回环免令牌模式（127.0.0.1 免鉴权直连）。",
                    ));
                }
                let config = if has_token {
                    serde_json::json!({
                        "url": self.mission.embedded_mcp_url,
                        "headers": {
                            "Authorization": format!("Bearer {}", self.mission.embedded_mcp_token)
                        }
                    })
                } else {
                    serde_json::json!({
                        "url": self.mission.embedded_mcp_url
                    })
                };
                let config = serde_json::to_string_pretty(&config).unwrap_or_default();
                kit::code(ui, &config);
                ui.horizontal_wrapped(|ui| {
                    kit::copy_button(
                        ui,
                        "mcp-http-config",
                        l.t("Copy HTTP MCP config", "复制 HTTP MCP 配置"),
                        crate::app::i18n::copied(l),
                        &config,
                    );
                    if ui
                        .button(l.t("Stop embedded MCP", "停止内嵌 MCP"))
                        .clicked()
                    {
                        self.stop_embedded_mcp();
                    }
                });
            } else if self.async_ops.embedded_mcp_pending() {
                ui.spinner();
            } else {
                let mut prefs_changed = false;
                ui.horizontal_wrapped(|ui| {
                    ui.label(l.t("Port", "端口"));
                    let mut port = self.prefs.mcp_http_port_or_default();
                    if ui
                        .add(egui::DragValue::new(&mut port).range(1024..=65535))
                        .changed()
                    {
                        self.prefs.mcp_http_port = port;
                        prefs_changed = true;
                    }
                    if ui
                        .checkbox(
                            &mut self.prefs.mcp_http_require_auth,
                            l.t(
                                "Require Bearer token (optional on localhost)",
                                "需要 Bearer 令牌（本机可选）",
                            ),
                        )
                        .changed()
                    {
                        if self.prefs.mcp_http_require_auth
                            && self.prefs.mcp_http_token.trim().is_empty()
                        {
                            if let Ok(token) = crate::embedded_mcp::fresh_token() {
                                self.prefs.mcp_http_token = token;
                            }
                        }
                        prefs_changed = true;
                    }
                });
                if self.prefs.mcp_http_require_auth {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(l.t("Token", "令牌"));
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.prefs.mcp_http_token)
                                    .desired_width(260.0),
                            )
                            .changed()
                        {
                            prefs_changed = true;
                        }
                        if ui.button(l.t("Regenerate", "重新生成")).clicked() {
                            if let Ok(token) = crate::embedded_mcp::fresh_token() {
                                self.prefs.mcp_http_token = token;
                                prefs_changed = true;
                            }
                        }
                    });
                }
                if prefs_changed {
                    self.save_prefs();
                }
                if ui
                    .button(l.t("Start embedded MCP", "启动内嵌 MCP"))
                    .clicked()
                {
                    self.start_embedded_mcp();
                }
            }
        }
        #[cfg(not(feature = "embedded-mcp-http"))]
        {
            ui.label(l.t(
                "Rebuild Desktop with --features embedded-mcp-http to enable the in-process HTTP MCP listener.",
                "使用 --features embedded-mcp-http 重新构建 Desktop 可启用进程内 HTTP MCP。",
            ));
        }
    }
}

#[cfg(test)]
mod ai_box_tests {
    use super::*;

    fn draw(app: &mut App, ctx: &egui::Context, page: fn(&mut App, &mut egui::Ui)) -> String {
        ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| page(app, ui));
        })
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.job.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
    }

    #[test]
    fn stdio_feedback_belongs_to_checked_executable_and_probe() {
        let ctx = egui::Context::default();
        let mut app = crate::app::e2e_tests::mock_app(&ctx);
        app.prefs.language = Language::English;
        app.mcp_path = "first".into();
        app.mcp_check_key = Some(app.stdio_check_key());
        app.mcp_test = Some(Ok(crate::mcp::Catalog {
            count: 7,
            profile: None,
        }));
        assert!(draw(&mut app, &ctx, App::mcp_stdio_panel).contains("Handshake passed"));
        app.mcp_path = "second".into();
        assert!(!draw(&mut app, &ctx, App::mcp_stdio_panel).contains("Handshake passed"));
        app.tx
            .send(Message::McpDone(Ok(crate::mcp::Catalog {
                count: 7,
                profile: None,
            })))
            .unwrap();
        app.poll();
        assert!(app.mcp_test.is_none());
        app.mcp_check_key = Some(app.stdio_check_key());
        app.probe_selection_revision += 1;
        app.tx
            .send(Message::McpDone(Err("obsolete failure".into())))
            .unwrap();
        app.poll();
        assert!(!draw(&mut app, &ctx, App::mcp_stdio_panel).contains("obsolete failure"));
        // Test fixture injects the result; no process is launched.
        app.mcp_check_key = Some(app.stdio_check_key());
        app.tx
            .send(Message::McpDone(Ok(crate::mcp::Catalog {
                count: 9,
                profile: None,
            })))
            .unwrap();
        app.poll();
        assert!(draw(&mut app, &ctx, App::mcp_stdio_panel).contains("9 tools"));
    }

    #[cfg(feature = "embedded-mcp-http")]
    #[test]
    fn stdio_uses_external_catalog_and_older_executables_remain_unknown() {
        use crate::mcp::Catalog;
        let ctx = egui::Context::default();
        let mut app = crate::app::e2e_tests::mock_app(&ctx);
        app.prefs.language = Language::English;
        let profile = probex_mcp::tools::surface_profile(probex_mcp::Toolset::Debug);
        let mut list = serde_json::json!({"tools":[], "_meta":{"io.github.probex-embedded/capabilities":profile}});
        // The chosen binary may have a different feature build than Desktop.
        list["_meta"]["io.github.probex-embedded/capabilities"]
            ["cortex_m_flash_programming_compiled"] = true.into();
        app.mcp_test = Some(Ok(Catalog::from_list(&list).unwrap()));
        let shown = draw(&mut app, &ctx, App::mcp_stdio_panel);
        assert!(
            shown.contains("ELF symbols")
                && shown.contains("Cortex-M Flash programming: included.")
        );
        assert!(!shown.contains("CPU monitor") && !shown.contains("Open Programmer"));
        for legacy in [
            serde_json::json!({"tools":[]}),
            serde_json::json!({"tools":[],"_meta":{"io.github.probex-embedded/capabilities":{"version":9}}}),
        ] {
            app.mcp_test = Some(Ok(Catalog::from_list(&legacy).unwrap()));
            let old = draw(&mut app, &ctx, App::mcp_stdio_panel);
            assert!(
                old.contains("Handshake passed")
                    && old.contains("did not report its build capabilities")
            );
            assert!(!old.contains("Cortex-M Flash programming:") && !old.contains("ELF symbols"));
        }
    }

    #[cfg(feature = "embedded-mcp-http")]
    #[test]
    fn unavailable_embedded_flash_link_only_navigates() {
        if probex_mcp::CORTEX_M_FLASH_ENABLED {
            return;
        }
        let ctx = egui::Context::default();
        let mut app = crate::app::e2e_tests::mock_app(&ctx);
        app.prefs.language = Language::English;
        app.page = Page::MissionControl;
        let before = (
            app.selected.clone(),
            app.hpm_board.clone(),
            app.program_mode,
            app.probe_selection_revision,
        );
        let frame = |app: &mut App, events| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000., 720.),
                )),
                events,
                ..Default::default()
            };
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.mcp_embedded_panel(ui));
            })
            .shapes
        };
        frame(&mut app, vec![]);
        let shapes = frame(&mut app, vec![]);
        let pos = shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == "Open Programmer" => {
                    Some(s.shape.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("navigation link");
        assert!(app.page == Page::MissionControl);
        for pressed in [true, false] {
            frame(
                &mut app,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        assert!(app.page == Page::Programmer);
        assert!(
            before
                == (
                    app.selected.clone(),
                    app.hpm_board.clone(),
                    app.program_mode,
                    app.probe_selection_revision
                )
        );
        assert!(!app.target_actions.has_confirmation() && !app.transfer_busy());
        assert!(app.embedded_mcp.is_none());
    }

    #[cfg(feature = "embedded-mcp-http")]
    #[test]
    fn stopped_worker_replaces_endpoint_with_inline_cause_without_opening_listener() {
        let ctx = egui::Context::default();
        let mut app = crate::app::e2e_tests::mock_app(&ctx);
        app.prefs.language = Language::English;
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            rx.recv().unwrap();
            Err(std::io::Error::other("fixture listener failure"))
        });
        app.embedded_mcp = Some(crate::embedded_mcp::EmbeddedMcp::mock_worker(worker));
        app.mission.embedded_mcp_url = "fixture endpoint".into();
        let running = draw(&mut app, &ctx, App::mcp_embedded_panel);
        assert!(running.contains("Stop embedded MCP") && running.contains("fixture endpoint"));
        assert!(running.contains("Direct mode: activity and views are not sent to Desktop."));
        assert_eq!(
            running.contains("Cortex-M Flash programming is not included"),
            !probex_mcp::CORTEX_M_FLASH_ENABLED,
        );
        app.embedded_mcp.as_mut().unwrap().daemon_backed = true;
        let broker = draw(&mut app, &ctx, App::mcp_embedded_panel);
        assert!(!broker.contains("Direct mode:") && broker.contains("Stop embedded MCP"));
        tx.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while app.embedded_mcp.is_some() {
            app.poll_embedded_mcp();
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        let stopped = draw(&mut app, &ctx, App::mcp_embedded_panel);
        assert!(
            stopped.contains("Start embedded MCP") && stopped.contains("fixture listener failure")
        );
        assert!(!stopped.contains("Stop embedded MCP") && !stopped.contains("fixture endpoint"));
        assert!(!stopped.contains("Direct mode:"));
        assert!(app.error.is_none());
    }

    #[test]
    fn held_or_stale_session_does_not_claim_ai_is_debugging() {
        use probex_proto::{ClientId, ProbeKey, SessionId, SessionSummary};
        let ctx = egui::Context::default();
        let mut app = crate::app::e2e_tests::mock_app(&ctx);
        app.prefs.language = Language::English;
        app.selected.clear();
        app.mission.set_sessions(vec![SessionSummary {
            session: SessionId(1),
            probe: ProbeKey::Serial("fixture".into()),
            target: 0,
            transport: TransportType::Jtag4Wire,
            clock_hz: 1_000_000,
            control_holder: Some(ClientId(1)),
            observer_count: 0,
        }]);
        let active = draw(&mut app, &ctx, App::mission_control);
        assert!(active.contains("Control lease held") && !active.contains("AI debugging"));
        app.mission.sessions_valid = false;
        let stale = draw(&mut app, &ctx, App::mission_control);
        assert!(stale.contains("Unknown") && !stale.contains("Control lease held"));
    }
}
