// SPDX-License-Identifier: BSD-3-Clause

use std::collections::BTreeMap;

use probex_core::{ArmNativeReceipt, FirmwareStatus};
use probex_proto::WatchpointOptions;
use probex_runtime::{DebugPoint, DebugTarget};

use super::{refused, ArmSession};
use crate::{commands::Rtt, dispatch, output, watch::Watch, Failure};

pub(super) struct SessionFeatures {
    flash: std::collections::BTreeSet<u32>,
    points: BTreeMap<(bool, u32), Point>,
    control_addr: Option<u32>,
}

struct Point {
    id: u32,
    slot: String,
    description: String,
}

impl SessionFeatures {
    pub(super) fn new(control_addr: Option<u32>) -> Self {
        Self {
            flash: Default::default(),
            points: BTreeMap::new(),
            control_addr,
        }
    }
}

pub(super) fn check_receipt(operation: &str, receipt: &ArmNativeReceipt) -> Result<(), Failure> {
    if receipt.status != FirmwareStatus::Ok || receipt.cleanup != FirmwareStatus::Ok {
        return Err(refused(format!(
            "{operation}: firmware status {}, cleanup {}",
            receipt.status.as_str(),
            receipt.cleanup.as_str(),
        )));
    }
    Ok(())
}

impl ArmSession {
    fn point(&mut self, operation: DebugPoint) -> Result<ArmNativeReceipt, Failure> {
        if let Some(base) = self.apv2 {
            use probex_core::{ArmNativeOp as Op, ArmPointKind};
            let op = match operation {
                DebugPoint::HardwareBreakpoint { address } => Op::Install {
                    kind: ArmPointKind::Execute,
                    address,
                    size: 2,
                },
                DebugPoint::Remove {
                    id,
                    watchpoint: false,
                } => Op::Remove { point_id: id },
                _ => return Err(refused("Unsupported APv2 point operation")),
            };
            return self.apv2_point(base, op);
        }
        match self
            .client
            .debug_point(
                self.id,
                DebugTarget::CortexM {
                    clock_hz: self.hz,
                    ap: self.ap,
                },
                operation,
            )?
            .arm_receipt()
        {
            Some(receipt) => Ok(receipt),
            _ => Err(refused("unexpected Cortex-M comparator response")),
        }
    }

    fn install_point(
        &mut self,
        watch: bool,
        address: u32,
        operation: DebugPoint,
        description: String,
    ) -> Result<(), Failure> {
        let key = (watch, address);
        if self.features.points.contains_key(&key)
            || !watch && self.features.flash.contains(&address)
        {
            return Err(Failure::usage(format!(
                "session already owns a {description} at {address:#010x}"
            )));
        }

        let receipt = self.point(operation)?;
        // A partial install can return an owned, dirty point for cleanup.
        if receipt.token != 0 && receipt.point_slot().is_some() {
            let slot = (receipt.detail >> 8) & 255;
            self.features.points.insert(
                key,
                Point {
                    id: receipt.token,
                    slot: slot.to_string(),
                    description: description.clone(),
                },
            );
        }
        check_receipt("install point", &receipt)?;
        let point = self
            .features
            .points
            .get(&key)
            .ok_or_else(|| refused("missing Cortex-M point handle"))?;
        crate::outln!(
            "{description} at {address:#010x} (slot {}, handle {})",
            point.slot,
            point.id
        );
        Ok(())
    }

    pub(super) fn install_flash_point(
        &mut self,
        device: &str,
        address: u32,
        automatic: bool,
    ) -> Result<(), Failure> {
        if self.features.points.contains_key(&(false, address)) {
            return Err(Failure::usage("Address already has a hardware point"));
        }
        if self.features.flash.contains(&address) {
            return Ok(());
        }
        let place = if automatic {
            probex_cortex_points::automatic
        } else {
            probex_cortex_points::install
        };
        self.client
            .cortex_flash_point(
                self.id,
                place(
                    self.hz,
                    address,
                    probex_cortex_points::binding(device, address).map_err(Failure::usage)?,
                ),
            )
            .map_err(refused)?;
        self.features.flash.insert(address);
        crate::outln!(
            "{} breakpoint at {address:#010x}",
            if automatic {
                "automatic"
            } else {
                "Flash software"
            }
        );
        Ok(())
    }

