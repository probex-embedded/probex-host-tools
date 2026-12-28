// SPDX-License-Identifier: BSD-3-Clause

mod core_info;
mod ram_speed;
mod session_features;

// Give the backend a sustained stream of frames. With a 4092-byte body,
// every previous 4096-byte batch ended in a 16-byte request and a drain.
const MEMORY_BATCH: usize = 64 * 1024;

use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::time::Duration;

use probex_core::{Apv2Action, ArmCoreRegOp, ArmCoreStatus, FirmwareStatus};
use probex_cortex::{
    profile::{self, Profile},
    programmer::{ArmLink, CortexSecurityState, Progress},
};
use probex_proto::{ClientError, DaemonError, FlashOutcome, FlashPlan, SessionId};
use probex_runtime::{CoreControl, CoreControlResult, DebugTarget, RuntimeClient};

use session_features::SessionFeatures;

use crate::{dispatch, output, shell, Cli, Command, Failure, Mode};

fn trustzone_core(core: &str) -> bool {
    CortexSecurityState::Disabled
        .security_view_for_core(core)
        .is_some()
}

pub(super) fn run(cli: &Cli, link: ArmLink) -> Result<(), Failure> {
    if matches!(cli.command, Some(Command::Devices)) {
        let mut output = Vec::new();
        profile::list_devices(cli.dfp.as_deref(), &mut output).map_err(refused)?;
        crate::output::emit(format_args!("{}", String::from_utf8_lossy(&output)), false);
        return Ok(());
    }
    if cli.hart != 0 || cli.mode != Mode::Direct {
        return Err(Failure::usage("Cortex-M uses --ap in direct mode"));
    }
    if let Some(Command::Swo { action }) = &cli.command {
        if !matches!(link, ArmLink::Swd) {
            return Err(Failure::usage("SWO requires SWD, not Arm JTAG"));
        }
        let client = RuntimeClient::open_with_policy(cli.daemon_policy()?)?;
        return crate::swo::run(&client, &cli.probe, action.clone());
    }
    if let Some(Command::SwdCheck { count }) = cli.command {
        if !matches!(link, ArmLink::Swd) {
            return Err(Failure::usage("swd-check requires --transport swd"));
        }
        let check = probex_core::SwdCheck::new(count).map_err(Failure::usage)?;
        let hz = cli.clock_hz.filter(|&hz| hz != 0).unwrap_or(1_000_000);
        let client = RuntimeClient::open_with_policy(cli.daemon_policy()?)?;
        let mut wire = client.open_cortex_wire(&cli.probe)?;
        let result = (|| {
            let probe = wire.arm_swd_probe(hz).map_err(refused)?;
            if probe.ack != 1 {
                return Err(refused("SWD probe did not acknowledge"));
            }
            let start = std::time::Instant::now();
            let report = wire.swd_check(hz, check).map_err(refused)?;
            Ok((report, start.elapsed().as_micros()))
        })();
        let release = wire.release_transport();
        let (report, elapsed) = result?;
        release.map_err(refused)?;
        crate::outln!("{report} elapsed_us={elapsed}");
        return Ok(());
    }
    if let Some(Command::Flash {
        image,
        base,
        no_verify,
        board,
        flash_bank,
        dry_run,
    }) = cli.command.as_ref()
    {
        if *no_verify {
            return Err(Failure::usage(
                "Cortex-M programming always verifies the written bytes",
            ));
        }
        let part = cli
            .device
            .as_deref()
            .ok_or_else(|| Failure::usage("Cortex-M flashing requires --device"))?;
        let profile = load_profile(cli, part)?.with_flash_board(board);
        let link = profile.resolve_link(link, cli.bypass_ir_bits);
        let mut settings = profile
            .settings(
                cli.probe.clone(),
                cli.clock_hz.unwrap_or(1_000_000),
                link,
                cli.ap,
                None,
            )
            .map_err(Failure::usage)?;
        settings.security_state = cli
            .trustzone_disabled
            .then_some(CortexSecurityState::Disabled);
        let address = base.as_deref().map(dispatch::address).transpose()?;
        let bank = flash_bank.as_deref().map(dispatch::address).transpose()?;
        if *dry_run {
            profile
                .flash(
                    settings,
                    None,
                    image.clone(),
                    address,
                    bank,
                    true,
                    report_flash,
                )
                .map_err(refused)?;
        } else {
            let mut runtime = probex_runtime::RuntimeClient::open_with_policy(cli.daemon_policy()?)
                .map_err(Failure::from)?;
            if runtime.is_daemon() {
                let (debugger, clock_hz, link) =
                    (settings.debugger.clone(), settings.clock_hz, settings.link);
                let (plan, payloads) =
                    daemon_cortex_plan(&profile, settings, image.clone(), address, bank)?;
                let session = match link {
                    ArmLink::Swd => {
                        runtime
                            .attach_arm_swd(&debugger, clock_hz, false)
                            .map_err(Failure::from)?
                            .session
                    }
                    ArmLink::Jtag { bypass_ir_bits } => {
                        runtime
                            .attach_arm_jtag(&debugger, clock_hz, bypass_ir_bits, false)
                            .map_err(Failure::from)?
                            .session
                    }
                };
                let outcome = runtime.flash_transaction(session, plan, &payloads);
                let _ = runtime.detach_on_exit(session);
                match outcome.map_err(Failure::from)? {
                    FlashOutcome::Completed { verified, .. } if verified => {}
                    FlashOutcome::Completed { .. } => {
                        return Err(refused("Cortex-M Flash verification did not complete"))
                    }
                    other => {
                        return Err(refused(format!(
                            "Cortex-M Flash transaction did not complete: {other:?}"
                        )))
                    }
                }
            } else {
                let wire = runtime
                    .open_cortex_wire(&settings.debugger)
                    .map_err(Failure::from)?;
                profile
                    .flash(
                        settings,
                        Some(wire),
                        image.clone(),
                        address,
                        bank,
                        false,
                        report_flash,
                    )
                    .map_err(refused)?;
            }
        }
        if *dry_run {
            crate::outln!("Image and Flash geometry verified");
        } else {
            crate::outln!("Flash programmed and verified");
        }
        return Ok(());
    }
    let profile = cli
        .device
        .as_deref()
        .map(|part| load_profile(cli, part))
        .transpose()?;
    let link = profile
        .as_ref()
        .map_or(link, |p| p.resolve_link(link, cli.bypass_ir_bits));
    let ap = cli
        .ap
        .or_else(|| profile.as_ref().map(|p| p.device().ap))
        .unwrap_or(0);
    let core = profile
        .as_ref()
        .map(|p| p.device().core.as_str())
        .or(cli.core.as_deref());
    let core_hint = core.or(cli.processor.as_deref());
    let route = profile
        .as_ref()
        .map(|p| p.device().debug_route(ap))
        .transpose()
        .map_err(Failure::usage)?
        .flatten();
    use probex_runtime::TargetLink;
    let target = match (route, link) {
        (Some(route), _) => TargetLink::apv2_debug(
            route,
            matches!(link, ArmLink::Swd),
            cli.trustzone_disabled && core.is_none_or(trustzone_core),
        )
        .map_err(Failure::usage)?,
        _ if cli.trustzone_disabled && core.is_none_or(trustzone_core) => {
            TargetLink::ArmV1Disabled {
                ap,
                jtag_bypass: match link {
                    ArmLink::Swd => None,
                    ArmLink::Jtag { bypass_ir_bits } => Some(bypass_ir_bits),
                },
            }
        }
        (_, ArmLink::Swd) => TargetLink::ArmSwd { ap },
        (_, ArmLink::Jtag { bypass_ir_bits }) => TargetLink::ArmJtag { ap, bypass_ir_bits },
    };
    let open = || {
        ArmSession::open(
            &cli.probe,
            cli.clock_hz.unwrap_or(1_000_000),
            link,
            ap,
            cli.rtt_control_addr,
            cli.daemon_policy()?,
            target,
        )
    };
    let execute_command = |held: &mut Option<ArmSession>, command: &Command| {
        if let Command::Reset { kind, halt } = command {
            if !profile
                .as_ref()
                .is_some_and(|p| p.device().banks.iter().any(|b| b.is_psoc6()))
            {
                return Err(Failure::usage(
                    "Cortex-M reset requires a built-in PSoC 6 --device",
                ));
            }
            if kind.as_deref().is_some_and(|kind| kind != "soft") {
                return Err(Failure::usage(
                    "PSoC 6 supports only --kind soft (SYSRESETREQ)",
                ));
            }
            // A reset invalidates the session's point tokens. Reattach on the next command.
            close_session(held)?;
            let runtime = RuntimeClient::open_with_policy(cli.daemon_policy()?)?;
            let wire = runtime.open_cortex_wire(&cli.probe)?;
            let mut arm = probex_cortex::programmer::Arm::from_wire(
                wire,
                cli.clock_hz.unwrap_or(1_000_000),
                link,
                ap,
                Some(0),
            );
            arm.reset_psoc6(*halt, Duration::from_secs(3))
                .map_err(refused)?;
            crate::outln!(
                "PSoC 6 system reset confirmed, AP{ap} {}",
                if *halt { "halted" } else { "running" }
            );
            return Ok(());
        }
        check_command(command)?;
        if held.is_none() {
            *held = Some(open()?);
        }
        let session = held.as_mut().expect("attached session");
        execute(cli, link, core_hint, session, command)
    };
    let script = match cli.command.as_ref() {
        Some(Command::Run { file }) => Some(file.as_path()),
        Some(Command::Shell) => None,
        None if cli.interactive() => None,
        Some(command) => {
            if matches!(
                command,
                Command::Break { .. }
                    | Command::Unbreak { .. }
                    | Command::Watch {
                        action: crate::watch::Watch::Set { .. } | crate::watch::Watch::Clear { .. }
                    }
            ) {
                return Err(Failure::usage(
                    "use shell or run for session-owned Cortex-M points",
                ));
            }
            let mut active = None;
            let result = execute_command(&mut active, command);
            return match (result, close_session(&mut active)) {
                (Err(e), Err(c)) => Err(e.context(format!("session cleanup failed ({c})"))),
                (r, c) => r.and(c),
            };
        }
        None => {
            return Err(Failure::usage(
                "select a Cortex-M command such as core-info",
            ))
        }
    };
    run_commands(cli, script, execute_command)
}

