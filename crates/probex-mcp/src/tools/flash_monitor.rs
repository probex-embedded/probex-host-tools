// SPDX-License-Identifier: BSD-3-Clause

//! High-speed HPMicro flashloader, SEGGER RTT (RISC-V & ARM), firmware-timed
//! periodic region dumps (`0x2D` / ARM `0x07`), and SRAM bandwidth benchmarks.

use probex_proto::{FlashOutcome, FlashPlan, FlashSegment, IpcRequest, IpcResponse, SessionId};
use serde_json::{json, Value};

use crate::parse;
use crate::state::{McpContext, TargetArch};
use crate::tools::{session_id_arg, ToolAnnotations, ToolError, ToolSpec};

#[cfg(feature = "cortex-m")]
mod cortex_flash;
mod periodic;
mod rtt;

pub fn specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "probex_flash",
            description: if crate::CORTEX_M_FLASH_ENABLED {
                "Flash operations on HPMicro/WCH RISC-V targets. Cortex-M DFP targets support program only."
            } else {
                "Flash operations on HPMicro/WCH RISC-V targets. Cortex-M Flash programming is not included in this MCP build."
            },
            input_schema: json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["geometry", "sfdp", "read", "checksums", "verify_blank", "erase_range", "erase_chip", "program", "configure_manifest"],
                        "default": "geometry"
                    },
                    "session_id": { "type": "integer" },
                    "address": { "type": ["integer", "string"], "default": "0x80000000" },
                    "length": { "type": ["integer", "string"] },
                    "board": { "type": "string", "description": "RISC-V board/WCH profile or Cortex-M board for a board-specific Flashloader (e.g. STM32N6570-DK)" },
                    "manifest": { "type": "string" },
                    "verify": { "type": "boolean", "default": true },
                    "erase": { "type": "boolean", "default": true },
                    "preserve_running": { "type": "boolean", "default": false },
                    "confirm": { "type": "boolean", "description": "Optional explicit confirmation flag" },
                    "data_hex": { "type": "string" },
                    "data_base64": { "type": "string" },
                    "file_path": { "type": "string" },
                    "output_file": { "type": "string" },
                    "device": { "type": "string", "description": "Cortex-M DFP device name (optional if board/session board is set)" },
                    "vendor": { "type": "string" },
                    "processor": { "type": "string" },
                    "core": { "type": "string", "description": "Cortex-M model, e.g. Cortex-M4" },
                    "ap": { "type": "integer", "minimum": 0, "maximum": 255, "description": "Optional ARM MEM-AP override; defaults to the target device profile AP" },
                    "dfp": { "type": "string", "description": "CMSIS DFP file or ProbeX pack directory" },
                    "flash_base": { "type": ["integer", "string"] },
                    "bypass_ir_bits": { "type": "integer", "minimum": 0, "maximum": 255, "default": 0 },
                    "reset_and_run": { "type": "boolean", "default": false },
                    "capture_rtt_ms": { "type": "integer", "minimum": 0, "maximum": 10000, "default": 0 }
                }
            }),
            annotations: ToolAnnotations::control(true, false),
        },
        ToolSpec {
            name: "probex_rtt",
            description: "SEGGER RTT for RISC-V (SBA) and ARM (MEM-AP): scan control block, list channels, read/write, and wait_for_pattern.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["scan", "channels", "read", "write", "wait_for_pattern"],
                        "default": "read"
                    },
                    "session_id": { "type": "integer" },
                    "start": { "type": ["integer", "string"] },
                    "length": { "type": ["integer", "string"] },
                    "control_addr": { "type": ["integer", "string"] },
                    "channel": { "type": "integer", "default": 0 },
                    "hart": { "type": "integer" },
                    "ap": { "type": "integer" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 32768, "default": 8192 },
                    "pattern": { "type": "string" },
                    "regex": { "type": "boolean", "default": false },
                    "timeout_ms": { "type": "integer", "minimum": 1, "maximum": 60000, "default": 5000 },
                    "text": { "type": "string" },
                    "data_hex": { "type": "string" },
                    "data_base64": { "type": "string" },
                    "file_path": { "type": "string" },
                    "format": { "type": "string", "enum": ["utf8", "hex", "base64", "both"], "default": "both" },
                    "output_file": { "type": "string" }
                }
            }),
            annotations: ToolAnnotations::control(false, false),
        },
        ToolSpec {
            name: "probex_periodic_dump",
            description: "Firmware-timed multi-region sampling (RISC-V 0x2D, ARM 0x07/0x0F). Supports strict cadence and CSV/JSONL export.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "session_id": { "type": "integer" },
                    "regions": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": probex_core::MAX_SAMPLE_REGIONS,
                        "items": {
                            "type": "object",
                            "properties": {
                                "address": { "type": ["integer", "string"] },
                                "length": { "type": "integer" },
                                "access_size": { "type": "integer", "enum": [1, 2, 4, 8], "default": 4 }
                            },
                            "required": ["address", "length"]
                        }
                    },
                    "period_us": { "type": "integer", "default": 1000, "description": "Interval us (0=free-running)" },
                    "sample_count": { "type": "integer", "default": 64 },
                    "samples_per_frame": { "type": "integer", "default": 0 },
                    "strict": { "type": "boolean", "default": false },
                    "ap": { "type": "integer" },
                    "decode": { "type": "string", "enum": ["u32_le", "i32_le", "f32_le", "hex"], "default": "u32_le" },
                    "preview_limit": { "type": "integer", "default": 32 },
                    "output_file": { "type": "string", "description": "Optional .csv or .jsonl path" }
                },
                "required": ["regions"]
            }),
            annotations: ToolAnnotations::read_only(),
        },
        ToolSpec {
            name: "probex_ram_speed_test",
            description: "Benchmark read/write speed on scratch RAM and restore original contents.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "session_id": { "type": "integer" },
                    "address": { "type": ["integer", "string"] },
                    "length": { "type": ["integer", "string"], "default": 4096 },
                    "path": { "type": "string", "enum": ["auto", "sba", "progbuf", "abstract"], "default": "auto" },
                    "runs": { "type": "integer", "default": 16 }
                },
                "required": ["address"]
            }),
            annotations: ToolAnnotations::control(false, true),
        },
    ]
}

