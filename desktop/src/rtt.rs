// SPDX-License-Identifier: BSD-3-Clause

use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::mpsc::{Receiver, Sender},
    thread,
    time::Duration,
};

use probex_core::{JtagFrequencySupport, RttChannel, RttControlBlock};
use probex_proto::ArmDebugFeature;
use probex_symbols::ElfImage;

use crate::app::Link;
use probex_cortex::{catalog::read_file, Range};

const QUEUE_LIMIT: usize = 256 * 1024;

#[derive(Debug)]
pub enum Command {
    Write(Vec<u8>),
    Channels(u8, Option<u8>),
    Bridge(u16, bool),
    StopBridge,
    #[cfg(unix)]
    OpenPty,
    #[cfg(unix)]
    ClosePty,
    Stop,
}

#[derive(Debug)]
pub enum Event {
    Open(RttControlBlock, u32),
    Data(Vec<u8>),
    Bridge(String),
    Pty(String),
    Error(String),
    Closed(Result<(), String>),
}

pub struct Config {
    pub trustzone_disabled: bool,
    pub recording: crate::rtt_ui::recorder::Feed,
    pub cancel: crate::task_manager::CancelToken,
    pub runtime: probex_runtime::RuntimeClient,
    pub debugger: String,
    pub link: Link,
    pub wch_target: Option<probex_proto::WchTarget>,
    pub clock: u32,
    pub core: u32,
    pub bypass_ir_bits: u8,
    pub location: Location,
}

#[derive(Clone, Copy)]
pub enum Location {
    Scan(Range),
    Elf(u32),
    Address(u32),
}

impl Location {
    fn resolve<E: std::fmt::Display>(
        self,
        scan: impl FnOnce(Range) -> Result<Option<u32>, E>,
    ) -> Result<u32, String> {
        match self {
            Self::Elf(address) | Self::Address(address) => Ok(address),
            Self::Scan(range) => scan(range)
                .map_err(|error| error.to_string())?
                .ok_or_else(|| "No SEGGER RTT control block in the selected memory range".into()),
        }
    }
}

fn block_from_channels(channels: probex_proto::RttChannels) -> RttControlBlock {
    let channel = |channel: probex_proto::RttChannelInfo| RttChannel {
        index: channel.index,
        descriptor_address: 0,
        name: channel.name,
        buffer_address: 0,
        capacity: channel.capacity,
        write_offset: channel.write_offset,
        read_offset: channel.read_offset,
        flags: channel.flags,
    };
    RttControlBlock {
        address: u64::from(channels.control_block),
        up: channels.up.into_iter().map(channel).collect(),
        down: channels.down.into_iter().map(channel).collect(),
    }
}

pub struct ElfControlBlock {
    pub path: PathBuf,
    pub symbol: &'static str,
    pub address: u32,
    pub arm: bool,
}

impl ElfControlBlock {
    pub fn load(path: PathBuf) -> Result<Self, String> {
        let bytes = read_file(&path, 64 * 1024 * 1024)?;
        Self::parse(path, &bytes)
    }

    fn parse(path: PathBuf, bytes: &[u8]) -> Result<Self, String> {
        let image = ElfImage::parse(bytes.to_vec()).map_err(|error| error.to_string())?;
        let location = image
            .find_rtt_control_block()
            .map_err(|error| error.to_string())?
            .ok_or("ELF has no defined _SEGGER_RTT or SEGGER_RTT symbol. Use the ELF with its symbol table.")?;
        let address = u32::try_from(location.address)
            .map_err(|_| "RTT control block exceeds the frontend's 32-bit address range")?;
        let symbol = match location.symbol.as_str() {
            "_SEGGER_RTT" => "_SEGGER_RTT",
            "SEGGER_RTT" => "SEGGER_RTT",
            other => return Err(format!("Unexpected RTT symbol {other}")),
        };
        Ok(Self {
            path,
            symbol,
            address,
            arm: image.is_arm(),
        })
    }
}

