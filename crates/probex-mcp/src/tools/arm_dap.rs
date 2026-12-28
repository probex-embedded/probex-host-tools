// SPDX-License-Identifier: BSD-3-Clause

use probex_core::{ArmDapBatchExecutionFailure, ArmDapBatchOp, FirmwareStatus, ProberError};
use probex_proto::{ClientError, DaemonError, SessionId};
use probex_runtime::DapBatchReport;
use serde_json::{json, Value};

use crate::{
    parse,
    state::{McpContext, TargetArch},
    tools::ToolError,
};

struct RegisterOp {
    ap_not_dp: bool,
    ap: Option<u8>,
    read: bool,
    offset: u8,
    value: u32,
    check_overrun: bool,
    line_reset: bool,
}

impl RegisterOp {
    fn batch_op(&self, completed: bool) -> ArmDapBatchOp {
        if completed {
            ArmDapBatchOp::Register {
                ap: self.ap,
                read: self.read,
                offset: self.offset,
                value: self.value,
                ignore_fault: false,
            }
        } else {
            ArmDapBatchOp::Transfer {
                ap: self.ap_not_dp,
                read: self.read,
                offset: self.offset,
                value: self.value,
            }
        }
    }

    fn item(&self, index: usize, ack: u8, value: u64) -> Value {
        let value = self.read.then_some(value);
        let mut item = json!({"index": index, "status": "ok", "ap": self.ap_not_dp,
            "offset": self.offset, "read": self.read, "ack": ack,
            "hex": value.map(|v| format!("0x{v:08x}")), "value": value});
        if let Some(ap) = self.ap {
            item["ap_index"] = json!(ap);
        }
        item
    }
}

fn arm_arch(arch: TargetArch) -> Result<(), ToolError> {
    if matches!(arch, TargetArch::ArmSwd | TargetArch::ArmJtag) {
        Ok(())
    } else {
        Err(ToolError::runtime(
            "wrong_mode",
            "Access requires an ARM session",
            None,
        ))
    }
}

fn packet_limit(args: &Value) -> Result<Option<usize>, ToolError> {
    let max = parse::opt_u32(args, "max_packets")?;
    if max == Some(0) {
        return Err(ToolError::invalid_params("max_packets must be positive"));
    }
    Ok(max.map(|max| max as usize))
}

fn run(
    ctx: &McpContext,
    sid: SessionId,
    clock: u32,
    ops: Vec<ArmDapBatchOp>,
    limit: Option<usize>,
    required: bool,
) -> Result<Option<DapBatchReport>, ToolError> {
    let result = ctx
        .client
        .arm_dap_batch_report(sid, clock, ops, limit)
        .map_err(|error| match error {
            ClientError::Daemon(DaemonError::InvalidArgument { message }) if limit.is_some() => {
                ToolError::runtime("batch_too_large", message, None)
            }
            other => ToolError::from_client(other),
        })?;
    if result.is_none() && required {
        return Err(ToolError::runtime(
            "unsupported",
            "Probe firmware cannot batch these ARM operations",
            None,
        ));
    }
    Ok(result)
}

fn finish(result: Value, execution: DapBatchReport) -> Result<Value, ToolError> {
    finish_batch(result, execution, false)
}

fn finish_batch(
    mut result: Value,
    execution: DapBatchReport,
    may_read_ahead: bool,
) -> Result<Value, ToolError> {
    let DapBatchReport {
        result: execution,
        diagnostic,
    } = execution;
    // More ID reads can already be in flight when the first failed reply arrives.
    let ordered = !may_read_ahead || execution.execution_packets <= 1;
    result["execution"] = json!("firmware");
    result["opcode"] = json!("0x0b");
    result["execution_packets"] = json!(execution.execution_packets);
    result["completed"] = json!(execution.completed.len());
    match execution.failure {
        Some(ArmDapBatchExecutionFailure::Operation(failure)) => {
            result["failure"] = json!({"index":failure.index,"status":format!("{:?}",failure.status),
                "ack":failure.ack,"effect":"unknown"});
            let mut message = format!("ARM batch stopped at item {}", failure.index);
            if let Some(diag) = diagnostic {
                result["failure"]["diagnostic"] = json!(diag);
                message.push_str(&format!(". {diag}"));
            }
            if ordered {
                result["failure"]["not_attempted_from"] = json!(failure.index + 1);
            }
            Err(ToolError::runtime("partial_failure", message, None).with_receipt(result))
        }
        Some(ArmDapBatchExecutionFailure::Exchange { index, error }) => {
            let rejected = matches!(error, ProberError::FirmwareError { .. });
            result["failure"] =
                json!({"index": index, "effect": if rejected { "none" } else { "unknown" }});
            if rejected && ordered {
                result["failure"]["not_attempted_from"] = json!(index);
            }
            let code = if rejected {
                "batch_rejected"
            } else {
                "outcome_unknown"
            };
            Err(ToolError::runtime(code, error.to_string(), None).with_receipt(result))
        }
        None => {
            result["failure"] = Value::Null;
            Ok(result)
        }
    }
}

