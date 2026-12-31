// SPDX-License-Identifier: BSD-3-Clause

use std::{
    io::Cursor,
    sync::{Arc, Mutex},
};

use probex_core::{FirmwareStatus, Session, TransportError, TunnelTransport};

use super::*;
use probex_cortex::{
    catalog::{Catalog, DfpFlashBlock, DfpFlashRegion},
    development_boards,
    flm::Loader,
    programmer::{ArmLink, DfpInputs},
    types::FlashOwnership,
};

const DHCSR: u32 = 0xe000_edf0;
const DFSR: u32 = 0xe000_ed30;
const CPUID: u32 = 0xe000_ed00;
const TEST_ERASE: u32 = 0x4000_1000;

#[test]
fn ram_is_visible_without_splitting_flash_or_overriding_rom() {
    let range = |start, size| Range::new(start, size).unwrap();
    let map = flash::memory_map(
        &[range(0x1000, 0x2000)],
        &[range(0, 0x2800), range(0x2000, 0x2000)],
        &[(range(0x2000, 0x1000), 0x400)],
    );
    let doc = roxmltree::Document::parse(&map).unwrap();
    let regions: Vec<_> = doc
        .root_element()
        .children()
        .filter(|e| e.is_element())
        .map(|e| {
            (
                e.attribute("type").unwrap(),
                e.attribute("start").unwrap(),
                e.attribute("length").unwrap(),
            )
        })
        .collect();
    assert_eq!(
        regions,
        [
            ("ram", "0x0", "0x1000"),
            ("rom", "0x1000", "0x1000"),
            ("flash", "0x2000", "0x1000"),
            ("ram", "0x3000", "0x1000"),
        ]
    );
}

#[test]
fn gd32_main_flash_gdb_map_advertises_both_erase_granularities() {
    let catalog = Catalog::bundled();
    for (name, bank1_length) in [
        ("GD32F103ZG", 0x80000),
        ("GD32F303ZG", 0x80000),
        ("GD32F403ZG", 0x80000),
        ("GD32F503RGT6", 0x80000),
        ("GD32F207IK", 0x280000),
    ] {
        let device = catalog
            .devices
            .iter()
            .find(|device| device.name == name)
            .unwrap();
        let bank = &device.banks[0];
        let loader = catalog.loader(bank).unwrap();
        let settings = Settings {
            security_state: None,
            debugger: String::new(),
            core: device.core.clone(),
            clock_hz: 1_000_000,
            link: ArmLink::Swd,
            cpu_hz: device.clock_hz.unwrap_or(0),
            ap: device.ap,
            ram: bank.ram,
            stack_bytes: probex_cortex::programmer::default_stack(&loader, bank.ram),
            script: None,
            dfp_inputs: DfpInputs::default(),
        };
        let profile =
            flash::Profile::new(FlashMethod::Flm(loader, bank.clone()), &settings).unwrap();
        let map = profile.memory_map(&device.flash_regions, &device.ram_regions);
        assert!(map.contains(
            "start=\"0x8000000\" length=\"0x80000\"><property name=\"blocksize\">0x800</property>"
        ));
        assert!(map.contains(&format!("start=\"0x8080000\" length=\"{bank1_length:#x}\"><property name=\"blocksize\">0x1000</property>")));
        let mut transaction = flash::Transaction::default();
        transaction
            .erase(&profile, Range::new(0x0807_f800, 6144).unwrap())
            .unwrap();
    }
}

#[test]
fn gd32_f20_f4_gdb_map_keeps_each_bank_mode_and_sector_size() {
    let catalog = Catalog::bundled();
    for (name, bank_index, boundary, length, first, second) in [
        ("GD32F450IK", 0, 0x0810_0000, 0x10000, 0x20000, 0x4000),
        ("GD32F450IK", 0, 0x0820_0000, 0x100000, 0x20000, 0x40000),
        ("GD32F450VG", 1, 0x0808_0000, 0x10000, 0x20000, 0x4000),
    ] {
        let device = catalog
            .devices
            .iter()
            .find(|device| device.name == name)
            .unwrap();
        let bank = &device.banks[bank_index];
        let loader = catalog.loader(bank).unwrap();
        let mut settings = settings(&device.core, bank.ram, "");
        settings.script = None;
        settings.stack_bytes = probex_cortex::programmer::default_stack(&loader, bank.ram);
        let profile =
            flash::Profile::new(FlashMethod::Flm(loader, bank.clone()), &settings).unwrap();
        let map = profile.memory_map(&device.flash_regions, &device.ram_regions);
        assert!(map.contains(&format!("start=\"{boundary:#x}\" length=\"{length:#x}\"><property name=\"blocksize\">{second:#x}</property>")));
        flash::Transaction::default()
            .erase(
                &profile,
                Range::new(boundary - first, first + second).unwrap(),
            )
            .unwrap();
    }
}

struct TargetMemory {
    bytes: BTreeMap<u32, u8>,
    regs: [u32; 128],
    loader: Option<Loader>,
    cpuid: u32,
    erases: Vec<u32>,
    checks: Vec<Range>,
}

impl TargetMemory {
    fn data(&self, address: u32, length: u32) -> Vec<u8> {
        (address..address + length)
            .map(|a| *self.bytes.get(&a).unwrap_or(&0))
            .collect()
    }

    fn store(&mut self, address: u32, data: &[u8]) {
        self.bytes.extend((address..).zip(data.iter().copied()));
    }

    fn erase(&mut self, address: u32, length: u32) {
        self.erases.push(address);
        self.bytes
            .extend((address..address + length).map(|a| (a, 0xff)));
    }

    fn run_flm(&mut self) {
        let loader = self.loader.as_ref().unwrap();
        let [address, length, buffer, ..] = self.regs;
        let base = self.regs[14] & !1;
        let entry = (self.regs[15] & !1) - base - 4;
        let mut result = 0;
        if entry == loader.erase_sector {
            let sector = loader.sector(address).unwrap();
            assert_eq!(address, sector.start);
            if loader.check_range.is_some() {
                assert!(self.checks.iter().any(|range| range.contains(sector)));
            }
            self.erase(address, sector.size);
        } else if entry == loader.program_page {
            let bytes = self.data(buffer, length);
            self.store(address, &bytes);
        } else if Some(entry) == loader.check_range {
            assert!(self.erases.is_empty());
            self.checks.push(Range::new(address, length).unwrap());
        } else if Some(entry) == loader.verify {
            assert_eq!(self.data(address, length), self.data(buffer, length));
            result = address + length;
        } else {
            assert!(entry == loader.init || Some(entry) == loader.uninit);
        }
        self.regs[0] = result;
        self.regs[15] = base;
        self.store(DFSR, &2u32.to_le_bytes());
    }
}

type PointLog = Arc<Mutex<Vec<(u8, u32)>>>;
struct Debugger(Arc<Mutex<TargetMemory>>, Option<PointLog>);

impl TunnelTransport for Debugger {
    fn exchange(&mut self, tunnel: u8, req: &[u8]) -> Result<Vec<u8>, TransportError> {
        let mut mem = self.0.lock().unwrap();
        let mut response = vec![req[0], 0];
        match (tunnel, req[0]) {
            (0, 1) => response.extend([2, 0, 0, 0xf4, 0x1f, 1, 0, 0, 0]),
            (0, 0x23) => assert_eq!(req, &[0x23]),
            (3, 1) => {
                response.extend([1, 0, 0, 0]);
                response.extend(0x2ba0_1477u32.to_le_bytes());
            }
            (3, 2) => {
                response.extend([1, 0, 0, 0]);
                if req[5] & 2 != 0 {
                    response.extend(0xf000_0000u32.to_le_bytes());
                }
            }
            (3, 3) => {
                let address = u32::from_le_bytes(req[5..9].try_into().unwrap());
                let length = u32::from(u16::from_le_bytes(req[9..11].try_into().unwrap())) * 4;
                match address {
                    CPUID => response.extend(mem.cpuid.to_le_bytes()),
                    DHCSR if mem.bytes.contains_key(&DHCSR) => response.extend(mem.data(DHCSR, 4)),
                    DHCSR if mem.cpuid == 0x410fc241 => response.extend(0x30001u32.to_le_bytes()),
                    DHCSR => response.extend((1u32 << 17).to_le_bytes()),
                    0xe000_1028 if length == 4 => {
                        let value = u32::from_le_bytes(mem.data(address, 4).try_into().unwrap());
                        response.extend(value.to_le_bytes());
                        mem.store(address, &(value & !(1 << 24)).to_le_bytes());
                    }
                    _ => response.extend(mem.data(address, length)),
                }
            }
            (3, 4) => {
                let address = u32::from_le_bytes(req[5..9].try_into().unwrap());
                if address == DHCSR {
                    if req[13] & 4 != 0 && mem.cpuid == 0x410fc241 {
                        let comparator = mem.data(FP_CTRL + 8, 4);
                        if comparator[0] & 1 == 0 {
                            mem.regs[15] += 2;
                        }
                    }
                    if mem.bytes.contains_key(&DHCSR) {
                        let control = u32::from(req[13]);
                        mem.store(DHCSR, &(control | ((control & 2) << 16)).to_le_bytes());
                    }
                    if req[13] & 3 == 1 && mem.loader.is_some() {
                        mem.run_flm();
                    }
                } else if address == 0x4001e508 && mem.cpuid == 0x410fc241 {
                    mem.erase(u32::from_le_bytes(req[13..17].try_into().unwrap()), 4096);
                } else if address == TEST_ERASE {
                    mem.erase(u32::from_le_bytes(req[13..17].try_into().unwrap()), 16);
                } else {
                    mem.store(address, &req[13..]);
                }
            }
            (3, 9) => {
                response.push(req[6]);
                for record in req[7..].chunks_exact(6) {
                    let slot = &mut mem.regs[usize::from(record[1])];
                    if record[0] == 1 {
                        *slot = u32::from_le_bytes(record[2..6].try_into().unwrap());
                    }
                    response.push(0);
                    response.extend(slot.to_le_bytes());
                }
            }
            (3, 0x0e) if self.1.is_some() => {
                if req[1] == 0 {
                    response.extend([1, 2, 8, 10, 0xfe, 7, 0, 0]);
                } else if req[1] == 10 {
                    let token = u32::from_le_bytes(req[9..13].try_into().unwrap());
                    self.1.as_ref().unwrap().lock().unwrap().push((10, token));
                    response.extend([10, 0, 0, 15]);
                    for word in [token, mem.cpuid, 1, 0x30003, 1, 15, 0]
                        .into_iter()
                        .chain(0..17)
                    {
                        response.extend(word.to_le_bytes());
                    }
                } else {
                    response.resize(34, 0);
                    response[2] = req[1];
                    response[5] = 4;
                    response[6..10].copy_from_slice(&req[9..13]);
                    response[20] = 2; // DHCSR.S_HALT
                    response[22..26].copy_from_slice(&mem.data(DFSR, 4));
                    if req[1] == 4 {
                        self.1
                            .as_ref()
                            .unwrap()
                            .lock()
                            .unwrap()
                            .push((4, mem.regs[15]));
                    }
                    if matches!(req[1], 7 | 8) {
                        let argument = u32::from_le_bytes(req[13..17].try_into().unwrap());
                        self.1
                            .as_ref()
                            .unwrap()
                            .lock()
                            .unwrap()
                            .push((req[1], argument));
                        // Simulate slot exhaustion on the second install at 0x1200.
                        let rearm_failed = req[1] == 7 && argument == 0x1200 && req[9] == 5;
                        if rearm_failed
                            || (req[1], argument) == (7, 0x3000)
                            || (req[1], argument) == (8, 5)
                        {
                            response[3] = FirmwareStatus::Unavailable as u8;
                        } else {
                            response[30] = if req[1] == 7 { req[17] } else { 1 };
                        }
                    }
                }
            }
            (3, 0x0a | 0x0e) => response[1] = FirmwareStatus::UnsupportedOpcode as u8,
            _ => panic!("unhandled command {tunnel:#x}: {req:?}"),
        }
        Ok(response)
    }

