// SPDX-License-Identifier: BSD-3-Clause

use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::TcpStream,
    time::{Duration, Instant},
};

use crate::{rsp, script::Script, wire::Ended};
use probex_core::{ArmCoreRegOp as Reg, ArmNativeOp, ArmPointKind, FirmwareStatus};

use probex_cortex::{
    gdb_flash as flash,
    programmer::{Arm, FlashMethod, Progress, Settings, FP_CTRL},
    Range,
};
#[path = "points.rs"]
mod points;

const XPSR: u8 = 25;
// Allow a 16 KiB memory reply to reach the MEM-AP streaming path.
const PACKET: usize = 0x8000;

const RUN_POLL: Duration = Duration::from_millis(2);
const IDLE_TIMEOUT: Duration = Duration::from_millis(25);

trait DebugStream: Read + Write {
    fn set_running(&self, running: bool) -> std::io::Result<()>;
}

impl DebugStream for TcpStream {
    fn set_running(&self, running: bool) -> std::io::Result<()> {
        self.set_read_timeout(Some(if running { RUN_POLL } else { IDLE_TIMEOUT }))
    }
}

pub struct Target {
    pub auto_breakpoints: bool,
    software: Option<points::Options>,
    settings: Settings,
    memory_ap: Option<u8>,
    psoc6: bool,
    flash: Option<flash::Profile>,
    protected: Vec<Range>,
    memory_map: Option<String>,
}

pub enum FlashEvent {
    Started(String),
    Finished(Result<(), String>),
}

impl Target {
    pub fn new(
        settings: Settings,
        memory_ap: Option<u8>,
        method: Option<FlashMethod>,
        protected: Vec<Range>,
    ) -> Result<Self, String> {
        let bindings = method.map(|method| {
            vec![probex_cortex::programmer::batch::Binding::new(
                method, &settings,
            )]
        });
        Self::from_bindings(settings, memory_ap, bindings, protected, None)
    }

    /// Build the GDB memory map from selected Flash banks, protected regions and device RAM.
    pub fn from_bindings(
        settings: Settings,
        memory_ap: Option<u8>,
        bindings: Option<Vec<probex_cortex::programmer::batch::Binding>>,
        protected: Vec<Range>,
        device: Option<&probex_cortex::catalog::Device>,
    ) -> Result<Self, String> {
        let ram = device.map_or(&[][..], |d| d.ram_regions.as_slice());
        let psoc6 = device.is_some_and(|d| d.banks.iter().any(|bank| bank.is_psoc6()));
        let flash = bindings
            .map(|bindings| flash::Profile::from_bindings(bindings, &settings))
            .transpose()?;
        let memory_map = match &flash {
            Some(profile) => Some(profile.memory_map(&protected, ram)),
            None if !protected.is_empty() => Some(flash::memory_map(&protected, ram, &[])),
            None => None,
        };
        Ok(Self {
            auto_breakpoints: false,
            software: None,
            settings,
            memory_ap,
            psoc6,
            flash,
            protected,
            memory_map,
        })
    }

    /// Enable deferred Z0 patching only for a bundled, matching Flash bank.
    pub fn with_flash_breakpoints(
        mut self,
        device: &probex_cortex::catalog::Device,
        path: std::path::PathBuf,
        bank: Option<u32>,
    ) -> Result<Self, String> {
        let flash = self.flash.as_ref().ok_or("Flash programming is disabled")?;
        let options = points::Options::new(device, self.settings.ap, path, bank)?;
        flash.check_span(options.bank()?, true)?;
        if probex_cortex::cortex_patch::attached_view(options.part()).is_some() {
            use probex_cortex::programmer::CortexSecurityState;
            if self.settings.security_state == Some(CortexSecurityState::NonSecure) {
                return Err("Incompatible non-secure Flash breakpoint view".into());
            }
            self.settings.security_state = Some(CortexSecurityState::Disabled);
        }
        self.software = Some(options);
        Ok(self)
    }

    pub fn serve(
        &self,
        stream: TcpStream,
        report: impl FnMut(Progress),
        flash_event: impl FnMut(FlashEvent),
    ) -> Result<Ended, String> {
        let runtime = probex_runtime::RuntimeClient::open();
        self.serve_with_runtime(stream, &runtime, || Ok(()), report, flash_event)
    }

    pub fn serve_with_runtime(
        &self,
        mut stream: TcpStream,
        runtime: &probex_runtime::RuntimeClient,
        check_cancel: impl Fn() -> Result<(), String> + 'static,
        report: impl FnMut(Progress),
        flash_event: impl FnMut(FlashEvent),
    ) -> Result<Ended, String> {
        // RSP writes the ACK and reply separately. Do not hold the reply
        // until the peer's delayed TCP ACK arrives.
        stream.set_nodelay(true).map_err(show)?;
        stream.set_running(false).map_err(show)?;
        let settings = &self.settings;
        check_cancel()?;
        let wire = runtime.open_cortex_wire(&settings.debugger).map_err(show)?;
        let mut arm = Arm::from_wire(
            wire,
            settings.clock_hz,
            settings.link,
            settings.ap,
            self.memory_ap,
        );
        arm.set_cancel_check(check_cancel);
        self.serve_arm(arm, &mut stream, report, flash_event)
    }

