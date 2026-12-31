// SPDX-License-Identifier: BSD-3-Clause

//! Short-lived target operations share the same engine, leases and IPC checks as debug sessions.

use probex_proto::{
    ClientError, DaemonError, IpcRequest, IpcResponse, LeaseKind, LeaseType, ResetRequest,
    SessionConfig, SessionId, TransportType, TransportTypeOrDefault,
};

use crate::RuntimeClient;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetLink {
    ArmSwd {
        ap: u8,
    },
    #[cfg(feature = "cortex-flash")]
    ArmSwdV2 {
        route: probex_cortex::apv2::Route,
    },
    /// An explicit debug view is independent of the Flash loader's bank.
    #[cfg(feature = "cortex-flash")]
    ArmSwdV2View {
        route: probex_cortex::apv2::Route,
        state: probex_cortex::programmer::CortexSecurityState,
    },
    /// An explicit TrustZone-disabled selection on an Armv8-M APv1 target.
    #[cfg(feature = "cortex-flash")]
    ArmV1Disabled {
        ap: u8,
        jtag_bypass: Option<u8>,
    },
    ArmJtag {
        ap: u8,
        bypass_ir_bits: u8,
    },
    Riscv {
        transport: TransportType,
        hart: u32,
    },
}

#[cfg(feature = "cortex-flash")]
impl TargetLink {
    pub fn apv2_debug(
        route: probex_cortex::apv2::Route,
        swd: bool,
        disabled: bool,
    ) -> Result<Self, String> {
        if !swd {
            return Err("APv2 debug requires SWD".into());
        }
        Ok(if disabled {
            Self::ArmSwdV2View {
                route,
                state: probex_cortex::programmer::CortexSecurityState::Disabled,
            }
        } else {
            Self::ArmSwdV2 { route }
        })
    }

