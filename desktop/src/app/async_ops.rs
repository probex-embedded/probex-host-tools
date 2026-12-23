// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use crate::daemon_control::DaemonSession;
use probex_proto::{ApprovalResolution, CoreKey, LeaseGrantResult, LeaseType, SessionId};
use probex_runtime::RuntimeClient;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Operation {
    Interfaces,
    LanDiscovery,
    Sessions,
    SessionContext,
    Control,
    Policy,
    Approval,
    DaemonBinding,
    PackImport,
    DfpImport,
    ScriptExport,
    InspectorRead,
    InspectorElf,
    InspectorSymbol,
    InspectorSvd,
    InspectorExport,
    FileWatch,
    FileSnapshot,
    ProjectOpen,
    ProjectSave,
    VoltageWrite,
    VoltageRead,
    ProbeMaintenance,
    DiagnosticExport,
    TargetAction,
    WatchSymbols,
    WatchExport,
    #[cfg(feature = "embedded-mcp-http")]
    EmbeddedMcp,
    ValidateImage,
    InspectImage,
}

impl Operation {
    fn remains_on_rebind(self) -> bool {
        match self {
            Self::Interfaces
            | Self::LanDiscovery
            | Self::PackImport
            | Self::DfpImport
            | Self::ScriptExport
            | Self::ValidateImage
            | Self::InspectImage
            | Self::WatchSymbols
            | Self::WatchExport
            | Self::FileWatch
            | Self::ProjectOpen
            | Self::ProjectSave
            | Self::DiagnosticExport
            | Self::InspectorExport
            | Self::InspectorElf
            | Self::InspectorSvd => true,
            #[cfg(feature = "embedded-mcp-http")]
            Self::EmbeddedMcp => true,
            _ => false,
        }
    }
}

#[derive(Default)]
pub(crate) struct AsyncOps {
    generation: u64,
    running: BTreeSet<Operation>,
    pending_files: std::collections::BTreeMap<Operation, ApplyResult>,
    broker_stop: Option<Sender<()>>,
    repaint: egui::Context,
}

impl AsyncOps {
    pub(crate) fn with_context(repaint: egui::Context) -> Self {
        Self {
            repaint,
            ..Self::default()
        }
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    #[cfg(feature = "embedded-mcp-http")]
    pub(crate) fn embedded_mcp_pending(&self) -> bool {
        self.in_flight(Operation::EmbeddedMcp)
    }

    pub(crate) fn in_flight(&self, operation: Operation) -> bool {
        self.running.contains(&operation)
    }

    fn begin(&mut self, operation: Operation) -> bool {
        self.running.insert(operation)
    }

    fn rebind(&mut self) {
        self.generation += 1;
        self.running
            .retain(|operation| operation.remains_on_rebind());
    }
}

type ApplyResult = Box<dyn FnOnce(&mut App) + Send>;

pub(crate) struct AsyncResult {
    operation: Operation,
    generation: u64,
    apply: ApplyResult,
}

impl App {
    pub(crate) fn run_async<T: Send + 'static>(
        &mut self,
        operation: Operation,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
        apply: impl FnOnce(&mut Self, Result<T, String>) + Send + 'static,
    ) -> bool {
        if !self.async_ops.begin(operation) {
            return false;
        }
        let generation = self.async_ops.generation();
        let tx = self.tx.clone();
        let repaint = self.async_ops.repaint.clone();
        thread::spawn(move || {
            // Always deliver completion, including after an unwind. The normal
            // callback also releases any associated probe reservation.
            let result = crate::task_manager::run_worker(work);
            let _ = tx.send(Message::Async(AsyncResult {
                operation,
                generation,
                apply: Box::new(move |app| apply(app, result)),
            }));
            repaint.request_repaint();
        });
        true
    }