    fn serve_arm(
        &self,
        mut arm: Arm<'static>,
        stream: &mut impl DebugStream,
        mut report: impl FnMut(Progress),
        mut flash_event: impl FnMut(FlashEvent),
    ) -> Result<Ended, String> {
        let settings = &self.settings;
        arm.set_dfp_inputs(settings.dfp_inputs.clone());
        arm.debug_connection = true;
        let mut globals = None;
        let script = settings.script.as_ref();
        let mut detached = false;
        let result = (|| {
            let dpidr = arm.attach(script, &mut globals, &mut report)?;
            arm.configure_debug_view(settings.security_state, &settings.core)?;
            arm.check_core(&settings.core)?;
            let initial = arm.core_status()?;
            let was_running = !initial.halted && !initial.lockup && initial.dhcsr & 0x2e == 0;
            arm.halt()?;
            arm.hook(script, "AfterHalt", &mut globals, &mut report)?;
            let mut remote = Remote {
                target: self,
                arm: &mut arm,
                dpidr,
                script,
                globals: &mut globals,
                report: &mut report,
                flash_event: &mut flash_event,
                staged: flash::Transaction::default(),
                breakpoints: BTreeMap::new(),
                fpb_owned: false,
                point_error: false,
                software: Default::default(),
                hit: None,
            };
            let session = remote.run(stream, was_running);
            let cleanup = remote.clear_breakpoints();
            match (session, cleanup) {
                (Err(e), Err(c)) => Err(format!("{e}\nCleanup: {c}")),
                (result, cleanup) => {
                    cleanup?;
                    if let Some(resume) = result? {
                        if resume && arm.halted()? {
                            arm.resume()?;
                        }
                        detached = true;
                    }
                    Ok(())
                }
            }
        })();
        arm.disconnect(script, &mut globals, &mut report, result)?;
        if detached {
            stream.write_all(&rsp::encode(b"OK")).map_err(show)?;
        }
        Ok(Ended::PeerClosed)
    }
}

#[derive(Clone, Copy)]
enum Point {
    Native {
        token: u32,
        slot: u8,
        installed: bool,
    },
    Legacy {
        register: u32,
        original: u32,
    },
}

struct Remote<'a, 'wire> {
    target: &'a Target,
    arm: &'a mut Arm<'wire>,
    dpidr: u32,
    script: Option<&'a Script>,
    globals: &'a mut Option<BTreeMap<String, i64>>,
    report: &'a mut dyn FnMut(Progress),
    flash_event: &'a mut dyn FnMut(FlashEvent),
    staged: flash::Transaction,
    breakpoints: BTreeMap<(u8, u32, u16), Point>,
    fpb_owned: bool,
    point_error: bool,
    software: points::Session,
    hit: Option<u32>,
}