    fn apv2_point(
        &self,
        base: u64,
        op: probex_core::ArmNativeOp,
    ) -> Result<ArmNativeReceipt, Failure> {
        let probex_runtime::Apv2DebugReply::Receipt(r) = self.client.arm_apv2_debug(
            self.id,
            self.hz,
            base,
            probex_runtime::Apv2DebugRequest::Point(op),
        )?
        else {
            return Err(refused("Expected point receipt"));
        };
        Ok(r)
    }

    pub(super) fn install_breakpoints(&mut self, addr: &str) -> Result<(), Failure> {
        let pcs = addr
            .split(',')
            .map(dispatch::address)
            .collect::<Result<Vec<_>, _>>()?;
        if pcs.len() == 1 {
            return self.install_breakpoint(pcs[0]);
        }
        let op =
            probex_core::ArmNativeOp::group(&pcs).map_err(|e| Failure::usage(e.to_string()))?;
        if pcs.iter().any(|a| {
            self.features.points.contains_key(&(false, *a)) || self.features.flash.contains(a)
        }) {
            return Err(Failure::usage("Breakpoint already owned"));
        }
        if !self
            .client
            .arm_native_capabilities(self.id)?
            .is_some_and(|c| c.supports_group(self.hz, self.apv2.is_some(), pcs.len() as u8))
        {
            for address in pcs {
                self.install_breakpoint(address)?;
            }
            return Ok(());
        }
        let r = match self.apv2 {
            Some(base) => self.apv2_point(base, op)?,
            None => self
                .client
                .arm_native_command(self.id, self.hz, self.ap, op)?,
        };
        for (i, &address) in pcs.iter().take(r.detail as usize).enumerate() {
            self.features.points.insert(
                (false, address),
                Point {
                    id: r.token + i as u32,
                    slot: "group".into(),
                    description: "hardware breakpoint".into(),
                },
            );
        }
        crate::outln!(
            "installed {} of {} hardware breakpoints",
            r.detail,
            pcs.len()
        );
        check_receipt("install group", &r)?;
        if r.detail as usize != pcs.len() {
            return Err(refused("FPB full, installed prefix retained"));
        }
        Ok(())
    }

    pub(super) fn install_breakpoint(&mut self, address: u32) -> Result<(), Failure> {
        if address & 1 != 0 {
            return Err(Failure::usage(
                "breakpoint address must be halfword-aligned",
            ));
        }
        self.install_point(
            false,
            address,
            DebugPoint::HardwareBreakpoint { address },
            "hardware breakpoint".into(),
        )
    }

    pub(super) fn remove_point(&mut self, watch: bool, address: u32) -> Result<(), Failure> {
        if !watch && self.features.flash.contains(&address) {
            self.client
                .cortex_flash_point(self.id, probex_runtime::FlashPointOp::Clear(address))
                .map_err(refused)?;
            self.features.flash.remove(&address);
            crate::outln!("cleared breakpoint at {address:#010x}");
            return Ok(());
        }
        let kind = if watch { "watchpoint" } else { "breakpoint" };
        let point = self
            .features
            .points
            .get(&(watch, address))
            .ok_or_else(|| Failure::usage(format!("no session {kind} at {address:#010x}")))?;
        let receipt = self.point(DebugPoint::Remove {
            id: point.id,
            watchpoint: watch,
        })?;
        check_receipt(&format!("clear {kind} at {address:#010x}"), &receipt)?;
        self.features.points.remove(&(watch, address));
        crate::outln!("cleared {kind} at {address:#010x}");
        Ok(())
    }