fn daemon_cortex_plan(
    profile: &Profile,
    settings: probex_cortex::programmer::Settings,
    image_path: std::path::PathBuf,
    address: Option<u32>,
    bank: Option<u32>,
) -> Result<(FlashPlan, Vec<Vec<u8>>), Failure> {
    profile
        .daemon_plan(settings, &image_path, address, bank)
        .map_err(Failure::usage)
}

fn check_command(command: &Command) -> Result<(), Failure> {
    match command {
        Command::Halt(opts) | Command::Step { opts, .. } | Command::WaitStop { opts, .. }
            if opts.enabled() =>
        {
            Err(Failure::usage("stop context requires RISC-V"))
        }
        Command::RamSpeed { method, .. } => {
            if *method != crate::RamMethod::Auto {
                return Err(Failure::usage(
                    "Cortex-M ram-speed requires --method auto (MEM-AP)",
                ));
            }
            // Share alignment, length and overflow checks with the RISC-V CLI.
            crate::to_invocation(command).map(|_| ())
        }
        Command::Connect
        | Command::CoreInfo
        | Command::Status
        | Command::Read { .. }
        | Command::Write { .. }
        | Command::Regs { .. }
        | Command::RegsWrite { .. }
        | Command::Halt(_)
        | Command::Resume { if_stop: None }
        | Command::Step { .. }
        | Command::Break { .. }
        | Command::Unbreak { .. }
        | Command::Breaks
        | Command::Watch { .. }
        | Command::WaitStop { .. }
        | Command::Rtt { .. } => Ok(()),
        _ => Err(Failure::usage(
            "command unavailable on Cortex-M with the selected transport",
        )),
    }
}