impl Remote<'_, '_> {
    // Only an explicit detach can restore execution. A download may
    // replace the instruction at the old PC, so leave that target stopped.
    fn run(
        &mut self,
        stream: &mut impl DebugStream,
        mut resume: bool,
    ) -> Result<Option<bool>, String> {
        let mut incoming = Vec::new();
        let mut chunk = [0; 4096];
        let mut no_ack = false;
        let mut running = false;
        let mut last_stop = String::from("S05");
        let mut last_reply = Vec::new();
        let mut polled: Option<Instant> = None;
        loop {
            let was_running = running;
            match stream.read(&mut chunk) {
                Ok(0) => return Ok(None),
                Ok(size) => incoming.extend_from_slice(&chunk[..size]),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => return Err(show(e)),
            }
            if incoming.len() > PACKET * 2 {
                return Err("Cortex-M RSP frame exceeds packet limit".into());
            }
            loop {
                let item = match rsp::decode(&incoming) {
                    Ok(Some((item, consumed))) => {
                        incoming.drain(..consumed);
                        item
                    }
                    Ok(None) => break,
                    Err(_) => {
                        if !no_ack {
                            stream.write_all(b"-").map_err(show)?;
                        }
                        let consumed = incoming
                            .iter()
                            .position(|&b| b == b'#')
                            .map_or(incoming.len(), |i| i + 3);
                        incoming.drain(..consumed);
                        continue;
                    }
                };
                let reply = match item {
                    rsp::Decoded::Ack => continue,
                    rsp::Decoded::Nak => {
                        if !no_ack {
                            stream.write_all(&last_reply).map_err(show)?;
                        }
                        continue;
                    }
                    rsp::Decoded::Interrupt => {
                        self.staged = flash::Transaction::default();
                        self.arm.halt()?;
                        self.restore_flash()?;
                        running = false;
                        last_stop = "S02".into();
                        last_stop.to_owned()
                    }
                    rsp::Decoded::Packet(packet) if packet.is_empty() => continue,
                    rsp::Decoded::Packet(packet) => {
                        if !no_ack {
                            stream.write_all(b"+").map_err(show)?;
                        }
                        // vFlashWrite may contain bytes outside UTF-8.
                        let command = std::str::from_utf8(&packet).unwrap_or_default();
                        // A successful step or owned hit may leave a verified patch set
                        // on a stopped target. Restore before downloads or reset.
                        let parked = !running && self.software.rearmed;
                        if parked
                            && (packet.starts_with(b"vFlash") || command.starts_with("qRcmd,"))
                        {
                            self.restore_flash()?;
                        }
                        if self.software.active()
                            && !parked
                            && command != "k"
                            && !command.starts_with("vKill")
                            && command != "D"
                            && !command.starts_with("D;")
                            && command != "?"
                        {
                            "E01".into()
                        } else if packet.starts_with(b"vFlash") {
                            resume = false;
                            if packet == b"vFlashDone" && !running && !self.staged.is_empty() {
                                last_stop = "S05".into();
                            }
                            match self.flash_command(&packet, running) {
                                Ok(reply) => reply,
                                Err(error) => {
                                    // Reject subsequent fragments of the same load, including
                                    // its Done, instead of committing either side of a bad packet.
                                    if packet == b"vFlashDone" {
                                        self.staged = flash::Transaction::default();
                                    } else {
                                        self.staged.reject();
                                    }
                                    (self.report)(Progress::Message(error));
                                    "E01".into()
                                }
                            }
                        } else if command == "QStartNoAckMode" {
                            no_ack = true;
                            "OK".into()
                        } else if command == "k" || command.starts_with("vKill") {
                            self.restore_flash()?;
                            if command != "k" {
                                stream.write_all(&rsp::encode(b"OK")).map_err(show)?;
                            }
                            return Ok(None);
                        } else if command == "D" || command.starts_with("D;") {
                            return Ok(Some(resume));
                        } else if command == "?" {
                            last_stop.to_owned()
                        } else {
                            match self.command(command) {
                                Err(error) if self.software.active() || self.point_error => {
                                    return Err(error)
                                }
                                Ok(Some(reply)) => {
                                    if command.starts_with("qRcmd,") && reply == "OK" {
                                        last_stop = "S05".into();
                                    }
                                    reply
                                }
                                Ok(None) => {
                                    self.staged = flash::Transaction::default();
                                    running = true;
                                    polled = Some(Instant::now());
                                    continue;
                                }
                                Err(error) => {
                                    resume = false;
                                    (self.report)(Progress::Message(error));
                                    "E01".into()
                                }
                            }
                        }
                    }
                };
                if reply == "S05" || reply.starts_with("T05") {
                    last_stop.clone_from(&reply);
                }
                last_reply = rsp::encode(reply.as_bytes());
                stream.write_all(&last_reply).map_err(show)?;
            }
            // Continue already observed the core. Bound subsequent polling even if
            // the peer is continuously sending packets.
            if running && polled.is_none_or(|last| last.elapsed() >= RUN_POLL) {
                let cause = self.arm.halted_dfsr()?;
                polled = Some(Instant::now());
                if let Some(dfsr) = cause {
                    running = false;
                    last_stop = self.finish_stop(dfsr)?;
                    last_reply = rsp::encode(last_stop.as_bytes());
                    stream.write_all(&last_reply).map_err(show)?;
                }
            }
            if running != was_running {
                stream.set_running(running).map_err(show)?;
            }
        }
    }

    fn restore_flash(&mut self) -> Result<(), String> {
        if self.software.active() {
            if self.software.uncertain {
                return Err("Flash state uncertain, retain the backup for inspection".into());
            }
            if !self.arm.halted()? {
                self.arm.halt()?;
            }
            self.software.rearmed = false;
            self.update_flash(true)?;
        }
        Ok(())
    }

    fn update_flash(&mut self, restore: bool) -> Result<(), String> {
        let options = self
            .target
            .software
            .as_ref()
            .ok_or("Missing Flash options")?;
        if self.software.points.is_empty() || self.breakpoints.is_empty() {
            return self.software.update(options, self.arm, restore);
        }
        // Let the probe release its own TRCENA lease. Never disable externally
        // owned trace or bypass the debug FLM context checks.
        let mut watches = Vec::new();
        for (&(kind, address, size), point) in &self.breakpoints {
            if kind == ArmPointKind::Execute as u8 {
                continue;
            }
            if !matches!(
                point,
                Point::Native {
                    installed: true,
                    ..
                }
            ) {
                return Err("Watchpoint needs cleanup before Flash update".into());
            }
            let kind = match kind {
                k if k == ArmPointKind::Write as u8 => ArmPointKind::Write,
                k if k == ArmPointKind::Read as u8 => ArmPointKind::Read,
                k if k == ArmPointKind::Access as u8 => ArmPointKind::Access,
                _ => return Err("Unknown watchpoint kind".into()),
            };
            watches.push((kind, address, size));
        }
        // A failed native operation must end the session before another resume.
        // Session cleanup still owns all outstanding tokens and Flash backups.
        self.point_error = true;
        for &(kind, address, size) in &watches {
            self.breakpoint(kind, address, size, false)?;
        }
        let result = self.software.update(options, self.arm, restore);
        if self.software.uncertain {
            return result;
        }
        for (kind, address, size) in watches {
            if !self.breakpoint(kind, address, size, true)? {
                return Err("Failed to reinstall DWT watchpoint after Flash update".into());
            }
        }
        self.point_error = false;
        result
    }

    fn step_target(&mut self) -> Result<u32, String> {
        if let Some(pc) = self.hit.take() {
            if self
                .target
                .software
                .as_ref()
                .is_some_and(points::Options::is_stm32f103)
            {
                return self.arm.step_restored_f103(pc);
            }
        }
        self.arm.step_with_dfsr()
    }