    pub(super) fn remove_points(&mut self) -> Result<(), Failure> {
        if !self.features.flash.is_empty() {
            self.client
                .cortex_flash_point(self.id, probex_runtime::FlashPointOp::ClearAll)
                .map_err(refused)?;
            self.features.flash.clear();
        }
        let points: Vec<_> = self.features.points.keys().copied().collect();
        let mut failures = Vec::new();
        for (watch, address) in points {
            if let Err(error) = self.remove_point(watch, address) {
                failures.push(error.to_string());
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(refused(failures.join(", ")))
        }
    }

    pub(super) fn list_points(&self, watch: bool) {
        let mut points = self
            .features
            .points
            .iter()
            .filter(|((is_watch, _), _)| *is_watch == watch)
            .peekable();
        let hw = if !watch && !self.features.flash.is_empty() {
            self.client
                .cortex_flash_point(self.id, probex_runtime::FlashPointOp::Hardware)
                .ok()
        } else {
            None
        };
        for address in self.features.flash.iter().filter(|_| !watch) {
            let placement = match &hw {
                Some(h) if h.contains(address) => "automatic hardware",
                Some(_) => "Flash software",
                None => "unknown",
            };
            crate::outln!("{address:#010x} {placement} breakpoint");
        }
        if points.peek().is_none() && (watch || self.features.flash.is_empty()) {
            crate::outln!(
                "no session {}",
                if watch { "watchpoints" } else { "breakpoints" }
            );
        }
        for ((_, address), point) in points {
            crate::outln!(
                "{address:#010x} {} (slot {}, handle {})",
                point.description,
                point.slot,
                point.id
            );
        }
    }

    pub(super) fn watch(&mut self, action: &Watch) -> Result<(), Failure> {
        action.validate()?;
        match *action {
            Watch::Set {
                addr,
                access,
                length,
                access_size,
                value,
                value_mask,
            } => {
                if access_size != 0 || value.is_some() || value_mask.is_some() {
                    return Err(Failure::usage(
                        "Cortex-M watchpoints match addresses with --length and --access",
                    ));
                }
                if u16::try_from(length).is_err() || !length.is_power_of_two() || addr % length != 0
                {
                    return Err(Failure::usage("Cortex-M watchpoint length must be a power of two up to 32768 bytes, aligned to the address"));
                }
                let options = WatchpointOptions {
                    length,
                    ..WatchpointOptions::default()
                };
                self.install_point(
                    true,
                    addr,
                    DebugPoint::Watchpoint {
                        address: addr,
                        kind: access.into(),
                        options,
                    },
                    format!("hardware watchpoint ({access:?}, {length} address bytes)"),
                )?;
            }
            Watch::List => self.list_points(true),
            Watch::Clear { addr } => self.remove_point(true, addr)?,
            Watch::Caps => {
                let receipt = self.point(DebugPoint::Inventory)?;
                check_receipt("read comparator capabilities", &receipt)?;
                crate::outln!("FPB hardware breakpoints: {}", receipt.detail & 0xff);
                if receipt.detail & (1 << 24) != 0 {
                    crate::outln!("DWT hardware watchpoints: unavailable while DWT is gated");
                } else {
                    crate::outln!(
                        "DWT hardware watchpoints: {}",
                        (receipt.detail >> 16) & 0xff
                    );
                }
            }
        }
        Ok(())
    }

    pub(super) fn rtt(&mut self, action: &Rtt) -> Result<(), Failure> {
        let (client, id, hz, ap) = (&self.client, self.id, self.hz, self.ap);
        let control_addr = || {
            self.features.control_addr.ok_or_else(|| {
                Failure::usage("supply --rtt-control-addr or run rtt scan in this session")
            })
        };
        match action {
            Rtt::Capture {
                address,
                period_us,
                samples,
                channel,
            } => {
                let rtt = probex_core::ArmCaptureRtt {
                    control_addr: control_addr()?,
                    channel: *channel,
                };
                let result = client
                    .arm_periodic_dump_with_rtt(id, hz, ap, *address, *samples, *period_us, rtt)?;
                let capture = result.capture;
                let cycles_per_period =
                    u64::from(capture.timer_hz) * u64::from(*period_us) / 1_000_000;
                let origin = capture.deadline_origin_cycles.unwrap_or(0);
                let late = capture
                    .samples
                    .iter()
                    .enumerate()
                    .map(|(index, sample)| {
                        sample.cycles - origin - index as u64 * cycles_per_period
                    })
                    .max()
                    .unwrap_or(0);
                let mut intervals = capture
                    .samples
                    .windows(2)
                    .map(|pair| pair[1].cycles - pair[0].cycles);
                let extrema = intervals.next().map(|first| {
                    intervals.fold((first, first), |(min, max), next| {
                        (min.min(next), max.max(next))
                    })
                });
                crate::outln!(
                    "{}",
                    serde_json::json!({
                        "period_us": period_us, "samples": capture.completed, "sample_frames": capture.frame_count,
                        "timer_hz": capture.timer_hz, "max_late_cycles": late, "interval_cycles": extrema,
                        "rtt_channel": channel, "rtt_bytes_during_capture": result.rtt_bytes_during_capture,
                        "rtt_bytes": result.rtt, "rtt_text": String::from_utf8_lossy(&result.rtt),
                    })
                );
            }
            Rtt::Scan { start, length } => {
                self.features.control_addr = None;
                let address = client
                    .arm_rtt_scan(id, hz, ap, *start, *length)?
                    .ok_or_else(|| refused("RTT control block not found"))?;
                self.features.control_addr = Some(address);
                crate::outln!("RTT control block at {address:#010x}");
            }
            Rtt::Status { .. } | Rtt::Channels => {
                let control_addr = control_addr()?;
                let block = client.arm_rtt_channels(id, hz, ap, control_addr)?;
                crate::outln!("RTT control block at {control_addr:#010x}");
                for (direction, channels) in [("up", block.up), ("down", block.down)] {
                    for ch in channels {
                        if let Rtt::Status { channel } = action {
                            if direction != "up" || ch.index != u32::from(*channel) {
                                continue;
                            }
                        }
                        let queued = (u64::from(ch.write_offset) + u64::from(ch.capacity)
                            - u64::from(ch.read_offset))
                            % u64::from(ch.capacity);
                        crate::outln!(
                            "{direction} {} {} ({queued}/{} bytes queued)",
                            ch.index,
                            ch.name.as_deref().unwrap_or(""),
                            ch.capacity
                        );
                        if matches!(action, Rtt::Status { .. }) {
                            return Ok(());
                        }
                    }
                }
                if let Rtt::Status { channel } = action {
                    return Err(Failure::usage(format!(
                        "RTT up-channel {channel} is unavailable"
                    )));
                }
            }
            Rtt::Read { channel, bytes } => {
                if !(1..=32768).contains(bytes) {
                    return Err(Failure::usage("RTT --bytes must be 1 through 32768"));
                }
                let reply =
                    client.arm_rtt_read(id, hz, ap, control_addr()?, *channel, *bytes as u16)?;
                output::print_rtt_bytes(&reply.data);
            }
            Rtt::Write { channel, data, hex } => {
                let bytes = if *hex {
                    dispatch::bytes(data)?
                } else {
                    data.as_bytes().to_vec()
                };
                let count = bytes.len();
                if !(1..=32768).contains(&count) {
                    return Err(Failure::usage("RTT write requires 1 through 32768 bytes"));
                }
                let reply = client.arm_rtt_write(id, hz, ap, control_addr()?, *channel, bytes)?;
                crate::outln!(
                    "wrote {} of {count} bytes to RTT down-channel {channel}",
                    reply.confirmed
                );
                if usize::from(reply.confirmed) != count {
                    return Err(refused("RTT down-channel has insufficient space"));
                }
            }
        }
        Ok(())
    }
}