pub fn supported_clocks(link: Link, support: &JtagFrequencySupport) -> &[u32] {
    let arm_caps = match link {
        Link::ArmSwd => support.arm_swd.as_ref(),
        Link::ArmJtag => support.arm_jtag.as_ref(),
        Link::Riscv(_) => return link.clocks(support),
    };
    arm_caps
        .filter(|caps| caps.features.contains(&ArmDebugFeature::SeggerRtt))
        .map_or(&[], |caps| caps.frequencies_hz.as_slice())
}

pub fn run(conf: Config, commands: Receiver<Command>, events: Sender<Event>) {
    let result = crate::task_manager::run_worker(|| serve(conf, commands, &events));
    let _ = events.send(Event::Closed(result));
}

fn serve(
    mut conf: Config,
    commands: Receiver<Command>,
    events: &Sender<Event>,
) -> Result<(), String> {
    conf.cancel.check()?;
    let ap = if conf.link.is_arm() {
        Some(u8::try_from(conf.core).map_err(|_| "Invalid MEM-AP")?)
    } else {
        None
    };
    let link = conf
        .link
        .target_link(ap.unwrap_or_default(), conf.bypass_ir_bits, conf.core);
    let target = conf
        .runtime
        .open_target_checked(&conf.debugger, link, conf.clock, conf.wch_target)
        .map_err(|error| error.to_string())?;
    let id = target.id();
    let clock = target.clock_hz();
    let disabled = conf.trustzone_disabled;
    let runtime = conf.runtime.clone();
    let run = || serve_attached(&mut conf, commands, events, id, clock, ap);
    let result = match ap {
        Some(ap) if disabled => runtime.with_trustzone_disabled_view(id, clock, ap, run)?,
        _ => run(),
    };
    let cleanup = target.finish().map_err(|error| error.to_string());
    result.and(cleanup)
}

