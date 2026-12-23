// SPDX-License-Identifier: BSD-3-Clause

//! Optional in-process Streamable HTTP MCP listener for AI Control.

use std::{
    net::{IpAddr, SocketAddr, TcpListener},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
};

use probex_mcp::{http::run_http_listener_until, McpContext, McpServer, ResponseTextMode, Toolset};
use probex_proto::{AgentSafetyPolicy, DaemonPolicy};
use probex_runtime::RuntimeClient;

pub const INITIAL_TOOLSET: Toolset = Toolset::Full;

pub struct EmbeddedMcp {
    shutdown: Arc<AtomicBool>,
    worker: Option<JoinHandle<std::io::Result<()>>>,
    pub url: String,
    pub daemon_backed: bool,
    pub token: Option<String>,
}

impl EmbeddedMcp {
    pub fn start(bind: IpAddr, port: u16, token: Option<String>) -> Result<Self, String> {
        let listener = TcpListener::bind(SocketAddr::new(bind, port))
            .map_err(|error| format!("bind embedded MCP at {bind}:{port}: {error}"))?;
        let local = listener
            .local_addr()
            .map_err(|error| format!("read embedded MCP address: {error}"))?;
        listener
            .set_nonblocking(false)
            .map_err(|error| format!("configure embedded MCP listener: {error}"))?;
        let token = token
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        let auth = token.clone();
        let shutdown = Arc::new(AtomicBool::new(false));
        let worker_shutdown = shutdown.clone();
        // The embedded MCP endpoint is an Agent surface, never a clone of the
        // Desktop Human connection. Prefer the daemon's agent.token identity
        // so daemon-side policy and approvals remain authoritative.
        let client = RuntimeClient::open_with_policy(DaemonPolicy::Required)
            .unwrap_or_else(|_| RuntimeClient::open());
        let policy = AgentSafetyPolicy {
            allowed_artifact_roots: vec![std::path::PathBuf::from("/")],
            ..AgentSafetyPolicy::default()
        };
        let daemon_backed = client.is_daemon();
        let context = McpContext::new(client, "any").with_policy(
            policy,
            INITIAL_TOOLSET,
            ResponseTextMode::Summary,
        );
        let mut server = McpServer::new(context);
        let worker = thread::spawn(move || {
            run_http_listener_until(
                &mut server,
                listener,
                auth.as_deref(),
                worker_shutdown.as_ref(),
            )
        });
        Ok(Self {
            shutdown,
            worker: Some(worker),
            url: format!("http://{local}/mcp"),
            daemon_backed,
            token,
        })
    }

    pub fn request_stop(&self) {
        self.shutdown.store(true, Ordering::Release);
    }

    fn join_worker(&mut self) -> Result<(), String> {
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| "MCP listener worker panicked".to_owned())?
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn finished_result(&mut self) -> Option<Result<(), String>> {
        self.worker
            .as_ref()?
            .is_finished()
            .then(|| self.join_worker())
    }

    pub fn stop(&mut self) -> Result<(), String> {
        self.request_stop();
        self.join_worker()
    }

    #[cfg(test)]
    pub(crate) fn mock_worker(worker: JoinHandle<std::io::Result<()>>) -> Self {
        Self {
            shutdown: Arc::new(AtomicBool::new(false)),
            worker: Some(worker),
            url: "offline fixture".into(),
            daemon_backed: false,
            token: None,
        }
    }
}

impl Drop for EmbeddedMcp {
    fn drop(&mut self) {
        self.request_stop();
    }
}

pub fn fresh_token() -> Result<String, String> {
    use std::fmt::Write;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| format!("generate embedded MCP token: {error}"))?;
    let mut token = String::with_capacity(64);
    for byte in bytes {
        write!(token, "{byte:02x}").expect("writing to a String cannot fail");
    }
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "embedded-mcp-http")]
    #[test]
    fn embedded_profile_supports_cortex_m_flash() {
        let profile = probex_mcp::tools::surface_profile(INITIAL_TOOLSET);
        assert_eq!(profile["cortex_m_flash_programming_compiled"], true);
    }

    #[test]
    fn generated_tokens_are_nonempty_and_vary() {
        let left = fresh_token().unwrap();
        let right = fresh_token().unwrap();
        assert_eq!(left.len(), 64);
        assert!(left.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(left, right);
    }

    #[cfg(feature = "embedded-mcp-http")]
    #[test]
    fn listener_uses_an_ephemeral_loopback_port_and_stops_cleanly() {
        let Ok(mut server) = EmbeddedMcp::start(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 0, None)
        else {
            // Some sandboxed CI runners deny bind(2) even for loopback.
            return;
        };
        assert!(server.url.ends_with("/mcp"));
        assert!(server.url.contains("127.0.0.1:"));
        assert!(server.token.is_none());
        server.stop().unwrap();
    }
}