pub(super) fn register_batch(
    ctx: &McpContext,
    sid: SessionId,
    arch: TargetArch,
    clock: u32,
    default_ap: u8,
    args: &Value,
    inputs: &[Value],
) -> Result<Value, ToolError> {
    arm_arch(arch)?;
    let completed = match parse::opt_str(args, "dap_access").unwrap_or("raw") {
        "raw" => false,
        "completed" => true,
        _ => {
            return Err(ToolError::invalid_params(
                "dap_access must be raw or completed",
            ))
        }
    };
    let execution = parse::opt_str(args, "execution").unwrap_or("auto");
    if !matches!(execution, "auto" | "legacy" | "firmware_required") {
        return Err(ToolError::invalid_params(
            "execution must be auto, legacy, or firmware_required",
        ));
    }
    let max = packet_limit(args)?;
    let required = completed || execution == "firmware_required" || max.is_some();
    if execution == "legacy" && required {
        return Err(ToolError::invalid_params(
            "legacy execution requires raw access and no packet limit",
        ));
    }
    let ops = inputs
        .iter()
        .map(|input| {
            let read = match parse::opt_str(input, "op").unwrap_or("read") {
                "read" => true,
                "write" => false,
                _ => return Err(ToolError::invalid_params("arm_dap supports read and write")),
            };
            let ap_not_dp = parse::opt_bool(input, "ap_not_dp", false);
            let offset = parse::opt_u8(input, "reg_offset")?
                .ok_or_else(|| ToolError::invalid_params("reg_offset is required"))?;
            let mask = if completed && ap_not_dp { 0xfc } else { 0x0c };
            if offset & !mask != 0 {
                return Err(ToolError::invalid_params("invalid DP/AP register offset"));
            }
            Ok(RegisterOp {
                ap_not_dp,
                read,
                offset,
                ap: if completed && ap_not_dp {
                    Some(parse::opt_u8(input, "ap")?.unwrap_or(default_ap))
                } else {
                    None
                },
                value: if read {
                    0
                } else {
                    parse::req_u32(input, "value")?
                },
                check_overrun: parse::opt_bool(input, "check_overrun", false),
                line_reset: parse::opt_bool(input, "line_reset", false),
            })
        })
        .collect::<Result<Vec<_>, ToolError>>()?;
    let incompatible = ops.iter().any(|op| op.check_overrun || op.line_reset);
    if required && incompatible {
        return Err(ToolError::invalid_params(
            "line_reset and check_overrun require legacy raw access",
        ));
    }
    if required && ops.is_empty() {
        return Err(ToolError::invalid_params(
            "ops must contain at least one operation",
        ));
    }
    let result =
        |items: Vec<Value>| json!({"session_id": sid.0, "mode": "arm_dap", "items": items});
    if !ops.is_empty() && !incompatible && execution != "legacy" {
        let batch_ops = ops.iter().map(|op| op.batch_op(completed)).collect();
        if let Some(execution) = run(ctx, sid, clock, batch_ops, max, required)? {
            let items = ops
                .iter()
                .zip(&execution.result.completed)
                .enumerate()
                .map(|(index, (op, item))| op.item(index, item.ack, item.value))
                .collect();
            let may_read_ahead = matches!(arch, TargetArch::ArmSwd)
                && !completed
                && ops
                    .iter()
                    .all(|op| op.read && !op.ap_not_dp && op.offset == 0);
            return finish_batch(result(items), execution, may_read_ahead);
        }
    }
    let mut items = Vec::with_capacity(ops.len());
    for (index, op) in ops.into_iter().enumerate() {
        let response = ctx
            .client
            .arm_dap_transfer(
                sid,
                clock,
                op.ap_not_dp,
                op.read,
                op.offset,
                op.check_overrun,
                op.line_reset,
                op.value,
            )
            .map_err(ToolError::from_client)?;
        items.push(op.item(index, response.ack, u64::from(response.data.unwrap_or(0))));
    }
    let count = items.len();
    let mut reply = result(items);
    reply["execution"] = json!("legacy");
    reply["execution_packets"] = json!(count);
    reply["opcode"] = json!("0x02");
    reply["completed"] = json!(count);
    Ok(reply)
}