    fn move_fpb(&mut self, old: u32, new: u32, step: bool) -> Result<u32, String> {
        // Do not accept another run command after an uncertain removal,
        // step or reinstallation. Session teardown cleans up remaining points.
        self.point_error = true;
        let key = (ArmPointKind::Execute as u8, old, 2);
        let point = *self.breakpoints.get(&key).ok_or("Missing FPB breakpoint")?;
        if matches!(
            point,
            Point::Native {
                installed: false,
                ..
            }
        ) {
            return Err("Unconfirmed FPB breakpoint".into());
        }
        let removed = self.remove_point(point)?;
        self.breakpoints.remove(&key);
        if !removed {
            return Err("Stale FPB breakpoint".into());
        }
        let cause = if step { self.arm.step_with_dfsr()? } else { 0 };
        if !self.breakpoint(ArmPointKind::Execute, new, 2, true)? {
            return Err("Failed to rearm FPB breakpoint".into());
        }
        self.point_error = false;
        Ok(cause)
    }

    fn hardware_step(&mut self, single_step: bool) -> Result<Option<u32>, String> {
        if self.software.uncertain {
            return Err("Uncertain breakpoint state".into());
        }
        // Explicit Z1 stops need not populate the Flash hit cache. The
        // client may also have changed PC since the last stop.
        let execute = ArmPointKind::Execute as u8;
        if self.hit.is_none() && !(single_step && self.breakpoints.keys().any(|k| k.0 == execute)) {
            return Ok(None);
        }
        let pc = self.arm.regs(&[Reg::Read(15)])?[0] & !1;
        if self.hit != Some(pc) {
            self.hit = None;
        }
        let automatic = self.software.auto_hw.contains(&pc);
        if single_step && self.breakpoints.contains_key(&(execute, pc, 2))
            || automatic && self.hit.is_some()
        {
            self.hit = None;
            if automatic {
                self.software.heat.hit(pc, false);
            }
            return self.move_fpb(pc, pc, true).map(Some);
        }
        Ok(None)
    }

    fn rebalance(&mut self, pc: u32) -> Result<(), String> {
        let Some(o) = self.target.software.as_ref().filter(|o| o.uses_loader()) else {
            return Ok(());
        };
        if !self.software.points.contains(&pc) {
            return Ok(());
        }
        self.software.heat.hit(pc, true);
        let peers = self.software.auto_hw.iter().copied();
        let points = &self.software.points;
        if let Some(cold) = self.software.heat.select(o.part(), pc, peers, |base| {
            points.iter().any(|&a| o.base(a) == base)
        }) {
            self.move_fpb(cold, pc, false)?;
            self.software.auto_hw.remove(&cold);
            self.software.auto_hw.insert(pc);
            self.software.points.remove(&pc);
            self.software.points.insert(cold);
        }
        Ok(())
    }

    fn step_reply(&mut self) -> Result<String, String> {
        if self.hit.is_none() && self.target.software.is_none() && self.breakpoints.is_empty() {
            if let Some((cause, regs)) = self.arm.try_step_with_registers()? {
                if cause == 1 {
                    return Ok(expedite_registers(regs));
                }
                return Ok(self.stop_reply(cause));
            }
        }
        if let Some(cause) = self.hardware_step(true)? {
            return Ok(self.stop_reply(cause));
        }
        let hit = self.hit;
        if let (Some(pc), Some(options)) = (self.hit, self.target.software.as_ref()) {
            if self.software.displace(options, self.arm, pc)? {
                self.software.heat.hit(pc, false);
                self.hit = None;
                return Ok(self.stop_reply(1));
            }
        }
        // A previous single-step may already have rearmed loader sectors.
        self.restore_flash()?;
        let cause = self.step_target()?;
        let reply = self.stop_reply(cause);
        if cause & 31 == 1
            && self
                .target
                .software
                .as_ref()
                .is_some_and(points::Options::uses_loader)
        {
            if let Some(pc) = hit {
                self.rebalance(pc)?;
            }
            self.update_flash(false)?;
            self.software.rearmed = self.software.active();
        }
        Ok(reply)
    }

    fn continue_target(&mut self) -> Result<Option<String>, String> {
        if self.target.software.is_some() {
            if let Some(cause) = self.hardware_step(false)? {
                if cause & 31 != 1 {
                    return Ok(Some(self.stop_reply(cause)));
                }
            }
            if let Some(pc) = self.hit {
                if self.software.points.contains(&pc)
                    && self.arm.regs(&[Reg::Read(15)])?[0] & !1 == pc
                {
                    let options = self
                        .target
                        .software
                        .as_ref()
                        .ok_or("Missing Flash options")?;
                    if !self.software.displace(options, self.arm, pc)? {
                        self.restore_flash()?;
                        let cause = self.step_target()?;
                        if cause & 31 == 1 {
                            self.rebalance(pc)?;
                        }
                        if cause & !1 != 0 {
                            return Ok(Some(self.stop_reply(cause)));
                        }
                    } else {
                        self.software.heat.hit(pc, false);
                    }
                }
            }
            self.hit = None;
            self.update_flash(false)?;
        }
        self.software.rearmed = false;
        match self.arm.resume_and_poll() {
            Ok(Some(dfsr)) => {
                self.staged = flash::Transaction::default();
                self.finish_stop(dfsr).map(Some)
            }
            Ok(None) => Ok(None),
            Err(error) => {
                self.restore_flash()?;
                Err(error)
            }
        }
    }

