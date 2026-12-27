// SPDX-License-Identifier: BSD-3-Clause
//! Opt-in STM32F103ZE, SWD AP0, asynchronous NRZ and ITM port zero.
//! Every attempted edit, including a write with a lost ACK, enters the journal.
use super::{map_err, ClientError, ProberError, RuntimeClient, Session, SessionError};
use probex_core::ProberError::Protocol;
use probex_core::{
    swo_baud::{Rates, Request},
    swo_target::{self, Edit, Snapshot},
    SwoCommand, SwoReply, SwoReport,
};
use std::{
    io::Write,
    path::Path,
    time::{Duration, Instant},
};

pub type SwoDiscovery = (SwoReply, Option<Rates>);
type Result<T, E = ProberError> = std::result::Result<T, E>;
const HZ: u32 = 1_000_000;
const DEMCR: u32 = 0xe000_edfc;
const TRACE: u32 = 1 << 24;
const DBG: u32 = 0xe004_2004;
const TCR: u32 = 0xe000_0e80;
const TER: u32 = 0xe000_0e00;
const DHCSR: u32 = 0xe000_edf0;
const RCC: u32 = 0x4002_1004;

#[derive(Clone, PartialEq, Eq, serde::Serialize)]
pub struct SwoPreview {
    pub baud: probex_core::swo_baud::Plan,
    pub rates: Option<Rates>,
    pub request: Request,
    pub edits: Vec<Edit>,
    pub deferred: bool,
    #[serde(skip)]
    identity: Identity,
    #[serde(skip)]
    snapshot: Option<Snapshot>,
    #[serde(skip)]
    probe: String,
}

#[derive(Clone, PartialEq, Eq)]
struct Identity {
    uid: [u32; 3],
    device: u32,
    clock: u32,
}

fn read(s: &mut Session, address: u32) -> Result<u32> {
    let bytes = s.arm_mem_read(HZ, 0, address, 1)?;
    Ok(u32::from_le_bytes(
        bytes
            .try_into()
            .map_err(|_| Protocol("Invalid AP0 word".into()))?,
    ))
}

fn identity(s: &mut Session) -> Result<Identity> {
    let device = read(s, 0xe004_2000)?;
    let flash = read(s, 0x1fff_f7e0)?;
    let uid = [
        read(s, 0x1fff_f7e8)?,
        read(s, 0x1fff_f7ec)?,
        read(s, 0x1fff_f7f0)?,
    ];
    let clock = read(s, RCC)?;
    if read(s, 0xe000_ed00)? & 0xff00_fff0 != 0x4100_c230
        || device & 0xfff != 0x414
        || matches!(device >> 16, 4867 | 4873 | 5892 | 6406 | 6409)
        || !matches!(flash, 512 | 0xffff_0200)
        || uid == [0; 3]
        || uid == [u32::MAX; 3]
        || clock == u32::MAX
    {
        return Err(Protocol(
            "Expected STM32F103ZE Cortex-M3, 512 KiB on SWD AP0".into(),
        ));
    }
    Ok(Identity { uid, device, clock })
}

fn snapshot(s: &mut Session) -> Result<Snapshot> {
    let demcr = read(s, DEMCR)?;
    if demcr & TRACE == 0 || demcr == u32::MAX {
        return Err(Protocol("Trace gate unavailable".into()));
    }
    Ok(Snapshot {
        demcr,
        dbg_cr: read(s, DBG)?,
        acpr: read(s, 0xe004_0010)?,
        sppr: read(s, 0xe004_00f0)?,
        ffcr: read(s, 0xe004_0304)?,
        tcr: read(s, TCR)?,
        ter: read(s, TER)?,
        lsr: read(s, 0xe000_0fb4)?,
        devid: read(s, 0xe004_0fc8)?,
    })
}

