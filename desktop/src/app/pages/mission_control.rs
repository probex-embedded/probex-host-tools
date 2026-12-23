// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;

type PolicyChange = Box<dyn FnOnce(&mut AgentSafetyPolicy)>;

impl App {
    pub(crate) fn mission_control(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        self.refresh_sessions_if_due();
        kit::page_title(
            ui,
            l.t("AI Control", "AI 控制中心"),
            l.t(
                "Manage AI assistant access, safety approvals and live observability. Use GDB Server from your IDE for source-level stepping.",
                "管理 AI 助手接入、安全审批与实时观测；源码单步调试请通过 GDB Server 接入 IDE。",
            ),
        );

        let daemon = self.mission.daemon.clone();
        if daemon.is_external() && !self.mission.approvals_allowed() {
            self.external_daemon_banner(ui, l, &daemon);
            ui.add_space(8.);
        }

        if !self.mission.pending_approvals.is_empty() {
            self.pending_approval_card(ui, l);
            ui.add_space(8.);
        }

        self.collaboration_status_card(ui, l);
        ui.add_space(8.);
        self.mcp_connection_card(ui);
        ui.add_space(8.);
        self.daemon_diagnostics(ui, l, &daemon);
    }

    fn external_daemon_banner(
        &mut self,
        ui: &mut egui::Ui,
        l: Language,
        daemon: &crate::daemon_control::DaemonStatus,
    ) {
        let mut verify_external = false;
        let mut restart_external = false;
        let visuals = ui.visuals();
        let warning = kit::SemanticPalette::from_visuals(visuals).danger;
        let binding = self
            .async_ops
            .in_flight(crate::app::async_ops::Operation::DaemonBinding);
        egui::Frame::new()
            .fill(visuals.window_fill.lerp_to_gamma(warning, 0.09))
            .stroke(egui::Stroke::new(1_f32, warning))
            .corner_radius(kit::RADIUS_MD)
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.strong(l.t(
                    "Approvals are locked until the external daemon is verified.",
                    "外部 Daemon 完成核验前禁止审批。",
                ));
                ui.label(l.t(
                    "Verify the challenge printed on the daemon TTY, or terminate this kernel-verified process and restart as a managed daemon.",
                    "请核验 Daemon TTY 输出的挑战码，或终止该经内核身份核验的进程并重启为受管 Daemon。",
                ));
                if let Some(path) = &daemon.process_path {
                    ui.weak(path);
                }
                if let Some(command) = &daemon.process_command {
                    kit::code(ui, command);
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(l.t("TTY challenge", "TTY 挑战码"));
                    let challenge = ui.add(
                        egui::TextEdit::singleline(&mut self.mission.external_challenge)
                            .desired_width(140.0)
                            .password(true),
                    );
                    if std::mem::take(&mut self.mission.focus_external_challenge) {
                        challenge.request_focus();
                        challenge.scroll_to_me(Some(egui::Align::Center));
                    }
                    if binding {
                        ui.spinner();
                    }
                    let enter = challenge.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    if ui.add_enabled(!binding, egui::Button::new(l.t("Verify external Human", "核验外部 Human"))).clicked()
                        || (enter && !binding)
                    {
                        verify_external = true;
                    }
                    if ui
                        .add_enabled(!binding, egui::Button::new(if self.mission.confirm_external_restart {
                            l.t("Confirm terminate and restart", "确认终止并重启")
                        } else {
                            l.t(
                                "Terminate external and restart managed",
                                "终止外部实例并重启受管 Daemon",
                            )
                        }))
                        .clicked()
                    {
                        restart_external = true;
                    }
                });
            });
        if verify_external {
            self.verify_external_human();
        }
        if restart_external {
            self.restart_external_daemon();
        }
    }

    fn pending_approval_card(&mut self, ui: &mut egui::Ui, l: Language) {
        kit::card(
            ui,
            l.t("Actions awaiting your approval", "待你确认的操作"),
            |ui| {
                let pending = self
                    .mission
                    .pending_approvals
                    .values()
                    .cloned()
                    .collect::<Vec<_>>();
                let mut decision = None;
                let submitting = self
                    .async_ops
                    .in_flight(crate::app::async_ops::Operation::Approval);
                let warning = kit::SemanticPalette::from_visuals(ui.visuals()).warning;
                for request in pending {
                    egui::Frame::new()
                        .stroke(egui::Stroke::new(1_f32, warning))
                        .corner_radius(egui::CornerRadius::same(5))
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                kit::status(ui, &format!("{:?}", request.risk), warning);
                                ui.monospace(&request.tool);
                                ui.weak(format!("{} ms", request.timeout_ms));
                            });
                            ui.label(egui::RichText::new(&request.summary).strong());
                            egui::CollapsingHeader::new(
                                l.t("Raw parameters (JSON)", "查看原始参数 (JSON)"),
                            )
                            .default_open(false)
                            .show(ui, |ui| kit::code(ui, &request.params.to_string()));
                            if self.mission.approvals_allowed() {
                                if let Some((choice, remember)) =
                                    super::mission_approval::approval_buttons(
                                        ui,
                                        l,
                                        submitting,
                                        request.risk,
                                    )
                                {
                                    decision =
                                        Some((request.req_id, request.risk, choice, remember));
                                }
                            } else {
                                ui.colored_label(
                                ui.visuals().error_fg_color,
                                l.t(
                                    "Approval is blocked until the external Daemon is verified.",
                                    "外部 Daemon 完成核验前禁止审批。",
                                ),
                            );
                            }
                        });
                    ui.add_space(6.);
                }
                if let Some((id, risk, choice, remember)) = decision {
                    self.submit_approval_choice(id, risk, choice, remember);
                }
            },
        );
    }

    fn collaboration_status_card(&mut self, ui: &mut egui::Ui, l: Language) {
        let palette = kit::SemanticPalette::from_visuals(ui.visuals());
        // A lease identifies a client, not its role or the target's execution state.
        let selected = self.selected_probe_key();
        let held = self.mission.sessions_valid
            && self.mission.sessions.values().any(|s| {
                s.control_holder.is_some()
                    && if self.selected.is_empty() {
                        true // No probe selected: report the overall daemon state.
                    } else {
                        selected.as_ref() == Some(&s.probe)
                    }
            });
        let control = if !self.mission.sessions_valid {
            l.t("Unknown", "未知")
        } else if held {
            l.t("Control lease held", "控制权已被占用")
        } else {
            l.t("No control lease", "无人持有控制权")
        };
        let control_color = if held {
            palette.primary
        } else {
            ui.visuals().weak_text_color()
        };
        let (policy, policy_color) =
            if self.mission.daemon.is_external() && !self.mission.approvals_allowed() {
                (
                    l.t(
                        "Approvals locked (external unverified)",
                        "审批已锁定（外部未核验）",
                    ),
                    palette.danger,
                )
            } else if self.mission.ai_read_only {
                (
                    l.t("Strict read-only (locked)", "严格只读（已锁定）"),
                    palette.warning,
                )
            } else {
                (
                    l.t(
                        "Safe read/write (high-risk approval)",
                        "安全读写（高危需审批）",
                    ),
                    palette.success,
                )
            };
        let task = self.mission.tasks.active_for(&self.selected);
        kit::card(
            ui,
            l.t("Current collaboration", "当前协同状态"),
            |ui| {
                ui.columns(3, |columns| {
                    columns[0].label(l.t("Control", "控制权"));
                    columns[0].colored_label(control_color, egui::RichText::new(control).strong());
                    columns[1].label(l.t("AI write policy", "AI 写入策略"));
                    columns[1].colored_label(policy_color, egui::RichText::new(policy).strong());
                    columns[2].label(l.t("Probe task", "探针任务"));
                    if let Some(task) = &task {
                        columns[2].strong(&task.label);
                        columns[2].label(format!("{:.1}s", task.elapsed.as_secs_f64()));
                        if task.cancellable
                            && columns[2].button(l.t("Cancel task", "取消任务")).clicked()
                        {
                            self.cancel_probe_task(task.id);
                        }
                    } else {
                        columns[2].weak(l.t("No exclusive task", "无独占任务"));
                    }
                });
                ui.add_space(6.);
                let mut policy_change: Option<PolicyChange> = None;
                if self.runtime.is_daemon() && self.mission.approvals_allowed() {
                    let current = self.mission.policy.clone().unwrap_or_default();
                    let busy = self
                        .async_ops
                        .in_flight(crate::app::async_ops::Operation::Policy);
                    ui.horizontal_wrapped(|ui| {
                        let mut ro = current.read_only;
                        if ui
                            .add_enabled(
                                !busy,
                                egui::Checkbox::new(&mut ro, l.t("Read-only lock", "AI 只读锁")),
                            )
                            .changed()
                        {
                            policy_change = Some(Box::new(move |p| p.read_only = ro));
                        }
                        let mut erase = current.allow_erase_chip;
                        if ui
                            .add_enabled(
                                !busy && !current.read_only,
                                egui::Checkbox::new(
                                    &mut erase,
                                    l.t("Allow chip erase", "允许全片擦除"),
                                ),
                            )
                            .changed()
                        {
                            policy_change = Some(Box::new(move |p| p.allow_erase_chip = erase));
                        }
                        let mut power = current.allow_power_control;
                        if ui
                            .add_enabled(
                                !busy && !current.read_only,
                                egui::Checkbox::new(
                                    &mut power,
                                    format!(
                                        "{} (≤{} mV)",
                                        l.t("Allow power control", "允许电源控制"),
                                        current.max_voltage_mv
                                    ),
                                ),
                            )
                            .changed()
                        {
                            policy_change = Some(Box::new(move |p| p.allow_power_control = power));
                        }
                        let mut boot = current.allow_bootloader;
                        if ui
                            .add_enabled(
                                !busy && !current.read_only,
                                egui::Checkbox::new(
                                    &mut boot,
                                    l.t("Allow bootloader", "允许进 Bootloader"),
                                ),
                            )
                            .changed()
                        {
                            policy_change = Some(Box::new(move |p| p.allow_bootloader = boot));
                        }
                    });
                    ui.add_space(4.);
                }
                ui.horizontal_wrapped(|ui| {
                    if !self.mission.view_samples.is_empty()
                        && ui.button(l.t("Open Live View", "打开实时视图")).clicked()
                    {
                        self.page = Page::View;
                    }
                    ui.toggle_value(
                        &mut self.mission.drawer_open,
                        l.t("Toggle AI activity drawer", "展开/收起 AI 活动抽屉"),
                    );
                });
                if let Some(mutate) = policy_change {
                    self.update_agent_policy(mutate);
                }
            },
        );
    }

    fn daemon_diagnostics(
        &self,
        ui: &mut egui::Ui,
        l: Language,
        daemon: &crate::daemon_control::DaemonStatus,
    ) {
        let badge = if daemon.is_managed() {
            "Managed"
        } else if daemon.is_external() {
            "External"
        } else {
            "In-process"
        };
        egui::CollapsingHeader::new(format!(
            "{} · {badge}",
            l.t(
                "Backend services and advanced diagnostics",
                "后台服务与高级诊断"
            )
        ))
        .default_open(false)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!(
                    "role={}",
                    daemon
                        .role
                        .map_or_else(|| "none".into(), |role| format!("{role:?}"))
                ));
                ui.label(format!(
                    "managed_pid={}",
                    daemon
                        .managed_child_pid
                        .map_or_else(|| "—".into(), |pid| pid.to_string())
                ));
                ui.label(format!(
                    "kernel_pid={}",
                    daemon
                        .kernel_server_pid
                        .map_or_else(|| "—".into(), |pid| pid.to_string())
                ));
                ui.label(format!(
                    "bootstrap_peer_pid={}",
                    daemon
                        .bootstrap_peer_pid
                        .map_or_else(|| "—".into(), |pid| pid.to_string())
                ));
            });
            ui.label(&daemon.message);
            if let Some(path) = &daemon.process_path {
                ui.weak(path);
            }
            if let Some(command) = &daemon.process_command {
                kit::code(ui, command);
            }
            ui.separator();
            ui.strong(l.t("Daemon sessions", "Daemon 会话"));
            if self.mission.sessions.is_empty() {
                ui.weak(l.t("No active daemon sessions.", "当前没有活动 Daemon 会话。"));
            }
            for session in self.mission.sessions.values() {
                ui.horizontal_wrapped(|ui| {
                    ui.monospace(format!("#{}", session.session.0));
                    ui.label(format!("{:?}", session.probe));
                    ui.label(format!(
                        "{} {}",
                        l.t("Target core", "目标核"),
                        session.target
                    ));
                    ui.label(format!("{:?} · {} Hz", session.transport, session.clock_hz));
                    ui.label(format!(
                        "{} {}",
                        l.t("Observers", "观察者"),
                        session.observer_count
                    ));
                });
            }
            ui.separator();
            ui.strong(l.t("Recent probe task history", "最近探针任务历史"));
            let history = self
                .mission
                .tasks
                .history()
                .cloned()
                .rev()
                .take(8)
                .collect::<Vec<_>>();
            if history.is_empty() {
                ui.weak(l.t("No task history yet.", "暂无任务历史。"));
            }
            for task in history {
                ui.horizontal_wrapped(|ui| {
                    ui.monospace(format!("#{}", task.id));
                    ui.label(crate::app::i18n::task_state(l, task.state));
                    ui.label(task.label);
                    ui.weak(format!("{:.1}s", task.elapsed.as_secs_f64()));
                });
            }
        });
    }

    #[cfg(feature = "embedded-mcp-http")]
    pub(crate) fn start_embedded_mcp(&mut self) {
        if self.embedded_mcp.is_some() {
            return;
        }
        self.mission.embedded_mcp_error = None;
        let port = self.prefs.mcp_http_port_or_default();
        let token = if self.prefs.mcp_http_require_auth {
            if self.prefs.mcp_http_token.trim().is_empty() {
                match crate::embedded_mcp::fresh_token() {
                    Ok(generated) => {
                        self.prefs.mcp_http_token = generated;
                        self.save_prefs();
                    }
                    Err(error) => {
                        self.error = Some(error);
                        return;
                    }
                }
            }
            Some(self.prefs.mcp_http_token.clone())
        } else {
            None
        };
        self.run_async(
            crate::app::async_ops::Operation::EmbeddedMcp,
            move || {
                crate::embedded_mcp::EmbeddedMcp::start(
                    std::net::Ipv4Addr::LOCALHOST.into(),
                    port,
                    token,
                )
            },
            |app, result| match result {
                Ok(server) => {
                    app.mission.embedded_mcp_url = server.url.clone();
                    app.mission.embedded_mcp_token = server.token.clone().unwrap_or_default();
                    app.embedded_mcp = Some(server);
                }
                Err(error) => app.mission.embedded_mcp_error = Some(error),
            },
        );
    }

    #[cfg(feature = "embedded-mcp-http")]
    pub(crate) fn poll_embedded_mcp(&mut self) {
        let Some(result) = self.embedded_mcp.as_mut().and_then(|s| s.finished_result()) else {
            return;
        };
        self.embedded_mcp = None;
        self.mission.embedded_mcp_url.clear();
        self.mission.embedded_mcp_token.clear();
        let stopped = self
            .prefs
            .language
            .t("MCP listener stopped", "MCP 监听器已停止");
        self.mission.embedded_mcp_error = Some(match result {
            Ok(()) => stopped.to_owned(),
            Err(reason) => format!("{stopped}: {reason}"),
        });
    }

    #[cfg(feature = "embedded-mcp-http")]
    pub(crate) fn stop_embedded_mcp(&mut self) {
        if let Some(mut server) = self.embedded_mcp.take() {
            self.mission.embedded_mcp_error = None;
            self.mission.embedded_mcp_url.clear();
            self.mission.embedded_mcp_token.clear();
            self.run_async(
                crate::app::async_ops::Operation::EmbeddedMcp,
                move || server.stop(),
                |app, result| {
                    if let Err(error) = result {
                        app.mission.embedded_mcp_error = Some(error);
                    }
                },
            );
        }
    }
}