    fn finish_stop(&mut self, dfsr: u32) -> Result<String, String> {
        // Removing DWT comparators loses MATCHED and can change slots.
        let reply = self.stop_reply(dfsr);
        if self.software.active() {
            if dfsr & 2 != 0 {
                let pc = self.arm.regs(&[Reg::Read(15)])?[0] & !1;
                self.hit = (self.software.points.contains(&pc)
                    || self.software.auto_hw.contains(&pc))
                .then_some(pc);
            }
            if dfsr == 2
                && self.hit.is_some()
                && self
                    .target
                    .software
                    .as_ref()
                    .is_some_and(points::Options::uses_loader)
            {
                self.software.rearmed = true;
            } else {
                self.restore_flash()?;
            }
        }
        Ok(reply)
    }

    fn stop_reply(&mut self, dfsr: u32) -> String {
        watch_stop(&self.breakpoints, dfsr, |address| {
            self.arm.word(address).ok()
        })
        .unwrap_or_else(|| "S05".into())
    }

    fn flash_command(&mut self, packet: &[u8], running: bool) -> Result<String, String> {
        if !packet.starts_with(b"vFlashErase:")
            && !packet.starts_with(b"vFlashWrite:")
            && packet != b"vFlashDone"
        {
            return Err("Malformed vFlash packet".into());
        }
        let profile = self
            .target
            .flash
            .as_ref()
            .ok_or("GDB Flash programming is unavailable for this session")?;
        if running {
            return Err("Halt the Cortex-M core before programming Flash".into());
        }
        if let Some(data) = packet.strip_prefix(b"vFlashErase:") {
            let (address, length) = pair(std::str::from_utf8(data).map_err(show)?)?;
            self.staged.erase(profile, Range::new(address, length)?)?;
        } else if let Some(data) = packet.strip_prefix(b"vFlashWrite:") {
            let colon = data
                .iter()
                .position(|&b| b == b':')
                .ok_or("Expected vFlashWrite address and data")?;
            let address = hex(std::str::from_utf8(&data[..colon]).map_err(show)?)?;
            let bytes = rsp::unescape(&data[colon + 1..]).map_err(show)?;
            self.staged.write(profile, address, bytes)?;
        } else {
            let (image, erase) = self.staged.finish()?;
            // The loader may reset or reconnect even when programming fails.
            // Release comparators while the old tokens are still meaningful.
            self.clear_breakpoints()?;
            (self.flash_event)(FlashEvent::Started(profile.name().into()));
            self.arm.debug_connection = false;
            let result = profile
                .prepare(&image, &erase, &self.target.settings)
                .and_then(|plan| {
                    plan.program_attached(self.arm, self.dpidr, self.globals, self.report)
                });
            self.arm.debug_connection = true;
            (self.flash_event)(FlashEvent::Finished(result.clone()));
            result?;
        }
        Ok("OK".into())
    }

