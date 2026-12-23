// SPDX-License-Identifier: BSD-3-Clause

use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

use serde_json::{json, Value};

#[derive(Debug)]
pub struct Catalog {
    pub count: usize,
    pub profile: Option<Value>,
}

impl Catalog {
    pub(crate) fn from_list(reply: &Value) -> Result<Self, String> {
        let count = reply["tools"]
            .as_array()
            .ok_or("Invalid MCP tools/list result")?
            .len();
        let profile = reply["_meta"]
            .get("io.github.probex-embedded/capabilities")
            .filter(|p| p["version"] == 1)
            .cloned();
        Ok(Self { count, profile })
    }
}

pub fn check(program: &str, debugger: &str) -> Result<Catalog, String> {
    let mut command = Command::new(program);
    command
        .args(["--probe", debugger])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut process = command.spawn().map_err(|e| format!("{program}: {e}"))?;
    let mut input = process.stdin.take().expect("piped stdin");
    let output = process.stdout.take().expect("piped stdout");
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(output).lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let result = (|| {
        let mut send = |message: Value| writeln!(input, "{message}").map_err(|e| e.to_string());
        let read = |id: u64| -> Result<Value, String> {
            let until = std::time::Instant::now() + Duration::from_secs(4);
            loop {
                let line = rx
                    .recv_timeout(until.saturating_duration_since(std::time::Instant::now()))
                    .map_err(|e| format!("MCP handshake: {e}"))?;
                let message: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
                if message["id"] == id {
                    return message
                        .get("result")
                        .cloned()
                        .ok_or_else(|| format!("MCP returned {message}"));
                }
            }
        };
        send(
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "protocolVersion":"2025-03-26","capabilities":{},
                "clientInfo":{"name":"ProbeX Desktop","version":crate::shared::APP_VERSION}
            }}),
        )?;
        if !read(1)?["capabilities"]["tools"].is_object() {
            return Err("MCP server did not advertise tools".into());
        }
        send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))?;
        let reply = read(2)?;
        Catalog::from_list(&reply)
    })();
    drop(input);
    let _ = process.kill();
    let _ = process.wait();
    result
}
