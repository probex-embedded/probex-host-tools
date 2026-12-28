// SPDX-License-Identifier: BSD-3-Clause

use probex_core::{ArmNativeCapabilities, ArmNativeReceipt, Rv32NativeReceipt};
use probex_proto::{NativeDebugCapabilities, NativeDebugOperation, NativeDebugProfile, SessionId};
use serde_json::{json, Value};

use super::arm_status_json;
use crate::{parse, state::McpContext, tools::ToolError};

pub(super) fn stop_guard(args: &Value) -> Result<Option<u32>, ToolError> {
    let id = parse::opt_u32(args, "if_stop_id")?;
    if id == Some(0) {
        return Err(ToolError::invalid_params("if_stop_id must be nonzero"));
    }
    Ok(id)
}

pub(super) fn run_request(
    action: &str,
    ap: u8,
    args: &Value,
) -> Result<probex_core::ArmRun, ToolError> {
    use probex_core::ArmRun;
    if !matches!(
        action,
        "resume_wait" | "step_registers" | "apv2_resume_wait"
    ) {
        return Err(ToolError::invalid_params("Unknown ARM run operation"));
    }
    let v2 = action == "apv2_resume_wait";
    let step = action == "step_registers";
    for key in args
        .as_object()
        .ok_or_else(|| ToolError::invalid_params("Expected arguments"))?
        .keys()
    {
        let allowed = match key.as_str() {
            "session_id" | "action" => true,
            "apv2_base" => v2,
            "ap" | "if_stop_id" => !v2,
            "timeout_ms" => !step,
            _ => false,
        };
        if !allowed {
            return Err(ToolError::invalid_params(format!(
                "Unsupported {action} option: {key}"
            )));
        }
    }
    let stop_id = stop_guard(args)?.unwrap_or(0);
    if step {
        return Ok(ArmRun::StepRegisters { ap, stop_id });
    }
    let wait_ms = parse::req_u32(args, "timeout_ms")?;
    if !(1..=255).contains(&wait_ms) {
        return Err(ToolError::invalid_params(
            "Expected a firmware wait window of 1..255 ms",
        ));
    }
    let wait_ms = wait_ms as u16;
    if v2 {
        let base = parse::opt_u64(args, "apv2_base")?
            .filter(|v| v & 4095 == 0 && v >> 52 == 0)
            .ok_or_else(|| ToolError::invalid_params("Invalid APv2 base"))?;
        Ok(ArmRun::Apv2ResumeWait { base, wait_ms })
    } else {
        Ok(ArmRun::ResumeWait {
            ap,
            stop_id,
            wait_ms,
        })
    }
}