    fn command(&mut self, command: &str) -> Result<Option<String>, String> {
        if let Some(encoded) = command.strip_prefix("qRcmd,") {
            let bytes = unhex(encoded)?;
            if let Some(check) =
                probex_core::SwdCheck::monitor(std::str::from_utf8(&bytes).map_err(show)?)
            {
                let start = Instant::now();
                let report = self.arm.swd_check(check?)?;
                return Ok(Some(hex_bytes(
                    format!("{report} elapsed_us={}\n", start.elapsed().as_micros()).bytes(),
                )));
            }
        }
        if command.starts_with("qSupported") {
            let mut features = format!(
                "PacketSize={PACKET:x};QStartNoAckMode+;qXfer:features:read+;vContSupported+",
            );
            if self.target.memory_map.is_some() {
                features.push_str(";qXfer:memory-map:read+");
            }
            return Ok(Some(features));
        }
        if let Some(range) = command.strip_prefix("qXfer:features:read:target.xml:") {
            let (offset, length) = pair(range)?;
            return Ok(Some(xml_reply(offset as usize, length as usize)));
        }
        if let Some(range) = command.strip_prefix("qXfer:memory-map:read::") {
            let (offset, length) = pair(range)?;
            return Ok(Some(
                self.target
                    .memory_map
                    .as_ref()
                    .map_or_else(String::new, |xml| {
                        xfer_reply(xml, offset as usize, length as usize)
                    }),
            ));
        }
        let reply = match command {
            "qAttached" => "1".into(),
            "qC" => "QC1".into(),
            "qfThreadInfo" => "m1".into(),
            "qsThreadInfo" => "l".into(),
            "vCont?" => "vCont;c;s".into(),
            "Hg0" | "Hc0" | "Hg1" | "Hc1" | "Hc-1" | "T1" => "OK".into(),
            "g" => hex_bytes(
                self.arm
                    .regs(&core_registers().map(Reg::Read).collect::<Vec<_>>())?
                    .into_iter()
                    .flat_map(u32::to_le_bytes),
            ),
            "vCont;c" | "vCont;c:1" => {
                return self.continue_target();
            }
            "vCont;s" | "vCont;s:1" => self.step_reply()?,
            _ if command.starts_with('c') || command.starts_with('s') => {
                let addr = &command[1..];
                if !addr.is_empty() {
                    self.arm.regs(&[Reg::Write(15, hex(addr)? & !1)])?;
                }
                if command.starts_with('c') {
                    return self.continue_target();
                }
                self.step_reply()?
            }
            _ if command.starts_with('G') => {
                let bytes = unhex(&command[1..])?;
                if bytes.len() != 17 * 4 {
                    return Err("Invalid Cortex-M register block".into());
                }
                let ops = core_registers()
                    .zip(bytes.chunks_exact(4))
                    .map(|(reg, bytes)| {
                        let bytes: [u8; 4] =
                            bytes.try_into().expect("chunks_exact(4) yields four bytes");
                        Reg::Write(reg, u32::from_le_bytes(bytes))
                    })
                    .collect::<Vec<_>>();
                self.arm.regs(&ops)?;
                "OK".into()
            }
            _ if command.starts_with('p') => {
                let reg = register(&command[1..])?;
                hex_bytes(self.arm.regs(&[Reg::Read(reg)])?[0].to_le_bytes())
            }
            _ if command.starts_with('P') => {
                let (reg, value) = command[1..]
                    .split_once('=')
                    .ok_or("Invalid register write")?;
                let value = unhex(value)?
                    .try_into()
                    .map_err(|_| "Expected a 32-bit register value")?;
                self.arm
                    .regs(&[Reg::Write(register(reg)?, u32::from_le_bytes(value))])?;
                "OK".into()
            }
            _ if command.starts_with('m') => {
                let (address, len) = pair(&command[1..])?;
                // An m reply contains only hex digits, with no command header.
                let mut bytes = vec![0; limited(len, 0)?];
                self.arm.debug_memory(address, &mut bytes, true)?;
                hex_bytes(bytes)
            }
            _ if command.starts_with('M') => {
                let (range, bytes) = command[1..].split_once(':').ok_or("Invalid memory write")?;
                let (address, len) = pair(range)?;
                let mut bytes = unhex(bytes)?;
                if bytes.len() != limited(len, command.len() - bytes.len() * 2)? {
                    return Err("Invalid memory write length".into());
                }
                if len == 0 {
                    return Ok(Some("OK".into()));
                }
                let range = Range::new(address, len)?;
                if self
                    .target
                    .protected
                    .iter()
                    .any(|span| span.overlaps(range))
                    || self
                        .target
                        .flash
                        .as_ref()
                        .is_some_and(|profile| profile.overlaps(range))
                {
                    return Err(
                        "Flash must be written through the selected programming method".into(),
                    );
                }
                self.arm.debug_memory(address, &mut bytes, false)?;
                "OK".into()
            }
            _ if matches!(command.as_bytes(), [b'Z' | b'z', b'0'..=b'4', b',', ..]) => {
                let (address, size) = pair(&command[3..])?;
                let (kind, address, size) = point_spec(command.as_bytes()[1], address, size)?;
                if command.as_bytes()[1] == b'0'
                    && self
                        .target
                        .software
                        .as_ref()
                        .is_some_and(|o| o.contains(address))
                {
                    self.restore_flash()?;
                    if self.target.auto_breakpoints {
                        use probex_cortex::cortex_points::{free_fpb, prefer_fpb};
                        let install = command.starts_with('Z');
                        let key = (kind as u8, address, size);
                        if install {
                            self.software.heat.track(address)
                        } else {
                            self.software.heat.forget(address)
                        }
                        if self.software.auto_hw.contains(&address) {
                            if !install {
                                self.breakpoint(kind, address, size, false)?;
                                self.software.auto_hw.remove(&address);
                            }
                            return Ok(Some("OK".into()));
                        }
                        if install && self.breakpoints.contains_key(&key) {
                            return Err(
                                "Address already has an explicit hardware breakpoint".into()
                            );
                        }
                        if install && !self.software.points.contains(&address) {
                            let free = free_fpb(|a| self.arm.word(a))?;
                            let first = if free == 1 {
                                (self.arm.word(address & !3)? >> ((address & 2) * 8)) as u16
                            } else {
                                0
                            };
                            if prefer_fpb(first, free)
                                && self.breakpoint(kind, address, size, true)?
                            {
                                self.software.auto_hw.insert(address);
                                return Ok(Some("OK".into()));
                            }
                        }
                    }
                    if command.starts_with('Z') {
                        self.software.points.insert(address);
                    } else {
                        self.software.points.remove(&address);
                    }
                    "OK".into()
                } else if command.as_bytes()[1] == b'1'
                    && self.target.auto_breakpoints
                    && (self.software.auto_hw.contains(&address)
                        || self.software.points.contains(&address))
                {
                    return Err("Address is owned by an automatic Z0 point".into());
                } else if self.breakpoint(kind, address, size, command.starts_with('Z'))? {
                    "OK".into()
                } else {
                    String::new()
                }
            }
            _ if command == "qRcmd,72657365742068616c74" || command == "qRcmd,7265736574" => {
                if self.script.is_some_and(|s| s.has("ResetTarget")) {
                    self.arm
                        .hook(self.script, "ResetTarget", self.globals, self.report)?;
                    // The old native tokens and legacy comparator contents belong to the pre-reset core.
                    self.software.auto_hw.clear();
                    self.software.heat = Default::default();
                    self.breakpoints.clear();
                    self.hit = None;
                    self.fpb_owned = false;
                    self.arm.halt()?;
                } else if self.target.psoc6 {
                    self.clear_breakpoints()?;
                    self.arm.reset_psoc6(true, Duration::from_secs(3))?;
                } else {
                    return Err("The target profile has no ResetTarget script".into());
                }
                "OK".into()
            }
            _ => String::new(),
        };
        Ok(Some(reply))
    }