    fn exchange_stream(&mut self, tunnel: u8, data: &[u8]) -> Result<Vec<Vec<u8>>, TransportError> {
        Ok(vec![self.exchange(tunnel, data)?])
    }

    fn max_payload(&self) -> usize {
        8180
    }
    fn set_max_payload(&mut self, _: usize) {}
    fn set_session_nonce(&mut self, _: u32) {}
    fn exchange_deferred_response_with_status(
        &mut self,
        _: u8,
        _: &[Vec<u8>],
    ) -> Result<(Vec<u8>, u8), TransportError> {
        panic!("unexpected debug stream")
    }
}

#[derive(Default)]
struct Client {
    commands: Cursor<Vec<u8>>,
    replies: Vec<u8>,
}

impl DebugStream for Client {
    fn set_running(&self, _: bool) -> std::io::Result<()> {
        Ok(())
    }
}

impl Read for Client {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.commands.read(buffer)
    }
}

impl Write for Client {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.replies.write(data)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn settings(core: &str, ram: Option<Range>, extra_script: &str) -> Settings {
    let script = [
        r#"
        U32 attached;
        int InitTarget(void) { attached = PROBEX_DFP_Connection(); return 0; }
        int HandleBeforeFlashProg(void) {
            if (attached != 1 || PROBEX_DFP_Connection() != 2) { return -1; }
            attached = 2;
            return 0;
        }
        int HandleAfterFlashProg(void) {
            if (attached != 2 || PROBEX_DFP_Connection() != 2) { return -1; }
            attached = 1;
            return 0;
        }
        int OnDisconnectTarget(void) {
            if (attached != 1 || PROBEX_DFP_Connection() != 1) { return -1; }
            return 0;
        }
    "#,
        extra_script,
    ]
    .concat();
    Settings {
        security_state: None,
        debugger: "model".into(),
        core: core.into(),
        clock_hz: 1_000_000,
        link: ArmLink::Swd,
        cpu_hz: 0,
        ap: 0,
        ram,
        stack_bytes: 512,
        script: Some(Script::parse(&script).unwrap()),
        dfp_inputs: DfpInputs::default(),
    }
}

fn transaction(target: &Target, mem: Arc<Mutex<TargetMemory>>, base: u32, sector: u32) {
    let mut client = Client::default();
    let data = [0x00, 0xff, b'#', b'$', b'}', b'*', 0x80, 0x42];
    let first = [
        format!("vFlashWrite:{:x}:", base + 4).into_bytes(),
        rsp::escape(&data[..4]),
    ]
    .concat();
    let second = [
        format!("vFlashWrite:{:x}:", base + 8).into_bytes(),
        rsp::escape(&data[4..]),
    ]
    .concat();
    let erase = format!("vFlashErase:{base:x},{:x}", sector * 2);
    let read = format!("m{base:x},10");
    for command in [
        b"qSupported:".as_slice(),
        b"qXfer:memory-map:read::0,fff",
        b"QStartNoAckMode",
        erase.as_bytes(),
        &first,
        &second,
        b"vFlashDone",
        read.as_bytes(),
        b"D",
    ] {
        client.commands.get_mut().extend(rsp::encode(command));
    }
    let mut session = Session::new(Box::new(Debugger(mem.clone(), None)));
    session.init().unwrap();
    let arm = Arm::from_session(session, 1_000_000, ArmLink::Swd, target.settings.ap, None);
    let mut events = Vec::new();
    let mut phases = Vec::new();
    target
        .serve_arm(arm, &mut client, |p| phases.push(p), |e| events.push(e))
        .unwrap();
    let mut replies = client.replies.as_slice();
    let mut packets = Vec::new();
    while let Some((decoded, count)) = rsp::decode(replies).unwrap() {
        if let rsp::Decoded::Packet(packet) = decoded {
            packets.push(String::from_utf8(packet).unwrap());
        }
        replies = &replies[count..];
    }
    assert_eq!(packets.len(), 9);
    assert!(packets[0].contains("qXfer:memory-map:read+"));
    assert!(packets[1].starts_with('l'));
    let xml = roxmltree::Document::parse(&packets[1][1..]).unwrap();
    let region = xml.root_element().first_element_child().unwrap();
    assert_eq!(region.attribute("type"), Some("flash"));
    assert_eq!(
        region.first_element_child().unwrap().text(),
        Some(format!("{sector:#x}").as_str())
    );
    let failure = events.iter().find_map(|event| match event {
        FlashEvent::Finished(Err(reason)) => Some(reason.as_str()),
        _ => None,
    });
    assert_eq!(&packets[2..7], ["OK"; 5], "flash failure: {failure:?}");
    let expected = [[0xa5; 4].as_slice(), &data, &[0xa5; 4]].concat();
    assert_eq!(packets[7], hex_bytes(expected));
    assert_eq!(packets[8], "OK");
    assert!(matches!(
        events.as_slice(),
        [FlashEvent::Started(_), FlashEvent::Finished(Ok(()))]
    ));
    for name in ["Prepare", "Erase", "Program", "Verify"] {
        assert!(phases
            .iter()
            .any(|p| matches!(p, Progress::Stage(stage, ..) if *stage == name)));
    }
    let mem = mem.lock().unwrap();
    assert_eq!(mem.erases, [base, base + sector]);
    assert_eq!(mem.data(base + sector, sector), vec![0xff; sector as usize]);
    assert_eq!(
        mem.data(base + sector * 2, sector),
        vec![0xa5; sector as usize]
    );
}

#[test]
fn gdb_load_uses_board_flm_and_restores_work_ram() {
    let catalog = Catalog::bundled();
    let board = development_boards::supported()
        .iter()
        .find(|b| b.name == "FRDM-KE04Z")
        .unwrap();
    let device = catalog.devices.iter().find(|d| board.matches(d)).unwrap();
    let bank = &device.banks[board.preferred_bank(device).unwrap()];
    let loader = catalog.loader(bank).unwrap();
    let ram = bank.ram.unwrap();
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: Some(loader.clone()),
        cpuid: 0x410c_c601,
        erases: Vec::new(),
        checks: Vec::new(),
    };
    mem.store(0, &[0xa5; 0x800]);
    mem.store(ram.start, &vec![0x5a; ram.size as usize]);
    let mem = Arc::new(Mutex::new(mem));
    let mut config = settings(&device.core, Some(ram), "");
    config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);
    let target = Target::new(
        config,
        None,
        Some(FlashMethod::Flm(loader, bank.clone())),
        vec![],
    )
    .unwrap();
    transaction(&target, mem.clone(), 0x200, 0x200);
    let mem = mem.lock().unwrap();
    assert_eq!(mem.data(ram.start, ram.size), vec![0x5a; ram.size as usize]);
    assert_eq!(mem.regs, [0; 128]);
}

#[test]
fn stm32h7_gdb_load_writes_across_both_h7b3_flash_windows() {
    let catalog = Catalog::bundled();
    let device = catalog
        .devices
        .iter()
        .find(|device| device.name == "STM32H7B3LIHxQ")
        .unwrap();
    let bank = &device.banks[0];
    let loader = catalog.loader(bank).unwrap();
    let ram = bank.ram.unwrap();
    let sector = 8192;
    let base = 0x0810_0000 - sector;
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: Some(loader.clone()),
        cpuid: 0x411f_c271,
        erases: Vec::new(),
        checks: Vec::new(),
    };
    mem.store(base, &vec![0xa5; 3 * sector as usize]);
    mem.store(ram.start, &vec![0x5a; ram.size as usize]);
    let mem = Arc::new(Mutex::new(mem));
    let mut config = settings(&device.core, Some(ram), "");
    config.script = None;
    config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);
    let target = Target::new(
        config,
        None,
        Some(FlashMethod::Flm(loader, bank.clone())),
        vec![],
    )
    .unwrap();
    transaction(&target, mem.clone(), base, sector);
    let mem = mem.lock().unwrap();
    assert_eq!(mem.checks, [Range::new(base, 2 * sector).unwrap()]);
    assert_eq!(mem.data(ram.start, ram.size), vec![0x5a; ram.size as usize]);
}