pub(super) fn group(args: &Value) -> Result<probex_core::ArmNativeOp, ToolError> {
    let addresses = args
        .get("addresses")
        .and_then(Value::as_array)
        .filter(|a| a.len() <= 16)
        .ok_or_else(|| ToolError::invalid_params("Expected up to 16 addresses"))?;
    let pcs = addresses
        .iter()
        .map(|v| {
            v.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| ToolError::invalid_params("Expected u32 address"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    probex_core::ArmNativeOp::group(&pcs).map_err(|e| ToolError::invalid_params(e.to_string()))
}
pub(super) fn extension_request(
    action: &str,
    args: &Value,
) -> Result<Option<(u64, probex_runtime::Apv2DebugRequest)>, ToolError> {
    use probex_core::{ArmCoreRegOp as Reg, ArmNativeOp as Op, ArmPointKind as Kind};
    use probex_runtime::Apv2DebugRequest as Request;
    let allowed: &[&str] = match action {
        "apv2_batch" => &["register_ops"],
        "apv2_inventory" => &[],
        "apv2_install_group" => &["addresses"],
        "apv2_install" => &["address", "span", "point_kind"],
        "apv2_remove" | "apv2_result" => &["token"],
        _ => return Ok(None),
    };
    if args.as_object().is_none_or(|obj| {
        obj.keys().any(|key| {
            !matches!(key.as_str(), "action" | "session_id" | "apv2_base")
                && !allowed.contains(&key.as_str())
        })
    }) {
        return Err(ToolError::invalid_params("Unexpected APv2 argument"));
    }
    let base = parse::req_u64(args, "apv2_base")?;
    if base & 4095 != 0 || base >> 52 != 0 {
        return Err(ToolError::invalid_params("Invalid APv2 base"));
    }
    let op = match action {
        "apv2_batch" => {
            let items = args["register_ops"]
                .as_array()
                .filter(|a| (1..=32).contains(&a.len()))
                .ok_or_else(|| ToolError::invalid_params("Expected 1 to 32 register operations"))?;
            let mut ops = Vec::new();
            for item in items {
                let sel = probex_core::resolve_arm_core_reg_selector(parse::req_str(item, "name")?)
                    .map_err(|e| ToolError::invalid_params(e.to_string()))?;
                ops.push(match parse::req_str(item, "op")? {
                    "read" if item.get("value").is_none() => Reg::Read(sel),
                    "write" => Reg::Write(sel, parse::req_u32(item, "value")?),
                    _ => return Err(ToolError::invalid_params("Expected register read or write")),
                });
            }
            Request::Registers(ops)
        }
        "apv2_install_group" => Request::Point(group(args)?),
        "apv2_inventory" => Request::Point(Op::Inventory),
        "apv2_install" => {
            let kind = match parse::req_str(args, "point_kind")? {
                "execute" => Kind::Execute,
                "read" => Kind::Read,
                "write" => Kind::Write,
                "access" => Kind::Access,
                _ => return Err(ToolError::invalid_params("Invalid hardware point kind")),
            };
            let address = parse::req_u32(args, "address")?;
            let size = parse::opt_u16(args, "span")?.unwrap_or(2);
            if !size.is_power_of_two()
                || address % u32::from(size) != 0
                || (kind == Kind::Execute && size != 2)
            {
                return Err(ToolError::invalid_params("Invalid point span or alignment"));
            }
            Request::Point(Op::Install {
                kind,
                address,
                size,
            })
        }
        _ => {
            let token = parse::req_u32(args, "token")?;
            if token == 0 {
                return Err(ToolError::invalid_params("Expected nonzero token"));
            }
            if action == "apv2_remove" {
                Request::Point(Op::Remove { point_id: token })
            } else {
                Request::Result(token)
            }
        }
    };
    Ok(Some((base, op)))
}

pub(super) fn apv2_request(
    action: &str,
    args: &Value,
) -> Result<(u64, probex_core::Apv2Action), ToolError> {
    use probex_core::Apv2Action::*;
    if args.as_object().is_none_or(|o| {
        o.keys().any(|k| match k.as_str() {
            "session_id" | "action" | "apv2_base" => false,
            "after_stop_id" | "timeout_ms" => action != "apv2_wait",
            _ => true,
        })
    }) {
        return Err(ToolError::invalid_params(
            "Unsupported APv2 options; APSEL and guarded controls cannot be combined with APv2",
        ));
    }
    let base = parse::opt_u64(args, "apv2_base")?
        .filter(|base| base & 4095 == 0 && base >> 52 == 0)
        .ok_or_else(|| ToolError::invalid_params("Expected 4 KiB aligned 52-bit apv2_base"))?;
    let op = match action {
        "apv2_status" => Status,
        "apv2_halt" => Halt,
        "apv2_resume" => Resume,
        "apv2_step" => Step,
        "apv2_registers" => Registers,
        "apv2_step_registers" => StepRegisters,
        "apv2_wait" => Wait {
            after: parse::opt_u32(args, "after_stop_id")?.unwrap_or(0),
            wait_ms: parse::opt_u32(args, "timeout_ms")?
                .filter(|v| (1..=255).contains(v))
                .ok_or_else(|| {
                    ToolError::invalid_params("APv2 wait requires timeout_ms within firmware limit")
                })? as u16,
        },
        _ => {
            return Err(ToolError::invalid_params(
                "Use an apv2_ action with apv2_base",
            ))
        }
    };
    Ok((base, op))
}

pub(super) fn control(
    ctx: &McpContext,
    session: SessionId,
    target: probex_runtime::DebugTarget,
    action: &str,
    args: &Value,
) -> Result<Value, ToolError> {
    use probex_runtime::DebugTarget;
    if action == "operation_result" {
        return match target {
            DebugTarget::CortexM { ap, .. } => ctx
                .client
                .arm_native_result(session, ap, parse::req_u32(args, "token")?)
                .map(|r| receipt_json(ap, r))
                .map_err(ToolError::from_client),
            DebugTarget::Riscv { hart } => {
                let r = ctx
                    .client
                    .rv32_native_result(session, hart, parse::opt_u32(args, "token")?)
                    .map_err(ToolError::from_client)?;
                Ok(rv32_receipt_json(r))
            }
        };
    }
    let catalog = ctx
        .client
        .native_catalog(session)
        .map_err(ToolError::from_client)?;
    let (profile, caps) = match target {
        DebugTarget::Riscv { .. } => (catalog.and_then(|c| c.rv32), None),
        DebugTarget::CortexM { .. } => {
            let caps = if catalog.as_ref().is_some_and(|c| c.cortex_m.is_none()) {
                None
            } else {
                ctx.client
                    .arm_native_capabilities(session)
                    .map_err(ToolError::from_client)?
            };
            (arm_profile(catalog, caps), caps)
        }
    };
    Ok(capabilities_json(profile, caps))
}

fn arm_profile(
    catalog: Option<NativeDebugCapabilities>,
    caps: Option<ArmNativeCapabilities>,
) -> Option<NativeDebugProfile> {
    let actions = NativeDebugOperation::cortex_m(caps?.actions);
    match catalog {
        Some(catalog) => {
            let mut profile = catalog.cortex_m?;
            profile.operations.retain(|op| actions.contains(op));
            Some(profile)
        }
        // Legacy probes can implement Arm 0x0E without the Control 0x2A catalog.
        None => Some(NativeDebugProfile {
            transports: vec![],
            operations: actions,
        }),
    }
}

fn capabilities_json(
    profile: Option<NativeDebugProfile>,
    caps: Option<ArmNativeCapabilities>,
) -> Value {
    let mut value = json!({
        "transports": profile.as_ref().map_or(&[][..], |p| p.transports.as_slice()),
        "max_cores": caps.map(|c| c.tracked_cores),
        "max_points": caps.map(|c| c.tracked_points),
        "max_wait_ms": caps.map(|c| c.max_wait_ms),
        "actions": caps.map(|c| c.actions),
        "fpb_full":caps.is_some_and(|c|c.supports_fpb_full()),
        "wait_event":caps.is_some_and(|c|c.supports_wait_event()),
        "install_group":caps.is_some_and(|c|c.actions & (1<<16)!=0),
    });
    value["supported"] = json!(profile.is_some());
    value["operations"] = json!(profile.as_ref().map(|p| &p.operations));
    value["common_operations"] = json!(profile.as_ref().map(|p| p.common_operations()));
    value["extension_operations"] = json!(profile.as_ref().map(|p| p.extension_operations()));
    value
}

pub(super) fn fault_registers(words: [u32; 6]) -> Value {
    let mut registers = json!({});
    for (name, i) in [
        ("cfsr", 0),
        ("hfsr", 1),
        ("mmfar", 3),
        ("bfar", 4),
        ("afsr", 5),
    ] {
        registers[name] = json!(format!("0x{:08x}", words[i]));
    }
    registers
}

pub(super) fn receipt_json(ap: u8, result: ArmNativeReceipt) -> Value {
    let mut value = result
        .core
        .map(arm_status_json)
        .unwrap_or_else(|| json!({}));
    value["ap"] = json!(ap);
    if result.action == 16 {
        value["installed"] = json!(result.detail);
    }
    if result.action == 5 {
        value["wait_event"] = json!(result.wait_event());
    }
    if matches!(result.action, 7 | 8) {
        value["observed_dwt_matches"] = json!(result.observed_dwt_matches());
    }
    value["status"] = json!(result.status.as_str());
    value["cleanup"] = json!(result.cleanup.as_str());
    value["token"] = json!((result.token != 0).then_some(result.token));
    value["command_attempted"] = json!(result.command_attempted);
    value["command_accepted"] = json!(result.command_accepted);
    value["stop_id"] = json!(result.stop_id);
    value["cpuid"] = json!(result.cpuid.map(|v| format!("0x{v:08x}")));
    value["pc"] = json!(result.pc.map(|v| format!("0x{v:08x}")));
    value
}

// The raw receipt remains part of the JSON contract. An explicitly queried
// token may have no known action, so do not guess it from a short reply.
fn rv32_receipt_json(r: Rv32NativeReceipt) -> Value {
    let mut v = json!(r);
    v["status"] = json!(r.status.as_str());
    v["cleanup"] = json!(r.cleanup.as_str());
    let hex = |word: &[u8]| format!("0x{:08x}", u32::from_le_bytes(word.try_into().unwrap()));
    match (r.action, r.detail.as_slice()) {
        (Some(1), [count, lo, hi, _, _, _, _, _, _, records @ ..])
            if (1..=4).contains(count) && records.len() == usize::from(*count) * 24 =>
        {
            let first = u16::from_le_bytes([*lo, *hi]);
            let trigger = |data: &[u8]| {
                json!({
                    "tdata1": hex(&data[..4]), "tdata2": hex(&data[4..8]), "tdata3": hex(&data[8..12])
                })
            };
            v["first_slot"] = json!(first);
            v["slots"] = Value::Array(records.chunks_exact(24).enumerate().map(|(i, member)| {
                json!({"slot": usize::from(first) + i, "before": trigger(&member[..12]), "after": trigger(&member[12..])})
            }).collect());
        }
        (Some(6), [progress, slot, valid, 0, 0, _, _, _, _, regs @ ..]) if regs.len() == 8 => {
            v["slot"] = json!(slot);
            v["progress"] = json!(match progress {
                0 => "not_issued",
                1 => "maybe_issued",
                2 => "new_stop_confirmed",
                _ => return v,
            });
            v["registers_valid"] = json!(*valid == 1);
            if *valid == 1 {
                v["dpc"] = json!(hex(&regs[..4]));
                v["dcsr"] = json!(hex(&regs[4..]));
                v["dcsr_cause"] = json!((u16::from_le_bytes([regs[4], regs[5]]) >> 6) & 7);
            }
        }
        _ => {}
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use probex_core::FirmwareStatus;

    #[test]
    fn routed_groups_validate_before_dispatch() {
        let mut args = json!({"apv2_base":"0x100004000","addresses":[0,2]});
        assert!(matches!(
            extension_request("apv2_install_group", &args),
            Ok(Some((
                0x100004000,
                probex_runtime::Apv2DebugRequest::Point(probex_core::ArmNativeOp::InstallGroup {
                    count: 2,
                    ..
                })
            )))
        ));
        for bad in [
            json!([]),
            json!([0, 0]),
            json!([1]),
            json!([4294967296u64]),
            json!(vec![0; 17]),
        ] {
            args["addresses"] = bad;
            assert!(extension_request("apv2_install_group", &args).is_err());
        }
    }
    #[test]
    fn routed_point_and_register_requests_preserve_base_and_reject_ambiguous_inputs() {
        use probex_core::{ArmCoreRegOp, ArmNativeOp};
        use probex_runtime::Apv2DebugRequest::*;
        let args = json!({"apv2_base":"0x100001000","register_ops":[{"op":"read","name":"special_ns"},{"op":"write","name":"q7.3","value":7}]});
        let Some((base, Registers(ops))) = extension_request("apv2_batch", &args).unwrap() else {
            panic!()
        };
        assert_eq!(base, 0x1_0000_1000);
        assert_eq!(ops, [ArmCoreRegOp::Read(35), ArmCoreRegOp::Write(95, 7)]);
        let mut point = json!({"apv2_base":0,"point_kind":"access","span":32,"address":4096});
        assert!(matches!(
            extension_request("apv2_install", &point),
            Ok(Some((0, Point(ArmNativeOp::Install { size: 32, .. }))))
        ));
        point["address"] = json!(4097);
        assert!(extension_request("apv2_install", &point).is_err());
        assert!(
            extension_request("apv2_remove", &json!({"apv2_base":0,"ap":0,"token":7})).is_err()
        );
        assert!(extension_request("apv2_result", &json!({"apv2_base":0,"token":0})).is_err());
    }

    #[test]
    fn run_options_are_checked_before_execution() {
        for args in [
            json!({"timeout_ms":0}),
            json!({"timeout_ms":256}),
            json!({"timeout_ms":5,"steps":2}),
            json!({"timeout_ms":5,"apv2_base":0}),
        ] {
            assert!(run_request("resume_wait", 1, &args).is_err());
        }
        assert!(run_request(
            "apv2_resume_wait",
            1,
            &json!({"apv2_base":0,"timeout_ms":5,"if_stop_id":2})
        )
        .is_err());
        assert!(matches!(
            run_request("step_registers", 7, &json!({"if_stop_id":9})).unwrap(),
            probex_core::ArmRun::StepRegisters { ap: 7, stop_id: 9 }
        ));
    }

    #[test]
    fn apv2_requires_an_explicit_full_address_and_never_drops_guards() {
        let mut args = json!({"apv2_base":"0x100009000"});
        assert_eq!(
            apv2_request("apv2_step_registers", &args).unwrap(),
            (0x1_0000_9000, probex_core::Apv2Action::StepRegisters)
        );
        assert!(apv2_request("step", &args).is_err());
        for key in ["ap", "if_stop_id", "steps", "context"] {
            args[key] = json!(1);
            assert!(apv2_request("apv2_step", &args).is_err());
            args.as_object_mut().unwrap().remove(key);
        }
        for base in [json!(null), json!(1), json!(1u64 << 52)] {
            assert!(apv2_request("apv2_resume", &json!({"apv2_base":base})).is_err());
        }
    }

    #[test]
    fn arm_extensions_require_both_catalog_and_firmware_support() {
        for (catalog_mask, actions, expected) in [
            (
                0x1ffe,
                0x1ffe,
                json!([
                    "step_with_registers",
                    "apv2_core",
                    "apv2_register_batch",
                    "apv2_hardware_points"
                ]),
            ),
            (0xffe, 0xffe, json!(["step_with_registers", "apv2_core"])),
            (0x3fe, 0xffe, json!([])),
            (0xffe, 0x3fe, json!([])),
        ] {
            let catalog = NativeDebugCapabilities {
                cortex_m: Some(NativeDebugProfile {
                    transports: vec![probex_proto::NativeDebugTransport::ArmSwd],
                    operations: NativeDebugOperation::cortex_m(catalog_mask),
                }),
                rv32: None,
            };
            let caps = Some(ArmNativeCapabilities {
                tracked_cores: 2,
                tracked_points: 8,
                max_wait_ms: 10,
                actions,
            });
            let value = capabilities_json(arm_profile(Some(catalog), caps), caps);
            assert_eq!(value["extension_operations"], expected);
        }
    }

    #[test]
    fn arm_caps_preserve_session_link_and_legacy_limits() {
        use probex_proto::NativeDebugTransport::{ArmJtag, ArmSwd};
        let caps = Some(ArmNativeCapabilities {
            tracked_cores: 2,
            tracked_points: 8,
            max_wait_ms: 10,
            actions: 4,
        });
        for (link, name) in [(ArmSwd, "arm_swd"), (ArmJtag, "arm_jtag")] {
            let catalog = NativeDebugCapabilities {
                cortex_m: Some(NativeDebugProfile {
                    transports: vec![link],
                    operations: NativeDebugOperation::cortex_m(12),
                }),
                rv32: None,
            };
            let v = capabilities_json(arm_profile(Some(catalog), caps), caps);
            assert_eq!(v["transports"], json!([name]));
            assert_eq!(v["operations"], json!(["halt"]));
            assert_eq!(v["max_points"], 8);
        }
        let filtered = NativeDebugCapabilities {
            cortex_m: None,
            rv32: None,
        };
        assert!(arm_profile(Some(filtered), caps).is_none());
        let legacy = capabilities_json(arm_profile(None, caps), caps);
        assert_eq!(legacy["supported"], true);
        assert_eq!(legacy["transports"], json!([]));
        assert_eq!(legacy["max_cores"], 2);
    }

    fn result(action: Option<u8>, detail: Vec<u8>) -> Value {
        let receipt = Rv32NativeReceipt {
            hart: 0,
            token: 42,
            action,
            status: FirmwareStatus::Ok,
            cleanup: FirmwareStatus::Ok,
            hart_flags: 1,
            dmstatus: 0,
            detail: detail.clone(),
        };
        let v = rv32_receipt_json(receipt);
        assert_eq!(v["detail"], json!(detail));
        v
    }

    #[test]
    fn rv32_chain_has_distinct_before_and_after_values() {
        let mut detail = vec![2, 3, 0, 0, 0, 0, 0, 0, 0];
        for n in 1..=12u32 {
            detail.extend(n.to_le_bytes());
        }
        let v = result(Some(1), detail);
        assert_eq!(v["slots"][0]["before"]["tdata3"], "0x00000003");
        assert_eq!(v["slots"][1]["slot"], 4);
        assert_eq!(v["slots"][1]["after"]["tdata2"], "0x0000000b");
    }

    #[test]
    fn rv32_step_only_publishes_valid_registers() {
        let mut detail = vec![2, 7, 1, 0, 0, 0, 0, 0, 0];
        detail.extend(0x80001234u32.to_le_bytes());
        detail.extend(0x100u32.to_le_bytes());
        let v = result(Some(6), detail.clone());
        assert_eq!(v["dpc"], "0x80001234");
        assert_eq!(v["dcsr"], "0x00000100");
        assert_eq!(v["dcsr_cause"], 4);
        assert_eq!(v["progress"], "new_stop_confirmed");
        assert!(result(None, detail).get("slot").is_none());
        assert!(result(Some(6), vec![0; 17]).get("dpc").is_none());
    }
}