    fn breakpoint(
        &mut self,
        kind: ArmPointKind,
        address: u32,
        size: u16,
        install: bool,
    ) -> Result<bool, String> {
        let key = (kind as u8, address, size);
        if !install {
            if let Some(&entry) = self.breakpoints.get(&key) {
                self.remove_point(entry)?;
                self.breakpoints.remove(&key);
            }
            return Ok(true);
        }
        if let Some(point) = self.breakpoints.get(&key) {
            if matches!(
                point,
                Point::Native {
                    installed: false,
                    ..
                }
            ) {
                return Err("Previous install requires cleanup".into());
            }
            return Ok(true);
        }
        if self.arm.native_points_supported()? {
            let r = self.arm.native_point(ArmNativeOp::Install {
                kind,
                address,
                size,
            })?;
            if kind == ArmPointKind::Execute
                && r.status == FirmwareStatus::ResourceConflict
                && self
                    .arm
                    .native_capabilities()?
                    .is_some_and(|caps| r.fpb_full(caps))
            {
                return Err("No free hardware breakpoint comparator".into());
            }
            if r.status == FirmwareStatus::Unavailable
                && r.cleanup == FirmwareStatus::Ok
                && r.point_slot().is_none()
            {
                return Ok(false);
            }
            if r.token != 0 && r.point_slot().is_some() {
                self.breakpoints.insert(
                    key,
                    Point::Native {
                        token: r.token,
                        slot: (r.detail >> 8) as u8,
                        installed: r.status == FirmwareStatus::Ok
                            && r.cleanup == FirmwareStatus::Ok,
                    },
                );
            }
            if r.status != FirmwareStatus::Ok
                || r.cleanup != FirmwareStatus::Ok
                || r.token == 0
                || r.point_slot().is_none()
            {
                return Err(format!("Native install failed: {r:?}"));
            }
        } else {
            if kind != ArmPointKind::Execute {
                return Ok(false);
            }
            let (register, original, enabled) = self.arm.install_breakpoint(address)?;
            self.breakpoints
                .insert(key, Point::Legacy { register, original });
            self.fpb_owned |= enabled;
        }
        Ok(true)
    }
    /// A stale native token is already gone for cleanup, but cannot authorize a step.
    fn remove_point(&mut self, point: Point) -> Result<bool, String> {
        match point {
            Point::Legacy { register, original } => {
                self.arm.write_word(register, original).map(|()| true)
            }
            Point::Native {
                token: point_id, ..
            } => {
                let r = self.arm.native_point(ArmNativeOp::Remove { point_id })?;
                // A reset may have invalidated the token before the host noticed.
                let gone = r.status == FirmwareStatus::Unavailable && r.point_slot().is_none();
                if (!gone && r.status != FirmwareStatus::Ok) || r.cleanup != FirmwareStatus::Ok {
                    return Err(format!("Native removal failed: {r:?}"));
                }
                Ok(!gone)
            }
        }
    }