#[test]
fn n32g05x_gdb_load_preserves_bytes_across_write_protection_groups() {
    let catalog = Catalog::bundled();
    let device = catalog
        .devices
        .iter()
        .find(|device| device.name == "N32G052RB")
        .unwrap();
    let bank = &device.banks[0];
    let loader = catalog.loader(bank).unwrap();
    let ram = bank.ram.unwrap();
    let sector = 512;
    let base = loader.flash.start + 4096 - sector;
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: Some(loader.clone()),
        cpuid: 0x410c_c200,
        erases: Vec::new(),
        checks: Vec::new(),
    };
    mem.store(base, &vec![0xa5; 3 * sector as usize]);
    mem.store(ram.start, &vec![0x5a; ram.size as usize]);
    let mem = Arc::new(Mutex::new(mem));
    let mut config = settings(&device.core, Some(ram), "");
    config.script = None;
    config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);
    let target = Target::new(
        config,
        None,
        Some(FlashMethod::Flm(loader, bank.clone())),
        vec![],
    )
    .unwrap();
    transaction(&target, mem.clone(), base, sector);
    let mem = mem.lock().unwrap();
    assert_eq!(mem.checks, [Range::new(base, 2 * sector).unwrap()]);
    assert_eq!(mem.data(ram.start, ram.size), vec![0x5a; ram.size as usize]);
}

#[test]
fn nsing_motor_board_gdb_load_preserves_flash_and_work_ram() {
    let catalog = Catalog::bundled();
    let board = development_boards::supported()
        .iter()
        .find(|board| board.name == "N32M016H8Q7_STB")
        .unwrap();
    let device = catalog
        .devices
        .iter()
        .find(|device| board.matches(device))
        .unwrap();
    let bank = &device.banks[board.preferred_bank(device).unwrap()];
    let loader = catalog.loader(bank).unwrap();
    let ram = bank.ram.unwrap();
    let sector = 512;
    let base = loader.flash.end() as u32 - 3 * sector;
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: Some(loader.clone()),
        cpuid: 0x410c_c200,
        erases: Vec::new(),
        checks: Vec::new(),
    };
    mem.store(base, &vec![0xa5; 3 * sector as usize]);
    mem.store(ram.start, &vec![0x5a; ram.size as usize]);
    let mem = Arc::new(Mutex::new(mem));
    let mut config = settings(&device.core, Some(ram), "");
    config.ap = device.ap;
    config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);
    let target = Target::new(
        config,
        None,
        Some(FlashMethod::Flm(loader, bank.clone())),
        vec![],
    )
    .unwrap();
    transaction(&target, mem.clone(), base, sector);
    assert_eq!(
        mem.lock().unwrap().data(ram.start, ram.size),
        vec![0x5a; ram.size as usize]
    );
}

#[test]
fn xhsc_efm_gdb_load_preserves_data_across_the_bank_boundary() {
    let catalog = Catalog::bundled();
    let device = catalog
        .devices
        .iter()
        .find(|device| device.name == "HC32F4A8SITB")
        .unwrap();
    let bank = &device.banks[0];
    let loader = catalog.loader(bank).unwrap();
    let ram = bank.ram.unwrap();
    let sector = 8192;
    let base = 0x0010_0000 - sector;
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: Some(loader.clone()),
        cpuid: 0x410f_c241,
        erases: Vec::new(),
        checks: Vec::new(),
    };
    mem.store(base, &vec![0xa5; 3 * sector as usize]);
    mem.store(ram.start, &vec![0x5a; ram.size as usize]);
    mem.store(0xe004_2020, &0x8000u32.to_le_bytes());
    let mem = Arc::new(Mutex::new(mem));
    let mut config = settings(&device.core, Some(ram), "");
    config.script = device.default_script().unwrap();
    config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);
    let target = Target::new(
        config,
        None,
        Some(FlashMethod::Flm(loader, bank.clone())),
        vec![],
    )
    .unwrap();
    transaction(&target, mem.clone(), base, sector);
    let mem = mem.lock().unwrap();
    assert_eq!(mem.checks, [Range::new(base, 2 * sector).unwrap()]);
    assert_eq!(mem.data(ram.start, ram.size), vec![0x5a; ram.size as usize]);
    assert_eq!(mem.data(0xe004_2020, 4), 0x8003u32.to_le_bytes());
}

#[test]
fn n32h76x_gdb_load_uses_the_xip_read_phase_and_restores_axi_sram() {
    let catalog = Catalog::bundled();
    let device = catalog
        .devices
        .iter()
        .find(|device| device.name == "N32H760xIx7")
        .unwrap();
    let bank = &device.banks[0];
    let loader = catalog.loader(bank).unwrap();
    let ram = bank.ram.unwrap();
    let sector = loader.page;
    let base = loader.flash.start + 0x20_000 - sector;
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: Some(loader.clone()),
        cpuid: 0x411f_c271,
        erases: Vec::new(),
        checks: Vec::new(),
    };
    let ccr = 0x0003_0200u32.to_le_bytes();
    let ccsidr = 0x701f_e019u32.to_le_bytes();
    mem.store(0x5803_5400, &0x1276_0460u32.to_le_bytes());
    mem.store(0xe000_ed14, &ccr);
    mem.store(0xe000_ed80, &ccsidr);
    mem.store(0xe000_ed84, &1u32.to_le_bytes());
    mem.store(base, &vec![0xa5; 3 * sector as usize]);
    mem.store(ram.start, &vec![0x5a; ram.size as usize]);
    let mem = Arc::new(Mutex::new(mem));
    let mut config = settings(&device.core, Some(ram), "");
    config.script = device.default_script().unwrap();
    config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);
    let target = Target::new(
        config,
        None,
        Some(FlashMethod::Flm(loader, bank.clone())),
        vec![],
    )
    .unwrap();
    transaction(&target, mem.clone(), base, sector);
    let mem = mem.lock().unwrap();
    assert_eq!(mem.checks, [Range::new(base, 2 * sector).unwrap()]);
    assert_eq!(mem.data(ram.start, ram.size), vec![0x5a; ram.size as usize]);
    assert_eq!(mem.data(0xe000_ed14, 4), ccr);
    assert_eq!(mem.data(0xe000_ed84, 4), 1u32.to_le_bytes());
    assert_eq!(mem.data(0xe000_ef74, 4), 0xc000_1fe0u32.to_le_bytes());
}

#[test]
fn stm32h7rs_gdb_load_preserves_boot_flash_and_dedicated_work_ram() {
    let catalog = Catalog::bundled();
    let device = catalog
        .devices
        .iter()
        .find(|device| device.name == "STM32H7S7L8HxH")
        .unwrap();
    let bank = &device.banks[0];
    let loader = catalog.loader(bank).unwrap();
    let ram = bank.ram.unwrap();
    let sector = 8192;
    let base = loader.flash.start;
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: Some(loader.clone()),
        cpuid: 0x411f_c271,
        erases: Vec::new(),
        checks: Vec::new(),
    };
    mem.store(base, &vec![0xa5; 3 * sector as usize]);
    mem.store(ram.start, &vec![0x5a; ram.size as usize]);
    let mem = Arc::new(Mutex::new(mem));
    let mut config = settings(&device.core, Some(ram), "");
    config.ap = device.ap;
    config.script = None;
    config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);
    let target = Target::new(
        config,
        None,
        Some(FlashMethod::Flm(loader, bank.clone())),
        vec![],
    )
    .unwrap();
    transaction(&target, mem.clone(), base, sector);
    let mem = mem.lock().unwrap();
    assert_eq!(mem.checks, [Range::new(base, 2 * sector).unwrap()]);
    assert_eq!(mem.data(ram.start, ram.size), vec![0x5a; ram.size as usize]);
}

#[test]
fn stm32h7rs_gdb_load_uses_xspi_and_preserves_the_next_sector() {
    let catalog = Catalog::bundled();
    let device = catalog
        .devices
        .iter()
        .find(|device| device.name == "STM32H7S7L8HxH")
        .unwrap();
    let bank = device
        .banks
        .iter()
        .find(|bank| bank.is_external_flash())
        .unwrap();
    let loader = catalog.loader(bank).unwrap();
    let ram = bank.ram.unwrap();
    let sector = 4096;
    let base = loader.flash.start + (64 << 20) - sector;
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: Some(loader.clone()),
        cpuid: 0x411f_c271,
        erases: Vec::new(),
        checks: Vec::new(),
    };
    mem.store(base, &vec![0xa5; 3 * sector as usize]);
    mem.store(ram.start, &vec![0x5a; ram.size as usize]);
    let mem = Arc::new(Mutex::new(mem));
    let mut config = settings(&device.core, Some(ram), "");
    config.ap = device.ap;
    config.script = None;
    config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);

    let profile =
        super::flash::Profile::new(FlashMethod::Flm(loader.clone(), bank.clone()), &config)
            .unwrap();
    let mut full_flash = super::flash::Transaction::default();
    full_flash.erase(&profile, loader.flash).unwrap();
    let plan = probex_cortex::programmer::plan(&loader, bank, &[], &[loader.flash], &config);
    assert!(plan.is_ok());

    let target = Target::new(
        config,
        None,
        Some(FlashMethod::Flm(loader, bank.clone())),
        vec![],
    )
    .unwrap();
    transaction(&target, mem.clone(), base, sector);
    let mem = mem.lock().unwrap();
    assert_eq!(mem.data(ram.start, ram.size), vec![0x5a; ram.size as usize]);
}