pub(super) fn memory_reads(
    ctx: &McpContext,
    sid: SessionId,
    arch: TargetArch,
    clock: u32,
    default_ap: u8,
    args: &Value,
) -> Result<Value, ToolError> {
    arm_arch(arch)?;
    if parse::opt_str(args, "path") != Some("exact") {
        return Err(ToolError::invalid_params("ARM reads require path='exact'"));
    }
    if [
        "address",
        "length",
        "width",
        "addresses",
        "format",
        "output_file",
    ]
    .into_iter()
    .any(|key| args.get(key).is_some())
    {
        return Err(ToolError::invalid_params(
            "ARM reads specify addresses and widths per item and return ordered values",
        ));
    }
    if !matches!(
        parse::opt_str(args, "execution"),
        None | Some("auto" | "firmware_required")
    ) {
        return Err(ToolError::invalid_params(
            "ARM exact reads require firmware execution",
        ));
    }
    let limit = packet_limit(args)?;
    let reads = args["reads"]
        .as_array()
        .filter(|items| !items.is_empty())
        .ok_or_else(|| ToolError::invalid_params("reads must be a nonempty array"))?;
    let mut fields = Vec::with_capacity(reads.len());
    let mut ops = Vec::with_capacity(reads.len());
    let mut checked = std::collections::BTreeMap::new();
    for read in reads {
        let ap = parse::opt_u8(read, "ap")?.unwrap_or(default_ap);
        let address = parse::req_u32(read, "address")?;
        let width = parse::opt_u8(read, "width")?.unwrap_or(4);
        if !matches!(width, 1 | 2 | 4) || address % u32::from(width) != 0 {
            return Err(ToolError::invalid_params(
                "ARM exact reads require aligned widths of 1, 2, or 4 bytes",
            ));
        }
        let selected = match checked.entry(ap) {
            std::collections::btree_map::Entry::Occupied(e) => *e.get(),
            std::collections::btree_map::Entry::Vacant(e) => *e.insert(port(ctx, sid, ap)?),
        };
        if let Some(base) = selected {
            ops.push(ArmDapBatchOp::ExtendedMemAp {
                architecture: 6,
                ap: base,
                width: width * 8,
                read: true,
                address: u64::from(address),
                value: 0,
            });
        } else {
            ops.push(ArmDapBatchOp::MemAp {
                ap,
                width: width * 8,
                address,
                read: true,
                value: 0,
                ignore_fault: false,
            });
        }
        fields.push((ap, address, width));
    }
    let execution = run(ctx, sid, clock, ops, limit, true)?.expect("required batch");
    let items: Vec<_> = fields.into_iter().zip(&execution.result.completed).enumerate().map(|(index, ((ap, address, width), item))| {
        json!({"index":index,"ap":ap,"address":format!("0x{address:08x}"),"width":width,"status":"ok",
            "value":item.value,"hex":format!("0x{:0digits$x}",item.value,digits=usize::from(width)*2)})
    }).collect();
    finish(
        json!({"session_id":sid.0,"path":"exact","items":items}),
        execution,
    )
}

