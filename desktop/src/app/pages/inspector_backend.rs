// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;
use crate::{
    app::async_ops::Operation,
    task_manager::{CancelToken, TaskKind},
};
use probex_runtime::TargetSession;
use probex_symbols::svd::{
    FieldAccess, ModifiedWriteValues, ReadAction, ResolvedRegister, SvdDevice,
};

use super::inspector::{
    faults::{
        CortexMFaults, FaultSnapshot, RiscvFaults, CORTEX_SCB_FAULT_BASE, CORTEX_SCB_FAULT_BYTES,
    },
    Readout, WritePlan,
};

pub(super) const MEMORY_LIMIT: u32 = 64 * 1024;

pub(super) enum Inspect {
    Memory(Range),
    Registers(Vec<(String, ResolvedRegister)>),
    Write(WritePlan),
    CortexMFaults,
    RiscvFaults,
}

pub(super) fn register_width(register: &ResolvedRegister) -> Result<usize, String> {
    if !matches!(register.size_bits, 8 | 16 | 32) {
        return Err("Only 8-, 16- and 32-bit registers are supported".into());
    }
    let width = usize::from(register.size_bits / 8);
    if !register.address.is_multiple_of(width as u64)
        || matches!(
            register.access,
            FieldAccess::WriteOnly | FieldAccess::WriteOnce
        )
        || register.read_action != ReadAction::None
        || register
            .fields
            .iter()
            .any(|field| field.read_action != ReadAction::None)
    {
        return Err("Register is unaligned, write-only or has read side effects".into());
    }
    Ok(width)
}

pub(super) fn register_editable(register: &ResolvedRegister) -> bool {
    let unsafe_rule = |rule| {
        matches!(
            rule,
            ModifiedWriteValues::Clear | ModifiedWriteValues::Set | ModifiedWriteValues::Modify
        )
    };
    register_width(register).is_ok()
        && register.access == FieldAccess::ReadWrite
        && !register.has_write_constraint
        && !unsafe_rule(register.modified_write_values)
        && register.fields.iter().all(|field| {
            !unsafe_rule(field.modified_write_values)
                && !matches!(
                    field.access,
                    FieldAccess::WriteOnce | FieldAccess::ReadWriteOnce | FieldAccess::WriteOnly
                )
        })
}

pub(super) fn field_write(
    device: &SvdDevice,
    register: &ResolvedRegister,
    before: u32,
    edits: &[(String, u32)],
) -> Result<u32, String> {
    if !register_editable(register) || edits.is_empty() {
        return Err("Register does not support a safe read-modify-write".into());
    }
    device
        .apply_field_writes(register, before, edits)
        .map_err(format_error)
}

pub(super) fn changed_bytes(previous: &[u8], current: &[u8]) -> Vec<usize> {
    previous
        .iter()
        .zip(current)
        .enumerate()
        .filter_map(|(index, (before, after))| (before != after).then_some(index))
        .collect()
}

pub(super) fn value_from(bytes: &[u8]) -> u32 {
    let mut word = [0u8; 4];
    word[..bytes.len()].copy_from_slice(bytes);
    u32::from_le_bytes(word)
}