#[test]
fn rt685_audio_gdb_load_preserves_sectors_at_both_flash_aliases() {
    let catalog = Catalog::bundled();
    let board = development_boards::supported()
        .iter()
        .find(|board| board.name == "MIMXRT685-AUD-EVK")
        .unwrap();
    let device = catalog
        .devices
        .iter()
        .find(|device| board.matches(device))
        .unwrap();
    assert_eq!(
        device
            .banks
            .iter()
            .filter(|bank| board.allows(bank))
            .count(),
        2
    );
    for bank in device.banks.iter().filter(|bank| board.allows(bank)) {
        let loader = catalog.loader(bank).unwrap();
        let ram = bank.ram.unwrap();
        let sector = 4096;
        let base = loader.flash.start + (16 << 20) - sector;
        let mut mem = TargetMemory {
            bytes: BTreeMap::new(),
            regs: [0; 128],
            loader: Some(loader.clone()),
            cpuid: 0x410f_d213,
            erases: Vec::new(),
            checks: Vec::new(),
        };
        mem.store(base, &vec![0xa5; 3 * sector as usize]);
        mem.store(ram.start, &vec![0x5a; ram.size as usize]);
        let mem = Arc::new(Mutex::new(mem));
        let mut config = settings(&device.core, Some(ram), "");
        config.ap = device.ap;
        config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);
        let target = Target::new(
            config,
            None,
            Some(FlashMethod::Flm(loader, bank.clone())),
            vec![],
        )
        .unwrap();
        transaction(&target, mem.clone(), base, sector);
        assert_eq!(
            mem.lock().unwrap().data(ram.start, ram.size),
            vec![0x5a; ram.size as usize]
        );
    }
}

#[test]
fn stm32wl43_gdb_load_preserves_bytes_and_work_ram_at_the_end_of_flash() {
    let catalog = Catalog::bundled();
    let device = catalog
        .devices
        .iter()
        .find(|device| device.name == "STM32WL43REVx")
        .unwrap();
    let bank = &device.banks[0];
    let loader = catalog.loader(bank).unwrap();
    let ram = bank.ram.unwrap();
    let sector = 2048;
    let base = loader.flash.end() as u32 - 3 * sector;
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: Some(loader.clone()),
        cpuid: 0x410f_d210,
        erases: Vec::new(),
        checks: Vec::new(),
    };
    mem.store(base, &vec![0xa5; 3 * sector as usize]);
    mem.store(ram.start, &vec![0x5a; ram.size as usize]);
    let mem = Arc::new(Mutex::new(mem));
    let mut config = settings(&device.core, Some(ram), "");
    config.ap = device.ap;
    config.script = device.default_script().unwrap();
    config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);
    let target = Target::new(
        config,
        None,
        Some(FlashMethod::Flm(loader, bank.clone())),
        vec![],
    )
    .unwrap();
    transaction(&target, mem.clone(), base, sector);
    let mem = mem.lock().unwrap();
    assert_eq!(mem.checks, [Range::new(base, 2 * sector).unwrap()]);
    assert_eq!(mem.data(ram.start, ram.size), vec![0x5a; ram.size as usize]);
}

#[test]
fn stm32_radio_gdb_load_uses_the_wl3r_flash_window() {
    let catalog = Catalog::bundled();
    let device = catalog
        .devices
        .iter()
        .find(|device| device.name == "STM32WL3RKBVx")
        .unwrap();
    let bank = &device.banks[0];
    let loader = catalog.loader(bank).unwrap();
    let ram = bank.ram.unwrap();
    let base = 0x1004_0000;
    let sector = 2048;
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: Some(loader.clone()),
        cpuid: 0x410c_c601,
        erases: Vec::new(),
        checks: Vec::new(),
    };
    mem.store(base, &vec![0xa5; 3 * sector as usize]);
    mem.store(ram.start, &vec![0x5a; ram.size as usize]);
    let mem = Arc::new(Mutex::new(mem));
    let mut config = settings(&device.core, Some(ram), "");
    config.script = None;
    config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);
    let target = Target::new(
        config,
        None,
        Some(FlashMethod::Flm(loader, bank.clone())),
        vec![],
    )
    .unwrap();
    transaction(&target, mem.clone(), base, sector);
    let mem = mem.lock().unwrap();
    assert_eq!(mem.checks, [Range::new(base, 2 * sector).unwrap()]);
    assert_eq!(mem.data(ram.start, ram.size), vec![0x5a; ram.size as usize]);
}

#[test]
fn stm32f1_gdb_load_preserves_sectors_across_the_xl_bank_boundary() {
    let catalog = Catalog::bundled();
    let device = catalog
        .devices
        .iter()
        .find(|device| device.name == "STM32F103ZG")
        .unwrap();
    let bank = &device.banks[0];
    let loader = catalog.loader(bank).unwrap();
    let ram = bank.ram.unwrap();
    let sector = 2048;
    let base = 0x0808_0000 - sector;
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: Some(loader.clone()),
        cpuid: 0x411f_c231,
        erases: Vec::new(),
        checks: Vec::new(),
    };
    mem.store(0xe004_2000, &0x1000_0430u32.to_le_bytes());
    mem.store(base, &vec![0xa5; 3 * sector as usize]);
    mem.store(ram.start, &vec![0x5a; ram.size as usize]);
    let mem = Arc::new(Mutex::new(mem));
    let mut config = settings(&device.core, Some(ram), "");
    config.script = None;
    config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);
    let target = Target::new(
        config,
        None,
        Some(FlashMethod::Flm(loader, bank.clone())),
        vec![],
    )
    .unwrap();
    transaction(&target, mem.clone(), base, sector);
    let mem = mem.lock().unwrap();
    assert_eq!(mem.checks, [Range::new(base, 2 * sector).unwrap()]);
    assert_eq!(mem.data(ram.start, ram.size), vec![0x5a; ram.size as usize]);
}

#[test]
fn renesas_gdb_load_checks_and_preserves_the_upper_bank() {
    let catalog = Catalog::bundled();
    for (part, base, sector, cpuid) in [
        ("R7FA8M1AH", 0x0220_0000, 8192, 0x410f_d230),
        ("R7FA4L1BD", 0x0020_0000, 2048, 0x410f_d210),
    ] {
        let device = catalog
            .devices
            .iter()
            .find(|device| device.name == part)
            .unwrap();
        let bank = device.banks.iter().find(|bank| bank.start == base).unwrap();
        let loader = catalog.loader(bank).unwrap();
        let ram = bank.ram.unwrap();
        let mut mem = TargetMemory {
            bytes: BTreeMap::new(),
            regs: [0; 128],
            loader: Some(loader.clone()),
            cpuid,
            erases: Vec::new(),
            checks: Vec::new(),
        };
        mem.store(base, &vec![0xa5; 3 * sector as usize]);
        mem.store(ram.start, &vec![0x5a; ram.size as usize]);
        let mem = Arc::new(Mutex::new(mem));
        let mut config = settings(&device.core, Some(ram), "");
        config.script = None;
        config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);
        let target = Target::new(
            config,
            None,
            Some(FlashMethod::Flm(loader, bank.clone())),
            vec![],
        )
        .unwrap();
        transaction(&target, mem.clone(), base, sector);
        let mem = mem.lock().unwrap();
        assert_eq!(mem.checks, [Range::new(base, 2 * sector).unwrap()]);
        assert_eq!(mem.data(ram.start, ram.size), vec![0x5a; ram.size as usize]);
    }
}

#[test]
fn renesas_mf4_gdb_load_preserves_partial_blocks_in_the_ra0e3_work_area() {
    let catalog = Catalog::bundled();
    let device = catalog
        .devices
        .iter()
        .find(|device| device.name == "R7FA0E303")
        .unwrap();
    let bank = &device.banks[0];
    let loader = catalog.loader(bank).unwrap();
    let ram = bank.ram.unwrap();
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: Some(loader.clone()),
        cpuid: 0x410f_d201,
        erases: Vec::new(),
        checks: Vec::new(),
    };
    mem.store(0, &vec![0xa5; 3 * 2048]);
    mem.store(ram.start, &vec![0x5a; ram.size as usize]);
    let mem = Arc::new(Mutex::new(mem));
    let mut config = settings(&device.core, Some(ram), "");
    config.script = None;
    config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);
    let target = Target::new(
        config,
        None,
        Some(FlashMethod::Flm(loader, bank.clone())),
        vec![],
    )
    .unwrap();
    transaction(&target, mem.clone(), 0, 2048);
    let mem = mem.lock().unwrap();
    assert_eq!(mem.checks, [Range::new(0, 4096).unwrap()]);
    assert_eq!(mem.data(ram.start, ram.size), vec![0x5a; ram.size as usize]);
}

#[test]
fn gd32w515_gdb_load_checks_both_sectors_before_erasing_and_verifies_readback() {
    let catalog = Catalog::bundled();
    let device = catalog
        .devices
        .iter()
        .find(|device| device.name == "GD32W515PIQ6")
        .unwrap();
    for bank in &device.banks {
        let loader = catalog.loader(bank).unwrap();
        let ram = bank.ram.unwrap();
        let base = bank.start;
        let mut mem = TargetMemory {
            bytes: BTreeMap::new(),
            regs: [0; 128],
            loader: Some(loader.clone()),
            cpuid: 0x410f_d213,
            erases: Vec::new(),
            checks: Vec::new(),
        };
        mem.store(base, &vec![0xa5; 3 * 4096]);
        mem.store(ram.start, &vec![0x5a; ram.size as usize]);
        let mem = Arc::new(Mutex::new(mem));
        let mut config = settings(&device.core, Some(ram), "");
        config.script = None;
        config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);
        let target = Target::new(
            config,
            None,
            Some(FlashMethod::Flm(loader, bank.clone())),
            vec![],
        )
        .unwrap();
        transaction(&target, mem.clone(), base, 4096);
        let mem = mem.lock().unwrap();
        assert_eq!(mem.checks, [Range::new(base, 8192).unwrap()]);
        assert_eq!(mem.data(ram.start, ram.size), vec![0x5a; ram.size as usize]);
    }
}