pub fn handle(ctx: &mut McpContext, name: &str, args: &Value) -> Result<Option<Value>, ToolError> {
    match name {
        "probex_flash" => handle_flash(ctx, args).map(Some),
        "probex_rtt" => rtt::handle_rtt(ctx, args).map(Some),
        "probex_periodic_dump" => periodic::handle_periodic_dump(ctx, args).map(Some),
        "probex_ram_speed_test" => periodic::handle_ram_speed(ctx, args).map(Some),
        _ => Ok(None),
    }
}

pub(super) fn reset_and_run_after_flash(
    ctx: &mut McpContext,
    sid: u64,
    arch: TargetArch,
    clock_hz: u32,
) -> Result<(), ToolError> {
    match arch {
        TargetArch::ArmSwd | TargetArch::ArmJtag => {
            let session_id = SessionId(sid);
            ctx.client
                .arm_nreset(session_id, probex_core::ArmNresetOp::Assert)
                .map_err(ToolError::from_client)?;
            std::thread::sleep(std::time::Duration::from_millis(20));
            ctx.client
                .arm_nreset(session_id, probex_core::ArmNresetOp::Release)
                .map_err(ToolError::from_client)?;
            // Re-sync the debug port after nreset so follow-up core/memory calls stay healthy.
            std::thread::sleep(std::time::Duration::from_millis(50));
            if matches!(arch, TargetArch::ArmSwd) {
                let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
                loop {
                    match ctx
                        .client
                        .arm_dap_transfer(session_id, clock_hz, false, true, 0x00, false, true, 0)
                    {
                        Ok(_) => break,
                        Err(e) if std::time::Instant::now() >= deadline => {
                            return Err(ToolError::from_client(e));
                        }
                        Err(_) => {
                            std::thread::sleep(std::time::Duration::from_millis(20));
                        }
                    }
                }
            }
            ctx.client
                .arm_dap_power_up(session_id, clock_hz)
                .map_err(ToolError::from_client)?;
        }
        TargetArch::Riscv => {
            let request = probex_proto::ResetRequest {
                kind: probex_proto::ResetKind::Ndm,
                halt: false,
                delay: probex_proto::ResetDelay {
                    min_ms: 0,
                    default_ms: 10,
                    max_ms: 100,
                },
                writes: Vec::new(),
                gpcr: None,
            };
            match ctx
                .client
                .request(&IpcRequest::Reset {
                    session: SessionId(sid),
                    request,
                })
                .map_err(ToolError::from_client)?
            {
                IpcResponse::ResetOutcome { .. } | IpcResponse::Ok => {}
                IpcResponse::Error { error } => return Err(ToolError::from_daemon(error)),
                other => {
                    return Err(ToolError::runtime(
                        "unexpected",
                        format!("reset returned {other:?}"),
                        None,
                    ))
                }
            }
        }
        TargetArch::RawTap => {
            return Err(ToolError::runtime(
                "wrong_mode",
                "reset-and-run requires a debug session",
                None,
            ))
        }
    }
    Ok(())
}