    pub fn apv2_route(self) -> Option<probex_cortex::apv2::Route> {
        match self {
            Self::ArmSwdV2 { route } | Self::ArmSwdV2View { route, .. } => Some(route),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum ArmPort {
    V1(u8),
    #[cfg(feature = "cortex-flash")]
    V2(u64),
}

/// Owns a control lease. Call finish to observe cleanup errors on the success path.
pub struct TargetSession {
    client: RuntimeClient,
    id: SessionId,
    clock_hz: u32,
    wch: Option<probex_proto::WchLink>,
    arm_ap: Option<ArmPort>,
    #[cfg(feature = "cortex-flash")]
    saved_view: Option<probex_cortex::debug_view::SavedView>,
    #[cfg(feature = "cortex-flash")]
    batch_v1: bool,
    closed: bool,
}

#[cfg(feature = "cortex-flash")]
pub(crate) fn swd_word_read(ap: u8, address: u32) -> probex_core::ArmDapBatchOp {
    probex_core::ArmDapBatchOp::MemAp {
        ap,
        width: 32,
        read: true,
        address,
        value: 0,
        ignore_fault: false,
    }
}

fn invalid(message: &str) -> ClientError {
    ClientError::Daemon(DaemonError::InvalidArgument {
        message: message.into(),
    })
}

impl RuntimeClient {
    /// Transfer aligned APv2 words through the negotiated DAP batch interface.
    /// A failed batch may have committed a prefix. Never replay it via APSEL.
    pub fn arm_apv2_words(
        &self,
        session: SessionId,
        clock_hz: u32,
        base: u64,
        addr: u32,
        words: u32,
        data: Option<&[u8]>,
    ) -> Result<Vec<u8>, ClientError> {
        use probex_core::{ArmDapBatchOp, FirmwareStatus};
        let fail = |message: String| ClientError::Daemon(DaemonError::InvalidArgument { message });
        if base >> 52 != 0
            || base & 4095 != 0
            || words == 0
            || addr % 4 != 0
            || u64::from(addr) + 4 * u64::from(words) > 1 << 32
            || data.is_some_and(|d| d.len() as u64 != u64::from(words) * 4)
        {
            return Err(fail("Invalid APv2 word range".into()));
        }
        // Bound each daemon payload without downgrading larger SRAM requests.
        if words > 4096
            && addr >= 0x20000000
            && u64::from(addr) + 4 * u64::from(words) <= 0x22000000
        {
            let mut result = Vec::new();
            for first in (0..words).step_by(4096) {
                let n = (words - first).min(4096);
                let chunk = data.map(|d| &d[first as usize * 4..(first + n) as usize * 4]);
                result.extend(self.arm_apv2_words(
                    session,
                    clock_hz,
                    base,
                    addr + 4 * first,
                    n,
                    chunk,
                )?);
            }
            return Ok(result);
        }
        if (2..=4096).contains(&words)
            && addr >= 0x20000000
            && u64::from(addr) + 4 * u64::from(words) <= 0x22000000
        {
            match self.arm_apv2_debug(
                session,
                clock_hz,
                base,
                crate::Apv2DebugRequest::Sram {
                    address: addr,
                    words,
                    data: data.map(<[u8]>::to_vec),
                },
            )? {
                crate::Apv2DebugReply::Sram(Some(bytes))
                    if bytes.len()
                        == if data.is_some() {
                            0
                        } else {
                            4 * words as usize
                        } =>
                {
                    return Ok(bytes)
                }
                crate::Apv2DebugReply::Sram(None) => (),
                _ => return Err(fail("Invalid APv2 block receipt".into())),
            }
        }
        let mut bytes = Vec::new();
        for first in (0..words).step_by(256) {
            let count = (words - first).min(256);
            let ops = (first..first + count)
                .map(|i| {
                    let offset = i as usize * 4;
                    let value = data.map_or(0, |d| {
                        u32::from_le_bytes(
                            d[offset..offset + 4].try_into().expect("validated word"),
                        )
                    });
                    ArmDapBatchOp::ExtendedMemAp {
                        architecture: 6,
                        ap: base,
                        width: 32,
                        address: u64::from(addr) + 4 * u64::from(i),
                        read: data.is_none(),
                        value: u64::from(value),
                    }
                })
                .collect();
            let batch = self
                .arm_dap_batch_report(session, clock_hz, ops, None)?
                .ok_or_else(|| fail("APv2 transfers unavailable".into()))?;
            // Older probes omit the per-item ACK on logical memory operations.
            if let Some(fault) = batch.failure_detail() {
                return Err(fail(format!(
                    "APv2 batch starting at word {first} failed: {fault}"
                )));
            }
            let batch = batch.result;
            if batch.completed.len() != count as usize {
                return Err(ClientError::InvalidResponse);
            }
            if let Some((index, item)) = batch
                .completed
                .iter()
                .enumerate()
                .find(|(_, op)| op.status != FirmwareStatus::Ok || op.ack > 1)
            {
                return Err(fail(format!(
                    "APv2 word {} failed: {item:?}",
                    first as usize + index
                )));
            }
            if data.is_none() {
                for item in batch.completed {
                    bytes.extend_from_slice(&(item.value as u32).to_le_bytes());
                }
            }
        }
        Ok(bytes)
    }

    pub fn control_lease_kind(&self) -> Result<LeaseKind, ClientError> {
        #[cfg(unix)]
        if let Some(role) = self.daemon_role() {
            return role.lease_kind().ok_or_else(|| {
                ClientError::Daemon(DaemonError::PermissionDenied {
                    reason: "Observer cannot acquire a control lease".into(),
                })
            });
        }
        Ok(LeaseKind::Human)
    }

    fn target_request(&self, request: IpcRequest, data: &[u8]) -> Result<IpcResponse, ClientError> {
        match self.clone().request_with_bulk(&request, data)? {
            IpcResponse::Error { error } => Err(ClientError::Daemon(error)),
            response => Ok(response),
        }
    }

    /// Acquire a scoped control lease, including for multi-hart or deferred GDB attach.
    /// The daemon verifies the requested lease kind against the authenticated role.
    pub fn open_riscv_target(
        &self,
        probe: &str,
        hart: u32,
        kind: LeaseKind,
        mut config: SessionConfig,
    ) -> Result<TargetSession, ClientError> {
        // A foreground JTAG user can choose a TAP before the engine probes the DM.
        // Explicitly deferred board scripts still own the timing of CompleteAttach.
        let negotiate = self.has_jtag_selector()
            && config.transport.0 == TransportType::Jtag4Wire
            && !config.defer_discovery;
        config.defer_discovery |= negotiate;
        let IpcResponse::Opened { opened } = self.target_request(
            IpcRequest::Attach {
                probe_selector: probe.into(),
                target: hart,
                kind,
                lease_type: LeaseType::Control,
                config,
            },
            &[],
        )?
        else {
            return Err(ClientError::InvalidResponse);
        };
        let session = TargetSession {
            client: self.clone(),
            id: opened.session,
            clock_hz: opened.clock_hz,
            wch: opened.wch,
            arm_ap: None,
            #[cfg(feature = "cortex-flash")]
            saved_view: None,
            #[cfg(feature = "cortex-flash")]
            batch_v1: false,
            closed: false,
        };
        if negotiate {
            self.select_jtag_dtm(session.id)?;
            if !matches!(
                self.target_request(
                    IpcRequest::CompleteAttach {
                        session: session.id
                    },
                    &[]
                )?,
                IpcResponse::Ok
            ) {
                return Err(ClientError::InvalidResponse);
            }
        }
        Ok(session)
    }

    pub fn open_target(
        &self,
        probe: &str,
        link: TargetLink,
        clock_hz: u32,
    ) -> Result<TargetSession, ClientError> {
        self.open_target_with_clock(probe, link, clock_hz, false, None)
    }

    /// Use exact nonzero WCH clocks and optionally check board identity during discovery.
    pub fn open_target_checked(
        &self,
        probe: &str,
        link: TargetLink,
        clock_hz: u32,
        wch_target: Option<probex_proto::WchTarget>,
    ) -> Result<TargetSession, ClientError> {
        self.open_target_with_clock(probe, link, clock_hz, true, wch_target)
    }

    fn checked_swd(&self, probe: &str, clock_hz: u32) -> Result<crate::ArmSwdOpened, ClientError> {
        let opened = self.attach_arm_swd(probe, clock_hz, true)?;
        if opened.ack != 1 {
            let _ = self.clone().detach(opened.session, false);
            return Err(ClientError::Daemon(DaemonError::AttachFailed {
                reason: "SWD did not acknowledge".into(),
            }));
        }
        Ok(opened)
    }

    fn open_target_with_clock(
        &self,
        probe: &str,
        link: TargetLink,
        clock_hz: u32,
        exact_wch_clock: bool,
        wch_target: Option<probex_proto::WchTarget>,
    ) -> Result<TargetSession, ClientError> {
        let (id, actual, arm_ap, _dp) = match link {
            #[cfg(feature = "cortex-flash")]
            TargetLink::ArmV1Disabled {
                ap,
                jtag_bypass: Some(bits),
            } => {
                let x = self.attach_arm_jtag(probe, clock_hz, bits, true)?;
                (x.session, x.clock_hz, Some(ArmPort::V1(ap)), x.idcode)
            }
            #[cfg(feature = "cortex-flash")]
            TargetLink::ArmV1Disabled {
                ap,
                jtag_bypass: None,
            } => {
                let x = self.checked_swd(probe, clock_hz)?;
                (x.session, x.clock_hz, Some(ArmPort::V1(ap)), x.dpidr)
            }
            TargetLink::ArmSwd { ap } => {
                let x = self.checked_swd(probe, clock_hz)?;
                (x.session, x.clock_hz, Some(ArmPort::V1(ap)), x.dpidr)
            }
            #[cfg(feature = "cortex-flash")]
            TargetLink::ArmSwdV2 { route } | TargetLink::ArmSwdV2View { route, .. } => {
                let x = self.checked_swd(probe, clock_hz)?;
                (
                    x.session,
                    x.clock_hz,
                    Some(ArmPort::V2(route.base)),
                    x.dpidr,
                )
            }
            TargetLink::ArmJtag { ap, bypass_ir_bits } => {
                let x = self.attach_arm_jtag(probe, clock_hz, bypass_ir_bits, true)?;
                (x.session, x.clock_hz, Some(ArmPort::V1(ap)), x.idcode)
            }
            TargetLink::Riscv { transport, hart } => {
                return self.open_riscv_target(
                    probe,
                    hart,
                    self.control_lease_kind()?,
                    SessionConfig {
                        clock_hz,
                        exact_wch_clock,
                        wch_target,
                        transport: TransportTypeOrDefault(transport),
                        ..Default::default()
                    },
                );
            }
        };
        #[cfg(feature = "cortex-flash")]
        let (saved_view, batch_v1) = match self.prepare_view(id, actual, link, Some(_dp)) {
            Ok(saved) => saved,
            Err(error) => {
                let mut client = self.clone();
                return Err(invalid(&match client.detach(id, false) {
                    Ok(()) => error,
                    Err(other) => format!("{error}. Detach failed: {other}"),
                }));
            }
        };
        Ok(TargetSession {
            client: self.clone(),
            id,
            clock_hz: actual,
            wch: None,
            arm_ap,
            #[cfg(feature = "cortex-flash")]
            saved_view,
            #[cfg(feature = "cortex-flash")]
            batch_v1,
            closed: false,
        })
    }
}

impl TargetSession {
    pub fn id(&self) -> SessionId {
        self.id
    }
    pub fn wch_link(&self) -> Option<probex_proto::WchLink> {
        self.wch
    }
    pub fn clock_hz(&self) -> u32 {
        self.clock_hz
    }

    /// Read a single engine frame, up to 4096 bytes. Use read_register for MMIO.
    pub fn read_memory(&self, address: u32, len: u32) -> Result<Vec<u8>, ClientError> {
        if !(1..=4096).contains(&len) || address.checked_add(len - 1).is_none() {
            return Err(invalid("Invalid memory range"));
        }
        if let Some(ap) = self.arm_ap {
            let start = address & 3;
            let words = (len + start).div_ceil(4);
            let data = match ap {
                #[cfg(feature = "cortex-flash")]
                ArmPort::V1(ap) if self.batch_v1 && words == 1 => self
                    .client
                    .view_register(self.id, self.clock_hz, swd_word_read(ap, address & !3))
                    .map_err(|err| invalid(&err))?
                    .to_le_bytes()
                    .to_vec(),
                ArmPort::V1(ap) => {
                    self.client
                        .arm_mem_read(self.id, self.clock_hz, ap, address & !3, words)?
                }
                #[cfg(feature = "cortex-flash")]
                ArmPort::V2(base) => self.client.arm_apv2_words(
                    self.id,
                    self.clock_hz,
                    base,
                    address & !3,
                    words,
                    None,
                )?,
            };
            if data.len() != words as usize * 4 {
                return Err(ClientError::InvalidResponse);
            }
            if data.len() == len as usize {
                return Ok(data);
            }
            return Ok(data[start as usize..start as usize + len as usize].to_vec());
        }
        // The engine selects word transfers for aligned reads and handles the edges.
        match self.client.target_request(
            IpcRequest::ReadMemory {
                session: self.id,
                addr: address,
                len,
            },
            &[],
        )? {
            IpcResponse::Data { data } if data.len() == len as usize => Ok(data),
            _ => Err(ClientError::InvalidResponse),
        }
    }

    /// A register access must never be widened, split, or replayed.
    pub fn read_register(&self, address: u32, width: u8) -> Result<Vec<u8>, ClientError> {
        self.register_access(address, width, None)
    }

    pub fn write_register(&self, address: u32, bytes: &[u8]) -> Result<(), ClientError> {
        let width = u8::try_from(bytes.len()).map_err(|_| invalid("Invalid register width"))?;
        self.register_access(address, width, Some(bytes))
            .map(|_| ())
    }

    fn register_access(
        &self,
        address: u32,
        width: u8,
        write: Option<&[u8]>,
    ) -> Result<Vec<u8>, ClientError> {
        let addr = u64::from(address);
        probex_proto::validate_exact_memory_request(addr, width, usize::from(width))
            .map_err(invalid)?;
        if let Some(ap) = self.arm_ap {
            if width != 4 {
                return Err(invalid(
                    "This Arm interface supports only 32-bit register access",
                ));
            }
            if let Some(data) = write {
                match ap {
                    ArmPort::V1(ap) => self.client.arm_mem_write(
                        self.id,
                        self.clock_hz,
                        ap,
                        address,
                        data.to_vec(),
                    )?,
                    #[cfg(feature = "cortex-flash")]
                    ArmPort::V2(base) => {
                        self.client.arm_apv2_words(
                            self.id,
                            self.clock_hz,
                            base,
                            address,
                            1,
                            Some(data),
                        )?;
                    }
                }
                return Ok(Vec::new());
            }
            return self.read_memory(address, 4);
        }
        let session = self.id;
        let len = u32::from(width);
        let request = if write.is_some() {
            IpcRequest::WriteMemoryExact {
                session,
                addr,
                width,
                len,
            }
        } else {
            IpcRequest::ReadMemoryExact {
                session,
                addr,
                width,
                len,
            }
        };
        let unknown = || ClientError::ExactMemoryUnknown {
            address: addr,
            width,
            length: len,
            message: "Missing or mismatched register receipt".into(),
        };
        let IpcResponse::ExactMemory { receipt } = self
            .client
            .target_request(request, write.unwrap_or_default())?
        else {
            return Err(unknown());
        };
        if receipt.validate(write.is_none()).is_err()
            || receipt.address != addr
            || receipt.width != width
            || receipt.requested_items != 1
        {
            return Err(unknown());
        }
        if !receipt.is_success() {
            return Err(ClientError::Daemon(DaemonError::ExactMemoryFailed {
                receipt,
            }));
        }
        Ok(receipt.data)
    }

    pub fn riscv_xlen(&self) -> Result<u8, ClientError> {
        if self.arm_ap.is_some() {
            return Err(invalid("Expected a RISC-V session"));
        }
        match self
            .client
            .target_request(IpcRequest::TargetDescription { session: self.id }, &[])?
        {
            IpcResponse::TargetDescription { description } => Ok(description.xlen),
            _ => Err(ClientError::InvalidResponse),
        }
    }

    pub fn read_riscv_registers(&self, names: &[&str]) -> Result<Vec<(String, u64)>, ClientError> {
        if self.arm_ap.is_some() {
            return Err(invalid("Expected a RISC-V session"));
        }
        let requested: Vec<String> = names.iter().map(|&name| name.to_owned()).collect();
        match self.client.target_request(
            IpcRequest::ReadRegistersWide {
                session: self.id,
                names: requested.clone(),
            },
            &[],
        )? {
            IpcResponse::WideValues { values } if values.len() == requested.len() => {
                Ok(requested.into_iter().zip(values).collect())
            }
            _ => Err(ClientError::InvalidResponse),
        }
    }

    pub fn reset_and_run(&self, request: ResetRequest) -> Result<(), ClientError> {
        let session = self.id;
        if self.arm_ap.is_some() || request.halt {
            return Err(invalid("Expected a non-halting RISC-V reset"));
        }
        let IpcResponse::ResetOutcome { outcome } = self
            .client
            .target_request(IpcRequest::Reset { session, request }, &[])?
        else {
            return Err(ClientError::InvalidResponse);
        };
        if outcome.halted
            && !matches!(
                self.client
                    .target_request(IpcRequest::Resume { session }, &[])?,
                IpcResponse::Resumed { .. }
            )
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(())
    }

    fn close(&mut self) -> Result<(), ClientError> {
        self.closed = true;
        #[cfg(feature = "cortex-flash")]
        let restore = self.saved_view.take().map_or(Ok(()), |view| {
            view.restore(&mut |op| self.client.view_register(self.id, self.clock_hz, op))
        });
        let detach = self.client.detach(self.id, false);
        #[cfg(feature = "cortex-flash")]
        if let Err(error) = restore {
            return Err(invalid(&match detach {
                Ok(()) => format!("Restoring AP CSW: {error}"),
                Err(other) => format!("Restoring AP CSW: {error}. Detach failed: {other}"),
            }));
        }
        detach
    }

    pub fn finish(mut self) -> Result<(), ClientError> {
        self.close()
    }
}

impl Drop for TargetSession {
    fn drop(&mut self) {
        if !self.closed {
            if let Err(error) = self.close() {
                tracing::warn!(session = self.id.0, "target cleanup failed: {error}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use probex_proto::{ExactMemoryReceipt, ExactMemoryStage, FirmwareStatus, SessionOpened};
    use serde_json::json;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    const ID: SessionId = SessionId(9);
    const LINK: TargetLink = TargetLink::Riscv {
        transport: TransportType::Cjtag2WireOscan1,
        hart: 3,
    };

    fn opened() -> IpcResponse {
        IpcResponse::Opened {
            opened: SessionOpened {
                wch: None,
                session: ID,
                transport: TransportType::Cjtag2WireOscan1,
                clock_hz: 1_000_000,
            },
        }
    }

    fn receipt(address: u64, data: Vec<u8>) -> IpcResponse {
        IpcResponse::ExactMemory {
            receipt: ExactMemoryReceipt {
                address,
                width: 2,
                requested_items: 1,
                completed_items: 1,
                data,
                primary_status: FirmwareStatus::Ok,
                stage: ExactMemoryStage::None,
                cleanup_status: FirmwareStatus::Ok,
                current_item_may_have_taken_effect: false,
                cleanup_uncertain: false,
            },
        }
    }

    #[test]
    fn exact_register_access_preserves_hart_width_and_never_replays_a_write() {
        let calls = Arc::new(AtomicUsize::default());
        let count = calls.clone();
        let runtime = RuntimeClient::with_responder(move |request, bulk| {
            match (count.fetch_add(1, Ordering::SeqCst), request) {
                (
                    0,
                    IpcRequest::Attach {
                        probe_selector,
                        target: 3,
                        config,
                        lease_type: LeaseType::Control,
                        ..
                    },
                ) => {
                    assert_eq!(probe_selector, "probe");
                    assert_eq!(config.transport.0, TransportType::Cjtag2WireOscan1);
                    assert_eq!(config.clock_hz, 2_000_000);
                    opened()
                }
                (
                    1,
                    IpcRequest::ReadMemoryExact {
                        session: ID,
                        addr: 0x102,
                        width: 2,
                        len: 2,
                    },
                ) => {
                    assert!(bulk.is_empty());
                    receipt(0x102, vec![1, 2])
                }
                (
                    2,
                    IpcRequest::WriteMemoryExact {
                        session: ID,
                        addr: 0x102,
                        width: 2,
                        len: 2,
                    },
                ) => {
                    assert_eq!(bulk, [3, 4]);
                    receipt(0x104, vec![])
                }
                (
                    3,
                    IpcRequest::Detach {
                        session: ID,
                        force: false,
                    },
                ) => IpcResponse::Ok,
                unexpected => panic!("{unexpected:?}"),
            }
        });
        let target = runtime.open_target("probe", LINK, 2_000_000).unwrap();
        assert!(target.read_register(0x101, 2).is_err());
        assert_eq!(target.read_register(0x102, 2).unwrap(), [1, 2]);
        assert!(matches!(
            target.write_register(0x102, &[3, 4]),
            Err(ClientError::ExactMemoryUnknown {
                address: 0x102,
                width: 2,
                length: 2,
                ..
            })
        ));
        drop(target);
        assert_eq!(calls.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn memory_uses_the_engine_and_rejects_short_replies() {
        let runtime = RuntimeClient::with_responder(|request, _| match request {
            IpcRequest::Attach { .. } => opened(),
            IpcRequest::ReadMemory {
                session: ID,
                addr: 0x8000_0000,
                len: 4096,
            } => IpcResponse::Data {
                data: vec![1; 4096],
            },
            IpcRequest::ReadMemory {
                session: ID,
                addr: 0x8000_0001,
                len: 3,
            } => IpcResponse::Data { data: vec![2; 2] },
            IpcRequest::Detach {
                session: ID,
                force: false,
            } => IpcResponse::Ok,
            other => panic!("{other:?}"),
        });
        let target = runtime.open_target("probe", LINK, 2_000_000).unwrap();
        assert_eq!(
            target.read_memory(0x8000_0000, 4096).unwrap(),
            vec![1; 4096]
        );
        assert!(target.read_memory(u32::MAX, 2).is_err());
        assert!(target.read_memory(0, 4097).is_err());
        assert!(matches!(
            target.read_memory(0x8000_0001, 3),
            Err(ClientError::InvalidResponse)
        ));
        target.finish().unwrap();
    }

    #[test]
    fn arm_jtag_uses_negotiated_clock_and_ap_without_widening_registers() {
        let runtime = RuntimeClient::with_responder(|request, _| match request {
            IpcRequest::AttachArmJtag {
                bypass_ir_bits: 5,
                power_up: true,
                ..
            } => IpcResponse::Json {
                value: json!({"session":9, "clock_hz":500000, "bypass_ir_bits":5, "idcode":123}),
            },
            IpcRequest::DaemonRpc { operation, .. } if operation == "arm_dfp_capabilities" => {
                IpcResponse::Json { value: json!(null) }
            }
            IpcRequest::DaemonRpc { operation, payload } if operation == "arm_mem_read" => {
                assert_eq!(
                    *payload,
                    json!({"session":9,"clock_hz":500000,"ap":2,"address":0x100,"words":2})
                );
                IpcResponse::Json {
                    value: json!([0, 1, 2, 3, 4, 5, 6, 7]),
                }
            }
            IpcRequest::Detach {
                session: ID,
                force: false,
            } => IpcResponse::Ok,
            other => panic!("{other:?}"),
        });
        let link = TargetLink::ArmJtag {
            ap: 2,
            bypass_ir_bits: 5,
        };
        let target = runtime.open_target("probe", link, 1_000_000).unwrap();
        assert!(target.read_register(0x100, 2).is_err());
        assert!(target.write_register(0x101, &[0; 4]).is_err());
        assert_eq!(target.read_memory(0x103, 2).unwrap(), [3, 4]);
        target.finish().unwrap();
    }

    #[test]
    fn reset_resumes_only_when_the_requested_running_hart_stayed_halted() {
        use probex_proto::{ResetDelay, ResetKind, ResetOutcome};
        for halted in [false, true] {
            let resumes = Arc::new(AtomicUsize::default());
            let count = resumes.clone();
            let runtime = RuntimeClient::with_responder(move |request, _| match request {
                IpcRequest::Attach { target: 3, .. } => opened(),
                IpcRequest::Reset {
                    session: ID,
                    request,
                } => {
                    assert!(!request.halt);
                    IpcResponse::ResetOutcome {
                        outcome: ResetOutcome {
                            mechanism_used: ResetKind::Ndm,
                            halted,
                            hart_index: 3,
                        },
                    }
                }
                IpcRequest::Resume { session: ID } => {
                    count.fetch_add(1, Ordering::SeqCst);
                    IpcResponse::Resumed { at: 42 }
                }
                IpcRequest::Detach {
                    session: ID,
                    force: false,
                } => IpcResponse::Ok,
                other => panic!("{other:?}"),
            });
            let target = runtime.open_target("probe", LINK, 1_000_000).unwrap();
            target
                .reset_and_run(ResetRequest {
                    kind: ResetKind::Ndm,
                    halt: false,
                    delay: ResetDelay {
                        min_ms: 0,
                        default_ms: 10,
                        max_ms: 500,
                    },
                    gpcr: None,
                    writes: vec![],
                })
                .unwrap();
            target.finish().unwrap();
            assert_eq!(resumes.load(Ordering::SeqCst), usize::from(halted));
        }
    }

    #[cfg(feature = "cortex-flash")]
    #[test]
    fn single_swd_read_negotiates_before_io_and_never_replays() {
        use probex_core::{
            ArmDapBatchExecution, ArmDapBatchExecutionFailure, ArmDapBatchFailure, ArmDapBatchItem,
        };
        for (caps, hz, batch, fail) in [
            (0, 1_000_000, false, false),
            (16, 200_000, false, false),
            (16, 1_000_000, true, false),
            (16, 1_000_000, true, true),
        ] {
            let count = Arc::new(AtomicUsize::default());
            let reads = count.clone();
            let runtime = RuntimeClient::with_responder(move |request, _| match request {
                IpcRequest::AttachArmSwd { .. } => IpcResponse::Json {
                    value: json!({"session":9,"clock_hz":hz,"ack":1,"dpidr":1}),
                },
                IpcRequest::DaemonRpc { operation, .. } if operation == "arm_dfp_capabilities" => {
                    IpcResponse::Json {
                        value: json!({"max_operations":16,"max_batch_us":20000,"swd_flags":caps,"jtag_flags":0}),
                    }
                }
                IpcRequest::DaemonRpc { operation, payload } => {
                    assert_eq!(reads.fetch_add(1, Ordering::SeqCst), 0);
                    if !batch {
                        assert_eq!(operation, "arm_mem_read");
                        return IpcResponse::Json {
                            value: json!([1, 2, 3, 4]),
                        };
                    }
                    assert_eq!(operation, "arm_dap_batch");
                    assert_eq!(payload["ops"], json!([swd_word_read(2, 0xe000_ed00)]));
                    let reply = ArmDapBatchExecution {
                        execution_packets: 1,
                        completed: if fail {
                            vec![]
                        } else {
                            vec![ArmDapBatchItem {
                                ack: 0,
                                value: 0x04030201,
                                status: FirmwareStatus::Ok,
                            }]
                        },
                        failure: fail.then_some(ArmDapBatchExecutionFailure::Operation(
                            ArmDapBatchFailure {
                                index: 0,
                                status: FirmwareStatus::Busy,
                                ack: 2,
                            },
                        )),
                    };
                    IpcResponse::Json {
                        value: json!(reply),
                    }
                }
                IpcRequest::Detach {
                    session: ID,
                    force: false,
                } => IpcResponse::Ok,
                other => panic!("{other:?}"),
            });
            let target = runtime
                .open_target("probe", TargetLink::ArmSwd { ap: 2 }, hz)
                .unwrap();
            let reply = target.read_register(0xe000_ed00, 4);
            if fail {
                assert!(reply.unwrap_err().to_string().contains("Busy"));
            } else {
                assert_eq!(reply.unwrap(), [1, 2, 3, 4]);
            }
            target.finish().unwrap();
            assert_eq!(count.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn inspector_apv2_preserves_the_diagnostic_from_the_daemon() {
        let calls = Arc::new(AtomicUsize::default());
        let count = calls.clone();
        let runtime = RuntimeClient::with_responder(move |request, _| {
            let IpcRequest::DaemonRpc { operation, payload } = request else {
                panic!("{request:?}")
            };
            assert_eq!(operation, "arm_dap_batch");
            assert_eq!(count.fetch_add(1, Ordering::SeqCst), 0);
            let ops =
                serde_json::from_value::<Vec<probex_core::ArmDapBatchOp>>(payload["ops"].clone())
                    .unwrap();
            let reply = probex_core::ArmDfpCapabilities::from_wire(16, 20_000, 0xfbfb, 0)
                .decode_batch_report(
                    probex_core::ArmDapBatchTransport::Swd,
                    &[
                        11, 4, 0, 0, 0, 0, 2, 1, 0, 0, 1, 10, 15, 2, 7, 4, 0, 1, 4, 7, 4, 2,
                    ],
                    &ops,
                )
                .unwrap();
            IpcResponse::Json {
                value: json!(crate::DapBatchReport {
                    result: probex_core::ArmDapBatchExecution {
                        execution_packets: 1,
                        completed: vec![],
                        failure: reply
                            .result
                            .failure
                            .map(probex_core::ArmDapBatchExecutionFailure::Operation),
                    },
                    diagnostic: reply.diagnostic,
                }),
            }
        });
        let error = runtime
            .arm_apv2_words(ID, 1_000_000, 0x4000, 0xe000_edf0, 1, None)
            .unwrap_err()
            .to_string();
        for part in [
            "SWD DRW",
            "WAIT retries 7",
            "CSW restore Busy",
            "cleanup CSW",
        ] {
            assert!(error.contains(part), "{error}");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn inspector_and_cli_share_sram_rpc_without_write_replay() {
        let calls = Arc::new(AtomicUsize::default());
        let n = calls.clone();
        let runtime = RuntimeClient::with_responder(move |request, _| {
            let IpcRequest::DaemonRpc { operation, payload } = request else {
                panic!("{request:?}")
            };
            assert_eq!(operation, "arm_apv2_debug");
            assert_eq!(payload["base"], 0x1_0000_4000u64);
            let i = n.fetch_add(1, Ordering::SeqCst);
            assert_eq!(payload["action"]["Sram"]["words"], 2);
            assert_eq!(payload["action"]["Sram"]["data"].is_null(), i == 0);
            IpcResponse::Json {
                value: json!(crate::Apv2DebugReply::Sram(Some(vec![1; 8]))),
            }
        });
        let run = |data| runtime.arm_apv2_words(ID, 10000000, 0x1_0000_4000, 0x20000000, 2, data);
        assert_eq!(run(None).unwrap(), vec![1; 8]);
        assert!(run(Some(&[2; 8])).is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn extended_memory_uses_the_full_base_and_does_not_replay_a_short_write() {
        use probex_core::{ArmDapBatchExecution, ArmDapBatchItem, ArmDapBatchOp};
        let calls = Arc::new(AtomicUsize::default());
        let count = calls.clone();
        let base = 0x1_0000_4000;
        let runtime = RuntimeClient::with_responder(move |request, _| {
            let IpcRequest::DaemonRpc { operation, payload } = request else {
                panic!("{request:?}")
            };
            assert_eq!(operation, "arm_dap_batch");
            let ops: Vec<ArmDapBatchOp> = serde_json::from_value(payload["ops"].clone()).unwrap();
            let i = count.fetch_add(1, Ordering::SeqCst);
            assert_eq!(ops.len(), [256, 1, 1, 1, 1][i]);
            assert_eq!(
                ops[0],
                ArmDapBatchOp::ExtendedMemAp {
                    architecture: 6,
                    ap: base,
                    width: 32,
                    address: if i == 1 { 1024 } else { 0 },
                    read: i != 2,
                    value: if i == 2 { 0x04030201 } else { 0 }
                }
            );
            if i == 3 {
                return IpcResponse::Json { value: json!(null) };
            }
            let completed = vec![
                ArmDapBatchItem {
                    ack: [0, 1, 1, 1, 4][i],
                    status: FirmwareStatus::Ok,
                    value: 0x04030201
                };
                if i == 2 { 0 } else { ops.len() }
            ];
            IpcResponse::Json {
                value: json!(ArmDapBatchExecution {
                    execution_packets: 1,
                    completed,
                    failure: None
                }),
            }
        });
        assert!(runtime
            .arm_apv2_words(ID, 500000, base + 1, 0, 1, None)
            .is_err());
        assert_eq!(
            runtime
                .arm_apv2_words(ID, 500000, base, 0, 257, None)
                .unwrap(),
            [1, 2, 3, 4].repeat(257)
        );
        assert!(runtime
            .arm_apv2_words(ID, 500000, base, 0, 1, Some(&[1, 2, 3, 4]))
            .is_err());
        assert!(runtime
            .arm_apv2_words(ID, 500000, base, 0, 1, None)
            .is_err());
        // A legacy daemon can return FAULT with a successful envelope.
        assert!(runtime
            .arm_apv2_words(ID, 500000, base, 0, 1, None)
            .is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 5);
    }

    #[cfg(feature = "cortex-flash")]
    #[test]
    fn guarded_session_checks_core_before_register_write() {
        use probex_core::{ArmDapBatchExecution, ArmDapBatchItem, ArmDapBatchOp};
        let profile = probex_cortex::profile::Profile::load_target(
            "Pico2-RP2350",
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let route = profile.device().debug_route(1).unwrap().unwrap();
        for (core, disabled) in [(0, false), (1, false), (0, true), (1, true)] {
            let calls = Arc::new(AtomicUsize::default());
            let count = calls.clone();
            let runtime = RuntimeClient::with_responder(move |req, _| match req {
                IpcRequest::AttachArmSwd { .. } => IpcResponse::Json {
                    value: json!({"session":9,"clock_hz":500000,"ack":1,"dpidr":0x4c013477}),
                },
                IpcRequest::DaemonRpc { operation, payload } => {
                    if operation == "arm_dfp_capabilities" {
                        return IpcResponse::Json {
                            value: json!({"max_operations":16,"max_batch_us":200000,"swd_flags":0xa00,"jtag_flags":0}),
                        };
                    }
                    assert_eq!(operation, "arm_dap_batch");
                    let ops: Vec<ArmDapBatchOp> =
                        serde_json::from_value(payload["ops"].clone()).unwrap();
                    let i = count.fetch_add(1, Ordering::SeqCst);
                    let reply = match ops.as_slice() {
                        [ArmDapBatchOp::ExtendedMemAp {
                            architecture: 6,
                            ap,
                            width: 32,
                            address,
                            read,
                            value,
                        }] => {
                            assert_eq!(*ap, route.base);
                            assert_eq!(*read, i != 11);
                            match i {
                                2 => 0x30004927,
                                3 => core,
                                4 | 5 => 0x411fd210,
                                6 => 0x210,
                                7 => {
                                    assert_eq!(*address, 0xe000_efb8);
                                    0xff
                                }
                                11 => {
                                    assert_eq!((*address, *value), (0x20000000, 0x12345678));
                                    0
                                }
                                _ => panic!("unexpected memory request {i}"),
                            }
                        }
                        [ArmDapBatchOp::AccessPortV2 {
                            address,
                            read,
                            value,
                        }] => {
                            assert_eq!(*address, route.base + if i == 0 { 0xdfc } else { 0xd00 });
                            assert_eq!(*read, !matches!(i, 9 | 13));
                            match i {
                                0 => 0x34770008,
                                1 | 4 | 8 | 14 => 0x43800042,
                                9 => {
                                    assert_eq!(*value, 0x03800042);
                                    0
                                }
                                10 | 12 => 0x03800042,
                                13 => {
                                    assert_eq!(*value, 0x43800042);
                                    0
                                }
                                _ => panic!("unexpected register request {i}"),
                            }
                        }
                        _ => panic!("{ops:?}"),
                    };
                    let item = ArmDapBatchItem {
                        ack: 1,
                        status: FirmwareStatus::Ok,
                        value: reply,
                    };
                    IpcResponse::Json {
                        value: json!(ArmDapBatchExecution {
                            execution_packets: 1,
                            completed: vec![item],
                            failure: None
                        }),
                    }
                }
                IpcRequest::Detach {
                    session: ID,
                    force: false,
                } => IpcResponse::Ok,
                other => panic!("{other:?}"),
            });
            let target = runtime.open_target(
                "probe",
                TargetLink::apv2_debug(route, true, disabled).unwrap(),
                500000,
            );
            if core == 0 {
                assert!(target.is_err());
                assert_eq!(calls.load(Ordering::SeqCst), 5);
            } else {
                let target = target.unwrap();
                assert!(target.write_register(0x20000000, &[1]).is_err());
                target
                    .write_register(0x20000000, &0x12345678u32.to_le_bytes())
                    .unwrap();
                target.finish().unwrap();
                assert_eq!(calls.load(Ordering::SeqCst), 15);
            }
        }
    }

    #[cfg(feature = "cortex-flash")]
    #[test]
    fn guarded_route_releases_on_wrong_dp_before_memory_io() {
        let profile = probex_cortex::profile::Profile::load_target(
            "Pico2-RP2350",
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let route = profile.device().debug_route(1).unwrap().unwrap();
        let releases = Arc::new(AtomicUsize::default());
        let count = releases.clone();
        let runtime = RuntimeClient::with_responder(move |req, _| match req {
            IpcRequest::AttachArmSwd { .. } => IpcResponse::Json {
                value: json!({"session":9,"clock_hz":500000,"ack":1,"dpidr":1}),
            },
            IpcRequest::Detach {
                session: ID,
                force: false,
            } => {
                count.fetch_add(1, Ordering::SeqCst);
                IpcResponse::Ok
            }
            other => panic!("{other:?}"),
        });
        assert!(runtime
            .open_target("probe", TargetLink::ArmSwdV2 { route }, 500000)
            .is_err());
        assert_eq!(releases.load(Ordering::SeqCst), 1);
    }

    #[cfg(feature = "cortex-flash")]
    #[test]
    fn legacy_probe_rejects_explicit_views_before_access_and_detaches_once() {
        let profile = probex_cortex::profile::Profile::load_target(
            "Pico2-RP2350",
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let route = profile.device().debug_route(1).unwrap().unwrap();
        for link in [
            TargetLink::ArmV1Disabled {
                ap: 0,
                jtag_bypass: None,
            },
            TargetLink::apv2_debug(route, true, true).unwrap(),
        ] {
            let releases = Arc::new(AtomicUsize::default());
            let count = releases.clone();
            let runtime = RuntimeClient::with_responder(move |req, _| match req {
                IpcRequest::AttachArmSwd { .. } => IpcResponse::Json {
                    value: json!({"session":9,"clock_hz":500000,"ack":1,"dpidr":0x4c013477}),
                },
                IpcRequest::DaemonRpc { operation, .. } if operation == "arm_dfp_capabilities" => {
                    IpcResponse::Json { value: json!(null) }
                }
                IpcRequest::Detach {
                    session: ID,
                    force: false,
                } => {
                    count.fetch_add(1, Ordering::SeqCst);
                    IpcResponse::Ok
                }
                other => panic!("{other:?}"),
            });
            let err = runtime.open_target("probe", link, 500000).err().unwrap();
            assert!(err.to_string().contains("cannot select"), "{err}");
            assert_eq!(releases.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn failed_swd_ack_detaches_once_without_accessing_memory() {
        let calls = Arc::new(AtomicUsize::default());
        let count = calls.clone();
        let runtime = RuntimeClient::with_responder(move |request, _| match request {
            IpcRequest::AttachArmSwd { .. } => IpcResponse::Json {
                value: json!({"session":9, "clock_hz":500000, "ack":4, "dpidr":0}),
            },
            IpcRequest::Detach {
                session: ID,
                force: false,
            } => {
                count.fetch_add(1, Ordering::SeqCst);
                IpcResponse::Ok
            }
            other => panic!("{other:?}"),
        });
        assert!(runtime
            .open_target("probe", TargetLink::ArmSwd { ap: 0 }, 500_000)
            .is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn read_riscv_registers_pairs_names_and_wide_values() {
        let runtime = RuntimeClient::with_responder(move |request, _| match request {
            IpcRequest::Attach { .. } => opened(),
            IpcRequest::ReadRegistersWide { session: ID, names } => {
                assert_eq!(names.as_slice(), ["mcause", "mepc", "mtval"]);
                IpcResponse::WideValues {
                    values: vec![5, 0x8000_1234, 0x4000_0000],
                }
            }
            IpcRequest::Detach {
                session: ID,
                force: false,
            } => IpcResponse::Ok,
            other => panic!("{other:?}"),
        });
        let target = runtime.open_target("probe", LINK, 1_000_000).unwrap();
        let regs = target
            .read_riscv_registers(&["mcause", "mepc", "mtval"])
            .unwrap();
        assert_eq!(
            regs,
            vec![
                ("mcause".into(), 5),
                ("mepc".into(), 0x8000_1234),
                ("mtval".into(), 0x4000_0000),
            ]
        );
        target.finish().unwrap();
    }
}