#[test]
fn mcxe3_gdb_load_prepares_the_exact_work_area_before_flm_backup() {
    let catalog = Catalog::bundled();
    for name in ["MCXE31BMPB", "MCXE32BMPB"] {
        let device = catalog
            .devices
            .iter()
            .find(|device| device.name == name && device.ap == 4)
            .unwrap();
        for bank in &device.banks {
            let loader = catalog.loader(bank).unwrap();
            let ram = bank.ram.unwrap();
            let mut config = settings(
                &device.core,
                Some(ram),
                r#"
                U32 work_start;
                int PrepareFlashWorkArea(void) {
                    work_start = PROBEX_DFP_HookValue(0);
                    U32 size = PROBEX_DFP_HookValue(1);
                    if (attached != 2 || work_start != 0x20400000 || size <= 8192) { return -1; }
                    PROBEX_MEM_WriteU32(work_start, 0x11223344);
                    return 0;
                }
                int FinishFlashWorkArea(void) {
                    PROBEX_MEM_WriteU32(work_start + 4, 0x55667788);
                    return 0;
                }
            "#,
            );
            config.ap = device.ap;
            config.stack_bytes = probex_cortex::programmer::default_stack(&loader, Some(ram));
            let mut mem = TargetMemory {
                bytes: BTreeMap::new(),
                regs: [0; 128],
                loader: Some(loader.clone()),
                cpuid: 0x411f_c272,
                erases: Vec::new(),
                checks: Vec::new(),
            };
            mem.store(bank.start, &vec![0xa5; 3 * 8192]);
            let mem = Arc::new(Mutex::new(mem));
            let target = Target::new(
                config,
                None,
                Some(FlashMethod::Flm(loader, bank.clone())),
                vec![],
            )
            .unwrap();
            transaction(&target, mem.clone(), bank.start, 8192);
            assert_eq!(
                mem.lock().unwrap().data(ram.start, 8),
                [0x44, 0x33, 0x22, 0x11, 0x88, 0x77, 0x66, 0x55]
            );
        }
    }
}

#[test]
fn gdb_load_runs_dfp_programming_sequences_and_readback() {
    let script = r#"
        int DfpFlashEraseSector(void) {
            PROBEX_MEM_WriteU32(0x40001000, PROBEX_DFP_HookValue(1));
            return 0;
        }
        int DfpFlashProgramPage(void) {
            PROBEX_DFP_FlashWriteBuffer(0, 0, 5, PROBEX_DFP_HookValue(1), 0, PROBEX_DFP_HookValue(2), 33, -1);
            return 0;
        }
    "#;
    let flash = DfpFlashRegion {
        ownership: FlashOwnership::Unknown,
        name: "DFP test geometry".into(),
        region: Range::new(0x1000, 48).unwrap(),
        page_size: 4,
        blank_value: u64::MAX,
        filler: u64::MAX,
        program_timeout_ms: 100,
        erase_timeout_ms: 100,
        blocks: vec![DfpFlashBlock {
            start: 0x1000,
            size: 16,
            count: 3,
            arg: 0,
        }],
    };
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: None,
        cpuid: 0x410f_c240,
        erases: Vec::new(),
        checks: Vec::new(),
    };
    mem.store(0x1000, &[0xa5; 48]);
    // A vFlashErase can span two DFP regions even if vFlashWrite only
    // touches the first. Preserve the original single-region case below.
    let failing = settings(
        "Cortex-M4",
        None,
        &script.replace(
            "PROBEX_MEM_WriteU32",
            "if (PROBEX_DFP_HookValue(1) == 0x1010) { return -1; } PROBEX_MEM_WriteU32",
        ),
    );
    let make_region = |start: u32, config: &Settings| {
        let mut region = flash.clone();
        region.region = Range::new(start, 16).unwrap();
        region.blocks[0].start = start;
        region.blocks[0].count = 1;
        probex_cortex::programmer::batch::Binding::new(FlashMethod::Sequence(region), config)
    };
    let three = [0x1000, 0x1010, 0x1020].map(|start| make_region(start, &failing));
    let target = Target::from_bindings(failing, None, Some(three.into()), vec![], None).unwrap();
    let memory = Arc::new(Mutex::new(TargetMemory {
        bytes: mem.bytes.clone(),
        regs: mem.regs,
        loader: None,
        cpuid: mem.cpuid,
        erases: Vec::new(),
        checks: Vec::new(),
    }));
    let mut session = Session::new(Box::new(Debugger(memory.clone(), None)));
    session.init().unwrap();
    let arm = Arm::from_session(session, 1_000_000, ArmLink::Swd, 0, None);
    let mut client = Client::default();
    for cmd in ["vFlashErase:1000,30", "vFlashDone", "D"] {
        client
            .commands
            .get_mut()
            .extend(rsp::encode(cmd.as_bytes()));
    }
    let mut events = Vec::new();
    target
        .serve_arm(arm, &mut client, |_| {}, |event| events.push(event))
        .unwrap();
    let Some(FlashEvent::Finished(Err(reason))) = events.last() else {
        panic!("A failed second bank must report failure")
    };
    assert!(reason.contains("region 2/3 at 0x00001010"), "{reason}");
    {
        let memory = memory.lock().unwrap();
        assert_eq!(memory.erases, [0x1000]);
        assert_eq!(memory.data(0x1010, 32), [0xa5; 32]);
    }
    let config = settings("Cortex-M4", None, script);
    let regions = [0x1000, 0x1010].map(|start| make_region(start, &config));
    let multi = Target::from_bindings(config, None, Some(regions.into()), vec![], None).unwrap();
    let profile = multi.flash.as_ref().unwrap();
    let mut staged = super::flash::Transaction::default();
    for complete in [false, true] {
        staged
            .erase(profile, Range::new(0x1010, 16).unwrap())
            .unwrap();
        staged.write(profile, 0x101f, vec![]).unwrap();
        staged.write(profile, 0x100f, b"ab".to_vec()).unwrap();
        if complete {
            staged
                .erase(profile, Range::new(0x1000, 16).unwrap())
                .unwrap();
        }
        assert_eq!(staged.finish().is_ok(), complete);
    }
    let second = TargetMemory {
        bytes: mem.bytes.clone(),
        regs: mem.regs,
        loader: None,
        cpuid: mem.cpuid,
        erases: Vec::new(),
        checks: Vec::new(),
    };
    for bad in [
        "vFlashWrite",
        "vFlashErase",
        "vFlashDone:extra",
        "vFlashWrite:1010",
    ] {
        let memory = Arc::new(Mutex::new(TargetMemory {
            bytes: mem.bytes.clone(),
            regs: mem.regs,
            loader: None,
            cpuid: mem.cpuid,
            erases: Vec::new(),
            checks: Vec::new(),
        }));
        let mut client = Client::default();
        for cmd in [
            "vFlashErase:1000,20",
            "vFlashWrite:1000:code",
            bad,
            "vFlashWrite:1010:rest",
            "vFlashDone",
            "D",
        ] {
            client
                .commands
                .get_mut()
                .extend(rsp::encode(cmd.as_bytes()));
        }
        let mut session = Session::new(Box::new(Debugger(memory.clone(), None)));
        session.init().unwrap();
        let arm = Arm::from_session(session, 1_000_000, ArmLink::Swd, 0, None);
        let mut events = Vec::new();
        multi
            .serve_arm(arm, &mut client, |_| {}, |event| events.push(event))
            .unwrap();
        assert!(
            events.is_empty(),
            "partial transaction accepted after {bad}"
        );
        assert!(memory.lock().unwrap().erases.is_empty());
        assert!(client.replies.windows(3).any(|p| p == b"E01"));
    }
    transaction(&multi, Arc::new(Mutex::new(second)), 0x1000, 16);
    let target = Target::new(
        settings("Cortex-M4", None, script),
        None,
        Some(FlashMethod::Sequence(flash)),
        vec![],
    )
    .unwrap();
    let mem = Arc::new(Mutex::new(mem));
    transaction(&target, mem.clone(), 0x1000, 16);

    // The loader must run without any of the debugger's live comparators.
    let log = PointLog::default();
    let mut session = Session::new(Box::new(Debugger(mem, Some(log.clone()))));
    session.init().unwrap();
    let arm = Arm::from_session(session, 1_000_000, ArmLink::Swd, 0, None);
    let mut client = Client::default();
    for cmd in [
        "Z2,2000,4",
        "vFlashErase:1000,10",
        "vFlashDone",
        "z2,2000,4",
        "D",
    ] {
        client
            .commands
            .get_mut()
            .extend(rsp::encode(cmd.as_bytes()));
    }
    let mut started = false;
    target
        .serve_arm(
            arm,
            &mut client,
            |_| {},
            |event| {
                if matches!(event, FlashEvent::Started(_)) {
                    started = true;
                    assert_eq!(log.lock().unwrap()[..], [(7, 0x2000), (8, 2)]);
                }
            },
        )
        .unwrap();
    assert!(started);
    assert!(!client.replies.windows(3).any(|p| p == b"E01"));
    assert_eq!(log.lock().unwrap().len(), 2);
}

#[test]
fn immediate_breakpoint_is_reported_before_another_socket_read() {
    let target = Target::new(settings("Cortex-M0+", None, ""), None, None, vec![]).unwrap();
    for command in [b"c".as_slice(), b"vCont;c:1"] {
        let mem = TargetMemory {
            bytes: BTreeMap::new(),
            regs: [0; 128],
            loader: None,
            cpuid: 0x410c_c601,
            erases: vec![],
            checks: vec![],
        };
        let mut session = Session::new(Box::new(Debugger(Arc::new(Mutex::new(mem)), None)));
        session.init().unwrap();
        let arm = Arm::from_session(session, 1_000_000, ArmLink::Swd, 0, None);
        let mut client = Client::default();
        client.commands.get_mut().extend(rsp::encode(command));
        target.serve_arm(arm, &mut client, |_| {}, |_| {}).unwrap();
        assert_eq!(client.replies, [vec![b'+'], rsp::encode(b"S05")].concat());
    }
}

