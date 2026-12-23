// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use crate::daemon_control::DaemonSource;
use probex_proto::{ApprovalRisk, CoreKey, ProbeEpoch, SessionId};

fn status() -> DaemonStatus {
    DaemonStatus {
        source: DaemonSource::Managed,
        managed_child_pid: Some(10),
        kernel_server_pid: Some(10),
        bootstrap_peer_pid: Some(1),
        process_path: Some("/usr/bin/probexd".into()),
        process_command: Some("probexd --human-bootstrap-fd 3".into()),
        role: Some(PrincipalRole::Human),
        message: "managed".into(),
    }
}

#[test]
fn external_observer_blocks_approvals_until_verified() {
    let mut external = status();
    external.source = DaemonSource::External;
    external.role = Some(PrincipalRole::ObserverOnly);
    let mut state = MissionControlState::new(external.clone(), None);
    assert!(!state.approvals_allowed());
    external.role = Some(PrincipalRole::Human);
    state.replace_daemon(external, None);
    assert!(state.approvals_allowed());
}

#[test]
fn unverified_external_daemon_does_not_open_blocking_approval_modal() {
    let mut external = status();
    external.source = DaemonSource::External;
    external.role = Some(PrincipalRole::ObserverOnly);
    let mut state = MissionControlState::new(external.clone(), None);
    state.apply_event(BrokerEvent::ApprovalRequested {
        request: ApprovalRequest {
            req_id: 9,
            tool: "test_request".into(),
            risk: ApprovalRisk::Control,
            summary: "test approval".into(),
            params: serde_json::Value::Null,
            timeout_ms: 1000,
        },
    });

    assert!(state.approval_for_modal().is_none());
    assert_eq!(state.pending_approvals.len(), 1);
    assert_eq!(state.blocked_approval_count(), 1);

    external.role = Some(PrincipalRole::Human);
    state.replace_daemon(external, None);
    assert_eq!(state.approval_for_modal().unwrap().0.req_id, 9);
    assert_eq!(state.blocked_approval_count(), 0);

    state.tick(Instant::now() + Duration::from_secs(2));
    assert!(state.approval_for_modal().is_none());
    assert!(state.pending_approvals.is_empty());
}

#[test]
fn managed_human_role_does_not_imply_control_lease() {
    let state = MissionControlState::new(status(), None);
    assert_eq!(state.daemon.role, Some(PrincipalRole::Human));
    assert!(!state.human_control);
}

#[test]
fn approval_and_view_events_project_into_human_state() {
    let mut state = MissionControlState::new(status(), Some(AgentSafetyPolicy::default()));
    state.apply_event(BrokerEvent::ApprovalRequested {
        request: ApprovalRequest {
            req_id: 7,
            tool: "probex_probe_power_set".into(),
            risk: ApprovalRisk::Power,
            summary: "set 5 V".into(),
            params: serde_json::json!({"millivolts": 5000}),
            timeout_ms: 30_000,
        },
    });
    assert!(state.pending_approvals.contains_key(&7));
    state.apply_event(BrokerEvent::ViewBatch {
        view_id: 1,
        samples: serde_json::json!({"samples":[{"time_ms":1.5,"value":42}]}),
    });
    assert_eq!(state.view_samples.back().unwrap().values[0], Some(42.0));
    state.apply_event(BrokerEvent::ApprovalResolved {
        req_id: 7,
        resolution: ApprovalResolution::Allowed,
    });
    assert!(state.pending_approvals.is_empty());
}

#[test]
fn agent_activity_marks_agent_online_until_idle_tick() {
    let mut state = MissionControlState::new(status(), None);
    state.apply_event(BrokerEvent::AgentActivity {
        op_id: 1,
        agent_name: "test-agent".into(),
        tool: "probex_read_memory".into(),
        summary: "read".into(),
        phase: "started".into(),
    });
    assert!(state.agent_online);
    state.activity.back_mut().unwrap().at = Instant::now() - Duration::from_secs(31);
    state.tick(Instant::now());
    assert!(!state.agent_online);
}

#[test]
fn recent_activity_keeps_agent_online_even_when_old_history_exists() {
    let mut state = MissionControlState::new(status(), None);
    let now = Instant::now();
    state.apply_event(BrokerEvent::AgentActivity {
        op_id: 1,
        agent_name: "test-agent".into(),
        tool: "probex_read_memory".into(),
        summary: "old".into(),
        phase: "completed".into(),
    });
    state.apply_event(BrokerEvent::AgentActivity {
        op_id: 2,
        agent_name: "test-agent".into(),
        tool: "probex_session_status".into(),
        summary: "recent".into(),
        phase: "completed".into(),
    });
    state.activity.front_mut().unwrap().at = now - Duration::from_secs(60);
    state.activity.back_mut().unwrap().at = now - Duration::from_secs(1);
    state.tick(now);
    assert!(state.agent_online);
    state.activity.back_mut().unwrap().at = now - Duration::from_secs(31);
    state.tick(now);
    assert!(!state.agent_online);
}