fn run_commands(
    cli: &Cli,
    script: Option<&Path>,
    execute: impl Fn(&mut Option<ArmSession>, &Command) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let interactive = script.is_none() && cli.interactive();
    let mut reader: Box<dyn BufRead> = match script {
        Some(path) => Box::new(BufReader::new(
            std::fs::File::open(path)
                .map_err(|error| Failure::usage(format!("{}: {error}", path.display())))?,
        )),
        None => Box::new(io::stdin().lock()),
    };
    let mut session: Option<ArmSession> = None;
    let mut number = 0;
    let result = (|| loop {
        if interactive {
            eprint!("probex[Arm @ {}]> ", cli.probe);
            io::stderr().flush().map_err(refused)?;
        }
        let mut line = String::new();
        if reader.read_line(&mut line).map_err(refused)? == 0 {
            return Ok(());
        }
        number += 1;
        let command = shell::strip_comment(&line).trim();
        if matches!(command, "quit" | "exit") {
            return Ok(());
        }
        let result = (|| match command {
            "" => Ok(()),
            "disconnect" => close_session(&mut session),
            command => match shell::parse_command(command)? {
                Ok(command) => execute(&mut session, &command),
                Err(help) => {
                    crate::out!("{help}");
                    Ok(())
                }
            },
        })();
        if let Err(error) = result {
            let error = error.context(format!("line {number}"));
            if !interactive {
                return Err(error);
            }
            eprintln!("{error}");
        }
    })();
    let cleanup = close_session(&mut session);
    match (result, cleanup) {
        (Err(error), Err(cleanup)) => {
            Err(error.context(format!("session cleanup failed ({cleanup})")))
        }
        (result, cleanup) => result.and(cleanup),
    }
}

