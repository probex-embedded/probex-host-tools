// SPDX-License-Identifier: BSD-3-Clause

//! Cortex-M DFP/FLM flash planning, chunked upload, and post-flash RTT capture.

use probex_proto::{FlashOutcome, FlashPlan, IpcRequest, IpcResponse, SessionId};
use serde_json::{json, Value};

use super::reset_and_run_after_flash;
use crate::parse;
use crate::state::{McpContext, TargetArch};
use crate::tools::{paths, semantic, ToolError};

#[allow(clippy::too_many_arguments, deprecated)]
pub(super) fn handle_cortex_flash(
    ctx: &mut McpContext,
    sid: u64,
    probe: &str,
    session_clock: u32,
    session_board: Option<&str>,
    arch: TargetArch,
    transport: probex_proto::TransportType,
    args: &Value,
) -> Result<Value, ToolError> {
    if parse::opt_u64(args, "capture_rtt_ms")?.unwrap_or(0) > 0 {
        let session = ctx.session_mut(sid)?;
        crate::tools::arm_dap::require_apsel(session, session.arm_ap)?;
    }
    let image_path = parse::req_str(args, "file_path")?;
    let pack_path = parse::opt_str(args, "dfp")
        .map(|path| {
            let dir = std::path::Path::new(path);
            if !dir.is_dir() {
                return paths::validate_artifact(ctx, path, 512 * 1024 * 1024, "DFP pack");
            }
            let dir = dir
                .canonicalize()
                .map_err(|e| ToolError::invalid_params(e.to_string()))?;
            paths::ensure_allowed_path(ctx, &dir)?;
            Ok(dir)
        })
        .transpose()?;
    let explicit_device = parse::opt_str(args, "device");
    let explicit_board = parse::opt_str(args, "board");
    let (part, flash_board) = resolve_cortex_part(explicit_device, explicit_board, session_board)?;
    let explicit_ap = parse::opt_u8(args, "ap")?;
    let mut profile = probex_cortex::profile::Profile::load_target(
        &part,
        parse::opt_str(args, "vendor"),
        parse::opt_str(args, "core"),
        parse::opt_str(args, "processor"),
        explicit_ap,
        pack_path.as_deref(),
    )
    .map_err(|error| ToolError::invalid_params(format!("Cortex-M profile: {error}")))?;
    let part = profile.device().name.clone();
    let mut flash_board_applied = false;
    if let Some(board_name) = flash_board.as_deref() {
        let has_board_bank = profile.device().banks.iter().any(|bank| {
            bank.board_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(board_name))
        });
        if has_board_bank || (pack_path.is_some() && explicit_board.is_some()) {
            profile = profile.with_flash_board(board_name);
            flash_board_applied = true;
        }
    }
    let link = match arch {
        TargetArch::ArmJtag => probex_cortex::programmer::ArmLink::Jtag {
            bypass_ir_bits: parse::opt_u8(args, "bypass_ir_bits")?
                .unwrap_or_else(|| profile.device().default_bypass_ir_bits()),
        },
        _ => probex_cortex::programmer::ArmLink::Swd,
    };
    let clock_hz = parse::opt_u32(args, "clock_hz")?.unwrap_or(session_clock);
    let mut settings = profile
        .settings(probe.into(), clock_hz, link, explicit_ap, None)
        .map_err(ToolError::invalid_params)?;
    let used_ap = settings.ap;
    if !matches!(transport, probex_proto::TransportType::Jtag4Wire) {
        settings.link = probex_cortex::programmer::ArmLink::Swd;
    }
    let address = parse::opt_u32(args, "address")?;
    let bank = parse::opt_u32(args, "flash_base")?;
    let limit = if bank.is_some() || flash_board_applied {
        profile
            .flash_method(&mut settings, bank)
            .map_err(ToolError::invalid_params)?
            .work_limit()
    } else {
        probex_cortex::programmer::MAX_WORK_BYTES
    };
    let image_path = paths::validate_artifact(
        ctx,
        image_path,
        limit.max(probex_cortex::programmer::MAX_WORK_BYTES),
        "Cortex-M image",
    )?;
    let (plan, payloads) = build_cortex_plan(&profile, &image_path, settings, address, bank)?;
    if ctx.client.is_daemon() {
        return daemon_cortex_flash(
            ctx,
            sid,
            plan,
            payloads,
            &image_path,
            &part,
            used_ap,
            arch,
            clock_hz,
            args,
        );
    }
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watcher = {
        let cancel = cancel.clone();
        let done = done.clone();
        let requests = ctx.cancel_requests.clone();
        let request_id = ctx.active_request_id.clone();
        std::thread::spawn(move || {
            while !done.load(std::sync::atomic::Ordering::Acquire) {
                if requests.lock().unwrap().contains(&request_id) {
                    cancel.store(true, std::sync::atomic::Ordering::Release);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        })
    };
    let result = ctx
        .client
        .execute_cortex_plan(SessionId(sid), plan, payloads, cancel)
        .map_err(ToolError::from_client);
    done.store(true, std::sync::atomic::Ordering::Release);
    let _ = watcher.join();
    result?;
    let reset_and_run = parse::opt_bool(args, "reset_and_run", false);
    if reset_and_run {
        reset_and_run_after_flash(ctx, sid, arch, clock_hz)?;
    }
    let refreshed_rtt = semantic::refresh_symbols_after_flash(ctx, sid, &image_path)?;
    let captured_rtt = capture_rtt_after_flash(ctx, sid, refreshed_rtt, args)?;
    Ok(json!({
        "programmed": true,
        "device": part,
        "ap": used_ap,
        "image": image_path,
        "rtt_control_addr": refreshed_rtt.map(|address| format!("0x{address:08x}")),
        "captured_rtt": captured_rtt.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()),
        "reset_and_run": reset_and_run,
    }))
}