    fn clear_breakpoints(&mut self) -> Result<(), String> {
        self.restore_flash()?;
        self.software.auto_hw.clear();
        self.software.heat = Default::default();
        self.software.points.clear();
        self.hit = None;
        let mut first_error = None;
        for (key, point) in std::mem::take(&mut self.breakpoints) {
            if let Err(error) = self.remove_point(point) {
                self.breakpoints.insert(key, point);
                first_error.get_or_insert(error);
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        if self.fpb_owned {
            self.arm.write_word(FP_CTRL, 2)?;
            self.fpb_owned = false;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "gdb_flash_tests.rs"]
mod flash_tests;

fn show(error: impl std::fmt::Display) -> String {
    error.to_string()
}
fn hex(value: &str) -> Result<u32, String> {
    u32::from_str_radix(value, 16).map_err(show)
}
// FUNCTION.MATCHED is read-to-clear. Consume every owned match once and
// let the RSP loop cache the resulting stop packet for subsequent queries.
fn watch_stop(
    points: &BTreeMap<(u8, u32, u16), Point>,
    dfsr: u32,
    mut word: impl FnMut(u32) -> Option<u32>,
) -> Option<String> {
    let watches = points.iter().filter_map(|(&(kind, address, size), point)| {
        let Point::Native {
            slot,
            installed: true,
            ..
        } = *point
        else {
            return None;
        };
        let reason = match kind {
            k if k == ArmPointKind::Write as u8 => "watch",
            k if k == ArmPointKind::Read as u8 => "rwatch",
            k if k == ArmPointKind::Access as u8 => "awatch",
            _ => return None,
        };
        Some((slot, kind, address, size, reason))
    });
    if dfsr & (1 << 2) == 0 {
        return None;
    }
    let mut hit = None;
    let mut ambiguous = false;
    for (slot, kind, address, size, reason) in watches {
        let base = 0xe000_1020 + 16 * u32::from(slot);
        let Some(function) = word(base + 8) else {
            ambiguous = true;
            continue;
        };
        if function & (1 << 24) == 0 {
            continue;
        }
        if hit.is_some()
            || function & 15 != u32::from(kind) + 3
            || word(base) != Some(address)
            || word(base + 4) != Some(size.trailing_zeros())
        {
            ambiguous = true;
        } else {
            hit = Some(format!("T05{reason}:{address:x};"));
        }
    }
    if ambiguous {
        None
    } else {
        hit
    }
}

fn point_spec(code: u8, address: u32, size: u32) -> Result<(ArmPointKind, u32, u16), String> {
    let kind = match code {
        b'0' | b'1' if matches!(size, 2..=4) => {
            return Ok((ArmPointKind::Execute, address & !1, 2))
        }
        b'2' => ArmPointKind::Write,
        b'3' => ArmPointKind::Read,
        b'4' => ArmPointKind::Access,
        _ => return Err("Invalid Thumb breakpoint size".into()),
    };
    if !size.is_power_of_two() || address & (size - 1) != 0 || size > u32::from(u16::MAX) {
        return Err("Invalid DWT range".into());
    }
    Ok((kind, address, size as u16))
}

fn pair(value: &str) -> Result<(u32, u32), String> {
    let (a, b) = value
        .split_once(',')
        .ok_or("Expected two hexadecimal fields")?;
    Ok((hex(a)?, hex(b)?))
}
fn limited(len: u32, header: usize) -> Result<usize, String> {
    let len = len as usize;
    if header > PACKET || len > (PACKET - header) / 2 {
        Err("Cortex-M RSP request exceeds packet limit".into())
    } else {
        Ok(len)
    }
}
fn unhex(value: &str) -> Result<Vec<u8>, String> {
    if !value.is_ascii() || !value.len().is_multiple_of(2) {
        return Err("Invalid hexadecimal payload".into());
    }
    (0..value.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&value[i..i + 2], 16).map_err(show))
        .collect()
}
fn hex_bytes(bytes: impl IntoIterator<Item = u8>) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for byte in bytes {
        write!(out, "{byte:02x}").unwrap();
    }
    out
}
// Supply the stopped register file directly in the GDB T packet.
// RSP uses register number 0x19 for xPSR, while DCRSR uses selector 16.
fn expedite_registers(regs: [u32; 17]) -> String {
    use std::fmt::Write as _;
    let mut stop = String::from("T05");
    for (number, value) in (0..16).chain([0x19]).zip(regs) {
        write!(stop, "{number:02x}:{};", hex_bytes(value.to_le_bytes())).unwrap();
    }
    stop
}

#[test]
fn step_reply_encodes_core_registers_and_xpsr() {
    let regs = std::array::from_fn(|n| n as u32);
    let reply = expedite_registers(regs);
    assert!(reply.starts_with("T0500:00000000;01:01000000;"));
    assert!(reply.ends_with("0f:0f000000;19:10000000;"));
}

fn core_registers() -> impl Iterator<Item = u8> {
    (0..16).chain(std::iter::once(16))
}
fn register(value: &str) -> Result<u8, String> {
    match hex(value)? {
        reg @ 0..=15 => Ok(reg as u8),
        reg if reg == u32::from(XPSR) => Ok(16),
        _ => Err("Unknown Cortex-M register".into()),
    }
}
fn xml_reply(offset: usize, length: usize) -> String {
    use std::fmt::Write as _;
    let mut xml = String::from(
        "<?xml version=\"1.0\"?><!DOCTYPE target SYSTEM \"gdb-target.dtd\"><target><architecture>arm</architecture><feature name=\"org.gnu.gdb.arm.m-profile\">",
    );
    for i in 0..13 {
        write!(xml, "<reg name=\"r{i}\" bitsize=\"32\"/>").unwrap();
    }
    xml.push_str("<reg name=\"sp\" bitsize=\"32\" type=\"data_ptr\"/><reg name=\"lr\" bitsize=\"32\"/><reg name=\"pc\" bitsize=\"32\" type=\"code_ptr\"/>");
    write!(
        xml,
        "<reg name=\"xpsr\" bitsize=\"32\" regnum=\"{XPSR}\"/></feature></target>"
    )
    .unwrap();
    xfer_reply(&xml, offset, length)
}

fn xfer_reply(xml: &str, offset: usize, length: usize) -> String {
    let from = offset.min(xml.len());
    let to = from.saturating_add(length.min(PACKET - 1)).min(xml.len());
    format!(
        "{}{}",
        if to == xml.len() { 'l' } else { 'm' },
        &xml[from..to]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gdb_can_read_a_full_hex_reply_without_expanding_the_write_limit() {
        assert_eq!(limited(0x4000, 0).unwrap() * 2, PACKET);
        assert!(limited(0x4001, 0).is_err());
        assert!(limited(0x4000, 32).is_err());
    }

    #[test]
    fn cortex_routing_matches_the_gdb_target_description() {
        let actual = core_registers().collect::<Vec<_>>();
        let expected = (0..16).chain([register("19").unwrap()]).collect::<Vec<_>>();
        assert_eq!(actual, expected);
        assert!(register("10").is_err());
        let mut xml = String::new();
        loop {
            let reply = xml_reply(xml.len(), 41);
            xml.push_str(&reply[1..]);
            if reply.starts_with('l') {
                break;
            }
        }
        let doc = roxmltree::Document::parse(&xml[xml.find("<target>").unwrap()..]).unwrap();
        assert!(xml.contains("org.gnu.gdb.arm.m-profile"));
        assert!(xml.contains("name=\"xpsr\" bitsize=\"32\" regnum=\"25\""));
        assert_eq!(
            doc.descendants().filter(|n| n.has_tag_name("reg")).count(),
            17
        );
    }
}