#[test]
fn rsp_point_types_preserve_watch_ranges_and_normalize_thumb() {
    use probex_core::ArmPointKind::*;
    for code in b"01" {
        assert_eq!(
            super::point_spec(*code, 0x1001, 4).unwrap(),
            (Execute, 0x1000, 2)
        );
    }
    for (code, kind) in [(b'2', Write), (b'3', Read), (b'4', Access)] {
        assert_eq!(
            super::point_spec(code, 0x2001, 1).unwrap(),
            (kind, 0x2001, 1)
        );
        assert!(super::point_spec(code, 0x2001, 4).is_err());
        assert!(super::point_spec(code, 0x2000, 0).is_err());
    }
}

#[test]
fn rsp_native_points_are_removed_by_token_on_clear_and_disconnect() {
    let target = Target::new(settings("Cortex-M0+", None, ""), None, None, vec![]).unwrap();
    let regs = [0; 128];
    let log = PointLog::default();
    let mem = Arc::new(Mutex::new(TargetMemory {
        bytes: BTreeMap::new(),
        regs,
        loader: None,
        cpuid: 0x410c_c601,
        erases: vec![],
        checks: vec![],
    }));
    let mut session = Session::new(Box::new(Debugger(mem, Some(log.clone()))));
    session.init().unwrap();
    let arm = Arm::from_session(session, 1_000_000, ArmLink::Swd, 0, None);
    let mut client = Client::default();
    for cmd in [
        "Z0,1001,2",
        "Z1,1000,2",
        "Z2,2000,4",
        "z2,2000,4",
        "z1,1000,2",
        "Z3,2001,1",
        "Z4,2002,2",
        "D",
    ] {
        client
            .commands
            .get_mut()
            .extend(rsp::encode(cmd.as_bytes()));
    }
    target.serve_arm(arm, &mut client, |_| {}, |_| {}).unwrap();
    assert_eq!(
        log.lock().unwrap()[..],
        [
            (7, 0x1000),
            (7, 0x2000),
            (8, 3),
            (8, 2),
            (7, 0x2001),
            (7, 0x2002),
            (8, 6),
            (8, 7)
        ]
    );
}

fn fpb_step_session(commands: &[&str]) -> (Result<Ended, String>, Vec<(u8, u32)>) {
    let target = Target::new(settings("Cortex-M0+", None, ""), None, None, vec![]).unwrap();
    let log = PointLog::default();
    let mut regs = [0; 128];
    regs[15] = 0x1001;
    let mem = Arc::new(Mutex::new(TargetMemory {
        bytes: BTreeMap::new(),
        regs,
        loader: None,
        cpuid: 0x410c_c601,
        erases: vec![],
        checks: vec![],
    }));
    let mut session = Session::new(Box::new(Debugger(mem, Some(log.clone()))));
    session.init().unwrap();
    let arm = Arm::from_session(session, 1_000_000, ArmLink::Swd, 0, None);
    let mut client = Client::default();
    for cmd in commands {
        client
            .commands
            .get_mut()
            .extend(rsp::encode(cmd.as_bytes()));
    }
    let result = target.serve_arm(arm, &mut client, |_| {}, |_| {});
    let events = log.lock().unwrap().clone();
    (result, events)
}

#[test]
fn fpb_step_suspends_only_the_current_execute_point_once() {
    for step in ["s", "vCont;s", "vCont;s:1"] {
        let (result, events) =
            fpb_step_session(&["Z1,1000,2", "Z1,1002,2", step, "?", "z1,1000,2", "D"]);
        result.unwrap();
        assert_eq!(
            events,
            [
                (7, 0x1000),
                (7, 0x1002),
                (8, 2),
                (4, 0x1001),
                (7, 0x1000),
                (8, 6),
                (8, 3)
            ]
        );
    }
}

#[test]
fn fpb_step_honors_explicit_pc_and_leaves_other_points_armed() {
    let (result, events) = fpb_step_session(&["Z1,1000,2", "s1002", "D"]);
    result.unwrap();
    assert_eq!(events, [(7, 0x1000), (4, 0x1002), (8, 2)]);
}

#[test]
fn fpb_step_rejects_stale_token_before_execution() {
    // The simulated probe reports token 5 as stale.
    let (result, events) = fpb_step_session(&[
        "Z1,1002,2",
        "Z1,1004,2",
        "Z1,1006,2",
        "Z1,1000,2",
        "s",
        "c",
        "D",
    ]);
    assert!(matches!(result, Err(e) if e.contains("Stale FPB")));
    assert!(!events.iter().any(|op| op.0 == 4));
}

#[test]
fn fpb_step_failed_rearm_ends_session_without_replaying_step() {
    let (result, events) = fpb_step_session(&["Z1,1200,2", "s1200", "s", "c", "D"]);
    assert!(matches!(result, Err(e) if e.contains("Failed to rearm")));
    assert_eq!(events, [(7, 0x1200), (8, 2), (4, 0x1200), (7, 0x1200)]);
}

#[test]
fn fpb_step_legacy_rearms_and_restores_the_original_comparator() {
    let target = Target::new(settings("Cortex-M4", None, ""), None, None, vec![]).unwrap();
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: None,
        cpuid: 0x410f_c241,
        erases: vec![],
        checks: vec![],
    };
    mem.regs[15] = 0x1000;
    mem.store(FP_CTRL, &0x11u32.to_le_bytes());
    mem.store(FP_CTRL + 8, &0x40u32.to_le_bytes());
    let mem = Arc::new(Mutex::new(mem));
    let mut session = Session::new(Box::new(Debugger(mem.clone(), None)));
    session.init().unwrap();
    let arm = Arm::from_session(session, 1_000_000, ArmLink::Swd, 0, None);
    let mut client = Client::default();
    for cmd in ["Z1,1000,2", "s", "me0002008,4", "D"] {
        client
            .commands
            .get_mut()
            .extend(rsp::encode(cmd.as_bytes()));
    }
    target.serve_arm(arm, &mut client, |_| {}, |_| {}).unwrap();
    let packet = rsp::encode(b"01100040");
    assert!(client.replies.windows(packet.len()).any(|w| w == packet));
    let mem = mem.lock().unwrap();
    assert_eq!(mem.regs[15], 0x1002);
    assert_eq!(mem.data(FP_CTRL + 8, 4), 0x40u32.to_le_bytes());
}

#[test]
fn rsp_native_reset_unavailable_and_stale_tokens() {
    let target = Target::new(
        settings("Cortex-M0+", None, "int ResetTarget(void) { return 0; }"),
        None,
        None,
        vec![],
    )
    .unwrap();
    let regs = [0; 128];
    let log = PointLog::default();
    let mem = Arc::new(Mutex::new(TargetMemory {
        bytes: BTreeMap::new(),
        regs,
        loader: None,
        cpuid: 0x410c_c601,
        erases: vec![],
        checks: vec![],
    }));
    let mut session = Session::new(Box::new(Debugger(mem, Some(log.clone()))));
    session.init().unwrap();
    let arm = Arm::from_session(session, 1_000_000, ArmLink::Swd, 0, None);
    let mut client = Client::default();
    for cmd in [
        "Z2,3000,4",
        "Z1,1000,2",
        "qRcmd,7265736574",
        "z1,1000,2",
        "Z1,1000,2",
        "z1,1000,2",
        "D",
    ] {
        client
            .commands
            .get_mut()
            .extend(rsp::encode(cmd.as_bytes()));
    }
    target.serve_arm(arm, &mut client, |_| {}, |_| {}).unwrap();
    let empty = rsp::encode(b"");
    assert!(client.replies.windows(empty.len()).any(|p| p == empty));
    assert!(!client.replies.windows(3).any(|p| p == b"E01"));
    assert_eq!(
        log.lock().unwrap()[..],
        [(7, 0x3000), (7, 0x1000), (7, 0x1000), (8, 5)]
    );
}

#[test]
fn old_firmware_uses_direct_fpb_and_declines_watchpoints() {
    let target = Target::new(settings("Cortex-M0+", None, ""), None, None, vec![]).unwrap();
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: None,
        cpuid: 0x410c_c601,
        erases: vec![],
        checks: vec![],
    };
    mem.store(FP_CTRL, &0x11u32.to_le_bytes());
    mem.store(FP_CTRL + 8, &0x40u32.to_le_bytes());
    let mem = Arc::new(Mutex::new(mem));
    let mut session = Session::new(Box::new(Debugger(mem.clone(), None)));
    session.init().unwrap();
    let arm = Arm::from_session(session, 1_000_000, ArmLink::Swd, 0, None);
    let mut client = Client::default();
    for cmd in ["Z1,1000,2", "me0002008,4", "Z2,2000,4", "D"] {
        client
            .commands
            .get_mut()
            .extend(rsp::encode(cmd.as_bytes()));
    }
    target.serve_arm(arm, &mut client, |_| {}, |_| {}).unwrap();
    for expected in [b"01100040".as_slice(), b""] {
        let packet = rsp::encode(expected);
        assert!(client
            .replies
            .windows(packet.len())
            .any(|window| window == packet));
    }
    assert_eq!(
        mem.lock().unwrap().data(FP_CTRL + 8, 4),
        0x40u32.to_le_bytes()
    );
}