fn handle_flash(ctx: &mut McpContext, args: &Value) -> Result<Value, ToolError> {
    let sid = session_id_arg(ctx, args)?;
    let session_id = SessionId(sid);
    let action = parse::opt_str(args, "action").unwrap_or("geometry");
    #[allow(unused_variables)]
    let (default_board, arch, session_probe, session_clock, session_transport) = {
        let meta = ctx.session_mut(sid)?;
        (
            meta.board.clone(),
            meta.arch,
            meta.probe.clone(),
            meta.clock_hz,
            meta.transport,
        )
    };
    let explicit_board = parse::opt_str(args, "board").map(str::to_string);
    // Metadata must describe the selected target, not silently reuse another board's result.
    let selection = if matches!(action, "geometry" | "sfdp") && arch == TargetArch::Riscv {
        metadata_selection(default_board.as_deref(), explicit_board.as_deref())?
    } else {
        None
    };
    let board = explicit_board.clone().or_else(|| default_board.clone());
    if matches!(arch, TargetArch::ArmSwd | TargetArch::ArmJtag) {
        if action != "program" {
            return Err(ToolError::invalid_params(format!(
                "probex_flash action '{action}' is only supported on RISC-V flashloader sessions; on ARM Cortex-M use action='program' to flash or probex_memory_read to inspect memory-mapped flash"
            )));
        }
        #[cfg(feature = "cortex-m")]
        {
            return cortex_flash::handle_cortex_flash(
                ctx,
                sid,
                &session_probe,
                session_clock,
                default_board.as_deref(),
                arch,
                session_transport,
                args,
            );
        }
        #[cfg(not(feature = "cortex-m"))]
        {
            return Err(ToolError::runtime(
                "feature_disabled",
                "Cortex-M flashing requires the cortex-m feature",
                Some("Rebuild probex-mcp with --features cortex-m or cortex-m-bundled"),
            ));
        }
    }

    match action {
        "geometry" => {
            let preserve = parse::opt_bool(args, "preserve_running", false);
            if !preserve {
                let explicit_addr = parse::opt_u64(args, "address")?;
                maybe_configure_flash(
                    ctx,
                    session_id,
                    explicit_board.as_deref(),
                    board.as_deref(),
                    explicit_addr,
                    explicit_addr.map(|_| 1),
                    false,
                )?;
            }
            let req = if preserve {
                IpcRequest::FlashGeometryPreserveRunState {
                    session: session_id,
                }
            } else {
                IpcRequest::FlashGeometry {
                    session: session_id,
                }
            };
            match ctx.client.request(&req).map_err(ToolError::from_client)? {
                IpcResponse::Geometry { geometry } => {
                    let mut result = json!({ "geometry": geometry });
                    if let Some(selection) = selection {
                        result["catalog_selection"] = selection;
                    }
                    Ok(result)
                }
                IpcResponse::Error { error } => Err(ToolError::from_daemon(error)),
                other => Err(ToolError::runtime("unexpected", format!("{other:?}"), None)),
            }
        }
        "sfdp" => {
            let explicit_addr = parse::opt_u64(args, "address")?;
            maybe_configure_flash(
                ctx,
                session_id,
                explicit_board.as_deref(),
                board.as_deref(),
                explicit_addr,
                explicit_addr.map(|_| 1),
                false,
            )?;
            match ctx
                .client
                .request(&IpcRequest::FlashSfdp {
                    session: session_id,
                })
                .map_err(ToolError::from_client)?
            {
                IpcResponse::FlashSfdp { data } => {
                    let mut result = json!({ "sfdp": data });
                    if let Some(selection) = selection {
                        result["catalog_selection"] = selection;
                    }
                    Ok(result)
                }
                IpcResponse::Error { error } => Err(ToolError::from_daemon(error)),
                other => Err(ToolError::runtime("unexpected", format!("{other:?}"), None)),
            }
        }
        "read" => {
            let addr = parse::opt_u32(args, "address")?.unwrap_or(0x8000_0000);
            let len = parse::req_u32(args, "length")?;
            maybe_configure_flash(
                ctx,
                session_id,
                explicit_board.as_deref(),
                board.as_deref(),
                Some(u64::from(addr)),
                Some(len.max(1) as usize),
                false,
            )?;
            let data = match ctx
                .client
                .request(&IpcRequest::FlashRead {
                    session: session_id,
                    addr,
                    len,
                })
                .map_err(ToolError::from_client)?
            {
                IpcResponse::Data { data } => data,
                IpcResponse::Error { error } => return Err(ToolError::from_daemon(error)),
                other => return Err(ToolError::runtime("unexpected", format!("{other:?}"), None)),
            };
            if let Some(out) = parse::opt_str(args, "output_file") {
                let path = super::semantic::validate_output_path(ctx, out)?;
                std::fs::write(&path, &data).map_err(|e| {
                    ToolError::runtime(
                        "io_error",
                        format!("failed to write '{}': {e}", path.display()),
                        None,
                    )
                })?;
                return Ok(json!({
                    "address": format!("0x{addr:08x}"),
                    "bytes_written": data.len(),
                    "output_file": path,
                }));
            }
            Ok(json!({
                "address": format!("0x{addr:08x}"),
                "length": data.len(),
                "hexdump": parse::format_hexdump(u64::from(addr), &data, 64),
            }))
        }
        "checksums" => {
            let addr = parse::opt_u32(args, "address")?.unwrap_or(0x8000_0000);
            let len = parse::req_u32(args, "length")?;
            maybe_configure_flash(
                ctx,
                session_id,
                explicit_board.as_deref(),
                board.as_deref(),
                Some(u64::from(addr)),
                Some(len.max(1) as usize),
                false,
            )?;
            match ctx
                .client
                .request(&IpcRequest::FlashChecksums {
                    session: session_id,
                    addr,
                    len,
                })
                .map_err(ToolError::from_client)?
            {
                IpcResponse::FlashChecksums { checksums } => Ok(json!({
                    "address": format!("0x{addr:08x}"),
                    "length": len,
                    "crc32s": checksums.map(|v| v.into_iter().map(|c| format!("0x{c:08x}")).collect::<Vec<_>>()),
                })),
                IpcResponse::Error { error } => Err(ToolError::from_daemon(error)),
                other => Err(ToolError::runtime("unexpected", format!("{other:?}"), None)),
            }
        }
        "verify_blank" => {
            let addr = parse::opt_u32(args, "address")?.unwrap_or(0x8000_0000);
            let len = parse::req_u32(args, "length")?;
            maybe_configure_flash(
                ctx,
                session_id,
                explicit_board.as_deref(),
                board.as_deref(),
                Some(u64::from(addr)),
                Some(len.max(1) as usize),
                false,
            )?;
            match ctx
                .client
                .request(&IpcRequest::FlashVerifyBlank {
                    session: session_id,
                    addr,
                    len,
                })
                .map_err(ToolError::from_client)?
            {
                IpcResponse::FlashBlank { blank } => Ok(json!({
                    "address": format!("0x{addr:08x}"),
                    "length": len,
                    "blank": blank,
                })),
                IpcResponse::Error { error } => Err(ToolError::from_daemon(error)),
                other => Err(ToolError::runtime("unexpected", format!("{other:?}"), None)),
            }
        }
        "erase_range" => {
            let addr = parse::opt_u32(args, "address")?.unwrap_or(0x8000_0000);
            let len = parse::req_u32(args, "length")?;
            maybe_configure_flash(
                ctx,
                session_id,
                explicit_board.as_deref(),
                board.as_deref(),
                Some(u64::from(addr)),
                Some(len.max(1) as usize),
                true,
            )?;
            match ctx
                .client
                .request(&IpcRequest::FlashEraseRange {
                    session: session_id,
                    addr,
                    len,
                })
                .map_err(ToolError::from_client)?
            {
                IpcResponse::Ok => {
                    Ok(json!({ "erased": true, "address": format!("0x{addr:08x}"), "length": len }))
                }
                IpcResponse::Error { error } => Err(ToolError::from_daemon(error)),
                other => Err(ToolError::runtime("unexpected", format!("{other:?}"), None)),
            }
        }
        "erase_chip" => {
            if !ctx.policy.allow_erase_chip {
                let target = probex_proto::ApprovalTarget::EraseChip {
                    session: session_id,
                };
                if ctx.client.is_daemon() {
                    ctx.request_daemon_approval(target)?;
                } else if !ctx.request_foreground_approval(&target, 30_000) {
                    return Err(ToolError::runtime(
                        "policy_denied",
                        "erase_chip has no foreground approver",
                        Some("Start probex-desktop/probexd for Human approval, or pass --allow-erase-chip"),
                    ));
                }
            }
            let explicit_addr = parse::opt_u64(args, "address")?;
            maybe_configure_flash(
                ctx,
                session_id,
                explicit_board.as_deref(),
                board.as_deref(),
                explicit_addr,
                explicit_addr.map(|_| 1),
                true,
            )?;
            match ctx
                .client
                .request(&IpcRequest::FlashEraseChip {
                    session: session_id,
                })
                .map_err(ToolError::from_client)?
            {
                IpcResponse::Ok => Ok(json!({ "chip_erased": true })),
                IpcResponse::Error { error } => Err(ToolError::from_daemon(error)),
                other => Err(ToolError::runtime("unexpected", format!("{other:?}"), None)),
            }
        }
        "configure_manifest" => {
            let manifest = parse::req_str(args, "manifest")?.to_string();
            configure_manifest(ctx, session_id, manifest, true)?;
            Ok(json!({ "configured": true }))
        }
        "program" => {
            let base = parse::opt_u64(args, "address")?.unwrap_or(0x8000_0000);
            let verify = parse::opt_bool(args, "verify", true);
            let erase = parse::opt_bool(args, "erase", true);
            let image = load_payload_checked(ctx, args)?;
            if image.is_empty() {
                return Err(ToolError::invalid_params("flash image cannot be empty"));
            }
            let canonical_file = parse::opt_str(args, "file_path")
                .map(|path| {
                    super::paths::validate_artifact(ctx, path, 64 * 1024 * 1024, "flash image")
                })
                .transpose()?;
            let resolved_board = match board.as_deref() {
                Some(raw) => Some(resolve_board_or_raw(raw)?),
                None => None,
            };
            let wch = probex_targets::Boards::bundled()
                .wch_program(
                    resolved_board.as_deref().unwrap_or_default(),
                    session_transport,
                    base,
                    image.len(),
                )
                .map_err(ToolError::invalid_params)?;
            let (base, xpi_manifest) = if let Some((profile, address)) = wch {
                configure_manifest(
                    ctx,
                    session_id,
                    profile.manifest_reference().to_owned(),
                    false,
                )?;
                (address, None)
            } else {
                let manifest = maybe_configure_flash(
                    ctx,
                    session_id,
                    explicit_board.as_deref(),
                    resolved_board.as_deref(),
                    Some(base),
                    Some(image.len()),
                    true,
                )?;
                (base, manifest)
            };
            if ctx.client.is_daemon() {
                return flash_daemon_transaction(
                    ctx,
                    sid,
                    session_id,
                    xpi_manifest.as_deref(),
                    wch.map(|(profile, _)| profile.name()),
                    base,
                    erase,
                    &image,
                    args,
                    canonical_file.as_deref(),
                );
            }
            match ctx
                .client
                .request_with_bulk(
                    &IpcRequest::Flash {
                        session: session_id,
                        image_len: image.len() as u32,
                        base_addr: base,
                        verify,
                        erase,
                        progress: false,
                    },
                    &image,
                )
                .map_err(ToolError::from_client)?
            {
                IpcResponse::FlashResult {
                    verify_report,
                    timings,
                } => {
                    if wch.is_some()
                        && verify
                        && verify_report.as_ref().is_none_or(|r| {
                            r.total_bytes != image.len() || !r.mismatches.is_empty()
                        })
                    {
                        return Err(ToolError::runtime(
                            "verify_failed",
                            "WCH flash verification failed or incomplete",
                            None,
                        ));
                    }
                    let reset_and_run = parse::opt_bool(args, "reset_and_run", false);
                    if reset_and_run {
                        reset_and_run_after_flash(ctx, sid, TargetArch::Riscv, 0)?;
                    }
                    let refreshed_rtt = canonical_file
                        .as_deref()
                        .map(|path| super::semantic::refresh_symbols_after_flash(ctx, sid, path))
                        .transpose()?
                        .flatten();
                    Ok(json!({
                        "programmed_bytes": image.len(),
                        "base_addr": format!("0x{base:08x}"),
                        "verify": verify,
                        "verify_report": verify_report,
                        "timings": timings,
                        "rtt_control_addr": refreshed_rtt.map(|address| format!("0x{address:08x}")),
                        "reset_and_run": reset_and_run,
                    }))
                }
                IpcResponse::Error { error } => Err(ToolError::from_daemon(error)),
                other => Err(ToolError::runtime("unexpected", format!("{other:?}"), None)),
            }
        }
        other => Err(ToolError::invalid_params(format!(
            "unknown flash action '{other}'"
        ))),
    }
}

