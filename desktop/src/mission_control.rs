// SPDX-License-Identifier: BSD-3-Clause

//! Human-in-the-loop state projected from the daemon broker.

use std::{
    collections::{BTreeMap, VecDeque},
    time::{Duration, Instant},
};

use probex_proto::{
    AgentSafetyPolicy, ApprovalRequest, ApprovalResolution, BrokerEvent, PrincipalRole,
    SessionContext, SessionId, SessionSummary,
};

use crate::{
    daemon_control::DaemonStatus,
    mission_view_model::{
        json_number, json_optional_number, parse_color, parse_snapshot, parse_view_rows,
        signal_color,
    },
    task_manager::ProbeTaskManager,
};

const ACTIVITY_LIMIT: usize = 200;
const VIEW_SAMPLE_LIMIT: usize = 8_192;
const VIEW_TRACE_LIMIT: usize = 2_048;
const VIEW_TRACE_RETENTION_MS: f64 = 60_000.0;

#[derive(Clone, Debug)]
pub struct MissionActivity {
    pub at: Instant,
    pub kind: String,
    pub tool: String,
    pub summary: String,
    pub ok: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ViewSample {
    pub time_ms: f64,
    pub values: Vec<Option<f64>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ViewSignal {
    pub id: String,
    pub label: String,
    pub unit: String,
    pub color: [u8; 3],
    pub range: Option<[f64; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewWidgetKind {
    Number,
    Gauge,
    Progress,
    Bars,
    Trend,
    Waveform,
    Digital,
    Xy,
    Status,
    Table,
    Timeline,
    Events,
    CallStack,
    Exception,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ViewWidget {
    pub kind: ViewWidgetKind,
    pub title: Option<String>,
    pub signals: Vec<String>,
    pub window_ms: Option<u32>,
    pub span: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ViewTraceSpan {
    pub start_ms: f64,
    pub end_ms: f64,
    pub lane: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ViewStackFrame {
    pub pc: String,
    pub function: String,
    pub file: Option<String>,
    pub line: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ViewExceptionField {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ViewSnapshot {
    pub core_id: String,
    pub stop_id: Option<u64>,
    pub frames: Vec<ViewStackFrame>,
    pub exception: Vec<ViewExceptionField>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum McpPanel {
    #[default]
    Stdio,
    EmbeddedHttp,
}

pub struct MissionControlState {
    pub daemon: DaemonStatus,
    pub policy: Option<AgentSafetyPolicy>,
    pub agent_online: bool,
    last_agent_activity: Option<Instant>,
    pub ai_read_only: bool,
    pub human_control: bool,
    pub pending_approvals: BTreeMap<u64, ApprovalRequest>,
    approval_received: BTreeMap<u64, Instant>,
    pub focus_external_challenge: bool,
    pub activity: VecDeque<MissionActivity>,
    pub view_samples: VecDeque<ViewSample>,
    pub view_id: Option<u64>,
    pub view_title: String,
    pub view_signals: Vec<ViewSignal>,
    pub view_rows: Vec<Vec<ViewWidget>>,
    pub view_clock_id: Option<String>,
    pub view_trace: Vec<ViewTraceSpan>,
    pub view_snapshot: Option<ViewSnapshot>,
    pub view_window_ms: Option<f64>,
    pub view_follow_live: bool,
    pub view_end_ms: Option<f64>,
    pub sessions: BTreeMap<SessionId, SessionSummary>,
    pub sessions_valid: bool,
    pub sessions_refreshed: Option<Instant>,
    pub last_context: Option<(SessionId, SessionContext)>,
    pub context_refreshed: Option<Instant>,
    pub external_trusted: bool,
    pub external_challenge: String,
    pub confirm_external_restart: bool,
    pub drawer_open: bool,
    pub mcp_panel: McpPanel,
    pub tasks: ProbeTaskManager,
    #[cfg(feature = "embedded-mcp-http")]
    pub embedded_mcp_error: Option<String>,
    #[cfg(feature = "embedded-mcp-http")]
    pub embedded_mcp_url: String,
    #[cfg(feature = "embedded-mcp-http")]
    pub embedded_mcp_token: String,
}

impl MissionControlState {
    pub fn new(daemon: DaemonStatus, policy: Option<AgentSafetyPolicy>) -> Self {
        let ai_read_only = policy.as_ref().is_some_and(|policy| policy.read_only);
        let external_trusted = !daemon.is_external();
        Self {
            daemon,
            policy,
            agent_online: false,
            last_agent_activity: None,
            ai_read_only,
            human_control: false,
            pending_approvals: BTreeMap::new(),
            approval_received: BTreeMap::new(),
            focus_external_challenge: false,
            activity: VecDeque::new(),
            view_samples: VecDeque::new(),
            view_id: None,
            view_title: "Live View".into(),
            view_signals: Vec::new(),
            view_rows: Vec::new(),
            view_clock_id: None,
            view_trace: Vec::new(),
            view_snapshot: None,
            view_window_ms: None,
            view_follow_live: true,
            view_end_ms: None,
            sessions: BTreeMap::new(),
            sessions_valid: false,
            sessions_refreshed: None,
            last_context: None,
            context_refreshed: None,
            external_trusted,
            external_challenge: String::new(),
            confirm_external_restart: false,
            drawer_open: false,
            mcp_panel: McpPanel::Stdio,
            tasks: ProbeTaskManager::default(),
            #[cfg(feature = "embedded-mcp-http")]
            embedded_mcp_error: None,
            #[cfg(feature = "embedded-mcp-http")]
            embedded_mcp_url: "http://127.0.0.1:8765/mcp".into(),
            #[cfg(feature = "embedded-mcp-http")]
            embedded_mcp_token: String::new(),
        }
    }

    pub fn apply_event(&mut self, event: BrokerEvent) {
        match event {
            BrokerEvent::AgentActivity {
                op_id,
                agent_name,
                tool,
                summary,
                phase,
            } => {
                self.agent_online = true;
                self.last_agent_activity = Some(Instant::now());
                self.push_activity(
                    format!("agent:{op_id}:{phase}"),
                    format!("{agent_name} · {tool}"),
                    summary,
                    phase != "failed",
                );
            }
            BrokerEvent::ApprovalRequested { request } => {
                self.push_activity(
                    "approval:requested".into(),
                    request.tool.clone(),
                    request.summary.clone(),
                    true,
                );
                self.approval_received
                    .entry(request.req_id)
                    .or_insert_with(Instant::now);
                self.pending_approvals.insert(request.req_id, request);
            }
            BrokerEvent::ApprovalResolved { req_id, resolution } => {
                self.resolved(req_id);
                let (summary, ok) = match resolution {
                    ApprovalResolution::Allowed => ("Approval allowed".to_owned(), true),
                    ApprovalResolution::Denied { reason } => {
                        (format!("Approval denied: {reason}"), false)
                    }
                    ApprovalResolution::TimedOut => ("Approval timed out".to_owned(), false),
                };
                self.push_activity(
                    "approval:resolved".into(),
                    format!("request {req_id}"),
                    summary,
                    ok,
                );
            }
            BrokerEvent::FaultReportReady { session, report } => self.push_activity(
                "fault-report".into(),
                format!("session {}", session.0),
                report.to_string(),
                true,
            ),
            BrokerEvent::ProbeDisconnected { probe, epoch, at } => self.push_activity(
                "probe-disconnected".into(),
                format!("{probe:?}"),
                format!("Probe disconnected at {at}, epoch {}", epoch.0),
                false,
            ),
            BrokerEvent::LeasePreempted {
                session,
                holder,
                by,
                at,
            } => self.push_activity(
                "lease-preempted".into(),
                format!("session {}", session.0),
                format!("Client {} took control from {} at {at}", by.0, holder.0),
                true,
            ),
            BrokerEvent::ViewCreated {
                view_id,
                layout,
                signals,
            } => self.create_view(view_id, &layout, &signals),
            BrokerEvent::ViewBatch { view_id, samples } => self.extend_view(view_id, samples),
            BrokerEvent::ArmCaptureChunk { .. } | BrokerEvent::ArmCaptureFinished { .. } => {}
            other => self.push_activity(
                "broker".into(),
                "probexd".into(),
                format!("{other:?}"),
                true,
            ),
        }
    }

    /// Activity is observable; a connected but idle client is indistinguishable here.
    pub fn recent_agent_activity(&self, now: Instant) -> bool {
        self.last_agent_activity
            .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(30))
    }

    pub fn tick(&mut self, now: Instant) {
        self.pending_approvals.retain(|id, request| {
            self.approval_received.get(id).is_some_and(|received| {
                now.saturating_duration_since(*received) < Duration::from_millis(request.timeout_ms)
            })
        });
        self.approval_received
            .retain(|id, _| self.pending_approvals.contains_key(id));
        if self
            .activity
            .back()
            .is_some_and(|entry| now.duration_since(entry.at) > Duration::from_secs(30))
        {
            self.agent_online = false;
        }
    }

    pub fn set_policy(&mut self, policy: AgentSafetyPolicy) {
        self.ai_read_only = policy.read_only;
        self.policy = Some(policy);
    }

    pub fn set_sessions(&mut self, sessions: Vec<SessionSummary>) {
        self.sessions = sessions
            .into_iter()
            .map(|session| (session.session, session))
            .collect();
        self.sessions_valid = true;
        self.sessions_refreshed = Some(Instant::now());
    }

    pub fn latest_session(&self) -> Option<SessionSummary> {
        self.sessions.values().next_back().cloned()
    }

    pub fn replace_daemon(&mut self, daemon: DaemonStatus, policy: Option<AgentSafetyPolicy>) {
        if self.daemon.source != daemon.source
            || self.daemon.kernel_server_pid != daemon.kernel_server_pid
        {
            self.pending_approvals.clear();
            self.approval_received.clear();
        }
        self.external_trusted = !daemon.is_external() || daemon.role == Some(PrincipalRole::Human);
        self.human_control = false;
        self.last_agent_activity = None;
        self.daemon = daemon;
        if let Some(policy) = policy {
            self.set_policy(policy);
        }
        self.sessions.clear();
        self.sessions_valid = false;
        self.sessions_refreshed = None;
        self.last_context = None;
        self.context_refreshed = None;
    }

    pub fn approvals_allowed(&self) -> bool {
        !self.daemon.is_external() || self.external_trusted
    }

    pub fn blocked_approval_count(&self) -> usize {
        if self.approvals_allowed() {
            0
        } else {
            self.pending_approvals.len()
        }
    }

    pub fn approval_for_modal(&self) -> Option<(&ApprovalRequest, Duration)> {
        if !self.approvals_allowed() {
            return None;
        }
        self.pending_approvals.values().find_map(|request| {
            let elapsed = self.approval_received.get(&request.req_id)?.elapsed();
            let remaining = Duration::from_millis(request.timeout_ms).checked_sub(elapsed)?;
            (!remaining.is_zero()).then_some((request, remaining))
        })
    }

    pub fn resolved(&mut self, req_id: u64) {
        self.pending_approvals.remove(&req_id);
        self.approval_received.remove(&req_id);
    }

    fn push_activity(&mut self, kind: String, tool: String, summary: String, ok: bool) {
        if self.activity.len() >= ACTIVITY_LIMIT {
            self.activity.pop_front();
        }
        self.activity.push_back(MissionActivity {
            at: Instant::now(),
            kind,
            tool,
            summary,
            ok,
        });
    }

    fn create_view(
        &mut self,
        view_id: u64,
        layout: &serde_json::Value,
        signals: &serde_json::Value,
    ) {
        let title = layout
            .get("title")
            .and_then(serde_json::Value::as_str)
            .filter(|title| !title.trim().is_empty())
            .unwrap_or("Live View")
            .to_owned();
        let parsed_signals = signals
            .as_array()
            .map(|signals| {
                signals
                    .iter()
                    .enumerate()
                    .map(|(index, signal)| {
                        let id = signal
                            .get("id")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("signal")
                            .to_owned();
                        let label = signal
                            .get("label")
                            .and_then(serde_json::Value::as_str)
                            .filter(|label| !label.trim().is_empty())
                            .unwrap_or(id.as_str())
                            .to_owned();
                        let unit = signal
                            .get("unit")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        let color = signal
                            .get("color")
                            .and_then(serde_json::Value::as_str)
                            .and_then(parse_color)
                            .unwrap_or_else(|| signal_color(index));
                        let range = signal
                            .get("range")
                            .and_then(serde_json::Value::as_array)
                            .and_then(|range| {
                                let start = json_number(Some(range.first()?))?;
                                let end = json_number(Some(range.get(1)?))?;
                                (start.is_finite() && end.is_finite() && end > start)
                                    .then_some([start, end])
                            });
                        ViewSignal {
                            id,
                            label,
                            unit,
                            color,
                            range,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let parsed_rows = parse_view_rows(layout);
        let changed = self.view_id != Some(view_id)
            || self.view_title != title
            || self.view_signals != parsed_signals
            || self.view_rows != parsed_rows;
        self.view_id = Some(view_id);
        self.view_title = title;
        self.view_signals = parsed_signals;
        self.view_rows = parsed_rows;
        if changed {
            self.view_samples.clear();
            self.view_clock_id = None;
            self.view_trace.clear();
            self.view_snapshot = None;
            self.view_window_ms = None;
            self.view_end_ms = None;
            self.view_follow_live = true;
        }
    }

    fn ensure_view_signal_count(&mut self, count: usize) {
        while self.view_signals.len() < count {
            let index = self.view_signals.len();
            self.view_signals.push(ViewSignal {
                id: format!("signal{index}"),
                label: format!("Signal {}", index + 1),
                unit: String::new(),
                color: signal_color(index),
                range: None,
            });
        }
    }

    fn extend_view(&mut self, view_id: u64, samples: serde_json::Value) {
        if self.view_id.is_some_and(|active| active != view_id) {
            return;
        }
        if self.view_id.is_none() {
            self.view_id = Some(view_id);
            self.view_title = format!("Live View {view_id}");
        }
        let trace = samples.get("trace").cloned();
        let snapshot = samples.get("snapshot").cloned();
        let values = samples
            .get("samples")
            .and_then(serde_json::Value::as_array)
            .or_else(|| samples.as_array())
            .cloned()
            .unwrap_or_default();
        for sample in values {
            let time_ms = json_number(sample.get("time_ms"))
                .or_else(|| json_number(sample.get("t_ms")))
                .or_else(|| json_number(sample.get("time_ns")).map(|value| value / 1e6))
                .or_else(|| json_number(sample.get("t_ns")).map(|value| value / 1e6));
            let values = sample
                .get("values")
                .and_then(serde_json::Value::as_array)
                .map(|values| values.iter().map(json_optional_number).collect())
                .or_else(|| {
                    let value = json_number(sample.get("value"))?;
                    Some(vec![Some(value)])
                });
            let (Some(time_ms), Some(values)) = (time_ms, values) else {
                continue;
            };
            if !time_ms.is_finite() || values.is_empty() {
                continue;
            }
            self.ensure_view_signal_count(values.len());
            if self.view_samples.len() >= VIEW_SAMPLE_LIMIT {
                self.view_samples.pop_front();
            }
            self.view_samples.push_back(ViewSample { time_ms, values });
        }
        if let Some(trace) = trace {
            self.set_trace(&trace);
        }
        if let Some(snapshot) = snapshot {
            self.view_snapshot = parse_snapshot(&snapshot);
        }
    }

    fn set_trace(&mut self, value: &serde_json::Value) {
        if value.is_null() {
            self.view_clock_id = None;
            self.view_trace.clear();
            return;
        }
        let clock_id = value
            .get("clock_id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        let Some(spans) = value.get("spans").and_then(serde_json::Value::as_array) else {
            return;
        };
        let mut parsed_spans = Vec::new();
        for span in spans {
            let Some(start_ms) = json_number(span.get("start_ms")) else {
                continue;
            };
            let Some(end_ms) = json_number(span.get("end_ms")) else {
                continue;
            };
            let Some(lane) = span.get("lane").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let Some(label) = span.get("label").and_then(serde_json::Value::as_str) else {
                continue;
            };
            if !start_ms.is_finite() || !end_ms.is_finite() || end_ms < start_ms {
                continue;
            }
            let parsed = ViewTraceSpan {
                start_ms,
                end_ms,
                lane: lane.to_owned(),
                label: label.to_owned(),
            };
            parsed_spans.push(parsed);
        }
        let incoming_max = parsed_spans.iter().map(|span| span.end_ms).reduce(f64::max);
        let old_min = self
            .view_trace
            .iter()
            .map(|span| span.start_ms)
            .reduce(f64::min);
        let clock_changed = self.view_clock_id != clock_id;
        let replayed = incoming_max
            .zip(old_min)
            .is_some_and(|(new_max, old_min)| new_max < old_min);
        if clock_changed || replayed {
            self.view_trace.clear();
        }
        self.view_clock_id = clock_id;
        for parsed in parsed_spans {
            if !self.view_trace.contains(&parsed) {
                self.view_trace.push(parsed);
            }
        }
        self.view_trace.sort_by(|left, right| {
            left.start_ms
                .total_cmp(&right.start_ms)
                .then_with(|| left.end_ms.total_cmp(&right.end_ms))
        });
        if let Some(latest) = self
            .view_trace
            .iter()
            .map(|span| span.end_ms)
            .reduce(f64::max)
        {
            let cutoff = latest - VIEW_TRACE_RETENTION_MS;
            self.view_trace.retain(|span| span.end_ms >= cutoff);
        }
        if self.view_trace.len() > VIEW_TRACE_LIMIT {
            self.view_trace
                .drain(..self.view_trace.len() - VIEW_TRACE_LIMIT);
        }
    }
}

#[cfg(test)]
mod tests;