fn close_session(session: &mut Option<ArmSession>) -> Result<(), Failure> {
    if let Some(mut active) = session.take() {
        active.remove_points()?;
        active.restore_view()?;
    }
    Ok(())
}

fn execute(
    cli: &Cli,
    link: ArmLink,
    core_hint: Option<&str>,
    session: &mut ArmSession,
    command: &Command,
) -> Result<(), Failure> {
    let (hz, ap) = (session.hz, session.ap);
    if session.apv2.is_some()
        && matches!(
            command,
            Command::Break { flash: true, .. }
                | Command::Break { auto: true, .. }
                | Command::Watch { .. }
                | Command::Rtt { .. }
        )
    {
        return Err(Failure::usage("This command requires an APSEL session"));
    }
    match command {
        Command::Connect | Command::CoreInfo => {
            let cpuid = session.word(core_info::CPUID)?;
            if cpuid == 0 || cpuid == u32::MAX {
                return Err(refused(format!(
                    "invalid Cortex-M CPUID {cpuid:#010x} on AP {ap}"
                )));
            }
            let detailed = matches!(command, Command::CoreInfo);
            let mut info = core_info::read_info(
                cpuid,
                core_hint,
                detailed,
                |address| session.word(address).ok(),
                |count| {
                    let bytes = session.read_words(core_info::FP_COMP0, count).ok()?;
                    if bytes.len() != count as usize * 4 {
                        return None;
                    }
                    Some(
                        bytes
                            .chunks_exact(4)
                            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                            .collect(),
                    )
                },
            );
            info["device"] = serde_json::json!(cli.device);
            info["transport"] = serde_json::json!(if matches!(link, ArmLink::Swd) {
                "swd"
            } else {
                "arm-jtag"
            });
            info["ap"] = serde_json::json!(ap);
            if let Some(base) = session.apv2 {
                info["apv2_base"] = serde_json::json!(base);
            }
            info["clock_hz"] = serde_json::json!(hz);
            info["debug_port_id"] = serde_json::json!(format!("{:#010x}", session.debug_port_id));
            crate::outln!("{}", serde_json::to_string_pretty(&info).map_err(refused)?);
        }
        Command::Status => show_status(session.status()?),
        Command::Halt(_) => show_status(session.control(Apv2Action::Halt, 1)?),
        Command::Resume { .. } => show_status(session.control(Apv2Action::Resume, 1)?),
        Command::Step { n, .. } => show_status(session.control(Apv2Action::Step, *n)?),
        Command::RamSpeed {
            addr, len, runs, ..
        } => {
            ram_speed::run(session, link, dispatch::address(addr)?, *len, *runs)?;
        }
        Command::Read { addr, len } => {
            let addr = dispatch::address(addr)?;
            aligned(addr, *len)?;
            for offset in (0..*len).step_by(MEMORY_BATCH) {
                let count = (*len - offset).min(MEMORY_BATCH as u32);
                let data =
                    session
                        .read_words(addr + offset, count / 4)
                        .map_err(|err| {
                            match err {
                        ClientError::Daemon(DaemonError::Firmware {
                            status: probex_proto::FirmwareStatus::IoFault,
                            ..
                        }) if !cli.trustzone_disabled && core_hint.is_some_and(trustzone_core) => {
                            Failure::from(err).context(
                                "If TrustZone is disabled on this target, use --trustzone-disabled"
                                    .into(),
                            )
                        }
                        _ => Failure::from(err),
                    }
                        })?;
                if data.len() != count as usize {
                    return Err(refused("short Cortex-M memory read"));
                }
                output::hex_dump(addr + offset, &data);
            }
        }
        Command::Write { addr, bytes } => {
            let addr = dispatch::address(addr)?;
            let data = dispatch::bytes(bytes)?;
            let size = u32::try_from(data.len()).map_err(refused)?;
            aligned(addr, size)?;
            for (index, piece) in data.chunks(MEMORY_BATCH).enumerate() {
                session.write_words(addr + (index * MEMORY_BATCH) as u32, piece.to_vec())?;
            }
            crate::outln!("wrote {size} bytes at {addr:#010x}");
        }
        Command::Regs { names } => {
            let names = if names.is_empty() {
                (0..13)
                    .map(|n| format!("r{n}"))
                    .chain(["sp", "lr", "pc", "xpsr"].into_iter().map(str::to_owned))
                    .collect()
            } else {
                names.clone()
            };
            let ops = names
                .iter()
                .map(|name| register(name).map(ArmCoreRegOp::Read))
                .collect::<Result<Vec<_>, _>>()?;
            for (name, value) in names.iter().zip(session.registers(ops)?) {
                crate::outln!("{name:<8} {value:#010x}");
            }
        }
        Command::RegsWrite { writes } => {
            let ops = writes
                .iter()
                .map(|(name, value)| register(name).map(|reg| ArmCoreRegOp::Write(reg, *value)))
                .collect::<Result<Vec<_>, _>>()?;
            session.registers(ops)?;
        }
        Command::Break {
            addr, flash, auto, ..
        } if *flash || *auto => {
            if cli.device.is_none()
                || cli.dfp.is_some()
                || ap != 0
                || !matches!(link, ArmLink::Swd)
                || session.client.is_daemon()
            {
                return Err(Failure::usage(
                    "Flash points require --daemon off --device <device> over SWD AP0",
                ));
            }
            let address = dispatch::address(addr)?;
            let device = cli.device.as_deref().unwrap();
            session.install_flash_point(device, address, *auto)?;
        }
        Command::Break { addr, .. } => session.install_breakpoints(addr)?,
        Command::Unbreak { addr } => session.remove_point(false, dispatch::address(addr)?)?,
        Command::Breaks => session.list_points(false),
        Command::Watch { action } => session.watch(action)?,
        Command::Rtt { action } => {
            if matches!(action, crate::commands::Rtt::Capture { .. })
                && !matches!(link, ArmLink::Swd)
            {
                return Err(Failure::usage("rtt capture requires --transport swd"));
            }
            session.rtt(action)?;
        }
        Command::WaitStop { timeout_ms, .. } => session.wait_stop(*timeout_ms)?,
        _ => unreachable!("unsupported Cortex-M commands are rejected before attach"),
    }
    Ok(())
}