#[test]
fn unrelated_broker_events_do_not_crash_projection() {
    let mut state = MissionControlState::new(status(), None);
    state.apply_event(BrokerEvent::BreakpointsUpdated {
        session: SessionId(1),
        revision: 2,
    });
    state.apply_event(BrokerEvent::SymbolsUpdated {
        session: SessionId(1),
        core: CoreKey::RiscvHart(0),
        revision: 3,
    });
    state.apply_event(BrokerEvent::TargetStopped {
        session: SessionId(1),
        core: CoreKey::RiscvHart(0),
        snapshot: probex_proto::StopSnapshot {
            hart: 0,
            state: probex_proto::TargetState::Halted,
            context_revision: None,
            stop: None,
        },
    });
    assert_eq!(state.activity.len(), 3);
    let _ = ProbeEpoch(1);
}

#[test]
fn mock_agent_mission_chain_projects_activity_approval_and_view() {
    let mut state = MissionControlState::new(status(), Some(AgentSafetyPolicy::default()));
    let (task, _) = state
        .tasks
        .begin_probe(
            "mock-probe",
            crate::task_manager::TaskKind::CortexFlash,
            "mock flash",
            true,
        )
        .unwrap();
    for (op_id, tool) in [
        (1, "probex_session_open"),
        (2, "probex_symbols_load"),
        (3, "probex_flash"),
        (4, "probex_rtt_wait_for_pattern"),
    ] {
        state.apply_event(BrokerEvent::AgentActivity {
            op_id,
            agent_name: "mock-agent".into(),
            tool: tool.into(),
            summary: format!("{tool} completed"),
            phase: "completed".into(),
        });
    }
    state.apply_event(BrokerEvent::ApprovalRequested {
        request: ApprovalRequest {
            req_id: 11,
            tool: "probex_probe_power_set".into(),
            risk: ApprovalRisk::Power,
            summary: "mock 3.3 V".into(),
            params: serde_json::json!({"probe":"mock","millivolts":3300}),
            timeout_ms: 30_000,
        },
    });
    state.apply_event(BrokerEvent::ViewBatch {
        view_id: 5,
        samples: serde_json::json!({"samples":[
            {"time_ms":0.0,"value":1.0},
            {"time_ms":1.0,"value":2.0}
        ]}),
    });
    state.apply_event(BrokerEvent::ApprovalResolved {
        req_id: 11,
        resolution: ApprovalResolution::Denied {
            reason: "mock operator denied".into(),
        },
    });
    state.tasks.finish(task, Ok(())).unwrap();
    assert!(state.agent_online);
    assert!(state.pending_approvals.is_empty());
    assert_eq!(state.view_samples.len(), 2);
    assert_eq!(state.activity.len(), 6);
    assert!(!state.tasks.is_any_probe_busy());
}

#[test]
fn view_created_metadata_and_mcp_sample_schema_are_projected() {
    let mut state = MissionControlState::new(status(), None);
    state.apply_event(BrokerEvent::ViewCreated {
            view_id: 8,
            layout: serde_json::json!({"title": "Motor speed", "rows": [
                [{"kind": "gauge", "signals": ["speed"], "title": "Speed", "span": 1},
                 {"kind": "bars", "signals": ["speed", "current"], "span": 2}],
                [{"kind": "waveform", "signals": ["speed"], "window_ms": 250}]
            ]}),
            signals: serde_json::json!([
                {"id": "speed", "label": "Rotor speed", "unit": "rpm", "color": "#4095ff", "range": [0.0, 3000.0]},
                {"id": "current", "label": "Phase current", "unit": "A", "range": [0.0, 12.0]}
            ]),
        });
    state.apply_event(BrokerEvent::ViewBatch {
            view_id: 8,
            samples: serde_json::json!({
                "samples": [
                    {"seq": 1, "t_ms": 1.5, "values": [1200.0, 3.2]},
                    {"seq": 2, "t_ms": 2.0, "values": [1210.0, null]}
                ],
                "trace": {"clock_id": "vehicle", "spans": [
                    {"start_ms": 1.0, "end_ms": 2.0, "lane": "CAN", "label": "frame"}
                ]},
                "snapshot": {
                    "core_id": "CM4", "stop_id": 9,
                    "frames": [{"pc": "0x100", "function": "control_task", "file": "control.c", "line": 42}],
                    "exception": [{"label": "DTC", "value": "U0100"}]
                }
            }),
        });
    assert_eq!(state.view_title, "Motor speed");
    assert_eq!(state.view_signals.len(), 2);
    assert_eq!(state.view_signals[0].label, "Rotor speed");
    assert_eq!(state.view_signals[0].unit, "rpm");
    assert_eq!(state.view_signals[0].color, [0x40, 0x95, 0xff]);
    assert_eq!(state.view_rows.len(), 2);
    assert_eq!(state.view_rows[0][0].kind, ViewWidgetKind::Gauge);
    assert_eq!(state.view_rows[0][1].span, 2);
    assert_eq!(state.view_rows[1][0].kind, ViewWidgetKind::Waveform);
    assert_eq!(state.view_rows[1][0].window_ms, Some(250));
    assert_eq!(state.view_samples.len(), 2);
    assert_eq!(state.view_samples[1].values[1], None);
    assert_eq!(state.view_clock_id.as_deref(), Some("vehicle"));
    assert_eq!(state.view_trace[0].lane, "CAN");
    assert_eq!(
        state.view_snapshot.as_ref().unwrap().frames[0].function,
        "control_task"
    );
    state.apply_event(BrokerEvent::ViewCreated {
            view_id: 8,
            layout: serde_json::json!({"title": "Motor speed", "rows": [
                [{"kind": "gauge", "signals": ["speed"], "title": "Speed", "span": 1},
                 {"kind": "bars", "signals": ["speed", "current"], "span": 2}],
                [{"kind": "waveform", "signals": ["speed"], "window_ms": 250}]
            ]}),
            signals: serde_json::json!([
                {"id": "speed", "label": "Rotor speed", "unit": "rpm", "color": "#4095ff", "range": [0.0, 3000.0]},
                {"id": "current", "label": "Phase current", "unit": "A", "range": [0.0, 12.0]}
            ]),
        });
    assert_eq!(state.view_samples.len(), 2);
}