fn preview(s: &mut Session, probe: &str, baud: u32, clock: u32) -> Result<SwoPreview> {
    let (caps, rates) = s
        .arm_swo_capabilities_with_rates()?
        .ok_or_else(|| Protocol("SWO unavailable".into()))?;
    if caps.state != 0 || rates.as_ref().is_some_and(|r| !r.supports(baud)) {
        return Err(Protocol("SWO receiver busy or rate unavailable".into()));
    }
    let request = Request {
        requested_baud: baud,
        max_baud: caps.baud,
        actual_baud: None,
        trace_clock_hz: Some(clock),
        max_divisor: Some(8192),
    };
    let baud = swo_target::plan_baud(request).map_err(Protocol)?;
    if s.arm_swd_probe(HZ)?.ack != 1 {
        return Err(Protocol("SWD attach failed".into()));
    }
    let power = s.arm_dap_power_up(HZ)?;
    if !power.system_powered || !power.debug_powered {
        return Err(Protocol("DAP power unavailable".into()));
    }
    // Establish the reset baseline. DHCSR.S_RESET_ST is read-to-clear.
    if read(s, DHCSR)? == u32::MAX {
        return Err(Protocol("Invalid DHCSR baseline".into()));
    }
    let identity = identity(s)?;
    if read(s, DBG)? & 0xe0 != 0 {
        return Err(Protocol("Trace pins in use".into()));
    }
    let (snapshot, edits) =
        if let Some(gate) = swo_target::trace_gate(read(s, DEMCR)?).map_err(Protocol)? {
            (None, vec![gate])
        } else {
            let snap = snapshot(s)?;
            (
                Some(snap),
                swo_target::plan(request, snap).map_err(Protocol)?.edits,
            )
        };
    if read(s, DHCSR)? & (1 << 25) != 0 {
        return Err(Protocol("Target reset during preview".into()));
    }
    Ok(SwoPreview {
        baud,
        rates,
        request,
        edits,
        deferred: snapshot.is_none(),
        identity,
        snapshot,
        probe: probe.into(),
    })
}

fn combine<T>(result: Result<T>, cleanup: Result<()>) -> Result<T> {
    match (result, cleanup) {
        (result, Ok(())) => result,
        (Ok(_), Err(e)) => Err(e),
        (Err(e), Err(other)) => Err(Protocol(format!("{e}; cleanup: {other}"))),
    }
}

impl RuntimeClient {
    fn with_swo_target<T>(
        &self,
        probe: &str,
        run: impl FnOnce(&mut Session) -> Result<T>,
    ) -> Result<T, ClientError> {
        #[cfg(unix)]
        let mut session = if let super::super::ClientBackend::Daemon(client) = &self.backend {
            let opened = self.attach_arm_swd(probe, HZ, false)?;
            map_err(
                super::initialized(Box::new(super::super::DaemonTunnelTransport {
                    client: client.clone(),
                    session: opened.session,
                    max_payload: 8180,
                }))
                .map_err(SessionError::from),
            )?
        } else {
            self.device_session(probe)?
        };
        #[cfg(not(unix))]
        let mut session = self.device_session(probe)?;
        let result = run(&mut session);
        let result = if session.swo_start_uncertain() || session.swo_capture_id().is_some() {
            result
        } else {
            combine(result, session.release_transport())
        };
        map_err(result.map_err(SessionError::from))
    }

    pub fn preview_swo_target(
        &self,
        probe: &str,
        baud: u32,
        trace_clock_hz: u32,
    ) -> Result<SwoPreview, ClientError> {
        self.with_swo_target(probe, |s| preview(s, probe, baud, trace_clock_hz))
    }