fn execute(
    connection: &TargetSession,
    request: Inspect,
    cancel: &CancelToken,
) -> Result<Readout, String> {
    match request {
        Inspect::Memory(range) => {
            let mut bytes = Vec::with_capacity(range.size as usize);
            for offset in (0..range.size).step_by(4096) {
                cancel.check()?;
                let length = (range.size - offset).min(4096);
                let chunk = connection
                    .read_memory(range.start + offset, length)
                    .map_err(format_error)?;
                if chunk.len() != length as usize {
                    return Err("Incomplete memory snapshot".into());
                }
                bytes.extend(chunk);
            }
            Ok(Readout::Memory(range.start, bytes))
        }
        Inspect::Registers(registers) => {
            let mut values = Vec::new();
            for (path, register) in registers {
                cancel.check()?;
                let width = register_width(&register)?;
                let bytes = connection
                    .read_register(
                        u32::try_from(register.address).map_err(format_error)?,
                        width as u8,
                    )
                    .map_err(format_error)?;
                if bytes.len() != width {
                    return Err("Incomplete register read".into());
                }
                values.push((path, value_from(&bytes)));
            }
            Ok(Readout::Registers(values))
        }
        Inspect::Write(plan) => {
            let (address, width) = plan.region();
            cancel.check()?;
            let read = || {
                if plan.is_register() {
                    connection.read_register(address, width as u8)
                } else {
                    connection.read_memory(address, width as u32)
                }
                .map_err(format_error)
            };
            let before = read()?;
            if before != plan.before().to_le_bytes()[..width] {
                return Err(
                    "Target value changed since the preview. Refresh and confirm again.".into(),
                );
            }
            let requested = plan.compute()?;
            cancel.check()?;
            connection
                .write_register(address, &requested.to_le_bytes()[..width])
                .map_err(format_error)?;
            let readback = read()?;
            if readback.len() != width {
                return Err("Incomplete write verification".into());
            }
            if let WritePlan::Field { path, edits, .. } = plan {
                // Sticky fields and live hardware may change after the bus write.
                Ok(Readout::WrittenFields {
                    path,
                    edits,
                    value: value_from(&readback),
                })
            } else if readback == requested.to_le_bytes()[..width] {
                Ok(Readout::Word(address, readback))
            } else {
                Err("Memory verification did not match the requested word".into())
            }
        }
        Inspect::CortexMFaults => {
            cancel.check()?;
            let bytes = connection
                .read_memory(CORTEX_SCB_FAULT_BASE, CORTEX_SCB_FAULT_BYTES)
                .map_err(format_error)?;
            if bytes.len() != CORTEX_SCB_FAULT_BYTES as usize {
                return Err("Incomplete Cortex-M SCB fault readout".into());
            }
            let word = |index: usize| value_from(&bytes[index * 4..index * 4 + 4]);
            Ok(Readout::Faults(FaultSnapshot::CortexM(CortexMFaults {
                cfsr: word(0),
                hfsr: word(1),
                dfsr: word(2),
                mmfar: word(3),
                bfar: word(4),
                afsr: word(5),
            })))
        }
        Inspect::RiscvFaults => {
            cancel.check()?;
            let xlen = connection.riscv_xlen().map_err(format_error)?;
            cancel.check()?;
            let regs = connection
                .read_riscv_registers(&["mcause", "mepc", "mtval", "mstatus", "dcsr"])
                .map_err(format_error)?;
            let find = |name: &str| {
                regs.iter()
                    .find_map(|(key, value)| (key == name).then_some(*value))
                    .unwrap_or(0)
            };
            Ok(Readout::Faults(FaultSnapshot::Riscv(RiscvFaults {
                xlen,
                mcause: find("mcause"),
                mepc: find("mepc"),
                mtval: find("mtval"),
                mstatus: find("mstatus"),
                dcsr: find("dcsr"),
            })))
        }
    }
}

fn resolve_route(
    link: Link,
    ap: u8,
    bypass_ir: u8,
    hart: u32,
    secure: bool,
    device: Option<&probex_cortex::catalog::Device>,
) -> Result<probex_runtime::TargetLink, String> {
    if link.is_arm() {
        let device = device.ok_or("Missing Cortex-M device description")?;
        let disabled = !secure
            && probex_cortex::programmer::CortexSecurityState::Disabled
                .security_view_for_core(&device.core)
                .is_some();
        if let Some(port) = device.debug_route(ap)? {
            return probex_runtime::TargetLink::apv2_debug(port, link == Link::ArmSwd, disabled);
        }
        if disabled {
            return Ok(probex_runtime::TargetLink::ArmV1Disabled {
                ap,
                jtag_bypass: (link == Link::ArmJtag).then_some(bypass_ir),
            });
        }
    }
    Ok(link.target_link(ap, bypass_ir, hart))
}

impl App {
    pub(super) fn inspector_route(&self) -> Option<Result<probex_runtime::TargetLink, String>> {
        let (link, _) = self.gdb_connection()?;
        Some(resolve_route(
            link,
            self.gdb_arm.ap,
            self.gdb_arm.bypass_ir_bits,
            self.gdb_hart.unwrap_or(0),
            !self.cortex.trustzone_disabled,
            self.gdb_device().map(|(_, device, _)| device),
        ))
    }

