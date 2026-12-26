// SPDX-License-Identifier: BSD-3-Clause
//! Direct Watch uses continuous local RISC-V streams and bounded bursts for
//! ARM workers and remote sessions. A binary reply
//! carries the timer, optional terminal error and interleaved timestamped rows.
use crate::{
    engine::EngineCommand,
    runtime::{call_engine, ClientBackend},
    RuntimeClient, SessionError, SessionMode,
};
use probex_core::{
    ArmPeriodicRegion, ArmStreamPlan, ArmStreamRate, FirmwareBuildInfo, FirmwareStatus,
    ProberError, RegionDumpRequest, SampleRegion, Session,
};
use probex_proto::{ClientError, IpcRequest, IpcResponse, SessionId};

#[derive(serde::Serialize, serde::Deserialize)]
pub struct WatchRequest {
    pub session: SessionId,
    pub clock_hz: u32,
    pub ap: u8,
    pub regions: Vec<ArmPeriodicRegion>,
    pub hz: u32,
}

/// Each row contains the original sample index (u32), probe cycles (u64)
/// and the requested bytes in region order, all little endian.
#[derive(Default)]
pub struct WatchBatch {
    pub timer_hz: u32,
    pub rows: Vec<u8>,
    pub error: Option<String>,
}

impl WatchBatch {
    pub fn push(&mut self, index: u32, cycles: u64, bytes: &[u8]) {
        self.rows.extend(index.to_le_bytes());
        self.rows.extend(cycles.to_le_bytes());
        self.rows.extend_from_slice(bytes);
    }

    fn encode(mut self) -> Vec<u8> {
        let error = self.error.unwrap_or_default();
        self.rows.extend_from_slice(error.as_bytes());
        self.rows.extend((error.len() as u32).to_le_bytes());
        self.rows.extend(self.timer_hz.to_le_bytes());
        self.rows
    }

    fn decode(mut rows: Vec<u8>, width: usize) -> Result<Self, ClientError> {
        let end = rows
            .len()
            .checked_sub(8)
            .ok_or(ClientError::InvalidResponse)?;
        let timer_hz = u32::from_le_bytes(rows[end + 4..].try_into().unwrap());
        let len = u32::from_le_bytes(rows[end..end + 4].try_into().unwrap()) as usize;
        if timer_hz == 0 || len >= end || (end - len) % (12 + width) != 0 {
            return Err(ClientError::InvalidResponse);
        }
        let error = (len != 0).then(|| String::from_utf8_lossy(&rows[end - len..end]).into_owned());
        rows.truncate(end - len);
        Ok(Self {
            timer_hz,
            rows,
            error,
        })
    }
}

pub(crate) type WatchSink = Box<dyn FnMut(WatchBatch) -> Result<bool, ProberError> + Send>;

impl RuntimeClient {
    /// A local session can deliver continuous RISC-V watch batches without
    /// round trips. The callback keeps receiving rows during cancellation.
    pub fn stream_watch(
        &self,
        request: WatchRequest,
        emit: impl FnMut(WatchBatch) -> Result<bool, ProberError> + Send + 'static,
    ) -> Result<(), ClientError> {
        let ClientBackend::Live(rt) = &self.backend else {
            return Err(ClientError::InvalidResponse);
        };
        let map = |err: SessionError| ClientError::Daemon(err.into());
        let tx = rt.command_tx(request.session).map_err(map)?;
        call_engine(&tx, |respond_to| EngineCommand::WatchBurst {
            request,
            stream: Some(Box::new(emit)),
            respond_to,
        })
        .map_err(map)?;
        Ok(())
    }

    /// None permits legacy sampling. Never retry a partly delivered burst.
    pub fn watch_burst(&self, request: &WatchRequest) -> Result<Option<WatchBatch>, ClientError> {
        let width = request.regions.iter().map(|r| usize::from(r.bytes)).sum();
        match self.clone().request_with_bulk(
            &IpcRequest::DaemonRpc {
                operation: "watch_burst".into(),
                payload: serde_json::to_value(request).map_err(|_| ClientError::InvalidResponse)?,
            },
            &[],
        )? {
            IpcResponse::Ok => Ok(None),
            IpcResponse::Data { data } => WatchBatch::decode(data, width).map(Some),
            IpcResponse::Error { error } => Err(ClientError::Daemon(error)),
            _ => Err(ClientError::InvalidResponse),
        }
    }
}

