// SPDX-License-Identifier: BSD-3-Clause
//! SWO uses a control-only lease. The backend owns START through RELEASE.
use super::{map_err, ClientError, ProberError, RuntimeClient, Session, SessionError};
pub use probex_core::SwoPreview;
use probex_core::{swo_baud::Rates, SwoReply, SwoReport, SwoTargetReport};
use std::{
    io::Write,
    path::Path,
    time::{Duration, Instant},
};

pub type SwoDiscovery = (SwoReply, Option<Rates>);

impl RuntimeClient {
    pub(super) fn swo_session(&self, probe: &str) -> Result<Session, ClientError> {
        #[cfg(unix)]
        if let super::super::ClientBackend::Daemon(client) = &self.backend {
            let session = self.attach_control(probe)?;
            return map_err(
                super::initialized(Box::new(super::super::DaemonTunnelTransport {
                    client: client.clone(),
                    session,
                    max_payload: 8180,
                }))
                .map_err(SessionError::from),
            );
        }
        self.device_session(probe)
    }

    fn with_swo_target<T>(
        &self,
        probe: &str,
        run: impl FnOnce(&mut Session) -> Result<T, ProberError>,
    ) -> Result<T, ClientError> {
        let mut session = self.swo_session(probe)?;
        let result = run(&mut session);
        let result = if session.swo_start_uncertain() || session.swo_capture_id().is_some() {
            result
        } else {
            match (result, session.release_transport()) {
                (r, Ok(())) => r,
                (Ok(_), Err(e)) => Err(e),
                (Err(e), Err(other)) => Err(ProberError::Protocol(format!(
                    "{e}; transport release: {other}"
                ))),
            }
        };
        map_err(result.map_err(SessionError::from))
    }

    pub fn preview_swo_target(
        &self,
        probe: &str,
        baud: u32,
        trace_clock_hz: u32,
    ) -> Result<SwoPreview, ClientError> {
        self.with_swo_target(probe, |s| s.preview_swo_target(probe, baud, trace_clock_hz))
    }

    /// Compatibility wrapper for clients that only need the trace counts.
    pub fn record_swo_target(
        &self,
        probe: &str,
        approved: &SwoPreview,
        duration_ms: u64,
        path: &Path,
        cancelled: impl Fn() -> bool,
        observe: impl FnMut(&[u8]) -> bool,
    ) -> Result<SwoReport, ClientError> {
        self.record_swo_target_report(probe, approved, duration_ms, path, cancelled, observe)
            .map(|r| r.trace)
    }

    /// Caller must confirm device and PB3 availability for each recording.
    pub fn record_swo_target_report(
        &self,
        probe: &str,
        approved: &SwoPreview,
        duration_ms: u64,
        path: &Path,
        cancelled: impl Fn() -> bool,
        mut observe: impl FnMut(&[u8]) -> bool,
    ) -> Result<SwoTargetReport, ClientError> {
        self.with_swo_target(probe, |s| {
            let mut output = std::fs::File::create_new(path)
                .map_err(|e| ProberError::Protocol(format!("SWO output failed: {e}")))?;
            let mut began = None;
            s.stream_swo_target(probe, approved, cancelled, |chunk| {
                let start = began.get_or_insert_with(Instant::now);
                output.write_all(chunk)?;
                Ok(observe(chunk)
                    && (duration_ms == 0 || start.elapsed() < Duration::from_millis(duration_ms)))
            })
        })
    }
}