struct ArmSession {
    client: RuntimeClient,
    id: SessionId,
    hz: u32,
    ap: u8,
    apv2: Option<u64>,
    debug_port_id: u32,
    features: SessionFeatures,
    saved_view: Option<probex_cortex::debug_view::SavedView>,
}

fn load_profile(cli: &Cli, part: &str) -> Result<Profile, Failure> {
    Profile::load_target(
        part,
        cli.vendor.as_deref(),
        cli.core.as_deref(),
        cli.processor.as_deref(),
        cli.ap,
        cli.dfp.as_deref(),
    )
    .map_err(Failure::usage)
}

impl ArmSession {
    fn open(
        probe: &str,
        clock_hz: u32,
        link: ArmLink,
        ap: u8,
        rtt_control_addr: Option<u32>,
        daemon_policy: probex_proto::DaemonPolicy,
        target: probex_runtime::TargetLink,
    ) -> Result<Self, Failure> {
        let client = RuntimeClient::open_with_policy(daemon_policy).map_err(Failure::from)?;
        let (id, hz, debug_port_id) = match link {
            ArmLink::Swd => {
                let opened = client.attach_arm_swd(probe, clock_hz, true)?;
                (opened.session, opened.clock_hz, opened.dpidr)
            }
            ArmLink::Jtag { bypass_ir_bits } => {
                let opened = client.attach_arm_jtag(probe, clock_hz, bypass_ir_bits, true)?;
                (opened.session, opened.clock_hz, opened.idcode)
            }
        };
        let mut session = Self {
            apv2: None,
            client,
            id,
            hz,
            ap,
            debug_port_id,
            features: SessionFeatures::new(rtt_control_addr),
            saved_view: None,
        };
        if let Some(route) = target.apv2_route() {
            session.apv2 = Some(route.base);
        }
        session.saved_view = session
            .client
            .begin_debug_view(id, hz, target, debug_port_id)
            .map_err(refused)?;
        Ok(session)
    }
    fn restore_view(&mut self) -> Result<(), Failure> {
        self.client
            .end_debug_view(self.id, self.hz, self.saved_view.take())
            .map_err(refused)
    }