#[allow(clippy::too_many_arguments)]
fn flash_daemon_transaction(
    ctx: &mut McpContext,
    sid: u64,
    session: SessionId,
    xpi_manifest: Option<&str>,
    wch_part: Option<&str>,
    base: u64,
    erase: bool,
    image: &[u8],
    args: &Value,
    canonical_file: Option<&std::path::Path>,
) -> Result<Value, ToolError> {
    use sha2::{Digest, Sha256};

    let segments = vec![FlashSegment {
        address: base,
        length: image.len() as u64,
        erase,
    }];
    let plan = if let Some(part) = wch_part {
        FlashPlan::RiscvCodeFlash {
            part: part.into(),
            segments,
        }
    } else {
        let manifest = xpi_manifest
            .map(str::to_owned)
            .or_else(|| {
                ctx.flash_manifests
                    .get(&session.0)
                    .map(|state| state.manifest.clone())
            })
            .unwrap_or_else(|| "{}".into());
        FlashPlan::RiscvXpi { manifest, segments }
    };
    let sha256 = format!("{:x}", Sha256::digest(image));
    let (tx_id, max_chunk) = match ctx
        .client
        .request(&IpcRequest::BeginFlashUpload {
            session,
            plan,
            total_bytes: image.len() as u64,
            sha256,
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
        other => {
            return Err(ToolError::runtime(
                "unexpected",
                format!("begin_flash_upload returned {other:?}"),
                None,
            ))
        }
    };
    for (offset, chunk) in image.chunks(max_chunk).enumerate() {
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
        let offset = offset
            .checked_mul(max_chunk)
            .and_then(|value| u64::try_from(value).ok())
            .ok_or_else(|| ToolError::runtime("invalid_params", "flash offset overflow", None))?;
        match ctx
            .client
            .request_with_bulk(
                &IpcRequest::UploadFlashChunk {
                    tx_id,
                    segment_idx: 0,
                    offset,
                    len: chunk.len() as u32,
                },
                chunk,
            )
            .map_err(ToolError::from_client)?
        {
            IpcResponse::FlashUploadAccepted { .. } => {}
            IpcResponse::Error { error } => return Err(ToolError::from_daemon(error)),
            other => {
                return Err(ToolError::runtime(
                    "unexpected",
                    format!("upload_flash_chunk returned {other:?}"),
                    None,
                ))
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
        other => {
            return Err(ToolError::runtime(
                "unexpected",
                format!("commit_flash_transaction returned {other:?}"),
                None,
            ))
        }
    };
    match outcome {
        FlashOutcome::Completed {
            bytes_written,
            verified,
            ..
        } => {
            let reset_and_run = parse::opt_bool(args, "reset_and_run", false);
            if reset_and_run {
                reset_and_run_after_flash(ctx, sid, TargetArch::Riscv, 0)?;
            }
            let refreshed_rtt = canonical_file
                .map(|path| super::semantic::refresh_symbols_after_flash(ctx, sid, path))
                .transpose()?
                .flatten();
            Ok(json!({
                "programmed_bytes": bytes_written,
                "base_addr": format!("0x{base:08x}"),
                "verified": verified,
                "transaction": "committed",
                "rtt_control_addr": refreshed_rtt.map(|address| format!("0x{address:08x}")),
                "reset_and_run": reset_and_run,
            }))
        }
        FlashOutcome::AbortedDirty {
            tx_id,
            programmed_ranges,
            reason,
            ..
        } => Err(ToolError::runtime(
            "cancelled",
            format!("flash transaction {tx_id} aborted dirty: {reason}"),
            Some(&format!("programmed ranges: {programmed_ranges:?}")),
        )),
        FlashOutcome::CancelledBeforeCommit {
            tx_id,
            uploaded_bytes,
        } => Err(ToolError::runtime(
            "cancelled",
            format!(
                "flash transaction {tx_id} cancelled before commit after {uploaded_bytes} bytes"
            ),
            None,
        )),
        FlashOutcome::Failed {
            reason,
            target_dirty,
            ..
        } => Err(ToolError::runtime(
            "flash_failed",
            format!("flash transaction failed (dirty={target_dirty}): {reason}"),
            None,
        )),
    }
}

fn load_payload_checked(ctx: &McpContext, args: &Value) -> Result<Vec<u8>, ToolError> {
    super::paths::load_payload_bytes(ctx, args, 64 * 1024 * 1024, "flash image")
}

/// Identify the catalog match, not the physical board or the loader running on it.
fn metadata_selection(
    session: Option<&str>,
    requested: Option<&str>,
) -> Result<Option<Value>, ToolError> {
    let Some(name) = requested.or(session) else {
        return Ok(None);
    };
    static BOARDS: std::sync::OnceLock<probex_targets::Boards> = std::sync::OnceLock::new();
    let boards = BOARDS.get_or_init(probex_targets::Boards::bundled);
    let resolve = |name: &str| match boards.resolve_device(name) {
        Ok(profile) => Ok(profile.to_owned()),
        Err(probex_targets::BoardError::UnknownBoard { .. })
            if probex_proto::WchTarget::from_board(name).is_some() =>
        {
            Ok(name.to_ascii_lowercase())
        }
        Err(err) => Err(err),
    };
    let profile = resolve(name).map_err(|err| ToolError::invalid_params(err.to_string()))?;
    if let Some(previous) = session.filter(|s| !s.eq_ignore_ascii_case(name)) {
        let same = match resolve(previous) {
            Ok(existing) => existing == profile,
            // A specific board can disambiguate the chip already in the session.
            Err(probex_targets::BoardError::AmbiguousPart { boards, .. }) => {
                boards.contains(&profile)
            }
            Err(err) => return Err(ToolError::invalid_params(err.to_string())),
        };
        if !same {
            return Err(ToolError::invalid_params(format!(
                "Requested target '{name}' does not match session target '{previous}'"
            )));
        }
    }
    Ok(Some(json!({
        "selected": name,
        "profile": profile,
        "reference_board": !name.eq_ignore_ascii_case(&profile),
    })))
}

fn resolve_board_or_raw(raw: &str) -> Result<String, ToolError> {
    match probex_targets::Boards::bundled().resolve_device(raw) {
        Ok(canonical) => Ok(canonical.to_owned()),
        Err(probex_targets::BoardError::AmbiguousPart { part, boards }) => {
            Err(ToolError::invalid_params(format!(
                "chip/part '{part}' matches multiple boards ({}); pass an explicit 'board'",
                boards.join(", ")
            )))
        }
        Err(_) => Ok(raw.to_owned()),
    }
}

fn is_non_xpi_board(name: &str) -> bool {
    let boards = probex_targets::Boards::bundled();
    boards.wch_flash(name).is_some()
        || boards.riscv_code_flash(name).is_some()
        || probex_proto::WchTarget::from_board(name).is_some()
}

fn resolve_xpi_manifest(
    board: &str,
    base: Option<u64>,
    len: Option<usize>,
    strict: bool,
) -> Result<Option<String>, ToolError> {
    let canonical = resolve_board_or_raw(board)?;
    if is_non_xpi_board(&canonical) {
        return Ok(None);
    }
    if probex_targets::xpi::banks(&canonical).is_err() {
        if strict {
            return Err(ToolError::invalid_params(format!(
                "No XPI flash configuration for '{board}'"
            )));
        }
        return Ok(None);
    }
    let bank = match (base, len) {
        (Some(addr), Some(size)) => probex_targets::xpi::bank_for_range(&canonical, addr, size),
        _ => probex_targets::xpi::default_bank(&canonical),
    }
    .map_err(|e| ToolError::invalid_params(format!("flash bank lookup failed: {e}")))?;
    let manifest = bank
        .board_manifest(&canonical)
        .map_err(|e| ToolError::invalid_params(format!("flash manifest lookup failed: {e}")))?;
    Ok(Some(manifest))
}

fn maybe_configure_flash(
    ctx: &mut McpContext,
    session_id: SessionId,
    explicit_board: Option<&str>,
    effective_board: Option<&str>,
    base: Option<u64>,
    len: Option<usize>,
    strict: bool,
) -> Result<Option<String>, ToolError> {
    // Preserve an explicit configure_manifest unless the caller explicitly
    // specifies a board override on this request.
    if explicit_board.is_none() {
        if let Some(existing) = ctx.flash_manifests.get(&session_id.0) {
            if existing.custom {
                return Ok(Some(existing.manifest.clone()));
            }
        }
    }
    let Some(board_name) = effective_board else {
        return Ok(ctx
            .flash_manifests
            .get(&session_id.0)
            .map(|state| state.manifest.clone()));
    };
    let Some(manifest) = resolve_xpi_manifest(board_name, base, len, strict)? else {
        return Ok(None);
    };
    if !strict
        && ctx
            .flash_manifests
            .get(&session_id.0)
            .is_some_and(|state| !state.custom && state.manifest == manifest)
    {
        return Ok(Some(manifest));
    }
    configure_manifest(ctx, session_id, manifest.clone(), false)?;
    Ok(Some(manifest))
}

/// Returns whether the board positively identifies an XPI range. A custom
/// loader remains usable for explicit requests but never opts into Auto.
pub(super) fn configure_breakpoints(
    ctx: &mut McpContext,
    session: SessionId,
    addresses: &[u32],
) -> Result<bool, ToolError> {
    let existing = ctx.flash_manifests.get(&session.0);
    if existing.is_some_and(|state| state.custom) || addresses.is_empty() {
        return Ok(false);
    }
    let Some(board) = ctx.session_mut(session.0)?.board.as_deref() else {
        return Ok(false);
    };
    let Some(manifest) = probex_targets::xpi::breakpoint_manifest(board, addresses)
        .map_err(ToolError::invalid_params)?
    else {
        return Ok(false);
    };
    if ctx
        .flash_manifests
        .get(&session.0)
        .is_none_or(|state| state.manifest != manifest)
    {
        configure_manifest(ctx, session, manifest, false)?;
    }
    Ok(true)
}

fn configure_manifest(
    ctx: &mut McpContext,
    session_id: SessionId,
    manifest: String,
    custom: bool,
) -> Result<(), ToolError> {
    match ctx
        .client
        .request(&IpcRequest::ConfigureFlash {
            session: session_id,
            manifest: manifest.clone(),
        })
        .map_err(ToolError::from_client)?
    {
        IpcResponse::Ok => {
            ctx.flash_manifests.insert(
                session_id.0,
                crate::state::FlashManifestState { custom, manifest },
            );
            Ok(())
        }
        IpcResponse::Error { error } => Err(ToolError::from_daemon(error)),
        other => Err(ToolError::runtime("unexpected", format!("{other:?}"), None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{ManagedSession, TargetArch};
    use probex_proto::TransportType;
    use probex_runtime::RuntimeClient;
    use std::sync::{Arc, Mutex};

    fn test_ctx(board: Option<&str>) -> (McpContext, Arc<Mutex<Vec<String>>>) {
        let configured = Arc::new(Mutex::new(Vec::new()));
        let recorded = configured.clone();
        let client = RuntimeClient::with_responder(move |req, _| match req {
            IpcRequest::ConfigureFlash { manifest, .. } => {
                recorded.lock().unwrap().push(manifest.clone());
                IpcResponse::Ok
            }
            IpcRequest::FlashGeometry { .. } => IpcResponse::Geometry {
                geometry: probex_core::FlashGeometry {
                    total_size: 1024 * 1024,
                    sector_size: 4096,
                    block_size: 65536,
                    page_size: 256,
                    jedec_id: Some([0x20, 0x40, 0x14]),
                    legacy_id: Some([0x20, 0x13]),
                    jedec_continuations: Some(0),
                    uid_read_valid: Some(false),
                    sfdp: None,
                },
            },
            _ => IpcResponse::Ok,
        });
        let mut ctx = McpContext::new(client, "PX-TEST");
        ctx.register_session(ManagedSession {
            wch: None,
            id: SessionId(1),
            probe: "PX-TEST".into(),
            arch: TargetArch::Riscv,
            transport: TransportType::Jtag4Wire,
            clock_hz: 10_000_000,
            board: board.map(str::to_owned),
            default_hart: 0,
            harts: vec![0],
            arm_ap: 0,
            arm_dpidr: None,
            arm_pack_route: None,
            arm_jtag_idcode: None,
            rtt_control_addr: None,
            arm_rtt_control_by_ap: Default::default(),
            events: None,
            recent_events: Default::default(),
        });
        (ctx, configured)
    }

    #[test]
    fn auto_only_programs_board_xpi_after_confirmed_exhaustion() {
        use probex_proto::{BreakpointKind, DaemonError};
        for (address, full, custom, expect_flash) in [
            (0x80001000u32, true, false, true),
            (0x80001000, false, false, false),
            (0x532, true, false, false),
            (0x80001000, true, true, false),
        ] {
            let (mut ctx, _) = test_ctx(Some("HPM5151"));
            if custom {
                configure_manifest(&mut ctx, SessionId(1), "custom".into(), true).unwrap();
            }
            let trace = Arc::new(Mutex::new(Vec::new()));
            let calls = trace.clone();
            ctx.client = RuntimeClient::with_responder(move |req, _| {
                let mut calls = calls.lock().unwrap();
                match req {
                    IpcRequest::SetBreakpoint {
                        kind: BreakpointKind::Hardware,
                        ..
                    } => {
                        calls.push("hw");
                        IpcResponse::Error {
                            error: if full {
                                DaemonError::BreakpointSlotExhausted
                            } else {
                                DaemonError::BreakpointAlreadySet { addr: address }
                            },
                        }
                    }
                    IpcRequest::ConfigureFlash { manifest, .. } => {
                        assert_eq!(
                            Some(manifest.clone()),
                            resolve_xpi_manifest("hpm5100evk", None, None, true).unwrap()
                        );
                        calls.push("configure");
                        IpcResponse::Ok
                    }
                    IpcRequest::SetBreakpoint {
                        kind: BreakpointKind::Software,
                        ..
                    } => {
                        calls.push("sw");
                        IpcResponse::BreakpointId { id: address }
                    }
                    _ => panic!("unexpected request"),
                }
            });
            let result = crate::tools::core_mem::handle(
                &mut ctx,
                "probex_breakpoints",
                &json!({"session_id":1,"action":"set_bp","kind":"auto","address":address}),
            );
            if expect_flash {
                assert_eq!(result.unwrap().unwrap()["kind"], "software");
                assert_eq!(*trace.lock().unwrap(), ["hw", "configure", "sw"]);
            } else {
                assert!(result.is_err());
                assert_eq!(*trace.lock().unwrap(), ["hw"]);
            }
        }
    }

    #[test]
    fn resolves_chip_part_and_case_insensitive_board_names() {
        let by_case = resolve_xpi_manifest("HPM5100EVK", None, None, true)
            .unwrap()
            .expect("expected manifest");
        let by_part = resolve_xpi_manifest("HPM5151", None, None, true)
            .unwrap()
            .expect("expected manifest");
        assert_eq!(by_case, by_part);
        let parsed: Value = serde_json::from_str(&by_part).unwrap();
        assert_eq!(parsed["board"], "hpm5100evk");
    }

    #[test]
    fn catalog_selection_does_not_identify_a_physical_board() {
        let part = metadata_selection(None, Some("HPM5151")).unwrap().unwrap();
        assert_eq!(part["selected"], "HPM5151");
        assert_eq!(part["profile"], "hpm5100evk");
        assert_eq!(part["reference_board"], true);
        let board = metadata_selection(Some("HPM5151"), Some("HPM5100EVK"))
            .unwrap()
            .unwrap();
        assert_eq!(board["reference_board"], false);
        assert_eq!(metadata_selection(None, None).unwrap(), None);
        let explicit = metadata_selection(Some("HPM6750"), Some("hpm6750evk2"))
            .unwrap()
            .unwrap();
        assert_eq!(explicit["profile"], "hpm6750evk2");
        assert_eq!(explicit["reference_board"], false);
    }

    #[test]
    fn metadata_rejects_unknown_ambiguous_or_mismatched_selection_before_query() {
        for action in ["geometry", "sfdp"] {
            for (requested, expected) in [
                ("UNKNOWN_BOARD", "UNKNOWN_BOARD"),
                ("HPM6750", "hpm6750evkmini"),
                ("hpm6200evk", "does not match"),
            ] {
                let (mut ctx, _) = test_ctx(Some("hpm5100evk"));
                ctx.client = RuntimeClient::with_responder(|_, _| panic!("unexpected query"));
                let args = json!({"session_id": 1, "action": action, "board": requested});
                assert!(handle_flash(&mut ctx, &args)
                    .unwrap_err()
                    .message
                    .contains(expected));
            }
        }
    }

    #[test]
    fn wch_board_skips_xpi_auto_configuration() {
        assert!(resolve_xpi_manifest("CH32X315", None, None, false)
            .unwrap()
            .is_none());
        let (mut ctx, configured) = test_ctx(Some("CH32X315"));
        let res = handle_flash(&mut ctx, &json!({"session_id": 1, "action": "geometry"}));
        assert!(res.is_ok(), "{res:?}");
        assert!(configured.lock().unwrap().is_empty());
    }

    #[test]
    fn custom_manifest_is_not_overwritten_by_read_actions() {
        let (mut ctx, configured) = test_ctx(Some("hpm5100evk"));
        handle_flash(
            &mut ctx,
            &json!({"session_id": 1, "action": "configure_manifest", "manifest": "{\"custom\":true}"}),
        )
        .unwrap();
        handle_flash(&mut ctx, &json!({"session_id": 1, "action": "geometry"})).unwrap();
        assert_eq!(*configured.lock().unwrap(), vec!["{\"custom\":true}"]);
    }

    #[test]
    fn repeated_read_actions_reuse_matching_auto_manifest() {
        let (mut ctx, configured) = test_ctx(Some("hpm5100evk"));
        handle_flash(&mut ctx, &json!({"session_id": 1, "action": "geometry"})).unwrap();
        handle_flash(&mut ctx, &json!({"session_id": 1, "action": "geometry"})).unwrap();
        assert_eq!(configured.lock().unwrap().len(), 1);
    }

    #[test]
    fn program_with_unknown_board_fails_clearly_instead_of_falling_back() {
        let err = resolve_xpi_manifest("UNKNOWN_CHIP_9999", Some(0x8000_0000), Some(4096), true)
            .unwrap_err();
        assert!(err.invalid_params);
        assert!(err.message.contains("UNKNOWN_CHIP_9999"));
    }

    #[test]
    fn daemon_program_with_no_board_still_allows_daemon_default_manifest() {
        let (mut ctx, _) = test_ctx(None);
        let res = flash_daemon_transaction(
            &mut ctx,
            1,
            SessionId(1),
            None,
            None,
            0x8000_0000,
            true,
            &[1, 2, 3, 4],
            &json!({}),
            None,
        );
        // The mock responder replies Ok (not FlashUploadStarted), proving it
        // reached BeginFlashUpload cleanly instead of failing before dispatch.
        assert!(res.is_err());
        assert!(!res.unwrap_err().invalid_params);
    }
}