#[test]
fn rsp_reports_owned_dwt_hits_and_replays_the_cached_stop() {
    let target = Target::new(settings("Cortex-M4", None, ""), None, None, vec![]).unwrap();
    for (cmd, run, function, expected) in [
        ("Z2,2000,4", "c", 6u32, "T05watch:2000;"),
        ("Z3,2000,4", "vCont;c", 5, "T05rwatch:2000;"),
        ("Z4,2000,4", "vCont;c:1", 7, "T05awatch:2000;"),
        ("Z3,2000,4", "s", 5, "T05rwatch:2000;"),
        ("Z4,2000,4", "vCont;s:1", 7, "T05awatch:2000;"),
        ("Z4,2000,4", "s", 5, "S05"),
    ] {
        let mut mem = TargetMemory {
            bytes: BTreeMap::new(),
            regs: [0; 128],
            loader: None,
            cpuid: 0x410f_c240,
            erases: vec![],
            checks: vec![],
        };
        mem.store(DFSR, &4u32.to_le_bytes());
        mem.store(0xe000_1020, &0x2000u32.to_le_bytes());
        mem.store(0xe000_1024, &2u32.to_le_bytes());
        mem.store(0xe000_1028, &(function | (1 << 24)).to_le_bytes());
        let mut session = Session::new(Box::new(Debugger(
            Arc::new(Mutex::new(mem)),
            Some(PointLog::default()),
        )));
        session.init().unwrap();
        let arm = Arm::from_session(session, 1_000_000, ArmLink::Swd, 0, None);
        let mut client = Client::default();
        for command in [cmd, run] {
            client
                .commands
                .get_mut()
                .extend(rsp::encode(command.as_bytes()));
        }
        client.commands.get_mut().extend(rsp::encode(b"?"));
        target.serve_arm(arm, &mut client, |_| {}, |_| {}).unwrap();
        let packet = rsp::encode(expected.as_bytes());
        assert_eq!(
            client
                .replies
                .windows(packet.len())
                .filter(|p| *p == packet)
                .count(),
            2,
            "{cmd} {run} {:?}",
            client.replies
        );
    }
}

#[test]
fn ambiguous_dwt_hits_consume_all_matches_without_guessing() {
    let mut points = BTreeMap::new();
    for slot in [1u8, 3] {
        points.insert(
            (ArmPointKind::Write as u8, 0x2000, 1u16 << slot),
            Point::Native {
                token: u32::from(slot),
                slot,
                installed: true,
            },
        );
    }
    assert_eq!(watch_stop(&points, 2, |_| panic!("not a DWT stop")), None);
    let mut matched = vec![];
    assert_eq!(
        watch_stop(&points, 4, |address| match address & 15 {
            0 => Some(0x2000),
            4 => Some((address - 0xe000_1024) / 16),
            _ => {
                matched.push(address);
                Some((1 << 24) | 6)
            }
        }),
        None
    );
    assert_eq!(matched, [0xe000_1038, 0xe000_1058]);
}

#[test]
fn gdb_transaction_erases_across_two_banks_and_restores_work_ram() {
    use probex_cortex::programmer::batch::Binding;
    let catalog = Catalog::bundled();
    let board = development_boards::supported()
        .iter()
        .find(|b| b.name == "FRDM-KE04Z")
        .unwrap();
    let device = catalog.devices.iter().find(|d| board.matches(d)).unwrap();
    let bank = &device.banks[board.preferred_bank(device).unwrap()];
    let loader = catalog.loader(bank).unwrap();
    let ram = bank.ram.unwrap();
    let mut config = settings(&device.core, Some(ram), "");
    config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);
    let bindings = [0x200, 0x400].map(|start| {
        let mut part = bank.clone();
        part.start = start;
        part.size = Some(0x200);
        Binding::new(FlashMethod::Flm(loader.clone(), part), &config)
    });
    let mut mem = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: Some(loader),
        cpuid: 0x410c_c601,
        erases: Vec::new(),
        checks: Vec::new(),
    };
    mem.store(0, &[0xa5; 0x800]);
    mem.store(ram.start, &vec![0x5a; ram.size as usize]);
    let mem = Arc::new(Mutex::new(mem));
    let target = Target::from_bindings(config, None, Some(bindings.into()), vec![], None).unwrap();
    transaction(&target, mem.clone(), 0x200, 0x200);
    let mem = mem.lock().unwrap();
    assert_eq!(mem.data(ram.start, ram.size), vec![0x5a; ram.size as usize]);
    assert_eq!(mem.regs, [0; 128]);
}

#[test]
fn rsp_flash_points_share_one_erase_and_restore_on_stop() {
    use probex_cortex::cortex_flash::{PAGE, READY};
    let catalog = Catalog::bundled_shared();
    let device = catalog
        .devices
        .iter()
        .find(|d| d.name == "nRF52840_xxAA")
        .unwrap();
    let path = std::env::temp_dir().join(format!("probex-nvmc-{}.json", std::process::id()));
    use crate::cortex_gdb::ProfileGdbExt;
    let profile = probex_cortex::profile::Profile::load(&device.name, None, None, None).unwrap();
    let target = profile
        .gdb_target(settings("Cortex-M4", None, ""), true, Some(0))
        .unwrap()
        .with_flash_breakpoints(device, path.clone(), Some(0))
        .unwrap();
    let mut memory = TargetMemory {
        bytes: BTreeMap::new(),
        regs: [0; 128],
        loader: None,
        cpuid: 0x410fc241,
        erases: vec![],
        checks: vec![],
    };
    for (a, v) in [
        (READY, 1u32),
        (0x10000100, 0x52840),
        (0x10000010, PAGE),
        (0x10000014, 256),
        (0x10000060, 1),
        (0x10000064, 2),
    ] {
        memory.store(a, &v.to_le_bytes());
    }
    let mut page = vec![255; PAGE as usize];
    page[..6].fill(1);
    memory.store(PAGE, &page);
    let mem = Arc::new(Mutex::new(memory));
    let log = PointLog::default();
    let mut session = Session::new(Box::new(Debugger(mem.clone(), Some(log.clone()))));
    session.init().unwrap();
    let arm = Arm::from_session(session, 1_000_000, ArmLink::Swd, 0, None);
    let mut client = Client::default();
    for cmd in [
        "Z2,2000,4",
        "Z0,1001,2",
        "Z0,1002,2",
        "Z0,1004,2",
        "z0,1004,2",
        "c",
    ] {
        client
            .commands
            .get_mut()
            .extend(rsp::encode(cmd.as_bytes()));
    }
    target
        .serve_arm(
            arm,
            &mut client,
            |event| {
                if let Progress::Message(msg) = event {
                    eprintln!("{msg}")
                }
            },
            |_| {},
        )
        .unwrap();
    let mem = mem.lock().unwrap();
    // Suspend for both patch and restore. Cleanup must use the newest token.
    let ops = log.lock().unwrap();
    assert_eq!(
        ops.iter().map(|op| op.0).collect::<Vec<_>>(),
        [7, 8, 7, 8, 7, 8]
    );
    assert_ne!(ops[1].1, ops[3].1);
    assert_ne!(ops[3].1, ops[5].1);
    assert_eq!(mem.erases, [PAGE, PAGE]);
    assert_eq!(mem.data(PAGE, PAGE), page);
    assert!(!path.exists());
    assert!(client.replies.ends_with(&rsp::encode(b"S05")));
}

#[test]
fn flash_points_require_a_matching_bank_and_unused_backup_path() {
    let catalog = Catalog::bundled_shared();
    let device = catalog
        .devices
        .iter()
        .find(|d| d.name == "STM32F401CCUx")
        .unwrap();
    let path = std::env::temp_dir().join(format!("probex-flm-{}.json", std::process::id()));
    let options = points::Options::new(device, 0, path.clone(), Some(0x08000000)).unwrap();
    assert!(options.contains(0x08004000));
    assert!(!options.contains(0x20000000));
    assert!(points::Options::new(device, 1, path.clone(), None).is_err());
    assert!(points::Options::new(device, 0, path.clone(), Some(0)).is_err());
    let pending = path.with_extension("pending");
    std::fs::File::create_new(&pending).unwrap();
    let result = points::Options::new(device, 0, path, None);
    std::fs::remove_file(pending).unwrap();
    assert!(result.is_err());
}