fn serve_attached(
    conf: &mut Config,
    commands: Receiver<Command>,
    events: &Sender<Event>,
    session: probex_proto::SessionId,
    clock: u32,
    ap: Option<u8>,
) -> Result<(), String> {
    conf.cancel.check()?;
    let (address, block) = if let Some(ap) = ap {
        let address = conf.location.resolve(|range| {
            conf.runtime
                .arm_rtt_scan(session, clock, ap, range.start, range.size)
        })?;
        (
            address,
            conf.runtime
                .arm_rtt_channels(session, clock, ap, address)
                .map_err(|error| error.to_string())
                .map(Some),
        )
    } else {
        let address = conf.location.resolve(|range| {
            conf.runtime
                .rtt_scan(session, range.start, range.size, None)
        })?;
        (
            address,
            conf.runtime
                .rtt_channels(session)
                .map_err(|error| error.to_string())
                .map(|channels| channels.map(block_from_channels)),
        )
    };
    conf.cancel.check()?;
    let block = match block {
        Ok(Some(block)) => block,
        Ok(None) => {
            return Err(format!(
                "RTT control block at {address:#010x} has no channel table"
            ));
        }
        Err(error) => return Err(error),
    };
    let mut up = block
        .up
        .first()
        .map(|channel| channel.index as u8)
        .ok_or("No RTT up channels")?;
    let mut down = block.down.first().map(|channel| channel.index as u8);
    if events.send(Event::Open(block, clock)).is_err() {
        return Ok(());
    }
    let mut output = Sink::None;
    let mut pending = VecDeque::<u8>::new();
    while !conf.cancel.is_cancelled() {
        loop {
            match commands.try_recv() {
                Ok(Command::Write(bytes)) if !output.owns_input() => push(&mut pending, &bytes)?,
                Ok(Command::Write(_)) => {
                    let _ = events.send(Event::Error("External RTT endpoint owns input".into()));
                }
                Ok(Command::Channels(a, b)) => {
                    pending.clear();
                    up = a;
                    down = b;
                }
                Ok(Command::Bridge(port, telnet)) => {
                    match probex_runtime::RttBridge::tcp(port, telnet) {
                        Ok(bridge) => {
                            let endpoint = bridge.endpoint();
                            let _ = events.send(Event::Pty(String::new()));
                            let _ = events.send(Event::Bridge(endpoint));
                            output = Sink::Bridge(bridge);
                        }
                        Err(e) => {
                            let _ = events.send(Event::Error(e.to_string()));
                        }
                    }
                }
                Ok(Command::StopBridge) => {
                    if matches!(output, Sink::Bridge(_)) {
                        output = Sink::None;
                    }
                    let _ = events.send(Event::Bridge(String::new()));
                }
                #[cfg(unix)]
                Ok(Command::OpenPty) => match probex_runtime::RttBridge::pty() {
                    Ok(pty) => {
                        let endpoint = pty.endpoint();
                        let _ = events.send(Event::Bridge(String::new()));
                        let _ = events.send(Event::Pty(endpoint));
                        output = Sink::Bridge(pty);
                    }
                    Err(e) => {
                        let _ = events.send(Event::Error(e.to_string()));
                    }
                },
                #[cfg(unix)]
                Ok(Command::ClosePty) => {
                    if matches!(output, Sink::Bridge(_)) {
                        output = Sink::None;
                    }
                    let _ = events.send(Event::Pty(String::new()));
                }
                Ok(Command::Stop) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return Ok(())
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
            }
        }
        if let Err(e) = output.tick(&mut pending, down.is_some()) {
            let _ = events.send(Event::Error(e));
            let _ = events.send(Event::Bridge(String::new()));
            let _ = events.send(Event::Pty(String::new()));
            output = Sink::None;
        }
        if let Some(channel) = down {
            if !pending.is_empty() {
                let bytes: Vec<_> = pending.iter().copied().take(512).collect();
                let count = if let Some(ap) = ap {
                    usize::from(
                        conf.runtime
                            .arm_rtt_write(session, clock, ap, address, channel, bytes.clone())
                            .map_err(|error| error.to_string())?
                            .confirmed,
                    )
                } else {
                    conf.runtime
                        .write_rtt(session, Some(conf.core), channel, bytes.clone())
                        .map_err(|error| error.to_string())?
                };
                if count > bytes.len() {
                    return Err("Invalid RTT write receipt".into());
                }
                pending.drain(..count);
            }
        } else {
            pending.clear();
        }
        if conf.cancel.is_cancelled() {
            break;
        }
        let bytes = if let Some(ap) = ap {
            conf.runtime
                .arm_rtt_read(session, clock, ap, address, up, 4096)
                .map_err(|error| error.to_string())?
                .data
        } else {
            conf.runtime
                .read_rtt_with_options(session, Some(conf.core), up, Some(address), Some(4096))
                .map_err(|error| error.to_string())?
        };
        if !bytes.is_empty() {
            conf.recording.record(&bytes);
            if let Err(e) = output.enqueue(&bytes) {
                let _ = events.send(Event::Error(e));
                let _ = events.send(Event::Bridge(String::new()));
                let _ = events.send(Event::Pty(String::new()));
                output = Sink::None;
            }
            if events.send(Event::Data(bytes)).is_err() {
                return Ok(());
            }
        }
        thread::sleep(Duration::from_millis(15));
    }
    Ok(())
}

fn push(queue: &mut VecDeque<u8>, bytes: &[u8]) -> Result<(), String> {
    if queue.len() + bytes.len() > QUEUE_LIMIT {
        return Err("RTT endpoint backlog exceeded 256 KiB".into());
    }
    queue.extend(bytes);
    Ok(())
}

enum Sink {
    None,
    Bridge(probex_runtime::RttBridge),
}

impl Sink {
    fn owns_input(&self) -> bool {
        match self {
            Self::None => false,
            Self::Bridge(bridge) => bridge.owns_input(),
        }
    }