pub(crate) fn target_description(
    ctx: &McpContext,
    sid: SessionId,
    args: &Value,
) -> Result<Value, ToolError> {
    let session = ctx
        .sessions
        .get(&sid.0)
        .ok_or_else(|| ToolError::runtime("session_not_found", "No ARM session", None))?;
    arm_arch(session.arch)?;
    let aps = match args.get("aps") {
        Some(aps) => aps
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 16)
            .ok_or_else(|| ToolError::invalid_params("aps must contain 1 to 16 indices"))?
            .iter()
            .map(|ap| parse::parse_u8(ap, "aps"))
            .collect::<Result<Vec<_>, _>>()?,
        None => vec![parse::opt_u8(args, "ap")?.unwrap_or(session.arm_ap)],
    };
    let register = |ap, offset| ArmDapBatchOp::Register {
        ap,
        read: true,
        offset,
        value: 0,
        ignore_fault: ap.is_some(),
    };
    let mut ops = vec![register(None, 0)];
    let mut routes = Vec::with_capacity(aps.len());
    for ap in aps {
        let base = port(ctx, sid, ap)?;
        ops.push(match base {
            Some(base) => ArmDapBatchOp::AccessPortV2 {
                read: true,
                address: base + 0xdfc,
                value: 0,
            },
            None => register(Some(ap), 0xfc),
        });
        routes.push((ap, base));
    }
    let clock = session.clock_hz;
    let ids = run(ctx, sid, clock, ops, None, true)?.expect("required batch");
    let identity = |item: &probex_core::ArmDapBatchItem| {
        (item.status == FirmwareStatus::Ok && item.value != 0)
            .then(|| u32::try_from(item.value).ok())
            .flatten()
    };
    let dpidr = ids.result.completed.first().and_then(identity);
    let ports: Vec<_> = routes
        .into_iter()
        .zip(ids.result.completed.iter().skip(1))
        .map(|((ap, base), idr)| (ap, base, identity(idr)))
        .collect();
    finish(json!({"session_id": sid.0}), ids)?;

    let is_memap = |idr: Option<u32>| idr.is_some_and(|idr| (idr >> 13) & 0xf == 8);
    let core_reads: Vec<_> = ports
        .iter()
        .filter(|(_, _, idr)| is_memap(*idr))
        .flat_map(|&(ap, base, _)| {
            [0xe000_ed00, 0xe000_ef40]
                .into_iter()
                .map(move |address| match base {
                    Some(base) => ArmDapBatchOp::ExtendedMemAp {
                        architecture: 6,
                        ap: base,
                        width: 32,
                        read: true,
                        address: u64::from(address),
                        value: 0,
                    },
                    None => ArmDapBatchOp::MemAp {
                        ap,
                        width: 32,
                        address,
                        read: true,
                        value: 0,
                        ignore_fault: true,
                    },
                })
        })
        .collect();
    let mut core_values = Vec::new();
    if !core_reads.is_empty() {
        let execution = run(ctx, sid, clock, core_reads, None, true)?.expect("required batch");
        core_values.extend(execution.result.completed.iter().map(identity));
        finish(json!({"session_id":sid.0}), execution)?;
    }
    let mut core_values = core_values.chunks_exact(2);
    let access_ports: Vec<_> = ports
        .into_iter()
        .map(|(ap, base, idr)| {
            let values = if is_memap(idr) {
                core_values.next().unwrap_or(&[])
            } else {
                &[]
            };
            let cpuid = values
                .first()
                .copied()
                .flatten()
                .filter(|id| id >> 24 == 0x41);
            let fpu = cpuid.is_some()
                && values
                    .get(1)
                    .copied()
                    .flatten()
                    .is_some_and(|m| m & 0xf0 != 0);
            let groups: &[&str] = if fpu {
                &["core", "fpu", "all"]
            } else if cpuid.is_some() {
                &["core"]
            } else {
                &[]
            };
            let mut entry = json!({"ap":ap,"idr":idr.map(|id| format!("0x{id:08x}")),
            "cpuid":cpuid.map(|id| format!("0x{id:08x}")),"fpu":fpu,
            "core_id":cpuid.map(|_| format!("ap{ap}")),"register_groups":groups});
            if let Some(base) = base {
                entry["apv2_base"] = json!(base);
            }
            entry
        })
        .collect();
    Ok(
        json!({"arch":session.arch,"dpidr":dpidr.map(|id| format!("0x{id:08x}")),"access_ports":access_ports}),
    )
}