    /// File selection is replaceable. Keep at most one reader and the newest pending request.
    pub(crate) fn read_latest<T: Send + 'static>(
        &mut self,
        operation: Operation,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
        apply: impl FnOnce(&mut Self, Result<T, String>) + Send + 'static,
    ) {
        debug_assert!(operation.remains_on_rebind());
        if self.async_ops.in_flight(operation) {
            self.async_ops.pending_files.insert(
                operation,
                Box::new(move |app| {
                    app.run_async(operation, work, apply);
                }),
            );
        } else {
            self.run_async(operation, work, apply);
        }
    }

    pub(crate) fn apply_async_result(&mut self, result: AsyncResult) {
        let local = result.operation.remains_on_rebind();
        if (local || self.async_ops.generation() == result.generation)
            && self.async_ops.running.remove(&result.operation)
        {
            if let Some(next) = self.async_ops.pending_files.remove(&result.operation) {
                next(self);
            } else {
                (result.apply)(self);
            }
        }
    }

    pub(crate) fn start_broker_events(&mut self) {
        self.async_ops.broker_stop = None;
        if !self.runtime.is_daemon() {
            return;
        }
        let generation = self.async_ops.generation();
        let mut runtime = self.runtime.clone();
        let tx = self.tx.clone();
        let repaint = self.async_ops.repaint.clone();
        let (stop, stopped) = mpsc::channel();
        self.async_ops.broker_stop = Some(stop);
        thread::spawn(move || {
            let Ok(events) = runtime.subscribe_broker_events() else {
                return;
            };
            while stopped.try_recv() == Err(mpsc::TryRecvError::Empty) {
                match events.recv_timeout(Duration::from_millis(100)) {
                    Ok(event) => {
                        if tx.send(Message::Broker(generation, event)).is_err() {
                            break;
                        }
                        repaint.request_repaint();
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });
    }

    pub(crate) fn refresh_sessions_if_due(&mut self) {
        if !self.runtime.is_daemon()
            || self.async_ops.in_flight(Operation::DaemonBinding)
            || self
                .mission
                .sessions_refreshed
                .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
        {
            return;
        }
        let mut runtime = self.runtime.clone();
        self.run_async(
            Operation::Sessions,
            move || runtime.list_sessions().map_err(format_error),
            |app, result| match result {
                Ok(sessions) => app.mission.set_sessions(sessions),
                Err(error) => {
                    app.mission.sessions_valid = false;
                    app.mission.sessions_refreshed = Some(Instant::now());
                    let label = app
                        .prefs
                        .language
                        .t("Session inventory unavailable", "无法获取会话列表");
                    app.note = format!("{label} · {error}");
                }
            },
        );
    }

    pub(crate) fn sync_context_if_due(&mut self) {
        self.refresh_sessions_if_due();
        if !self.runtime.is_daemon()
            || self.async_ops.in_flight(Operation::DaemonBinding)
            || self.async_ops.in_flight(Operation::SessionContext)
            || self
                .mission
                .context_refreshed
                .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
        {
            return;
        }
        self.mission.context_refreshed = Some(Instant::now());
        let Some(key) = self.selected_probe_key() else {
            return;
        };
        let Some(session) = self
            .mission
            .sessions
            .values()
            .rev()
            .find(|session| session.probe == key)
        else {
            return;
        };
        let catalog = self
            .gdb_device()
            .map(|(catalog, _, _)| catalog)
            .or(self.cortex.catalog.as_deref());
        let selected = self.program_target.target();
        let device = selected.and_then(|target| match target {
            Target::Catalog { device, .. } => {
                catalog.and_then(|catalog| catalog.devices.get(*device))
            }
            Target::Board(_) => None,
        });
        let board = selected.and_then(|target| match target {
            Target::Board(name) => Some(name.clone()),
            Target::Catalog { .. } => None,
        });
        let chip = device.map(|device| device.name.clone());
        let core = match device {
            Some(device) if probex_cortex::catalog::is_cortex_m(&device.core) => {
                CoreKey::ArmAp(device.ap)
            }
            _ => CoreKey::RiscvHart(session.target),
        };
        let elf_path = (!self.cortex.firmware.trim().is_empty())
            .then(|| PathBuf::from(self.cortex.firmware.trim()));
        let svd_path = (!self.svd.trim().is_empty()).then(|| PathBuf::from(self.svd.trim()));
        let flash_ranges = selected
            .and_then(|target| match target {
                Target::Catalog { device, bank } => {
                    let device = catalog?.devices.get(*device)?;
                    let bank = bank
                        .and_then(|bank| device.banks.get(bank))
                        .or_else(|| device.banks.first())?;
                    let size = bank.size?;
                    probex_proto::AddressRange::new(u64::from(bank.start), u64::from(size))
                }
                Target::Board(_) => None,
            })
            .into_iter()
            .collect::<Vec<_>>();
        let has_context = chip.is_some()
            || board.is_some()
            || elf_path.is_some()
            || svd_path.is_some()
            || !flash_ranges.is_empty();
        if !has_context {
            return;
        }
        let mut context = probex_proto::SessionContext {
            chip: chip.clone(),
            board: board.clone(),
            flash_ranges,
            ..Default::default()
        };
        context.cores.insert(
            core,
            probex_proto::CoreContext {
                elf_path: elf_path.clone(),
                svd_path,
                chip,
                board,
                ..Default::default()
            },
        );
        if self
            .mission
            .last_context
            .as_ref()
            .is_some_and(|(id, previous)| *id == session.session && previous == &context)
        {
            return;
        }
        let mut runtime = self.runtime.clone();
        let session = session.session;
        let l = self.prefs.language;
        self.run_async(
            Operation::SessionContext,
            move || {
                let applied = patch_session_context(
                    runtime.request(&IpcRequest::PatchSessionContext {
                        session,
                        context: context.clone(),
                    }),
                    l,
                )?;
                Ok::<_, String>((context, applied))
            },
            move |app, result| match result {
                Ok((context, true)) => app.mission.last_context = Some((session, context)),
                Ok((_, false)) => {
                    app.mission.sessions.remove(&session);
                    if app
                        .mission
                        .last_context
                        .as_ref()
                        .is_some_and(|(id, _)| *id == session)
                    {
                        app.mission.last_context = None;
                    }
                    app.mission.context_refreshed = None;
                    app.mission.sessions_refreshed = None;
                }
                Err(error) => {
                    let label = app
                        .prefs
                        .language
                        .t("Context sync failed", "上下文同步失败");
                    app.note = format!("{label} · {error}");
                }
            },
        );
    }

    fn adopt_daemon_session(&mut self, session: DaemonSession) {
        let client = session.client.clone();
        #[cfg(unix)]
        let policy = client.daemon_policy();
        #[cfg(not(unix))]
        let policy = None;
        self.rtt.set_runtime(client.clone());
        self.runtime = client;
        self.mission.replace_daemon(session.status.clone(), policy);
        self._daemon_session = session;
        self.target_actions.invalidate_confirmation();
        self.file_watch.disarm();
        self.inspector.clear_target();
        self.async_ops.rebind();
        self.start_broker_events();
        self.refresh_sessions_if_due();
        self.refresh();
    }

    pub(crate) fn toggle_human_control(&mut self) {
        if self.async_ops.in_flight(Operation::DaemonBinding) {
            return;
        }
        let mut runtime = self.runtime.clone();
        let acquire = !self.mission.human_control;
        let l = self.prefs.language;
        self.run_async(
            Operation::Control,
            move || change_human_control(&mut runtime, acquire, l),
            move |app, result| {
                app.mission.sessions_refreshed = None;
                match result {
                    Ok(note) => {
                        app.mission.human_control = acquire;
                        app.note = note;
                    }
                    Err(error) => app.error = Some(error),
                }
            },
        );
    }

    pub(crate) fn verify_external_human(&mut self) {
        if self.mission.tasks.is_any_probe_busy() || self.busy() || self.pending {
            self.error = Some(
                self.prefs
                    .language
                    .t(
                        "Finish the current probe operation before verifying the daemon.",
                        "请先完成当前探针操作，再核验 Daemon。",
                    )
                    .into(),
            );
            return;
        }
        let challenge = self.mission.external_challenge.trim().to_owned();
        if challenge.is_empty() {
            self.error = Some(
                self.prefs
                    .language
                    .t(
                        "Enter the challenge printed by the external probexd.",
                        "请输入外部 probexd 打印的挑战码。",
                    )
                    .into(),
            );
            return;
        }
        self.run_async(
            Operation::DaemonBinding,
            move || DaemonSession::connect_external_human(challenge),
            |app, result| match result {
                Ok(session) => {
                    app.mission.external_challenge.clear();
                    app.adopt_daemon_session(session);
                    app.note = app
                        .prefs
                        .language
                        .t(
                            "External probexd verified as Human.",
                            "外部 probexd 已完成 Human 身份核验。",
                        )
                        .into();
                }
                Err(error) => app.error = Some(error),
            },
        );
    }

    pub(crate) fn restart_external_daemon(&mut self) {
        if self.mission.tasks.is_any_probe_busy()
            || self.busy()
            || self.pending
            || self.async_ops.in_flight(Operation::DaemonBinding)
        {
            return;
        }
        if !self.mission.confirm_external_restart {
            self.mission.confirm_external_restart = true;
            self.note = self
                .prefs
                .language
                .t(
                    "Click the restart button again to terminate the verified external daemon.",
                    "再次点击重启按钮，终止已核验进程身份的外部 Daemon。",
                )
                .into();
            return;
        }
        self.mission.confirm_external_restart = false;
        let status = self._daemon_session.status.clone();
        self.run_async(
            Operation::DaemonBinding,
            move || DaemonSession::restart_external_as_managed(&status),
            |app, result| match result {
                Ok((session, warning)) => {
                    app.adopt_daemon_session(session);
                    if let Some(warning) = warning {
                        app.error = Some(warning);
                    } else {
                        app.note = app
                            .prefs
                            .language
                            .t(
                                "External probexd replaced by a managed daemon.",
                                "外部 probexd 已替换为受管 Daemon。",
                            )
                            .into();
                    }
                }
                Err(error) => app.error = Some(error),
            },
        );
    }

    pub(crate) fn set_ai_read_only(&mut self, read_only: bool) {
        self.update_agent_policy(|policy| policy.read_only = read_only);
    }

    pub(crate) fn update_agent_policy(&mut self, mutate: impl FnOnce(&mut AgentSafetyPolicy)) {
        if self.async_ops.in_flight(Operation::DaemonBinding) {
            return;
        }
        let mut policy = self
            .mission
            .policy
            .clone()
            .unwrap_or_else(|| AgentSafetyPolicy {
                allowed_artifact_roots: vec![PathBuf::from("/")],
                ..AgentSafetyPolicy::default()
            });
        mutate(&mut policy);
        let mut runtime = self.runtime.clone();
        self.run_async(
            Operation::Policy,
            move || ipc_response(runtime.request(&IpcRequest::OverrideAgentPolicy { policy })),
            move |app, response| {
                let l = app.prefs.language;
                match response {
                    Ok(IpcResponse::AgentPolicy { policy }) => app.mission.set_policy(policy),
                    Ok(_) => {
                        app.error =
                            Some(l.t("Unexpected policy response", "收到异常策略响应").into())
                    }
                    Err(error) => {
                        let label = l.t("Could not update Agent policy", "无法更新 Agent 策略");
                        app.error = Some(format!("{label} · {error}"));
                    }
                }
            },
        );
    }

    pub(crate) fn submit_approval_choice(
        &mut self,
        req_id: u64,
        risk: ApprovalRisk,
        decision: ApprovalDecision,
        remember: bool,
    ) {
        if !self.mission.approvals_allowed()
            || !self.mission.pending_approvals.contains_key(&req_id)
            || self.async_ops.in_flight(Operation::DaemonBinding)
        {
            return;
        }
        let next_policy = if remember && matches!(decision, ApprovalDecision::Allow) {
            Some({
                let mut policy = self
                    .mission
                    .policy
                    .clone()
                    .unwrap_or_else(|| AgentSafetyPolicy {
                        allowed_artifact_roots: vec![PathBuf::from("/")],
                        ..AgentSafetyPolicy::default()
                    });
                match risk {
                    ApprovalRisk::EraseChip => policy.allow_erase_chip = true,
                    ApprovalRisk::Power => policy.allow_power_control = true,
                    ApprovalRisk::Bootloader => policy.allow_bootloader = true,
                    _ => {}
                }
                policy
            })
        } else {
            None
        };
        let mut runtime = self.runtime.clone();
        let l = self.prefs.language;
        self.run_async(
            Operation::Approval,
            move || {
                let approval = ipc_response(
                    runtime.request(&IpcRequest::SubmitApprovalDecision { req_id, decision }),
                )?;
                let updated_policy = next_policy
                    .filter(|_| {
                        matches!(
                            &approval,
                            IpcResponse::ApprovalResolved {
                                resolution: ApprovalResolution::Allowed,
                                ..
                            }
                        )
                    })
                    .map(|policy| {
                        match ipc_response(
                            runtime.request(&IpcRequest::OverrideAgentPolicy { policy }),
                        )? {
                            IpcResponse::AgentPolicy { policy } => Ok(policy),
                            _ => Err(l
                                .t("Unexpected policy response", "收到异常策略响应")
                                .to_owned()),
                        }
                    });
                Ok((approval, updated_policy))
            },
            move |app, response| {
                let l = app.prefs.language;
                match response {
                    Ok((IpcResponse::ApprovalResolved { resolution, .. }, updated_policy)) => {
                        app.mission.resolved(req_id);
                        let label = l.t("Approval", "审批");
                        let result = match resolution {
                            ApprovalResolution::Allowed => l.t("Allowed", "已允许").to_owned(),
                            ApprovalResolution::Denied { reason } => {
                                let denied = l.t("Denied", "已拒绝");
                                format!("{denied} · {reason}")
                            }
                            ApprovalResolution::TimedOut => l.t("Timed out", "已超时").into(),
                        };
                        app.note = format!("{label} #{req_id} · {result}");
                        match updated_policy {
                            Some(Ok(policy)) => {
                                app.mission.set_policy(policy);
                                app.note.push_str(
                                    l.t(" · Daemon settings updated", " · probexd 设置已更新"),
                                );
                            }
                            Some(Err(error)) => {
                                let message =
                                    l.t("Could not confirm settings update", "未能确认设置已更新");
                                app.note.push_str(&format!(" · {message}: {error}"));
                            }
                            None => {}
                        }
                    }
                    Ok(_) => {
                        app.error = Some(
                            l.t("Unexpected approval response", "收到异常审批响应")
                                .into(),
                        )
                    }
                    Err(error) => {
                        let label = l.t("Could not submit approval", "无法提交审批");
                        app.error = Some(format!("{label} · {error}"));
                    }
                }
            },
        );
    }
}

fn ipc_response(
    response: Result<IpcResponse, probex_proto::ClientError>,
) -> Result<IpcResponse, String> {
    match response {
        Ok(IpcResponse::Error { error }) => Err(error.to_string()),
        Ok(response) => Ok(response),
        Err(error) => Err(error.to_string()),
    }
}

fn expect_ok(
    response: Result<IpcResponse, probex_proto::ClientError>,
    l: Language,
) -> Result<(), String> {
    match ipc_response(response)? {
        IpcResponse::Ok => Ok(()),
        other => {
            let label = l.t("Unexpected daemon response", "收到异常 Daemon 响应");
            Err(format!("{label} · {other:?}"))
        }
    }
}

/// Apply a session context patch, treating a detached session as a stale
/// inventory entry rather than a user-facing failure.
fn patch_session_context(
    response: Result<IpcResponse, probex_proto::ClientError>,
    l: Language,
) -> Result<bool, String> {
    use probex_proto::{ClientError, DaemonError};

    if matches!(
        &response,
        Ok(IpcResponse::Error {
            error: DaemonError::SessionNotFound { .. }
        }) | Err(ClientError::Daemon(DaemonError::SessionNotFound { .. }))
    ) {
        return Ok(false);
    }
    expect_ok(response, l)?;
    Ok(true)
}

fn change_human_control(
    runtime: &mut RuntimeClient,
    acquire: bool,
    l: Language,
) -> Result<String, String> {
    let sessions = runtime.list_sessions().map_err(format_error)?;
    if acquire {
        let session = sessions
            .iter()
            .find(|session| session.control_holder.is_some())
            .or_else(|| sessions.last())
            .ok_or(l.t(
                "No active daemon session to take control of",
                "没有可接管的 Daemon 会话",
            ))?;
        match ipc_response(runtime.request(&IpcRequest::PreemptControl {
            session: session.session,
            target_client: session.control_holder,
        }))? {
            IpcResponse::LeaseGranted {
                result: LeaseGrantResult::Granted,
            } => Ok(format!(
                "{} #{}",
                l.t("Human control acquired for session", "已接管会话"),
                session.session.0
            )),
            other => {
                let label = l.t("Control was not granted", "未授予控制权");
                Err(format!("{label} · {other:?}"))
            }
        }
    } else {
        let mut errors = Vec::new();
        for session in &sessions {
            if let Err(error) = release_control(runtime, session.session, l) {
                errors.push(error);
            }
        }
        if errors.is_empty() {
            Ok(format!(
                "{} · {} {}",
                l.t("Human control released", "已释放人工控制权"),
                sessions.len(),
                l.t("session(s)", "个会话"),
            ))
        } else {
            Err(errors.join("\n"))
        }
    }
}

fn release_control(
    runtime: &mut RuntimeClient,
    session: SessionId,
    l: Language,
) -> Result<(), String> {
    expect_ok(
        runtime.request(&IpcRequest::ReleaseLease {
            session,
            lease_type: LeaseType::Control,
        }),
        l,
    )
    .map_err(|error| {
        let label = l.t(
            "Could not release control for session",
            "无法释放会话控制权",
        );
        format!("{label} #{} · {error}", session.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use probex_proto::{ClientError, DaemonError};

    #[test]
    fn repeating_session_refresh_while_in_flight_dispatches_once() {
        let mut ops = AsyncOps::default();
        let dispatched = (0..5).filter(|_| ops.begin(Operation::Sessions)).count();
        assert_eq!(dispatched, 1);
        ops.running.remove(&Operation::Sessions);
        assert!(ops.begin(Operation::Sessions));
    }

    #[test]
    fn stale_session_context_patch_is_treated_as_detached() {
        let l = Language::English;
        let missing = || DaemonError::SessionNotFound { session: 2 };
        for response in [
            Ok(IpcResponse::Error { error: missing() }),
            Err(ClientError::Daemon(missing())),
        ] {
            assert_eq!(patch_session_context(response, l), Ok(false));
        }

        let mut runtime = RuntimeClient::with_responder(|_, _| IpcResponse::Ok);
        let response = runtime.request(&IpcRequest::PatchSessionContext {
            session: SessionId(2),
            context: probex_proto::SessionContext::default(),
        });
        assert_eq!(patch_session_context(response, l), Ok(true));
    }

    #[test]
    fn other_context_patch_errors_are_still_reported() {
        let l = Language::English;
        let response = Ok(IpcResponse::Error {
            error: DaemonError::Other {
                message: "boom".into(),
            },
        });
        let error = patch_session_context(response, l).unwrap_err();
        assert!(error.contains("boom"), "{error}");
    }
}