    fn tick(&mut self, pending: &mut VecDeque<u8>, accept_input: bool) -> Result<(), String> {
        match self {
            Self::None => Ok(()),
            Self::Bridge(bridge) => push(pending, &bridge.tick(accept_input)?),
        }
    }

    fn enqueue(&mut self, bytes: &[u8]) -> Result<(), String> {
        match self {
            Self::None => Ok(()),
            Self::Bridge(bridge) => bridge.enqueue(bytes),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Config, ElfControlBlock, Event, Link, Location, Range};
    use crate::task_manager::{ProbeTaskManager, TaskKind};
    use probex_cortex::object::elf;
    use probex_proto::TransportType;
    use probex_proto::{IpcRequest, IpcResponse, SessionId};
    use probex_runtime::RuntimeClient;
    use std::sync::mpsc;

    fn firmware_elf(machine: u16, address: u32, name: &str) -> Vec<u8> {
        const SECTION_SIZE: usize = 40;
        const SECTIONS: usize = 52;
        const BSS: usize = SECTIONS + SECTION_SIZE;
        const SYMTAB: usize = BSS + SECTION_SIZE;
        const STRTAB: usize = SYMTAB + SECTION_SIZE;
        const SYMBOLS: usize = STRTAB + SECTION_SIZE;
        const SYMBOL: usize = SYMBOLS + 16;
        const STRINGS: usize = SYMBOL + 16;
        let mut bytes = vec![0; STRINGS + name.len() + 2];
        bytes[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
        bytes[16..18].copy_from_slice(&elf::ET_EXEC.to_le_bytes());
        bytes[18..20].copy_from_slice(&machine.to_le_bytes());
        bytes[40..42].copy_from_slice(&(SECTIONS as u16).to_le_bytes());
        bytes[46..48].copy_from_slice(&(SECTION_SIZE as u16).to_le_bytes());
        bytes[48..50].copy_from_slice(&4u16.to_le_bytes());
        bytes[50..52].copy_from_slice(&3u16.to_le_bytes());
        bytes[SYMBOL + 12] = (elf::STB_GLOBAL << 4) | elf::STT_OBJECT;
        bytes[SYMBOL + 14..SYMBOL + 16].copy_from_slice(&1u16.to_le_bytes());
        bytes[STRINGS + 1..STRINGS + 1 + name.len()].copy_from_slice(name.as_bytes());
        for (offset, value) in [
            (20, 1),
            (32, SECTIONS as u32),
            (BSS + 4, elf::SHT_NOBITS),
            (BSS + 8, elf::SHF_ALLOC | elf::SHF_WRITE),
            (BSS + 12, address),
            (BSS + 20, 72),
            (SYMTAB + 4, elf::SHT_SYMTAB),
            (SYMTAB + 16, SYMBOLS as u32),
            (SYMTAB + 20, 32),
            (SYMTAB + 24, 3),
            (SYMTAB + 36, 16),
            (STRTAB + 4, elf::SHT_STRTAB),
            (STRTAB + 16, STRINGS as u32),
            (STRTAB + 20, name.len() as u32 + 2),
            (SYMBOL, 1),
            (SYMBOL + 4, address),
            (SYMBOL + 8, 72),
        ] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn rtt_elf_uses_the_bss_symbol_address_without_scanning() {
        let address = 0x2000_4000;
        for (machine, arm, name) in [
            (elf::EM_ARM, true, "_SEGGER_RTT"),
            (elf::EM_RISCV, false, "SEGGER_RTT"),
        ] {
            let bytes = firmware_elf(machine, address, name);
            let file = ElfControlBlock::parse("firmware.elf".into(), &bytes).unwrap();
            assert_eq!((file.arm, file.symbol, file.address), (arm, name, address));
            assert_eq!(
                Location::Elf(file.address)
                    .resolve(|_| -> Result<Option<u32>, String> { panic!("unexpected scan") }),
                Ok(address)
            );
        }
        let missing = firmware_elf(elf::EM_ARM, address, "unrelated_symbol");
        assert!(ElfControlBlock::parse("missing.elf".into(), &missing)
            .err()
            .unwrap()
            .contains("no defined _SEGGER_RTT"));
        let range = Range::new(address, 0x1000).unwrap();
        assert_eq!(
            Location::Scan(range).resolve(|selected| -> Result<Option<u32>, String> {
                assert_eq!(selected, range);
                Ok(Some(address + 20))
            }),
            Ok(address + 20)
        );
    }

    #[test]
    fn disabled_view_restores_the_ap_even_when_rtt_fails() {
        use std::sync::{Arc, Mutex};
        let writes = Arc::new(Mutex::new(Vec::new()));
        let observed = writes.clone();
        let runtime = RuntimeClient::with_responder(move |request, _| {
            let IpcRequest::DaemonRpc { operation, payload } = request else {
                panic!("{request:?}")
            };
            if operation == "arm_dfp_capabilities" {
                return IpcResponse::Json {
                    value: serde_json::json!({"max_operations":16,"max_batch_us":20000,"swd_flags":64,"jtag_flags":0}),
                };
            }
            if operation == "arm_mem_read" {
                let word: u32 = match payload["address"].as_u64().unwrap() {
                    0xe000_ed00 => 0x410f_d214,
                    0xe000_ed44 => 0x210,
                    0xe000_efb8 => 0xff,
                    _ => panic!("{payload:?}"),
                };
                return IpcResponse::Json {
                    value: serde_json::json!(word.to_le_bytes()),
                };
            }
            assert_eq!(operation, "arm_dap_batch");
            let reg = &payload["ops"][0]["Register"];
            assert_eq!(reg["ap"], 0);
            let value = if reg["offset"] == 0xfc {
                0x8477_0001u32
            } else {
                if reg["read"] == false {
                    observed
                        .lock()
                        .unwrap()
                        .push(reg["value"].as_u64().unwrap());
                }
                observed
                    .lock()
                    .unwrap()
                    .last()
                    .copied()
                    .unwrap_or(0x4380_0052) as u32
            };
            IpcResponse::Json {
                value: serde_json::json!({
                    "execution_packets": 1, "failure": null,
                    "completed": [{"ack": 1,"value": value, "status": probex_proto::FirmwareStatus::Ok}]
                }),
            }
        });
        let result = runtime.with_trustzone_disabled_view(SessionId(9), 10_000_000, 0, || {
            assert_eq!(*writes.lock().unwrap(), [0x0380_0052]);
            Err::<(), _>("RTT stopped")
        });
        assert_eq!(result.unwrap(), Err("RTT stopped"));
        assert_eq!(*writes.lock().unwrap(), [0x0380_0052, 0x4380_0052]);
    }

    #[test]
    #[ignore = "requires the running PSoC 6 dual RTT echo fixture"]
    fn psoc6_rtt_echo_hil() {
        use std::time::{Duration, Instant};
        let debugger = std::env::var("PROBEX_PSOC6_SERIAL").unwrap();
        assert!(debugger.starts_with("PXLITE-"));
        let daemon = crate::daemon_control::DaemonSession::open();
        for link in [Link::ArmSwd, Link::ArmJtag] {
            for core in [1, 2] {
                let (_, cancel) = ProbeTaskManager::default()
                    .begin_probe(&debugger, TaskKind::RttCapture, "RTT", true)
                    .unwrap();
                let config = Config {
                    trustzone_disabled: false,
                    recording: Default::default(),
                    cancel,
                    runtime: daemon.client.clone(),
                    debugger: debugger.clone(),
                    link,
                    wch_target: None,
                    clock: 30_000_000,
                    core,
                    bypass_ir_bits: 18,
                    location: Location::Address(0x080f_0000 + (core - 1) * 1024),
                };
                let (send, commands) = mpsc::channel();
                let (events, recv) = mpsc::channel();
                let worker = std::thread::spawn(move || super::run(config, commands, events));
                let deadline = Instant::now() + Duration::from_secs(5);
                let msg = format!("Desktop-{link:?}-{core}");
                let mut received = Vec::new();
                loop {
                    match recv
                        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        .unwrap()
                    {
                        Event::Open(..) => send
                            .send(super::Command::Write(msg.as_bytes().to_vec()))
                            .unwrap(),
                        Event::Data(bytes) => {
                            received.extend_from_slice(&bytes);
                            if received.ends_with(msg.as_bytes()) {
                                send.send(super::Command::Stop).unwrap();
                            }
                        }
                        Event::Closed(Ok(())) => break,
                        other => panic!("{other:?}"),
                    }
                }
                worker.join().unwrap();
                assert_eq!(received, msg.as_bytes());
            }
        }
    }

    #[test]
    fn rtt_cancellation_during_attach_releases_the_actual_runtime_session() {
        for link in [
            Link::ArmSwd,
            Link::ArmJtag,
            Link::Riscv(TransportType::Jtag4Wire),
            Link::Riscv(TransportType::Cjtag2WireOscan1),
        ] {
            let (_, cancel) = ProbeTaskManager::default()
                .begin_probe("probe", TaskKind::RttCapture, "RTT", true)
                .unwrap();
            let stop = cancel.clone();
            let (record, calls) = mpsc::channel();
            let runtime = RuntimeClient::with_responder(move |request, _| {
                record.send(()).unwrap();
                stop.request_cancel();
                match (link, request) {
                    (Link::ArmSwd, IpcRequest::AttachArmSwd { power_up: true, .. }) => {
                        IpcResponse::Json {
                            value: serde_json::json!({"session":9,"ack":1,"dpidr":1,"clock_hz":1000000}),
                        }
                    }
                    (
                        Link::ArmJtag,
                        IpcRequest::AttachArmJtag {
                            power_up: true,
                            bypass_ir_bits: 18,
                            ..
                        },
                    ) => IpcResponse::Json {
                        value: serde_json::json!({"session":9,"bypass_ir_bits":18,"idcode":1,"clock_hz":1000000}),
                    },
                    (
                        Link::Riscv(transport),
                        IpcRequest::Attach {
                            target: 2, config, ..
                        },
                    ) => {
                        assert_eq!(config.transport.0, transport);
                        IpcResponse::Opened {
                            opened: probex_proto::SessionOpened {
                                wch: None,
                                session: SessionId(9),
                                transport,
                                clock_hz: 1_000_000,
                            },
                        }
                    }
                    (
                        _,
                        IpcRequest::Detach {
                            session: SessionId(9),
                            force: false,
                        },
                    ) => IpcResponse::Ok,
                    (_, IpcRequest::DaemonRpc { operation, .. })
                        if operation == "arm_dfp_capabilities" =>
                    {
                        IpcResponse::Json {
                            value: serde_json::Value::Null,
                        }
                    }
                    other => panic!("{other:?}"),
                }
            });
            let config = Config {
                trustzone_disabled: false,
                recording: Default::default(),
                cancel,
                runtime,
                debugger: "probe".into(),
                link,
                wch_target: None,
                clock: 1_000_000,
                core: 2,
                bypass_ir_bits: 18,
                location: Location::Address(0x2000_0000),
            };
            let (tx, rx) = mpsc::channel();
            super::run(config, mpsc::channel().1, tx);
            assert!(
                matches!(rx.recv().unwrap(), Event::Closed(Err(message)) if message.contains("cancelled"))
            );
            // ARM also queries register capabilities before handing out the session.
            assert_eq!(
                calls.try_iter().count(),
                if matches!(link, Link::Riscv(_)) { 2 } else { 3 }
            );
        }
    }
}