    /// Call only after explicit STM32F103ZE and PB3 consent. Recheck the
    /// preview under the same lease used for START, writes and rollback.
    pub fn record_swo_target(
        &self,
        probe: &str,
        approved: &SwoPreview,
        duration_ms: u64,
        path: &Path,
        cancelled: impl Fn() -> bool,
        mut observe: impl FnMut(&[u8]) -> bool,
    ) -> Result<SwoReport, ClientError> {
        self.with_swo_target(probe, |s| {
            let req = approved.request;
            if cancelled()
                || preview(
                    s,
                    probe,
                    req.requested_baud,
                    req.trace_clock_hz.unwrap_or_default(),
                )? != *approved
                || cancelled()
            {
                return Err(Protocol("Cancelled or stale SWO preview".into()));
            }
            let start = s.arm_swo(SwoCommand::Start {
                baud: req.requested_baud,
            })?;
            let id = start.id;
            let mut target = Target {
                s,
                approved,
                journal: Vec::new(),
                invalid: false,
            };
            let mut stream = Stream { start, bytes: 0 };
            let mut file = None;
            let result = (|| {
                stream.check(&stream.start, 1)?;
                let request = Request {
                    actual_baud: Some(stream.start.baud),
                    ..req
                };
                swo_target::plan_baud(request).map_err(Protocol)?;
                let output = file.insert(std::fs::File::create_new(path).map_err(output_error)?);
                target.configure(request, &cancelled)?;
                let began = Instant::now();
                let mut checked = began;
                loop {
                    let keep = stream.receive(target.s, output, &mut observe, None)?.0;
                    if !keep
                        || cancelled()
                        || (duration_ms != 0
                            && began.elapsed() >= Duration::from_millis(duration_ms))
                    {
                        break;
                    }
                    if checked.elapsed() >= Duration::from_millis(100) {
                        target.guard()?;
                        checked = Instant::now();
                    }
                }
                Ok(())
            })();
            let restored = target.rollback();
            let stopped = stream.stop(
                target.s,
                file.as_mut().filter(|_| result.is_ok()),
                &mut observe,
            );
            let released = target.s.arm_swo(SwoCommand::Release { id }).map(|_| ());
            combine(combine(combine(result, restored), stopped), released)?;
            Ok(SwoReport {
                baud: stream.start.baud,
                bytes: stream.bytes,
            })
        })
    }
}

struct Target<'a> {
    s: &'a mut Session,
    approved: &'a SwoPreview,
    journal: Vec<Edit>,
    invalid: bool,
}

impl Target<'_> {
    fn guard(&mut self) -> Result<()> {
        // A lost DHCSR response may already have cleared S_RESET_ST.
        // Never use a second read to clear uncertainty about target identity.
        let invalid = std::mem::replace(&mut self.invalid, true);
        if invalid
            || identity(self.s)? != self.approved.identity
            || read(self.s, DHCSR)? & (1 << 25) != 0
        {
            return Err(Protocol(
                "Target reset, changed identity or clock; unsafe to restore".into(),
            ));
        }
        self.invalid = false;
        Ok(())
    }

    fn write(&mut self, edit: &Edit, value: u32) -> Result<()> {
        self.s
            .arm_mem_write(HZ, 0, edit.address, &value.to_le_bytes())?;
        let actual = read(self.s, edit.address)?;
        if actual == u32::MAX || (actual ^ value) & edit.mask != 0 {
            return Err(Protocol(format!("{} readback failed", edit.name)));
        }
        Ok(())
    }

    fn apply(&mut self, edit: &Edit, cancelled: &impl Fn() -> bool) -> Result<()> {
        self.guard()?;
        if edit.address != DEMCR && read(self.s, DEMCR)? & TRACE == 0 {
            return Err(Protocol("Trace gate closed during setup".into()));
        }
        if read(self.s, edit.address)? != edit.before || cancelled() {
            return Err(Protocol(format!("Cancelled or stale {}", edit.name)));
        }
        self.journal.push(edit.clone());
        self.write(edit, edit.after)
    }

    fn configure(&mut self, request: Request, cancelled: impl Fn() -> bool) -> Result<()> {
        if self.approved.deferred {
            self.apply(&self.approved.edits[0], &cancelled)?;
        }
        let snap = snapshot(self.s)?;
        if self
            .approved
            .snapshot
            .is_some_and(|expected| snap != expected)
        {
            return Err(Protocol("SWO snapshot changed after START".into()));
        }
        for edit in swo_target::plan(request, snap).map_err(Protocol)?.edits {
            self.apply(&edit, &cancelled)?;
        }
        Ok(())
    }

    fn rollback(&mut self) -> Result<()> {
        // Disable stimulus before waiting for BUSY to clear and restoring TCR.
        if self.journal.last().is_some_and(|e| e.address == TCR) {
            let n = self.journal.len();
            self.journal.swap(n - 1, n - 2);
        }
        while let Some(edit) = self.journal.pop() {
            self.undo(&edit).map_err(|e| {
                Protocol(format!(
                    "Incomplete SWO register recovery at {}: {e}",
                    edit.name
                ))
            })?;
        }
        Ok(())
    }

    fn undo(&mut self, edit: &Edit) -> Result<()> {
        self.guard()?;
        let gate = read(self.s, DEMCR)?;
        if gate & TRACE == 0 && edit.address == DEMCR {
            return Ok(());
        }
        if gate == u32::MAX
            || gate & TRACE == 0
            || read(self.s, DBG)? & 0xc0 != 0
            || read(self.s, TER)? & !1 != 0
            || read(self.s, TCR)? & 0xc1e != 0
        {
            return Err(Protocol("Trace ownership changed".into()));
        }
        let mut current = read(self.s, edit.address)?;
        if edit.address == TCR {
            let begin = Instant::now();
            while current & (1 << 23) != 0 {
                if begin.elapsed() >= Duration::from_millis(100) {
                    return Err(Protocol("ITM busy".into()));
                }
                current = read(self.s, TCR)?;
            }
        }
        let retain = edit.address == DEMCR
            && (read(self.s, 0xe000_1000)? & 0x007f_1001 != 0
                || read(self.s, TCR)? & 1 != 0
                || read(self.s, TER)? != 0);
        let value = swo_target::restore(edit, current, retain).map_err(Protocol)?;
        if current != value {
            self.write(edit, value)?
        }
        Ok(())
    }
}