fn unsupported(error: &ProberError) -> bool {
    matches!(
        error,
        ProberError::FirmwareError {
            status: FirmwareStatus::UnsupportedOpcode | FirmwareStatus::Unavailable,
            ..
        }
    )
}

/// Rates expressed in whole microseconds, rounded to the nearest hertz.
/// Reject unrepresentable choices instead of silently changing the rate.
pub fn period_us(hz: u32) -> Option<u32> {
    if !(4..=200_000).contains(&hz) {
        return None;
    }
    let us = (1_000_000 + hz / 2) / hz;
    ((1_000_000 + us / 2) / us == hz).then_some(us)
}

impl WatchRequest {
    fn arm_plan(
        &self,
        fw: &FirmwareBuildInfo,
        words: u32,
    ) -> Result<Option<ArmStreamPlan>, ProberError> {
        let rate = if words == 1 && (200_000..=300_000).contains(&self.hz) && self.hz % 1000 == 0 {
            ArmStreamRate::GridKhz((self.hz / 1000) as u16)
        } else if let Some(us) = period_us(self.hz) {
            ArmStreamRate::PeriodUs(us)
        } else {
            return Ok(None);
        };
        // Three lanes can require either a 256-row bank block or an
        // 85-row region block. Let the backend decide which encoding fits.
        let plan = |block: u32| {
            ArmStreamPlan::new(
                fw,
                self.clock_hz,
                self.ap,
                &self.regions,
                (self.hz / 4 / block).max(1) * block,
                rate,
            )
        };
        if words <= 4 && matches!(rate, ArmStreamRate::PeriodUs(5..=10)) {
            match plan(256) {
                Err(_) if words == 3 => plan(85),
                result => result,
            }
        } else {
            plan(256 / words)
        }
    }