    pub(super) fn inspect_request(&mut self, request: Inspect) {
        if self.pending || self.busy() || self.async_ops.in_flight(Operation::InspectorRead) {
            return;
        }
        if matches!(request, Inspect::Write(_))
            && self.runtime.is_daemon()
            && !self.mission.approvals_allowed()
        {
            self.error = Some(
                self.prefs
                    .language
                    .t(
                        "Verify the external Daemon before writing.",
                        "写入前请核验外部 Daemon。",
                    )
                    .into(),
            );
            return;
        }
        let Some((link, clock)) = self.gdb_connection() else {
            self.error = Some(
                self.prefs
                    .language
                    .t(
                        "Select a target, probe and supported debug interface.",
                        "请选择目标、探针和受支持的调试接口。",
                    )
                    .into(),
            );
            return;
        };
        if (link == Link::ArmSwd && !self.gdb_arm.swd_targets.trim().is_empty())
            || (link == Link::ArmJtag && !self.gdb_arm.jtag_ir.trim().is_empty())
        {
            self.error = Some(self.prefs.language.t(
                "Inspector does not support an explicit SWD TARGETSEL map or JTAG TAP chain.",
                "在线检视暂不支持指定 SWD TARGETSEL 映射或完整 JTAG TAP 链。").into());
            return;
        }
        let wch_target = self
            .gdb_board()
            .as_deref()
            .and_then(probex_proto::WchTarget::from_board);
        let route = match self.inspector_route() {
            Some(Ok(route)) => route,
            Some(Err(error)) => {
                self.error = Some(error);
                return;
            }
            None => return,
        };
        let Some((id, cancel)) = self.begin_probe_task(TaskKind::Inspector, "Inspect target", true)
        else {
            return;
        };
        let revision = self.inspector.revision;
        let probe = self.selected.clone();
        let runtime = self.jtag_runtime(&self.gdb_target, &cancel);
        self.inspector.task = Some(id);
        self.run_async(
            Operation::InspectorRead,
            move || {
                cancel.check()?;
                let target = runtime
                    .open_target_checked(&probe, route, clock, wch_target)
                    .map_err(format_error)?;
                let result = execute(&target, request, &cancel);
                // A detach error cannot undo a write already read back from the target.
                let actual = target
                    .wch_link()
                    .map(|wch| format!("{} · {} Hz · {wch}", link.label(), target.clock_hz()));
                let release = target.finish().map_err(format_error);
                match (result, release) {
                    (Ok(result), release) => Ok((result, release, actual)),
                    (Err(error), Ok(())) => Err(error),
                    (Err(error), Err(cleanup)) => {
                        Err(format!("{error}. Cleanup failed: {cleanup}"))
                    }
                }
            },
            move |app, result| {
                app.inspector.task = None;
                let current =
                    app.inspector.revision == revision && app.inspector_route() == Some(Ok(route));
                let result = result.map(|(readout, release, actual)| {
                    if current {
                        app.inspector.last_wch = actual;
                    }
                    (readout, release)
                });
                let outcome = app.inspector.apply_completed(current, result);
                if current {
                    if let Err(error) = &outcome {
                        app.error = Some(error.clone());
                    }
                }
                app.finish_task(Some(id), outcome);
            },
        );
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn inspector_uses_the_selected_device_access_port() {
        use probex_runtime::TargetLink;
        let profile = |name| {
            probex_cortex::profile::Profile::load_target(name, None, None, None, None, None)
                .unwrap()
        };
        let legacy = profile("STM32F103ZE");
        let modern = profile("Pico2-RP2350");
        let route = |link, ap, secure, device| resolve_route(link, ap, 5, 0, secure, Some(device));
        assert_eq!(
            route(Link::ArmSwd, 0, false, legacy.device()).unwrap(),
            TargetLink::ArmSwd { ap: 0 }
        );
        assert_eq!(
            route(Link::ArmJtag, 2, true, legacy.device()).unwrap(),
            TargetLink::ArmJtag {
                ap: 2,
                bypass_ir_bits: 5
            }
        );
        let swd = |ap| route(Link::ArmSwd, ap, true, modern.device());
        let first = swd(0).unwrap();
        assert!(matches!(first, TargetLink::ArmSwdV2 { .. }));
        assert_ne!(first, swd(1).unwrap());
        assert!(swd(255).is_err());
        assert!(route(Link::ArmJtag, 0, true, modern.device()).is_err());
        let disabled = route(Link::ArmSwd, 0, false, modern.device()).unwrap();
        assert_ne!(disabled, first);
        assert_eq!(disabled.apv2_route(), first.apv2_route());
        assert!(route(Link::ArmJtag, 0, false, modern.device()).is_err());
    }

    #[test]
    #[ignore = "requires PROBEX_HIL_PROBE, PROBEX_HIL_DEVICE and a powered Cortex-M"]
    fn inspector_swd_hil() -> Result<(), String> {
        use crate::task_manager::ProbeTaskManager;
        let probe = std::env::var("PROBEX_HIL_PROBE").map_err(format_error)?;
        let name = std::env::var("PROBEX_HIL_DEVICE").map_err(format_error)?;
        let processor = std::env::var("PROBEX_HIL_PROCESSOR").ok();
        let pack = std::env::var_os("PROBEX_HIL_PACK").map(std::path::PathBuf::from);
        let profile = probex_cortex::profile::Profile::load_target(
            &name,
            None,
            None,
            processor.as_deref(),
            None,
            pack.as_deref(),
        )?;
        let device = profile.device();
        let ap = std::env::var("PROBEX_HIL_AP")
            .ok()
            .map(|v| v.parse::<u8>())
            .transpose()
            .map_err(format_error)?
            .unwrap_or(device.ap);
        let route = resolve_route(Link::ArmSwd, ap, 0, 0, true, Some(device))?;
        let client = crate::watch_test_runtime::hil_runtime();
        let mut tasks = ProbeTaskManager::default();
        let (_, cancel) = tasks
            .begin_probe(&probe, TaskKind::Inspector, "Inspect", true)
            .unwrap();
        let address = std::env::var("PROBEX_HIL_READ")
            .ok()
            .map(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16))
            .transpose()
            .map_err(format_error)?;
        let mut reference = None;
        for hz in [1_000_000, 10_000_000, 20_000_000] {
            let target = client
                .open_target_checked(&probe, route, hz, None)
                .map_err(format_error)?;
            let cpuid = target.read_register(0xe000_ed00, 4).map_err(format_error)?;
            let range = Range::new(0xe000_ed00, 4)?;
            let Readout::Memory(_, data) = execute(&target, Inspect::Memory(range), &cancel)?
            else {
                return Err("Expected a memory result".into());
            };
            assert_eq!(data, cpuid);
            assert_eq!(cpuid[3], 0x41);
            if let Some(address) = address {
                let range = Range::new(address, 4096)?;
                let Readout::Memory(_, bytes) = execute(&target, Inspect::Memory(range), &cancel)?
                else {
                    return Err("Expected a memory result".into());
                };
                assert_eq!(bytes.len(), 4096);
                assert_eq!(&bytes, reference.get_or_insert_with(|| bytes.clone()));
            }
            println!("AP{ap} {} Hz CPUID {cpuid:02x?}", target.clock_hz());
            target.finish().map_err(format_error)?;
        }
        Ok(())
    }