    fn wait_stop(&mut self, timeout_ms: u32) -> Result<(), Failure> {
        let (receipt, stopped) = if let Some(base) = self.apv2 {
            let caps = self
                .client
                .arm_native_capabilities(self.id)?
                .filter(|c| c.supports_apv2_core())
                .ok_or_else(|| refused("APv2 wait unavailable"))?;
            let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms.into());
            loop {
                let ms = deadline
                    .saturating_duration_since(std::time::Instant::now())
                    .as_millis()
                    .min(caps.max_wait_ms.into()) as u16;
                let op = if ms == 0 {
                    Apv2Action::Status
                } else {
                    Apv2Action::Wait {
                        after: 0,
                        wait_ms: ms,
                    }
                };
                let stop = self
                    .client
                    .arm_apv2(self.id, self.hz, base, op)?
                    .ok_or_else(|| refused("APv2 wait unavailable"))?;
                if stop.core.reset_sticky
                    || stop.core.lockup
                    || stop.core.halted
                    || ms == 0
                    || std::time::Instant::now() >= deadline
                {
                    break (
                        stop.receipt,
                        Some(stop.core.halted && stop.receipt.stop_id.is_some()),
                    );
                }
            }
        } else {
            let result = self.client.debug_core_control(
                self.id,
                DebugTarget::CortexM {
                    clock_hz: self.hz,
                    ap: self.ap,
                },
                CoreControl::WaitStop {
                    after_stop_id: None,
                    timeout: Duration::from_millis(u64::from(timeout_ms)),
                },
                |_| Err(std::sync::mpsc::RecvTimeoutError::Disconnected),
            )?;
            let CoreControlResult {
                arm: Some(receipt),
                stopped,
                ..
            } = result
            else {
                return Err(refused("unexpected Cortex-M stop response"));
            };
            (receipt, stopped)
        };
        if let Some(core) = receipt.core.filter(|c| c.lockup || c.reset_sticky) {
            show_status(core);
            return Err(refused(format!(
                "wait interrupted: reset={}, lockup={}, cleanup={}",
                core.reset_sticky,
                core.lockup,
                receipt.cleanup.as_str()
            )));
        }
        if stopped != Some(true)
            && receipt.cleanup == FirmwareStatus::Ok
            && matches!(receipt.status, FirmwareStatus::Timeout | FirmwareStatus::Ok)
        {
            return Err(refused(format!(
                "target did not halt within {timeout_ms} ms"
            )));
        }
        session_features::check_receipt("wait for stop", &receipt)?;
        if let Some(core) = receipt.core {
            show_status(core);
        }
        if let Some(pc) = receipt.pc {
            crate::outln!("PC            {pc:#010x}");
        }
        Ok(())
    }

    fn status(&self) -> Result<ArmCoreStatus, Failure> {
        self.control(Apv2Action::Status, 1)
    }

    fn control(&self, op: Apv2Action, count: u32) -> Result<ArmCoreStatus, Failure> {
        let (c, id, hz, ap) = (&self.client, self.id, self.hz, self.ap);
        if let Some(base) = self.apv2 {
            let mut last = None;
            for _ in 0..count {
                let stop = c
                    .arm_apv2(id, hz, base, op)?
                    .ok_or_else(|| refused("APv2 control unavailable"))?;
                session_features::check_receipt("APv2 control", &stop.receipt)?;
                last = Some(stop.core);
            }
            return last.ok_or_else(|| Failure::usage("steps must be positive"));
        }
        Ok(match op {
            Apv2Action::Status => c.arm_core_status(id, hz, ap)?,
            Apv2Action::Halt => c.arm_core_halt(id, hz, ap)?,
            Apv2Action::Resume => c.arm_core_resume(id, hz, ap)?,
            Apv2Action::Step => c.arm_core_step(id, hz, ap, count)?,
            _ => return Err(refused("Unsupported core action")),
        })
    }

    fn read_words(&self, addr: u32, words: u32) -> Result<Vec<u8>, ClientError> {
        match self.apv2 {
            None => self
                .client
                .arm_mem_read(self.id, self.hz, self.ap, addr, words),
            Some(base) => self
                .client
                .arm_apv2_words(self.id, self.hz, base, addr, words, None),
        }
    }
    fn write_words(&self, addr: u32, data: Vec<u8>) -> Result<(), ClientError> {
        match self.apv2 {
            None => self
                .client
                .arm_mem_write(self.id, self.hz, self.ap, addr, data),
            Some(base) => self
                .client
                .arm_apv2_words(
                    self.id,
                    self.hz,
                    base,
                    addr,
                    (data.len() / 4) as u32,
                    Some(&data),
                )
                .map(|_| ()),
        }
    }
    fn word(&self, addr: u32) -> Result<u32, Failure> {
        let word = self.read_words(addr, 1)?;
        Ok(u32::from_le_bytes(
            word.as_slice().try_into().map_err(refused)?,
        ))
    }

    fn registers(&self, ops: Vec<ArmCoreRegOp>) -> Result<Vec<u32>, Failure> {
        let expected = ops.len();
        let result = if let Some(base) = self.apv2 {
            let probex_runtime::Apv2DebugReply::Registers(batch) = self.client.arm_apv2_debug(
                self.id,
                self.hz,
                base,
                probex_runtime::Apv2DebugRequest::Registers(ops),
            )?
            else {
                return Err(refused("Unexpected APv2 register reply"));
            };
            batch
        } else {
            self.client
                .arm_core_registers_batch(self.id, self.hz, self.ap, ops)?
        };
        if let Some(status) = result.cleanup_status {
            return Err(refused(format!(
                "register transaction cleanup failed: {status:?}"
            )));
        }
        if result.items.len() != expected {
            return Err(refused("short Cortex-M register response"));
        }
        result
            .items
            .into_iter()
            .map(|item| {
                item.status.map_or(Ok(item.value), |status| {
                    Err(refused(format!("register {}: {status:?}", item.selector)))
                })
            })
            .collect()
    }
}