fn resolve_cortex_part(
    explicit_device: Option<&str>,
    explicit_board: Option<&str>,
    session_board: Option<&str>,
) -> Result<(String, Option<String>), ToolError> {
    let board_candidate = explicit_board
        .filter(|s| !s.is_empty())
        .or_else(|| session_board.filter(|s| !s.is_empty()));
    let part = if let Some(device) = explicit_device.filter(|s| !s.is_empty()) {
        device.to_owned()
    } else if let Some(board) = board_candidate {
        resolve_board_to_part(board).unwrap_or_else(|| board.to_owned())
    } else {
        return Err(ToolError::invalid_params(
            "missing required string 'device' (or 'board' / session board)",
        ));
    };
    let flash_board = board_candidate
        .filter(|b| !b.eq_ignore_ascii_case(&part))
        .map(str::to_owned);
    Ok((part, flash_board))
}

fn resolve_board_to_part(board_name: &str) -> Option<String> {
    #[cfg(feature = "cortex-m-bundled")]
    {
        for board in probex_cortex::development_boards::supported() {
            let name_match = board.name.eq_ignore_ascii_case(board_name);
            let alias_match = board
                .aliases
                .split(';')
                .any(|alias| !alias.is_empty() && alias.eq_ignore_ascii_case(board_name));
            if (name_match || alias_match) && !board.part.is_empty() {
                return Some(board.part.to_owned());
            }
        }
    }
    let _ = board_name;
    None
}

fn capture_rtt_after_flash(
    ctx: &mut McpContext,
    sid: u64,
    control_addr: Option<u32>,
    args: &Value,
) -> Result<Option<Vec<u8>>, ToolError> {
    let Some(control_addr) = control_addr else {
        return Ok(None);
    };
    let Some(ms) = parse::opt_u64(args, "capture_rtt_ms")?.filter(|ms| *ms > 0) else {
        return Ok(None);
    };
    let (clock_hz, ap) = {
        let meta = ctx.session_mut(sid)?;
        (meta.clock_hz, meta.arm_ap)
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(ms.min(10_000));
    let mut captured = Vec::new();
    while std::time::Instant::now() < deadline {
        let reply = ctx
            .client
            .arm_rtt_read(SessionId(sid), clock_hz, ap, control_addr, 0, u16::MAX)
            .map_err(ToolError::from_client)?;
        if reply.data.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        } else {
            captured.extend_from_slice(&reply.data);
        }
    }
    Ok(Some(captured))
}

fn build_cortex_plan(
    profile: &probex_cortex::profile::Profile,
    image_path: &std::path::Path,
    settings: probex_cortex::programmer::Settings,
    address: Option<u32>,
    bank: Option<u32>,
) -> Result<(FlashPlan, Vec<Vec<u8>>), ToolError> {
    profile
        .daemon_plan(settings, image_path, address, bank)
        .map_err(ToolError::invalid_params)
}