fn output_error(e: std::io::Error) -> ProberError {
    Protocol(format!("SWO output failed: {e}"))
}

// Auto mode needs access to SWD between START and STOP. Enforce the same
// continuity checks as Session::stream_swo, including the frozen tail.
struct Stream {
    start: SwoReply,
    bytes: u64,
}
impl Stream {
    fn check(&self, r: &SwoReply, state: u8) -> Result<()> {
        if r.flags != 0
            || r.offset != self.bytes as u32
            || r.state != state
            || r.baud != self.start.baud
            || r.capacity != self.start.capacity
        {
            return Err(Protocol("SWO loss or discontinuity".into()));
        }
        Ok(())
    }
    fn receive(
        &mut self,
        s: &mut Session,
        file: &mut std::fs::File,
        observe: &mut impl FnMut(&[u8]) -> bool,
        tail: Option<u32>,
    ) -> Result<(bool, u32)> {
        let r = s.arm_swo(SwoCommand::Read { id: self.start.id })?;
        self.check(&r, if tail.is_some() { 2 } else { 1 })?;
        let n = r.data.len() as u32;
        if (n == 0 && r.remaining > 0) || tail.is_some_and(|left| n + r.remaining != left) {
            return Err(Protocol("Invalid SWO drain count".into()));
        }
        file.write_all(&r.data).map_err(output_error)?;
        self.bytes += u64::from(n);
        let keep = observe(&r.data);
        if n == 0 && keep {
            std::thread::sleep(Duration::from_millis(1))
        }
        Ok((keep, r.remaining))
    }
    fn stop(
        &mut self,
        s: &mut Session,
        file: Option<&mut std::fs::File>,
        observe: &mut impl FnMut(&[u8]) -> bool,
    ) -> Result<()> {
        let stop = s.arm_swo(SwoCommand::Stop { id: self.start.id })?;
        self.check(&stop, 2)?;
        if let Some(file) = file {
            let mut left = stop.remaining;
            while left != 0 {
                left = self.receive(s, file, observe, Some(left))?.1
            }
        }
        Ok(())
    }
}