pub(super) fn capabilities(
    ctx: &McpContext,
    sid: SessionId,
    arch: TargetArch,
) -> Result<Value, ToolError> {
    use probex_core::ArmDapBatchTransport;
    let transport = match arch {
        TargetArch::ArmSwd => ArmDapBatchTransport::Swd,
        TargetArch::ArmJtag => ArmDapBatchTransport::Jtag,
        _ => return Ok(Value::Null),
    };
    let caps = ctx
        .client
        .arm_dfp_capabilities(sid)
        .map_err(ToolError::from_client)?;
    Ok(match caps {
        Some(caps) => json!({
            "swd_diagnostics":transport == ArmDapBatchTransport::Swd && caps.has_swd_diagnostics(),
            "max_operations":caps.max_operations,"max_batch_us":caps.max_batch_us,
            "raw":caps.supports(transport,ArmDapBatchOp::Transfer { ap:false,read:true,offset:0,value:0 }),
            "completed":caps.has_completed_register_access(transport),
            "exact_memory":caps.supports(transport,ArmDapBatchOp::MemAp {
                ap:0,width:32,address:0,read:true,value:0,ignore_fault:false,
            }),
        }),
        None => Value::Null,
    })
}

#[test]
fn diagnostic_is_nested_in_the_failure_receipt() {
    let caps = probex_core::ArmDfpCapabilities::from_wire(16, 20_000, 0xfbfb, 0);
    let op = ArmDapBatchOp::ExtendedMemAp {
        architecture: 6,
        ap: 0x4000,
        width: 32,
        read: true,
        address: 0xe000_edf0,
        value: 0,
    };
    let reply = caps
        .decode_batch_report(
            probex_core::ArmDapBatchTransport::Swd,
            &[
                11, 8, 0, 0, 0, 0, 7, 1, 0, 0, 1, 0xab, 14, 7, 0, 8, 255, 0, 255, 0, 0, 0,
            ],
            &[op],
        )
        .unwrap();
    let batch = DapBatchReport {
        result: probex_core::ArmDapBatchExecution {
            execution_packets: 1,
            completed: vec![],
            failure: reply
                .result
                .failure
                .map(ArmDapBatchExecutionFailure::Operation),
        },
        diagnostic: reply.diagnostic,
    };
    let error = finish(json!({}), batch).unwrap_err().to_mcp_value();
    assert_eq!(error["failure"]["diagnostic"]["posted"], "Drw");
    assert_eq!(error["failure"]["diagnostic"]["ack"], 7);
    assert_eq!(error["failure"]["effect"], "unknown");
}

#[test]
fn failed_dap_read_window_does_not_claim_later_reads_were_unsent() {
    for (packets, read_ahead, expected) in
        [(1, true, Some(1)), (4, false, Some(1)), (4, true, None)]
    {
        let execution = probex_core::ArmDapBatchExecution {
            execution_packets: packets,
            completed: vec![],
            failure: Some(ArmDapBatchExecutionFailure::Operation(
                probex_core::ArmDapBatchFailure {
                    index: 0,
                    status: FirmwareStatus::InternalFault,
                    ack: 0,
                },
            )),
        };
        let receipt = finish_batch(
            json!({}),
            DapBatchReport {
                result: execution,
                diagnostic: None,
            },
            read_ahead,
        )
        .unwrap_err()
        .to_mcp_value();
        assert_eq!(receipt["failure"]["index"], 0);
        assert_eq!(receipt["failure"]["not_attempted_from"].as_u64(), expected);
    }
}

pub(crate) fn require_apsel(
    session: &crate::state::ManagedSession,
    ap: u8,
) -> Result<(), ToolError> {
    if matches!(session.arch, TargetArch::ArmSwd | TargetArch::ArmJtag)
        && (session.arm_pack_route.is_some()
            || session
                .board
                .as_deref()
                .map(|b| probex_cortex::apv2::lookup(b, ap))
                .transpose()
                .map_err(ToolError::invalid_params)?
                .flatten()
                .is_some())
    {
        return Err(ToolError::invalid_params(
            "This operation requires APSEL. Use a supported APv2 action.",
        ));
    }
    Ok(())
}

fn resolve_port(
    board: Option<&str>,
    arch: TargetArch,
    dp: Option<u32>,
    ap: u8,
    read: impl FnMut(u64, u32) -> Result<u32, ToolError>,
) -> Result<Option<u64>, ToolError> {
    let Some(name) = board else { return Ok(None) };
    let Some(route) = probex_cortex::apv2::lookup(name, ap).map_err(ToolError::invalid_params)?
    else {
        return Ok(None);
    };
    route
        .validate(arch == TargetArch::ArmSwd, true)
        .map_err(ToolError::invalid_params)?;
    let mut read = read;
    route.verify(
        dp,
        |addr| read(route.base, addr),
        |e| ToolError::invalid_params(e),
    )?;
    Ok(Some(route.base))
}