#[test]
fn timeline_trace_accumulates_batches_and_prunes_to_retention_window() {
    let mut state = MissionControlState::new(status(), None);
    state.apply_event(BrokerEvent::ViewCreated {
        view_id: 12,
        layout: serde_json::json!({"title": "CPU", "rows": [[
                {"kind": "timeline", "window_ms": 2500}
            ]] }),
        signals: serde_json::json!([]),
    });
    state.apply_event(BrokerEvent::ViewBatch {
        view_id: 12,
        samples: serde_json::json!({
            "samples": [],
            "trace": {"clock_id": "cpu-trace", "spans": [
                {"start_ms": 0.0, "end_ms": 100.0, "lane": "Motor", "label": "run"}
            ]}
        }),
    });
    state.apply_event(BrokerEvent::ViewBatch {
        view_id: 12,
        samples: serde_json::json!({
            "samples": [],
            "trace": {"clock_id": "cpu-trace", "spans": [
                {"start_ms": 0.0, "end_ms": 100.0, "lane": "Motor", "label": "run"},
                {"start_ms": 100.0, "end_ms": 200.0, "lane": "Idle", "label": "idle"}
            ]}
        }),
    });
    assert_eq!(state.view_trace.len(), 2);
    state.apply_event(BrokerEvent::ViewBatch {
        view_id: 12,
        samples: serde_json::json!({
            "samples": [],
            "trace": {"clock_id": "cpu-trace", "spans": [
                {"start_ms": 61000.0, "end_ms": 61100.0, "lane": "Motor", "label": "run"}
            ]}
        }),
    });
    assert_eq!(state.view_trace.len(), 1);
    assert_eq!(state.view_trace[0].start_ms, 61000.0);
}

#[test]
fn timeline_trace_is_bounded_by_the_span_limit() {
    let mut state = MissionControlState::new(status(), None);
    let spans = (0..VIEW_TRACE_LIMIT + 32)
        .map(|index| {
            serde_json::json!({
                "start_ms": index as f64,
                "end_ms": index as f64 + 1.0,
                "lane": "CPU",
                "label": format!("span {index}")
            })
        })
        .collect::<Vec<_>>();
    state.apply_event(BrokerEvent::ViewBatch {
        view_id: 13,
        samples: serde_json::json!({
            "samples": [],
            "trace": {"clock_id": "cpu-trace", "spans": spans}
        }),
    });
    assert_eq!(state.view_trace.len(), VIEW_TRACE_LIMIT);
    assert_eq!(state.view_trace[0].start_ms, 32.0);
}

#[test]
fn ai_box_activity_indicator_counts_agent_events_only() {
    let mut state = MissionControlState::new(status(), None);
    state.apply_event(BrokerEvent::AgentActivity {
        op_id: 1,
        agent_name: "fixture".into(),
        tool: "fixture".into(),
        summary: String::new(),
        phase: "completed".into(),
    });
    let at = state.last_agent_activity.unwrap();
    assert!(state.recent_agent_activity(at));
    state.apply_event(BrokerEvent::ApprovalResolved {
        req_id: 1,
        resolution: ApprovalResolution::TimedOut,
    });
    assert!(!state.recent_agent_activity(at + Duration::from_secs(31)));
    state.replace_daemon(status(), None);
    assert!(!state.recent_agent_activity(at));
}

#[test]
fn ai_box_failed_tool_event_does_not_report_success() {
    let mut state = MissionControlState::new(status(), None);
    for phase in ["started", "completed", "failed"] {
        state.apply_event(BrokerEvent::AgentActivity {
            op_id: 3,
            agent_name: "fixture".into(),
            tool: "mock".into(),
            summary: "fixture status".into(),
            phase: phase.into(),
        });
        let last = state.activity.back().unwrap();
        assert_eq!(last.ok, phase != "failed");
        assert_eq!(last.kind, format!("agent:3:{phase}"));
    }
}