    pub(crate) fn capture(
        &self,
        mode: SessionMode,
        session: &mut Session,
        firmware: &mut Option<FirmwareBuildInfo>,
        mut stream: Option<WatchSink>,
    ) -> Result<Option<Vec<u8>>, SessionError> {
        if (stream.is_some() && mode != SessionMode::Riscv)
            || !(2000..=300_000).contains(&self.hz)
            || self.regions.is_empty()
            || self.regions.len() > 16
            || self.regions.iter().any(|r| {
                r.bytes == 0
                    || (r.address | u32::from(r.bytes)) & 3 != 0
                    || r.address.checked_add(u32::from(r.bytes) - 1).is_none()
            })
        {
            return Err(ProberError::Protocol("Invalid watch configuration".into()).into());
        }
        let width: usize = self.regions.iter().map(|r| usize::from(r.bytes)).sum();
        if width > 96 {
            return Err(ProberError::Protocol("Watch sample too wide".into()).into());
        }
        let mut batch = WatchBatch::default();
        let result = match mode {
            SessionMode::ArmSwd | SessionMode::ArmJtag => {
                if firmware.is_none() {
                    match session.firmware_info() {
                        Ok(info) => *firmware = Some(info),
                        Err(err) if unsupported(&err) => return Ok(None),
                        Err(err) => return Err(err.into()),
                    }
                }
                let Some(plan) = self.arm_plan(firmware.as_ref().unwrap(), width as u32 / 4)?
                else {
                    return Ok(None);
                };
                batch.timer_hz = plan.timer_hz();
                batch
                    .rows
                    .reserve((self.hz as usize / 4) * (12 + width) + 8);
                match session.arm_sample_stream(&plan, |block| {
                    for (i, (&cycles, data)) in block
                        .cycles
                        .iter()
                        .zip(block.data.chunks_exact(width))
                        .enumerate()
                    {
                        batch.push(block.first + i as u32, cycles, data);
                    }
                }) {
                    Ok(report) => {
                        if report.dropped != 0 || report.missed != 0 {
                            batch.error = Some(format!(
                                "ARM sampling: {} dropped, {} missed",
                                report.dropped, report.missed
                            ));
                        }
                        Ok(())
                    }
                    Err(err) if batch.rows.is_empty() && unsupported(&err) => return Ok(None),
                    Err(err) => Err(err),
                }
            }
            SessionMode::Riscv => {
                let request = RegionDumpRequest {
                    period_us: period_us(self.hz).ok_or_else(|| {
                        ProberError::Protocol("Unsupported RISC-V watch rate".into())
                    })?,
                    sample_count: 0,
                    samples_per_frame: (self.hz / 100)
                        .clamp(1, (8160 / (8 + width)).min(256) as u32)
                        as u16,
                    regions: self
                        .regions
                        .iter()
                        .map(|r| SampleRegion {
                            address: r.address.into(),
                            length: r.bytes.into(),
                            access_size: 4,
                        })
                        .collect(),
                };
                let chunk = self.hz as usize / 20 * (12 + width);
                let mut late = false;
                let result = session.capture_region_packets(&request, |packet, report| {
                    if packet[6] != probex_core::OP_PERIODIC_REGION_DUMP || packet[7] != 0 {
                        return Ok(false);
                    }
                    batch.timer_hz = report.probe_cpu_hz;
                    late |= report.late_frames > 0;
                    // Validated V2 header, followed by the 20-byte 0x2d header.
                    let mut index = u32::from_le_bytes(packet[10..14].try_into().unwrap());
                    if batch.rows.is_empty() {
                        batch.rows.reserve(chunk + packet.len());
                    }
                    for row in packet[28..].chunks_exact(8 + width) {
                        batch.rows.extend(index.to_le_bytes());
                        batch.rows.extend_from_slice(row);
                        index += 1;
                    }
                    if let Some(emit) = stream.as_mut() {
                        if batch.rows.len() >= chunk {
                            return emit(std::mem::take(&mut batch));
                        }
                        Ok(true)
                    } else {
                        Ok(report.samples < self.hz / 4)
                    }
                });
                if let Some(mut emit) = stream {
                    if !batch.rows.is_empty() {
                        emit(batch)?;
                    }
                    result?;
                    if late {
                        return Err(
                            ProberError::Protocol("Watch reported late frames".into()).into()
                        );
                    }
                    return Ok(None);
                }
                if late {
                    batch.error = Some("Watch reported late frames".into());
                }
                result.map(|_| ())
            }
            _ => {
                return Err(
                    ProberError::Protocol("Unsupported watch rate or transport".into()).into(),
                )
            }
        };
        if let Err(err) = result {
            if batch.rows.is_empty() {
                return Err(err.into());
            }
            batch.error = Some(err.to_string());
        }
        if batch.rows.is_empty() {
            return Err(ProberError::Protocol(
                batch.error.unwrap_or_else(|| "Empty watch burst".into()),
            )
            .into());
        }
        Ok(Some(batch.encode()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn watch_rates_are_never_silently_rounded_to_another_setting() {
        assert_eq!(period_us(166667), Some(6));
        assert_eq!(period_us(142857), Some(7));
        assert_eq!(period_us(125000), Some(8));
        assert_eq!(period_us(130000), None);
        assert_eq!(period_us(300000), None);
    }

    #[test]
    fn terminal_error_and_raw_bits_survive_ipc() {
        let mut batch = WatchBatch {
            timer_hz: 125_000_000,
            error: Some("lost receipt".into()),
            ..Default::default()
        };
        batch.push(256, u64::MAX, &u64::MAX.to_le_bytes());
        let raw = batch.rows.clone();
        let packed = batch.encode();
        assert!(WatchBatch::decode(packed.clone(), 4).is_err());
        let decoded = WatchBatch::decode(packed, 8).unwrap();
        assert_eq!(decoded.rows, raw);
        assert_eq!(decoded.error.as_deref(), Some("lost receipt"));
        assert_eq!(decoded.timer_hz, 125_000_000);
    }
}