    #[test]
    fn memory_diff_highlights_only_changed_bytes() {
        assert_eq!(changed_bytes(&[1, 2, 3, 5], &[1, 20, 3, 4]), [1, 3]);
        assert!(changed_bytes(&[], &[1]).is_empty());
    }

    pub(in crate::app::pages) const SVD: &str = r#"<device><name>Test</name><peripherals><peripheral><name>GPIO</name><baseAddress>0x40000000</baseAddress><registers><register><name>STATUS</name><addressOffset>0</addressOffset><size>32</size><access>read-write</access><fields>
        <field><name>MODE</name><bitOffset>0</bitOffset><bitWidth>2</bitWidth></field>
        <field><name>FLAG</name><bitOffset>7</bitOffset><bitWidth>1</bitWidth><modifiedWriteValues>oneToClear</modifiedWriteValues></field>
        <field><name>ID</name><bitOffset>12</bitOffset><bitWidth>1</bitWidth><access>read-only</access></field>
        </fields></register></registers></peripheral></peripherals></device>"#;

    #[test]
    fn inspector_rejects_declared_write_constraints() {
        for tag in ["register", "field"] {
            let xml = SVD.replacen(
                &format!("</{tag}>"),
                &format!(
                    "<writeConstraint><writeAsRead>true</writeAsRead></writeConstraint></{tag}>"
                ),
                1,
            );
            let device = SvdDevice::parse(&xml).unwrap();
            let register = device.resolve_register("GPIO.STATUS").unwrap();
            assert!(field_write(&device, &register, 0, &[("MODE".into(), 1)]).is_err());
        }
    }

    #[test]
    fn svd_field_write_preserves_w1c_sibling_bits_and_rejects_readonly() {
        let device = SvdDevice::parse(SVD).unwrap();
        let register = device.resolve_register("GPIO.STATUS").unwrap();
        assert_eq!(
            field_write(&device, &register, 0x1080, &[("MODE".into(), 2)]).unwrap(),
            0x1002
        );
        assert!(field_write(&device, &register, 0x1080, &[("ID".into(), 0)]).is_err());
    }
}