pub(super) fn port(ctx: &McpContext, sid: SessionId, ap: u8) -> Result<Option<u64>, ToolError> {
    let session = ctx
        .sessions
        .get(&sid.0)
        .ok_or_else(|| ToolError::invalid_params("Unknown ARM session"))?;
    if let Some(route) = session.arm_pack_route {
        if session.arm_ap != ap {
            return Err(ToolError::invalid_params(
                "AP differs from selected DFP processor",
            ));
        }
        return Ok(Some(route.base));
    }
    resolve_port(
        session.board.as_deref(),
        session.arch,
        session.arm_dpidr,
        ap,
        |base, address| {
            let bytes = read_direct(ctx, sid, session.clock_hz, base, address, 1)?;
            Ok(u32::from_le_bytes(bytes.try_into().map_err(|_| {
                ToolError::invalid_params("Incomplete identity read")
            })?))
        },
    )
}

pub(crate) fn status(
    ctx: &McpContext,
    sid: SessionId,
    hz: u32,
    ap: u8,
) -> Result<probex_core::ArmCoreStatus, ToolError> {
    if let Some(base) = port(ctx, sid, ap)? {
        return control(ctx, sid, hz, base, probex_core::Apv2Action::Status);
    }
    ctx.client
        .arm_core_status(sid, hz, ap)
        .map_err(ToolError::from_client)
}

pub(super) fn read_words(
    ctx: &McpContext,
    sid: SessionId,
    hz: u32,
    ap: u8,
    address: u32,
    words: u32,
) -> Result<Vec<u8>, ToolError> {
    let Some(base) = port(ctx, sid, ap)? else {
        return ctx
            .client
            .arm_mem_read(sid, hz, ap, address, words)
            .map_err(ToolError::from_client);
    };
    read_direct(ctx, sid, hz, base, address, words)
}
fn read_direct(
    ctx: &McpContext,
    sid: SessionId,
    hz: u32,
    base: u64,
    address: u32,
    words: u32,
) -> Result<Vec<u8>, ToolError> {
    if words > 16 * 1024 * 1024 || u64::from(address) + 4 * u64::from(words) > 1 << 32 {
        return Err(ToolError::invalid_params("Invalid APv2 read range"));
    }
    let mut bytes = Vec::new();
    for first in (0..words).step_by(256) {
        let count = (words - first).min(256);
        let ops = (first..first + count)
            .map(|i| ArmDapBatchOp::ExtendedMemAp {
                architecture: 6,
                ap: base,
                width: 32,
                read: true,
                address: u64::from(address + 4 * i),
                value: 0,
            })
            .collect();
        let batch = run(ctx, sid, hz, ops, None, true)?.expect("required batch");
        if batch.result.failure.is_some() {
            finish_batch(json!({"apv2_base":base,"prior_words":first}), batch, true)?;
            unreachable!();
        }
        if batch.result.completed.len() != count as usize
            || batch
                .result
                .completed
                .iter()
                .any(|item| item.status != FirmwareStatus::Ok)
        {
            return Err(ToolError::runtime(
                "partial_failure",
                "Incomplete APv2 memory read",
                None,
            ));
        }
        for item in batch.result.completed {
            bytes.extend_from_slice(&(item.value as u32).to_le_bytes());
        }
    }
    Ok(bytes)
}

#[test]
fn pico2_routes_require_an_explicit_board_and_matching_swd_dp() {
    let pico_port = |board, arch, dp, ap| {
        resolve_port(board, arch, dp, ap, |_, addr| {
            Ok(match addr {
                0x40000000 => 0x4927,
                0xd0000000 => ap.into(),
                0xe000ed00 => 0x411fd210,
                _ => panic!(),
            })
        })
    };
    let board = Some("Pico2-RP2350");
    let dp = Some(0x4c01_3477);
    let swd = TargetArch::ArmSwd;
    assert_eq!(pico_port(None, swd, dp, 0).unwrap(), None);
    assert_eq!(pico_port(Some("other"), swd, dp, 0).unwrap(), None);
    assert_eq!(pico_port(board, swd, dp, 0).unwrap(), Some(0x2000));
    assert_eq!(pico_port(board, swd, dp, 1).unwrap(), Some(0x4000));
    assert!(pico_port(board, swd, dp, 2).is_err());
    assert!(pico_port(board, swd, None, 0).is_err());
    assert!(pico_port(board, TargetArch::ArmJtag, dp, 0).is_err());
}