#[allow(clippy::too_many_arguments)]
fn daemon_cortex_flash(
    ctx: &mut McpContext,
    sid: u64,
    plan: FlashPlan,
    payloads: Vec<Vec<u8>>,
    image_path: &std::path::Path,
    part: &str,
    used_ap: u8,
    arch: TargetArch,
    clock_hz: u32,
    args: &Value,
) -> Result<Value, ToolError> {
    use sha2::{Digest, Sha256};

    let total = payloads.iter().map(Vec::len).sum::<usize>() as u64;
    let sha = {
        let mut digest = Sha256::new();
        for payload in &payloads {
            digest.update(payload);
        }
        format!("{:x}", digest.finalize())
    };
    let (tx_id, max_chunk) = match ctx
        .client
        .request(&IpcRequest::BeginFlashUpload {
            session: SessionId(sid),
            plan,
            total_bytes: total,
            sha256: sha,
        })
        .map_err(ToolError::from_client)?
    {
        IpcResponse::FlashUploadStarted {
            tx_id,
            max_chunk_bytes,
            ..
        } => (
            tx_id,
            usize::try_from(max_chunk_bytes)
                .unwrap_or(4 * 1024 * 1024)
                .max(1),
        ),
        IpcResponse::Error { error } => return Err(ToolError::from_daemon(error)),
        other => return Err(ToolError::runtime("unexpected", format!("{other:?}"), None)),
    };
    for (segment_idx, payload) in payloads.iter().enumerate() {
        for (chunk_index, chunk) in payload.chunks(max_chunk).enumerate() {
            if ctx
                .cancel_requests
                .lock()
                .unwrap()
                .contains(&ctx.active_request_id)
            {
                return Err(ToolError::runtime(
                    "cancelled",
                    "MCP request cancelled",
                    None,
                ));
            }
            let offset = (chunk_index * max_chunk) as u64;
            match ctx
                .client
                .request_with_bulk(
                    &IpcRequest::UploadFlashChunk {
                        tx_id,
                        segment_idx: segment_idx as u32,
                        offset,
                        len: chunk.len() as u32,
                    },
                    chunk,
                )
                .map_err(ToolError::from_client)?
            {
                IpcResponse::FlashUploadAccepted { .. } => {}
                IpcResponse::Error { error } => return Err(ToolError::from_daemon(error)),
                other => return Err(ToolError::runtime("unexpected", format!("{other:?}"), None)),
            }
        }
    }
    let outcome = match ctx
        .client
        .request(&IpcRequest::CommitFlashTransaction { tx_id })
        .map_err(ToolError::from_client)?
    {
        IpcResponse::FlashOutcome { outcome } => outcome,
        IpcResponse::Error { error } => return Err(ToolError::from_daemon(error)),
        other => return Err(ToolError::runtime("unexpected", format!("{other:?}"), None)),
    };
    match outcome {
        FlashOutcome::Completed {
            bytes_written,
            verified,
            ..
        } => {
            let reset_and_run = parse::opt_bool(args, "reset_and_run", false);
            if reset_and_run {
                reset_and_run_after_flash(ctx, sid, arch, clock_hz)?;
            }
            let refreshed_rtt = semantic::refresh_symbols_after_flash(ctx, sid, image_path)?;
            let captured = capture_rtt_after_flash(ctx, sid, refreshed_rtt, args)?;
            Ok(json!({
                "programmed": true,
                "device": part,
                "ap": used_ap,
                "image": image_path,
                "programmed_bytes": bytes_written,
                "verified": verified,
                "transaction": "committed",
                "rtt_control_addr": refreshed_rtt.map(|address| format!("0x{address:08x}")),
                "captured_rtt": captured.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()),
                "reset_and_run": reset_and_run,
            }))
        }
        FlashOutcome::AbortedDirty { reason, .. } => Err(ToolError::runtime(
            "flash_aborted_dirty",
            format!("Cortex-M flash aborted dirty: {reason}"),
            None,
        )),
        FlashOutcome::CancelledBeforeCommit { .. } => Err(ToolError::runtime(
            "cancelled",
            "flash cancelled before commit",
            None,
        )),
        FlashOutcome::Failed { reason, .. } => {
            Err(ToolError::runtime("flash_failed", reason, None))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_cortex_part_uses_device_before_board() {
        let (part, flash_board) =
            resolve_cortex_part(Some("CY8C624ABZI-S2D44"), Some("CY8CEVAL-062S2"), None).unwrap();
        assert_eq!(part, "CY8C624ABZI-S2D44");
        assert_eq!(flash_board.as_deref(), Some("CY8CEVAL-062S2"));
    }

    #[test]
    fn resolve_cortex_part_drops_chip_name_passed_as_board() {
        let (part, flash_board) =
            resolve_cortex_part(None, Some("CY8C624ABZI-S2D44"), None).unwrap();
        assert_eq!(part, "CY8C624ABZI-S2D44");
        assert_eq!(flash_board, None);
    }

    #[test]
    fn resolve_cortex_part_requires_device_or_board() {
        assert!(resolve_cortex_part(None, None, None).is_err());
    }

    #[cfg(feature = "cortex-m-bundled")]
    #[test]
    fn resolve_cortex_part_maps_bundled_board_to_device() {
        let (part, flash_board) = resolve_cortex_part(None, Some("CY8CEVAL-062S2"), None).unwrap();
        assert_eq!(part, "CY8C624ABZI-S2D44");
        assert_eq!(flash_board.as_deref(), Some("CY8CEVAL-062S2"));
    }
}