#[test]
fn stm32h7rs_xspi_read_attached_flm_initializes_and_restores_work_ram() {
    struct XspiReadTarget {
        bytes: BTreeMap<u32, u8>,
        regs: [u32; 128],
        loader: probex_cortex::flm::Loader,
        mapped: bool,
        events: Vec<(u32, u32)>,
    }
    struct SharedXspi(Arc<Mutex<XspiReadTarget>>);
    impl TunnelTransport for SharedXspi {
        fn exchange(&mut self, tunnel: u8, req: &[u8]) -> Result<Vec<u8>, TransportError> {
            let mut target = self.0.lock().unwrap();
            let mut response = vec![req[0], 0];
            match (tunnel, req[0]) {
                (0, 1) => response.extend([2, 0, 0, 0xf4, 0x1f, 1, 0, 0, 0]),
                (0, 0x23) => {}
                (3, 1) => {
                    response.extend([1, 0, 0, 0]);
                    response.extend(0x2ba0_1477u32.to_le_bytes());
                }
                (3, 2) => {
                    response.extend([1, 0, 0, 0]);
                    if req[5] & 2 != 0 {
                        response.extend(0xf000_0000u32.to_le_bytes());
                    }
                }
                (3, 3) => {
                    let addr = u32::from_le_bytes(req[5..9].try_into().unwrap());
                    let len = u32::from(u16::from_le_bytes(req[9..11].try_into().unwrap())) * 4;
                    match addr {
                        CPUID => response.extend(0x411f_c271u32.to_le_bytes()),
                        DHCSR => response.extend((1u32 << 17).to_le_bytes()),
                        a if a >= target.loader.flash.start && !target.mapped => {
                            response.extend(std::iter::repeat_n(0xee, len as usize));
                        }
                        _ => {
                            for a in addr..addr + len {
                                response.push(*target.bytes.get(&a).unwrap_or(&0));
                            }
                        }
                    }
                }
                (3, 4) => {
                    let addr = u32::from_le_bytes(req[5..9].try_into().unwrap());
                    if addr == DHCSR {
                        if req[13] & 3 == 1 {
                            let base = target.regs[14] & !1;
                            let entry = (target.regs[15] & !1) - base - 4;
                            if entry == target.loader.init {
                                assert_eq!(target.regs[2], 3);
                                target.mapped = true;
                                target.events.push((entry, 3));
                            } else if Some(entry) == target.loader.uninit {
                                assert_eq!(target.regs[0], 3);
                                target.mapped = false;
                                target.events.push((entry, 3));
                            } else {
                                panic!("unexpected FLM entry {entry:#x}");
                            }
                            target.regs[0] = 0;
                            target.regs[15] = base;
                            target.bytes.extend((DFSR..).zip(2u32.to_le_bytes()));
                        }
                    } else {
                        target.bytes.extend((addr..).zip(req[13..].iter().copied()));
                    }
                }
                (3, 9) => {
                    response.push(req[6]);
                    for record in req[7..].chunks_exact(6) {
                        let slot = &mut target.regs[usize::from(record[1])];
                        if record[0] == 1 {
                            *slot = u32::from_le_bytes(record[2..6].try_into().unwrap());
                        }
                        response.push(0);
                        response.extend(slot.to_le_bytes());
                    }
                }
                (3, 0x0a | 0x0e) => response[1] = FirmwareStatus::UnsupportedOpcode as u8,
                other => panic!("unexpected tunnel command {other:?}"),
            }
            Ok(response)
        }
        fn exchange_stream(
            &mut self,
            tunnel: u8,
            data: &[u8],
        ) -> Result<Vec<Vec<u8>>, TransportError> {
            Ok(vec![self.exchange(tunnel, data)?])
        }
        fn max_payload(&self) -> usize {
            8180
        }
        fn set_max_payload(&mut self, _: usize) {}
        fn set_session_nonce(&mut self, _: u32) {}
        fn exchange_deferred_response_with_status(
            &mut self,
            _: u8,
            _: &[Vec<u8>],
        ) -> Result<(Vec<u8>, u8), TransportError> {
            panic!("unexpected debug stream")
        }
    }

    let catalog = Catalog::bundled();
    let device = catalog
        .devices
        .iter()
        .find(|device| device.name == "STM32H7S7L8HxH")
        .unwrap();
    let bank = device
        .banks
        .iter()
        .find(|bank| bank.is_external_flash())
        .unwrap();
    let loader = catalog.loader(bank).unwrap();
    let ram = bank.ram.unwrap();
    let mut config = settings(&device.core, Some(ram), "");
    config.ap = device.ap;
    config.script = None;
    config.stack_bytes = probex_cortex::programmer::default_stack(&loader, config.ram);

    let mut bytes = BTreeMap::new();
    let payload: Vec<u8> = (0..16u8).collect();
    bytes.extend((loader.flash.start..).zip(payload.iter().copied()));
    bytes.extend((ram.start..ram.start + ram.size).map(|a| (a, 0x5a)));
    let target = Arc::new(Mutex::new(XspiReadTarget {
        bytes,
        regs: [0; 128],
        loader: loader.clone(),
        mapped: false,
        events: Vec::new(),
    }));
    let mut session = Session::new(Box::new(SharedXspi(target.clone())));
    session.init().unwrap();
    let mut arm = probex_cortex::programmer::Arm::from_wire(
        Box::new(session),
        config.clock_hz,
        config.link,
        config.ap,
        None,
    );
    let mut globals = None;
    let mut report = |_| {};
    let mut read_back = Vec::new();
    let dpidr = arm.attach(None, &mut globals, &mut report).unwrap();
    let res = arm.read_attached_flm(
        &loader,
        bank,
        &config,
        dpidr,
        probex_cortex::programmer::FlashHooks {
            script: None,
            globals: &mut globals,
            report: &mut report,
        },
        |read| {
            read_back = read(loader.flash.start, payload.len())?;
            Ok(())
        },
    );
    arm.disconnect(None, &mut globals, &mut report, res)
        .unwrap();

    assert_eq!(read_back, payload);
    let target = target.lock().unwrap();
    assert!(!target.mapped);
    assert_eq!(
        target.events,
        [(loader.init, 3), (loader.uninit.unwrap(), 3)]
    );
    let restored: Vec<u8> = (ram.start..ram.start + ram.size)
        .map(|a| target.bytes[&a])
        .collect();
    assert_eq!(restored, vec![0x5a; ram.size as usize]);
}

#[test]
fn native_step_replays_snapshot_without_stepping_again() {
    let target = Target::new(settings("Cortex-M4", None, ""), None, None, vec![]).unwrap();
    for run in ["s", "vCont;s", "vCont;s:1"] {
        let log = PointLog::default();
        let mem = TargetMemory {
            bytes: BTreeMap::new(),
            regs: [0; 128],
            loader: None,
            cpuid: 0x410f_c240,
            erases: vec![],
            checks: vec![],
        };
        let mut session = Session::new(Box::new(Debugger(
            Arc::new(Mutex::new(mem)),
            Some(log.clone()),
        )));
        session.init().unwrap();
        let arm = Arm::from_session(session, 10_000_000, ArmLink::Swd, 0, None);
        let mut client = Client::default();
        for command in [run, "?"] {
            client
                .commands
                .get_mut()
                .extend(rsp::encode(command.as_bytes()));
        }
        target.serve_arm(arm, &mut client, |_| {}, |_| {}).unwrap();
        let expected = expedite_registers(std::array::from_fn(|i| i as u32));
        let packet = rsp::encode(expected.as_bytes());
        assert_eq!(
            client
                .replies
                .windows(packet.len())
                .filter(|p| *p == packet)
                .count(),
            2,
            "{run} {:?}",
            client.replies
        );
        assert!(matches!(log.lock().unwrap().as_slice(), [(10, token)] if *token != 0));
    }
}

#[test]
#[ignore = "requires PROBEX_TCP_HIL connected to an idle SWD target"]
fn swd_monitor_hil() {
    use probex_core::{ArmDapBatchOp, ArmDapBatchTransport, SwdCheck};
    let endpoint = std::env::var("PROBEX_TCP_HIL").unwrap();
    assert!(endpoint.starts_with("tcp://"));
    let hz = 20_000_000;
    let client =
        probex_runtime::RuntimeClient::open_with_policy(probex_proto::DaemonPolicy::Disabled)
            .unwrap();
    let mut session = client.open_cortex_wire(&endpoint).unwrap();
    let id = session.arm_swd_probe(hz).unwrap().dpidr;
    let caps = session.arm_dfp_capabilities().unwrap().unwrap();
    assert!(caps.max_operations >= 64);
    let mut config = settings("Cortex-M33", None, "");
    config.clock_hz = hz;
    let target = Target::new(config, None, None, vec![]).unwrap();
    let cmd = format!("qRcmd,{}", hex_bytes("swd-check 513".bytes()));
    let ops = vec![
        ArmDapBatchOp::Transfer {
            ap: false,
            read: true,
            offset: 0,
            value: 0
        };
        513
    ];
    for round in 0..12 {
        for pos in 0..3 {
            let width = [16, 64, 0][(pos + round) % 3];
            let start = Instant::now();
            let report = if width != 0 {
                let mut items = Vec::new();
                for chunk in ops.chunks(width) {
                    let reply = session
                        .arm_execute_dap_batch(caps, ArmDapBatchTransport::Swd, hz, chunk)
                        .unwrap();
                    assert!(reply.failure.is_none());
                    items.extend(reply.completed);
                }
                SwdCheck::new(513)
                    .unwrap()
                    .report(&items, ops.len().div_ceil(width))
                    .unwrap()
            } else {
                let mut arm = Arm::from_wire(Box::new(session.as_mut()), hz, ArmLink::Swd, 0, None);
                let mut remote = Remote {
                    target: &target,
                    arm: &mut arm,
                    dpidr: id,
                    script: None,
                    globals: &mut None,
                    report: &mut |_| {},
                    flash_event: &mut |_| {},
                    staged: Default::default(),
                    breakpoints: Default::default(),
                    fpb_owned: false,
                    point_error: false,
                    software: Default::default(),
                    hit: None,
                };
                String::from_utf8(unhex(&remote.command(&cmd).unwrap().unwrap()).unwrap()).unwrap()
            };
            let elapsed = start.elapsed().as_micros();
            assert!(report.starts_with(&format!("DPIDR={id:#010x} samples=513 ")));
            println!("GDB {round} {width} {elapsed} {}", report.trim());
        }
    }
    session.release_transport().unwrap();
}

#[test]
fn only_clean_detach_restores_a_running_core() {
    let target = Target::new(settings("Cortex-M4", None, ""), None, None, vec![]).unwrap();
    for (initial, command, halted) in [
        (1u32, "D", false),
        (1, "D;1", false),
        (0x20003, "D", true),
        (1, "k", true),
        (1, "", true),
        (0x80001, "D", true),
    ] {
        let mut model = TargetMemory {
            bytes: BTreeMap::new(),
            regs: [0; 128],
            loader: None,
            cpuid: 0x410f_c240,
            erases: vec![],
            checks: vec![],
        };
        model.store(DHCSR, &initial.to_le_bytes());
        let mem = Arc::new(Mutex::new(model));
        let mut session = Session::new(Box::new(Debugger(mem.clone(), None)));
        session.init().unwrap();
        let arm = Arm::from_session(session, 1_000_000, ArmLink::Swd, 0, None);
        let mut client = Client::default();
        if !command.is_empty() {
            client
                .commands
                .get_mut()
                .extend(rsp::encode(command.as_bytes()));
        }
        target.serve_arm(arm, &mut client, |_| {}, |_| {}).unwrap();
        assert_eq!(
            mem.lock().unwrap().data(DHCSR, 4)[2] & 2 != 0,
            halted,
            "{initial:x} {command}"
        );
        assert_eq!(
            client.replies.ends_with(&rsp::encode(b"OK")),
            command.starts_with('D')
        );
    }
}