pub(super) fn control(
    ctx: &McpContext,
    sid: SessionId,
    hz: u32,
    base: u64,
    action: probex_core::Apv2Action,
) -> Result<probex_core::ArmCoreStatus, ToolError> {
    let stop = ctx
        .client
        .arm_apv2(sid, hz, base, action)
        .map_err(ToolError::from_client)?
        .ok_or_else(|| ToolError::invalid_params("APv2 control unavailable"))?;
    if stop.receipt.status != FirmwareStatus::Ok || stop.receipt.cleanup != FirmwareStatus::Ok {
        return Err(
            ToolError::runtime("apv2_control", "APv2 control or cleanup failed", None)
                .with_receipt(json!(stop.receipt)),
        );
    }
    Ok(stop.core)
}

fn write_ops(base: u64, address: u32, bytes: &[u8]) -> impl Iterator<Item = ArmDapBatchOp> + '_ {
    let mut offset = 0;
    std::iter::from_fn(move || {
        if offset == bytes.len() {
            return None;
        }
        let at = u64::from(address) + offset as u64;
        let n = if at % 4 == 0 && bytes.len() - offset >= 4 {
            4
        } else if at % 2 == 0 && bytes.len() - offset >= 2 {
            2
        } else {
            1
        };
        let mut value = [0; 8];
        value[..n].copy_from_slice(&bytes[offset..offset + n]);
        offset += n;
        Some(ArmDapBatchOp::ExtendedMemAp {
            architecture: 6,
            ap: base,
            address: at,
            read: false,
            width: (8 * n) as u8,
            value: u64::from_le_bytes(value),
        })
    })
}

pub(super) fn write_memory(
    ctx: &McpContext,
    sid: SessionId,
    hz: u32,
    ap: u8,
    address: u32,
    bytes: Vec<u8>,
) -> Result<(), ToolError> {
    let Some(base) = port(ctx, sid, ap)? else {
        return ctx
            .client
            .arm_mem_write(sid, hz, ap, address, bytes)
            .map_err(ToolError::from_client);
    };
    if bytes.is_empty() || u64::from(address) + bytes.len() as u64 > 1 << 32 {
        return Err(ToolError::invalid_params("Invalid APv2 write range"));
    }
    // Exact widths avoid read/modify/write of adjacent peripheral registers.
    // Never retry a batch with an uncertain result.
    let mut ops = write_ops(base, address, &bytes).peekable();
    let mut prior = 0;
    while ops.peek().is_some() {
        let group: Vec<_> = ops.by_ref().take(256).collect();
        let count = group.len();
        let batch = run(ctx, sid, hz, group, None, true)?.expect("required batch");
        let complete = batch.result.completed.len() == count
            && batch
                .result
                .completed
                .iter()
                .all(|op| op.status == FirmwareStatus::Ok);
        finish_batch(
            json!({"apv2_base":base,"prior_operations":prior}),
            batch,
            true,
        )?;
        if !complete {
            return Err(ToolError::runtime(
                "partial_failure",
                "Incomplete APv2 write",
                None,
            ));
        }
        prior += count;
    }
    Ok(())
}

#[test]
fn pico2_writes_cover_only_requested_bytes() {
    for start in 0..4 {
        for len in 1..=1031 {
            let data: Vec<_> = (0..len).map(|i| i as u8).collect();
            let mut actual = Vec::new();
            for op in write_ops(0x4000, start, &data) {
                let ArmDapBatchOp::ExtendedMemAp {
                    architecture: 6,
                    ap: 0x4000,
                    address,
                    read: false,
                    width,
                    value,
                } = op
                else {
                    panic!()
                };
                assert_eq!(address, u64::from(start) + actual.len() as u64);
                assert!(matches!(width, 8 | 16 | 32));
                assert_eq!(address % u64::from(width / 8), 0);
                actual.extend_from_slice(&value.to_le_bytes()[..usize::from(width / 8)]);
            }
            assert_eq!(actual, data);
        }
    }
}