impl Drop for ArmSession {
    fn drop(&mut self) {
        if let Err(error) = self.remove_points() {
            eprintln!("Cortex-M session cleanup failed: {error}");
        }
        if let Err(e) = self.restore_view() {
            eprintln!("Restoring AP CSW: {e}");
        }
        let _ = self.client.detach_on_exit(self.id);
    }
}

fn aligned(addr: u32, bytes: u32) -> Result<(), Failure> {
    if bytes == 0 || addr % 4 != 0 || bytes % 4 != 0 || addr.checked_add(bytes - 1).is_none() {
        return Err(Failure::usage(
            "use a nonempty, word-aligned Cortex-M memory range",
        ));
    }
    Ok(())
}

fn register(name: &str) -> Result<u8, Failure> {
    probex_core::resolve_arm_core_reg_selector(name).map_err(|e| Failure::usage(e.to_string()))
}

fn show_status(status: ArmCoreStatus) {
    let state = if status.lockup {
        "Lockup"
    } else if status.halted {
        "Halted"
    } else if status.sleeping {
        "Sleeping"
    } else {
        "Running"
    };
    crate::outln!("target        {state}");
    crate::outln!("DHCSR         {:#010x}", status.dhcsr);
    crate::outln!("DFSR          {:#010x}", status.dfsr);
}

fn report_flash(progress: Progress) {
    match progress {
        Progress::Stage(stage, done, total) => eprintln!("{stage} {done}/{total}"),
        Progress::Message(message) => eprintln!("{message}"),
        Progress::TransferredBytes(_) => {}
        Progress::Query(query) => {
            eprintln!("DFP requested interactive input: {}", query.message);
        }
    }
}

fn refused(error: impl std::fmt::Display) -> Failure {
    Failure {
        exit: crate::Exit::Refused,
        message: error.to_string(),
    }
}
