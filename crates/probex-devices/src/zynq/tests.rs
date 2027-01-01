// SPDX-License-Identifier: BSD-3-Clause

use super::{dap::Dap, *};
use std::time::{Duration, Instant};

const SECTOR: usize = 4096;

fn with_board(test: impl FnOnce(&mut Dap<'_>) -> Result<()>) -> Result<()> {
    let name = std::env::var("PROBEX_ZYNQ_JTAG_TARGET")
        .map_err(|_| "Set PROBEX_ZYNQ_JTAG_TARGET to the exact part after cold JTAG boot")?;
    let device = Device::for_part(&name).ok_or("Unknown Zynq part")?;
    let mut runtime = RuntimeClient::open();
    let probes = runtime.list_probes().map_err(|e| e.to_string())?;
    let [probe] = probes.as_slice() else {
        return Err(format!("Expected one probe, found {}", probes.len()));
    };
    let mut jtag = Jtag::open(&runtime, probe, 1_000_000)?;
    jtag.set_period(0)?;
    let (ids, extra_taps) = jtag.scan_idcodes(2)?;
    device.check_chain(&ids, extra_taps)?;
    println!("{name} TCK={} IDs={ids:08x?}", jtag.hz());
    let mut dap = Dap::connect(&mut jtag)?;
    let boot = dap.read(0xf800025c)?;
    let map = dap.read(0xf8000910)?;
    if boot & 15 != 0 || map & 15 != 8 {
        return Err(format!("Unexpected BOOT_MODE={boot:#x} OCM_CFG={map:#x}"));
    }
    let result = test(&mut dap);
    result.and(jtag.release())
}

#[test]
#[ignore = "Requires one authorized cold JTAG target; only JEDEC and SFDP, no array access"]
fn board_loader_detect() -> Result<()> {
    with_board(|dap| {
        let report = |event| println!("{event:?}");
        let result = loader::run(dap, PsClock::NoPllInit, Operation::Detect, &report, || {
            Ok(())
        })?;
        assert!(result.flash.contains("JEDEC"));
        assert!(result.readback.is_empty());
        Ok(())
    })
}

#[test]
#[ignore = "Requires one authorized cold JTAG target; reads and verifies one sector, no writes"]
fn board_loader_read_and_verify() -> Result<()> {
    with_board(|dap| {
        let report = |_| {};
        let read = loader::run(
            dap,
            PsClock::NoPllInit,
            Operation::Read {
                address: BASE,
                length: SECTOR,
            },
            &report,
            || Ok(()),
        )?;
        assert_eq!(read.readback.len(), SECTOR);
        let verify = loader::run(
            dap,
            PsClock::NoPllInit,
            Operation::Verify {
                address: BASE,
                bytes: &read.readback,
            },
            &report,
            || Ok(()),
        )?;
        assert_eq!(verify.flash, read.flash);
        let mut wrong = read.readback.clone();
        wrong[0] ^= 1;
        assert!(loader::run(
            dap,
            PsClock::NoPllInit,
            Operation::Verify {
                address: BASE,
                bytes: &wrong,
            },
            &report,
            || Ok(()),
        )
        .is_err());
        println!("Read and verified {SECTOR} bytes: {}", read.flash);
        Ok(())
    })
}

#[test]
#[ignore = "Requires one physical probe, cold cascaded JTAG boot and PROBEX_ZYNQ_JTAG_TARGET"]
fn board_debug_ap() -> Result<()> {
    with_board(|dap| {
        dap.enable_debug_ap()?;
        for (reg, name) in [
            (0x80090000, "DIDR"),
            (0x80090088, "DSCR"),
            (0x80090304, "OSLSR"),
            (0x80090fb4, "LSR"),
        ] {
            println!("{name} = {:#010x}", dap.debug(reg, None)?);
        }
        Ok(())
    })
}

#[test]
#[ignore = "Requires an authorized cold JTAG board; halts CPU0 and restores R0 before restarting"]
fn board_cpu_state() -> Result<()> {
    with_board(|dap| {
        dap.inspect_cpu(|_, state| {
            println!(
                "CPU0 PC={:#010x} CPSR={:#010x} SCTLR={:#010x}",
                state.pc, state.cpsr, state.sctlr
            );
            Ok(())
        })
    })
}

#[test]
#[ignore = "Executes an OCM-only CPU0 handshake on an authorized cold JTAG target"]
fn board_ocm_handshake() -> Result<()> {
    use super::ocm::{ENTRY, MAIL};
    with_board(|dap| {
        dap.inspect_cpu(|dap, _| {
            dap.with_ocm(&[(ENTRY, 2048), (MAIL, 4)], |dap, _| {
                // LDR r0,=MAIL; LDR r1,=magic; STR r1,[r0]; DSB SY; B .
                let mut code = vec![0xe1a0_0000; 512];
                code[..7].copy_from_slice(&[
                    0xe59f_000c,
                    0xe59f_100c,
                    0xe580_1000,
                    0xf57f_f04f,
                    0xeaff_fffe,
                    MAIL,
                    0x7150_3741,
                ]);
                dap.checked_upload(ENTRY, &code)?;
                dap.checked_upload(MAIL, &[0])?;
                dap.launch(ENTRY, 0)?;
                let deadline = Instant::now() + Duration::from_millis(500);
                while dap.read(MAIL)? != code[6] {
                    if Instant::now() > deadline {
                        return Err("OCM handshake timed out".into());
                    }
                }
                println!("CPU0 returned the expected OCM signature");
                Ok(())
            })
        })
    })
}

#[test]
#[ignore = "Requires authorized cold JTAG target; cancel after JEDEC and retry detection only"]
fn board_loader_cancel_and_reconnect() -> Result<()> {
    with_board(|dap| {
        let cancel = std::cell::Cell::new(false);
        let result = loader::run(
            dap,
            PsClock::NoPllInit,
            Operation::Detect,
            &|event| {
                if matches!(event, Progress::Message(ref text) if text.contains("JEDEC")) {
                    cancel.set(true);
                }
            },
            || {
                if cancel.get() {
                    Err("cancelled".into())
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(result.unwrap_err(), "cancelled");
        let again = loader::run(dap, PsClock::NoPllInit, Operation::Detect, &|_| {}, || {
            Ok(())
        })?;
        println!("After cancellation: {}", again.flash);
        Ok(())
    })
}

fn sfdp(capacity: u32) -> Vec<u8> {
    let mut bytes = vec![0; 320];
    bytes[..16].copy_from_slice(b"SFDP\x06\x01\x00\xff\x00\x06\x01\x0b\x00\x01\x00\xff");
    bytes[260..264].copy_from_slice(&(capacity * 8 - 1).to_le_bytes());
    bytes[284..288].copy_from_slice(&[12, 0x20, 16, 0xd8]);
    bytes[296] = 0x80;
    bytes
}

fn raw_image() -> Vec<u8> {
    (0..SECTOR + 17).map(|i| i as u8).collect()
}

#[test]
fn checks_the_selected_soc_before_ps_access() {
    let mut ids: Vec<_> = DEVICES.iter().map(|d| d.pl_id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), DEVICES.len());
    for part in DEVICES {
        let chain = [0x4ba0_0477, part.pl_id];
        part.check_chain(&chain, false).unwrap();
        assert!(part.check_chain(&chain, true).is_err());
        part.check_chain(&[0x4ba0_0477, part.pl_id | 0x2000_0000], false)
            .unwrap();
        let other = DEVICES.iter().find(|d| d.pl_id != part.pl_id).unwrap();
        assert!(part
            .check_chain(&[0x4ba0_0477, other.pl_id], false)
            .is_err());
        assert!(part.check_chain(&[part.pl_id, 0x4ba0_0477], false).is_err());
        assert!(part.check_chain(&[part.pl_id], false).is_err());
    }
}

fn program(bytes: &[u8]) -> Operation<'_> {
    Operation::Program {
        address: BASE,
        bytes,
    }
}

struct Nor {
    params: Vec<u8>,
    bytes: Vec<u8>,
    id: [u8; 3],
    sr: u8,
    erases: Vec<usize>,
    reads: usize,
    unstable: bool,
    program_started: bool,
    fail: bool,
}

impl Nor {
    fn new() -> Self {
        Self {
            params: sfdp(4 << 20),
            bytes: vec![0xa5; 3 * SECTOR],
            id: [0x85, 0x60, 0x16],
            sr: 0,
            erases: vec![],
            reads: 0,
            unstable: false,
            program_started: false,
            fail: false,
        }
    }
}

impl Wire for Nor {
    fn begin_program(&mut self) -> Result<()> {
        assert!(!self.program_started);
        self.program_started = true;
        Ok(())
    }

    fn transfer(&mut self, words: &mut [u32]) -> Result<()> {
        let [op, hi, mid, lo] = words[0].to_le_bytes();
        let addr = u32::from_be_bytes([0, hi, mid, lo]) as usize;
        match op {
            0x9f => words[0] = u32::from_le_bytes([0, self.id[0], self.id[1], self.id[2]]),
            0x5a => {
                assert!(words.len() <= 63);
                let mut payload = std::iter::once(0x55)
                    .chain(self.params.iter().skip(addr).copied())
                    .chain(std::iter::repeat(0xff));
                for word in &mut words[1..] {
                    *word = u32::from_le_bytes(std::array::from_fn(|_| payload.next().unwrap()));
                }
            }
            5 => words[0] = u32::from(self.sr) << 8,
            _ => panic!("Unexpected opcode {op:#x}"),
        }
        Ok(())
    }

    fn sector(
        &mut self,
        g: &flash::Geometry,
        id: [u8; 3],
        start: usize,
        action: Sector<'_>,
    ) -> Result<()> {
        assert_eq!(id, self.id);
        let base = start - start % g.sector;
        let data = &mut self.bytes[start..base + g.sector];
        match action {
            Sector::Read(out) => {
                assert!(!self.program_started);
                out.copy_from_slice(&data[..out.len()]);
                self.reads += 1;
                if self.unstable && self.reads == 2 {
                    out[1] ^= 1;
                }
            }
            Sector::Verify(input) if data[..input.len()] != *input => {
                return Err("verify mismatch".into())
            }
            Sector::Program(input) if data[..input.len()] != *input => {
                self.erases.push(base);
                if self.fail {
                    return Err("readback mismatch".into());
                }
                data[..input.len()].copy_from_slice(input);
            }
            Sector::Erase => {
                assert_eq!(base, start);
                self.erases.push(base);
                data.fill(0xff);
            }
            _ => (),
        }
        Ok(())
    }
}

#[test]
fn detect_cancellation_and_invalid_ranges_do_not_write() {
    let mut flash = Nor::new();
    operate(&mut flash, Operation::Detect, &|_| {}, || Ok(())).unwrap();
    assert!(operate(&mut flash, program(&[1]), &|_| {}, || Err("cancel".into())).is_err());
    assert!(operate(&mut flash, program(&[]), &|_| {}, || Ok(())).is_err());
    for (address, length) in [
        (0, SECTOR),
        (BASE, 1),
        (BASE + 4, SECTOR),
        (BASE + 0x1000000, SECTOR),
    ] {
        assert!(operate(
            &mut flash,
            Operation::Erase { address, length },
            &|_| {},
            || Ok(())
        )
        .is_err());
    }
    flash.sr = 4;
    assert!(operate(&mut flash, program(&raw_image()), &|_| {}, || Ok(())).is_err());
    flash.sr = 0;
    flash.id = [0xef, 0x40, 0x19];
    flash.params = sfdp(32 << 20);
    assert!(operate(&mut flash, program(&raw_image()), &|_| {}, || Ok(())).is_err());
    flash.id = [0xc8, 0x40, 0x16];
    flash.params = sfdp(4 << 20);
    assert!(operate(
        &mut flash,
        program(&vec![0; (4 << 20) + 1]),
        &|_| {},
        || Ok(())
    )
    .is_err());
    assert!(flash.erases.is_empty());
    assert_eq!(flash.sr, 0);
}

#[test]
fn sfdp_works_without_a_vendor_profile_and_blocks_unsafe_erase_maps() {
    let mut nor = Nor::new();
    let result = operate(&mut nor, Operation::Detect, &|_| {}, || Ok(())).unwrap();
    assert!(result.flash.contains("85 60 16") && result.flash.contains("4 MiB"));
    let geometry = result.geometry.unwrap();
    assert_eq!(
        (geometry.capacity, geometry.sector, geometry.page),
        (4 << 20, 4096, 256)
    );
    #[cfg(feature = "bundled-assets")]
    assert!(result.flash.contains("Puya P25Q32"));
    nor.id = [0x97, 0x12, 0x16];
    nor.params[6] = 31; // 256-byte parameter directory across multiple FIFO transfers.
    operate(&mut nor, program(&[1, 2, 3]), &|_| {}, || Ok(())).unwrap();
    nor.params[284..292].copy_from_slice(&[12, 0xc7, 0, 0, 0, 0, 0, 0]);
    assert!(operate(&mut nor, program(&[4]), &|_| {}, || Ok(())).is_err());
    nor.params.clear();
    assert!(operate(&mut nor, program(&[4]), &|_| {}, || Ok(())).is_err());
    assert_eq!(nor.erases, [0]);
}

#[test]
fn puya_sfdp_selects_sector_erase_over_page_erase() {
    let mut nor = Nor::new();
    nor.params[..24].copy_from_slice(
        b"SFDP\x00\x01\x01\xff\x00\x00\x01\x09\x30\0\0\xff\x85\0\x01\x03\x60\0\0\xff",
    );
    nor.params[0x30..0x54].copy_from_slice(&[
        0xe5, 0x20, 0xf9, 0xff, 0xff, 0xff, 0xff, 1, 0x44, 0xeb, 8, 0x6b, 8, 0x3b, 0x80, 0xbb,
        0xfe, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0xff, 0xff, 0xff, 0x44, 0xeb, 12, 0x20, 15, 0x52,
        16, 0xd8, 8, 0x81,
    ]);
    let id = nor.id;
    let (_, g) = flash::discover(&mut nor, id).unwrap();
    let g = g.unwrap();
    assert_eq!(
        (g.capacity, g.sector, g.page, g.erase),
        (4 << 20, 4096, 256, 0x20)
    );
    nor.params[16] = 0x81; // nonuniform sector map must still inhibit writes
    assert!(flash::discover(&mut nor, id).unwrap().1.is_none());
}

#[test]
#[cfg(feature = "bundled-assets")]
fn legacy_geometry_is_used_only_for_absent_sfdp() {
    let mut nor = Nor::new();
    nor.params.clear();
    assert!(operate(&mut nor, program(&[1]), &|_| {}, || Ok(())).is_err());
    for id in [[0xef, 0x40, 0x18], [0xc8, 0x40, 0x16]] {
        nor.id = id;
        assert!(operate(&mut nor, program(&[1]), &|_| {}, || Ok(())).is_err());
    }
    assert!(nor.erases.is_empty());
    nor.id = [0x37, 0x30, 0x14]; // unambiguous A25L080
    operate(&mut nor, program(&[1]), &|_| {}, || Ok(())).unwrap();
    nor.params = sfdp(4 << 20);
    assert!(operate(&mut nor, program(&[2]), &|_| {}, || Ok(())).is_err());
    nor.params[5] = 0xff;
    assert!(operate(&mut nor, program(&[2]), &|_| {}, || Ok(())).is_err());
    assert_eq!(nor.erases, [0]);
}

#[test]
fn verifies_sectors_preserves_tail_and_skips_unchanged() {
    let mut flash = Nor::new();
    let image = raw_image();
    for _ in 0..2 {
        operate(&mut flash, program(&image), &|_| {}, || Ok(())).unwrap();
        assert_eq!(flash.erases, [SECTOR, 0]);
        assert_eq!(&flash.bytes[..image.len()], &image);
        assert!(flash.bytes[image.len()..].iter().all(|&b| b == 0xa5));
    }
}

#[test]
fn failed_readback_stops_before_boot_sector() {
    let mut flash = Nor::new();
    flash.fail = true;
    let result = operate(&mut flash, program(&raw_image()), &|_| {}, || Ok(()));
    assert!(matches!(result, Err(e) if e.contains("readback mismatch")));
    assert_eq!(flash.erases, [SECTOR]);
}

#[test]
fn raw_bin_at_mapped_address_and_range_actions() {
    let mut flash = Nor::new();
    let address = BASE + SECTOR as u32 - 1;
    let bytes = &[0x81, 0x22, 0xcc];
    operate(
        &mut flash,
        Operation::Program { address, bytes },
        &|_| {},
        || Ok(()),
    )
    .unwrap();
    let read = operate(
        &mut flash,
        Operation::Read {
            address: address - 1,
            length: 5,
        },
        &|_| {},
        || Ok(()),
    )
    .unwrap();
    assert_eq!(read.readback, [0xa5, 0x81, 0x22, 0xcc, 0xa5]);
    let verify = Operation::Verify { address, bytes };
    operate(&mut flash, verify, &|_| {}, || Ok(())).unwrap();
    operate(
        &mut flash,
        Operation::Erase {
            address: BASE,
            length: SECTOR,
        },
        &|_| {},
        || Ok(()),
    )
    .unwrap();
    assert!(flash.bytes[..SECTOR].iter().all(|&b| b == 0xff));
    assert_eq!(flash.bytes[SECTOR], 0x22);
    assert!(operate(&mut flash, verify, &|_| {}, || Ok(())).is_err());
    assert_eq!(flash.erases, [SECTOR, 0, 0]);
}

fn part(offset: usize, bytes: &[u8]) -> Segment {
    Segment {
        address: BASE + offset as u32,
        bytes: bytes.to_vec(),
    }
}

#[test]
fn sparse_program_merges_per_sector_and_verifies_only_image_bytes() {
    let mut flash = Nor::new();
    let parts = [
        part(10, &[1, 2]),
        part(SECTOR - 1, &[3, 4]),
        part(SECTOR + 9, &[5]),
    ];
    let mut expected = flash.bytes.clone();
    expected[10..12].copy_from_slice(&[1, 2]);
    expected[SECTOR - 1..SECTOR + 1].copy_from_slice(&[3, 4]);
    expected[SECTOR + 9] = 5;
    let stages = std::cell::RefCell::new(Vec::new());
    operate(
        &mut flash,
        Operation::ProgramSegments(&parts),
        &|p| {
            if let Progress::Stage("Program", done, total) = p {
                stages.borrow_mut().push((done, total));
            }
        },
        || Ok(()),
    )
    .unwrap();
    assert_eq!(stages.into_inner(), [(0, 5), (2, 5), (5, 5)]);
    assert!(flash.program_started);
    assert_eq!(flash.reads, 4);
    assert_eq!(flash.erases, [SECTOR, 0]);
    assert_eq!(flash.bytes, expected);
    flash.bytes[12] ^= 1;
    let verify = Operation::VerifySegments(&parts);
    operate(&mut flash, verify, &|_| {}, || Ok(())).unwrap();
    flash.bytes[SECTOR] ^= 1;
    assert!(operate(&mut flash, verify, &|_| {}, || Ok(())).is_err());
    assert_eq!(flash.erases, [SECTOR, 0]);
}

#[test]
fn sparse_image_checks_all_ranges_and_preserved_data_before_writes() {
    let mut flash = Nor::new();
    for parts in [
        vec![],
        vec![part(0, &[])],
        vec![part(0, &[1, 2]), part(1, &[3])],
        vec![part(4, &[1]), part(0, &[2])],
        vec![part(0, &[1]), part((4 << 20) - 1, &[2, 3])],
        vec![part(0, &[1]), part(WINDOW, &[2])],
    ] {
        for op in [
            Operation::ProgramSegments(&parts),
            Operation::VerifySegments(&parts),
        ] {
            assert!(operate(&mut flash, op, &|_| {}, || Ok(())).is_err());
        }
    }
    assert_eq!(flash.reads, 0);
    flash.unstable = true;
    let parts = [part(0, &[1]), part(10, &[2]), part(SECTOR, &[3])];
    let error = operate(
        &mut flash,
        Operation::ProgramSegments(&parts),
        &|_| {},
        || Ok(()),
    )
    .unwrap_err();
    assert!(error.contains("Unstable"));
    assert!(!flash.program_started && flash.erases.is_empty());
}

#[test]
fn sparse_program_cancels_between_sectors_without_touching_gaps() {
    let mut flash = Nor::new();
    let parts = [part(0, &[1]), part(SECTOR * 2, &[2])];
    let cancel = std::cell::Cell::new(false);
    let result = operate(
        &mut flash,
        Operation::ProgramSegments(&parts),
        &|p| {
            if matches!(p, Progress::TransferredBytes(_)) {
                cancel.set(true);
            }
        },
        || {
            if cancel.get() {
                Err("cancel".into())
            } else {
                Ok(())
            }
        },
    );
    assert_eq!(result.unwrap_err(), "cancel");
    assert_eq!(flash.erases, [SECTOR * 2]);
    assert_eq!(flash.reads, 0);
    assert_eq!(flash.bytes[0], 0xa5);
}

// Scan-level fault injection. NOR transactions run in the ARM emulator tests.
#[derive(Default)]
struct Target {
    undefined_on_inject: bool,
    ignore_clock_write: bool,
    pll_writes: Vec<(u32, u32)>,
    regs: std::collections::HashMap<u32, u32>,
    bank: u32,
    tar: u32,
    increment: bool,
    fail_after_write: Option<u32>,
    lost: bool,
    doorbells: usize,
    acknowledge: bool,
}

impl Target {
    fn cold_clocks() -> Self {
        let mut target = Self::default();
        target.regs.extend([
            (0xf800_0100, 0x0001_a008),
            (0xf800_0104, 0x0001_a008),
            (0xf800_0108, 0x0001_a008),
            (0xf800_010c, 0x3f),
            (0xf800_0118, 0x0017_7ea0),
            (0xf800_0120, 0x1f00_0400),
            (0xf800_01c4, 1),
        ]);
        target
    }

    fn access(&mut self, ir: u64, request: u64) -> u32 {
        let data = (request >> 3) as u32;
        match (ir, request & 7) {
            (10, 4) => self.bank = data,
            (10, 2 | 7) => (),
            (10, 3) => return 0xf000_0001,
            (11, 7) if self.bank == 0xf0 => return 0x2477_0011,
            (11, 7) if self.bank == 0x0100_00f0 => return 0x2477_0002,
            (11, 0) => self.increment = data & 0x10 != 0,
            (11, 1) => return 0x42,
            (11, 2) => self.tar = data,
            (11, 6 | 7) => {
                let addr = self.tar;
                if self.increment {
                    self.tar += 4;
                }
                if request & 1 != 0 {
                    return *self.regs.get(&addr).unwrap_or(&0);
                }
                if self.ignore_clock_write && addr == 0xf800_014c {
                    return 0;
                }
                if addr == 0xe000_d004 {
                    // FIFO status is write-one-to-clear.
                    *self.regs.entry(addr).or_default() &= !data;
                } else {
                    self.regs.insert(addr, data);
                }
                if self.fail_after_write == Some(addr) {
                    self.fail_after_write = None;
                    self.lost = true;
                }
                match addr {
                    0xf800_0108 | 0xf800_0118 => self.pll_writes.push((addr, data)),
                    0x8009_0084 if self.undefined_on_inject => {
                        *self.regs.entry(0x8009_0088).or_default() |= 1 << 8;
                    }
                    0x8009_0090 => {
                        let dscr = self.regs.entry(0x8009_0088).or_default();
                        *dscr = (*dscr & !3) | data | (1 << 24);
                        if data == 2 && self.acknowledge {
                            assert_eq!(self.regs[&ocm::MAIL], 0);
                            self.regs.insert(ocm::MAIL + 12, 0x5a51_4301);
                        }
                    }
                    ocm::MAIL if data != 0 => {
                        self.doorbells += 1;
                        if self.acknowledge {
                            self.regs.insert(ocm::MAIL + 4, data);
                            if self.regs[&(ocm::MAIL + 16)] == 0 {
                                self.regs.insert(ocm::MAIL + 56, 0x5a51_4301);
                            }
                        }
                    }
                    _ => (),
                }
            }
            _ => panic!("Unexpected IR {ir}, request {request:#x}"),
        }
        0
    }
}

impl dap::Scan for Target {
    fn shift(&mut self, bits: u32, tms: &[u8], tdi: &[u8]) -> Result<Vec<u8>> {
        let mut out = vec![0; tdi.len()];
        if bits == 6 && tms == [31] {
            return Ok(out);
        }
        let at = |buf: &[u8], i: usize| (buf[i / 8] >> (i % 8)) & 1;
        let mut ir = 0;
        let mut i = 0;
        let mut reply = 0;
        while i < bits as usize {
            if at(tms, i) == 0 {
                i += 1;
                continue;
            }
            let instruction = at(tms, i + 1) != 0;
            i += if instruction { 4 } else { 3 };
            let width = if instruction { 10 } else { 36 };
            let mut value = 0u64;
            for j in 0..width {
                assert_eq!(at(tms, i), u8::from(j + 1 == width));
                value |= u64::from(at(tdi, i)) << j;
                if !instruction {
                    out[i / 8] |= (((reply >> j) & 1) as u8) << (i % 8);
                }
                i += 1;
            }
            assert_eq!(at(tms, i), 1); // Update-IR or Update-DR
            i += 1;
            if instruction {
                assert_eq!(value & 63, 63);
                ir = value >> 6;
            } else {
                let data = self.access(ir, value >> 1);
                reply = (u64::from(data) << 4) | 4;
            }
        }
        if std::mem::take(&mut self.lost) {
            return Err("lost reply".into());
        }
        Ok(out)
    }
}

#[test]
fn unsafe_clocks_are_rejected_before_unlock() {
    for (clock, addr, value) in [
        (PsClock::NoPllInit, 0xf800_01c4, 0), // equal clocks, 4:2:1
        (PsClock::NoPllInit, 0xf800_0108, 0x1a018), // IO alone bypassed
        (PsClock::NoPllInit, 0xf800_010c, 3), // IO unlocked
        (PsClock::NoPllInit, 0xf800_0120, 0x1f00_0100), // invalid divisor
        (PsClock::NoPllInit, 0xf800_0120, 0x1700_0400), // CPU_1XCLKACT gated
        (PsClock::Mhz50, 0xf800_0120, 0x1f00_0220), // DDR PLL / 12 > 20 / 10
        (PsClock::Mhz33, 0xf800_0120, 0x1f00_0430), // CPU uses IO PLL
    ] {
        let mut target = Target::cold_clocks();
        target.regs.insert(addr, value);
        let mut dap = Dap::connect(&mut target).unwrap();
        assert!(ps::with_controller(&mut dap, clock, |_| Ok(())).is_err());
        assert!(
            !target.regs.contains_key(&0xf800_0008),
            "{clock:?} {addr:#x}"
        );
    }
}

#[test]
fn ignored_clock_write_stops_before_qspi_access() {
    let mut target = Target {
        ignore_clock_write: true,
        ..Target::cold_clocks()
    };
    target.regs.insert(0x8009_0088, 0x0100_0001);
    let mut dap = Dap::connect(&mut target).unwrap();
    let error = ps::with_controller(&mut dap, PsClock::NoPllInit, |_| Ok(())).unwrap_err();
    assert!(
        error.contains("clock configuration did not take effect"),
        "{error}"
    );
    assert!(!target.regs.contains_key(&0xe000_d014));
}

#[test]
fn bypassed_plls_use_ps_clk_even_without_lock() {
    let mut target = Target::cold_clocks();
    target.regs.extend([
        (0xf800_025c, 0x10),
        (0xf800_010c, 0x38),
        (0x8009_0088, 0x0100_0001),
        (0xe000_d004, 4),
    ]);
    let mut dap = Dap::connect(&mut target).unwrap();
    ps::with_controller(&mut dap, PsClock::NoPllInit, |_| Ok(())).unwrap();
    assert!(target.pll_writes.is_empty());
}

#[test]
fn ps_restores_clocks_and_pins_even_if_controller_enable_fails() {
    for clock in PsClock::PROFILES {
        for fail in [None, Some(0xe000_d014), Some(0xf800_0704)] {
            let mut target = Target::cold_clocks();
            target.regs.extend([
                (0x8009_0088, 0x0100_0001),
                (0xf800_0704, 0x1601),
                (0xf800_000c, 1),
                (0xf800_014c, 0x501),
                (0xe000_d004, 4),
            ]);
            target.fail_after_write = fail;
            let mut dap = Dap::connect(&mut target).unwrap();
            let result = ps::with_controller(&mut dap, clock, |dap| {
                assert_eq!(dap.read(0xf800_0704)?, 0x1602);
                assert_eq!(dap.read(0xe000_d014)?, 1);
                let expected = match clock {
                    PsClock::Mhz33 => (0x1e008, 0x0014_52c0, 0xa01),
                    PsClock::Mhz50 => (0x14008, 0x001f_42c0, 0xa01),
                    PsClock::NoPllInit => (0x1a008, 0x0017_7ea0, 0x1001),
                };
                assert_eq!(
                    (
                        dap.read(0xf800_0108)?,
                        dap.read(0xf800_0118)?,
                        dap.read(0xf800_014c)?
                    ),
                    expected
                );
                Ok(())
            });
            assert_eq!(
                result.is_err(),
                fail.is_some(),
                "{clock:?} {fail:?}: {result:?}"
            );
            assert_eq!(target.regs[&0xf800_0704], 0x1601);
            assert_eq!(target.regs[&0xf800_014c], 0x501);
            assert_eq!(target.regs[&0xf800_0004], 0x767b);
            assert_eq!(
                target.regs.get(&0xe000_d014).copied().unwrap_or_default(),
                0
            );
            assert_eq!(target.regs[&0xf800_0108], 0x1a008);
            assert_eq!(target.regs[&0xf800_0118], 0x0017_7ea0);
            assert_eq!(target.pll_writes.is_empty(), clock == PsClock::NoPllInit);
            for writes in target.pll_writes.chunks(5) {
                assert_eq!(writes[0].1 & 0x18, 0x18); // force bypass, retain QUAL
                assert_eq!(writes[1].0, 0xf800_0118);
                assert_eq!(writes[2].1 & 0x19, 0x19); // reset under bypass
                assert_eq!(writes[3].1 & 0x19, 0x18);
                assert_eq!(writes[4].1 & 0x19, 8);
            }
        }
    }
}

#[test]
fn ps_cleanup_halt_failure_preserves_the_cause_and_leaves_controller_untouched() {
    let mut target = Target {
        fail_after_write: Some(0x8009_0088),
        ..Target::cold_clocks()
    };
    target.regs.extend([
        (0x8009_0088, 0x0300_0002),
        (0xe000_d004, 4),
        (0xf800_0704, 0x1601),
    ]);
    let mut dap = Dap::connect(&mut target).unwrap();
    let error = ps::with_controller(&mut dap, PsClock::NoPllInit, |_| -> Result<()> {
        Err("operation failed".into())
    })
    .unwrap_err();
    assert!(
        error.contains("operation failed; PS cleanup failed") && error.contains("lost reply"),
        "{error}"
    );
    assert!(error.contains("PS state not restored") && error.contains("power-cycle before retry"));
    assert_eq!(target.regs[&0xe000_d014], 1);
    assert_eq!(target.regs[&0xf800_0704], 0x1602);
}

#[test]
fn refuse_non_jtag_boot_before_writing_ps_registers() {
    let mut target = Target::default();
    target.regs.insert(0xf800_025c, 1);
    let mut dap = Dap::connect(&mut target).unwrap();
    assert!(dap.inspect_cpu(|_, _| Ok(())).is_err());
    assert_eq!(target.regs.len(), 1);
}

#[test]
fn undefined_instruction_blocks_attach_recovery_restart() {
    let mut target = Target {
        undefined_on_inject: true,
        ..Default::default()
    };
    target
        .regs
        .extend([(0xf800_0910, 8), (0x8009_0088, 0x0300_0002)]);
    let mut dap = Dap::connect(&mut target).unwrap();
    let error = dap.inspect_cpu(|_, _| Ok(())).unwrap_err();
    assert!(
        error.contains("instruction failed") && error.contains("debug state uncertain"),
        "{error}"
    );
    assert_eq!(target.regs[&0x8009_0090], 1); // halt only
}

#[test]
fn restart_requires_completed_instruction_and_clean_debug_state() {
    for status in [
        1,
        0x0100_0002,
        0x0100_0041,
        0x0100_0081,
        0x0100_0101,
        0x2100_0001,
        0x4100_0001,
    ] {
        let mut target = Target::default();
        target.regs.insert(0x8009_0088, status);
        let mut dap = Dap::connect(&mut target).unwrap();
        assert!(dap.restart().unwrap_err().contains("Unsafe CPU0 restart"));
        assert!(!target.regs.contains_key(&0x8009_0090));
    }
}

#[test]
fn early_cpu_failure_recovers_without_an_incomplete_snapshot() {
    for addr in [0x8009_0088, 0x8009_0090, 0x8009_0084] {
        let mut target = Target::default();
        target
            .regs
            .extend([(0xf800_0910, 8), (0x8009_0088, 0x0300_0002)]);
        target.fail_after_write = Some(addr);
        let mut dap = Dap::connect(&mut target).unwrap();
        let error = dap
            .inspect_cpu(|_, _| -> Result<()> { panic!("must not launch") })
            .unwrap_err();
        assert_eq!(error, "lost reply");
        assert_eq!(target.regs[&0x8009_0088], 0x0300_0002);
        if addr != 0x8009_0088 {
            assert_eq!(target.regs[&0x8009_0090], 2);
        }
    }
}

#[test]
fn sparse_program_switch_requires_stop_and_a_fresh_handshake() {
    for fail in [None, Some(ocm::MAIL)] {
        let mut target = Target {
            acknowledge: true,
            fail_after_write: fail,
            ..Default::default()
        };
        target
            .regs
            .extend([(0x8009_0088, 0x0300_0002), (ocm::MAIL + 12, 0x5a51_4301)]);
        let mut dap = Dap::connect(&mut target).unwrap();
        let result = loader::test_program_switch(&mut dap, &mut ocm::Loan::default());
        if fail.is_some() {
            assert!(result.is_err());
            assert_eq!(target.doorbells, 1);
            assert_eq!(target.regs[&(ocm::MAIL + 16)], 6); // STOP
            assert!(!target.regs.contains_key(&0x8009_0090));
        } else {
            result.unwrap();
            assert_eq!(target.doorbells, 2);
            assert_eq!(target.regs[&0x8009_0080], 4); // launch argument PROGRAM
            assert_eq!(target.regs[&ocm::MAIL], 1); // new PING
            assert_eq!(target.regs[&(ocm::MAIL + 16)], 0);
        }
    }
}

#[test]
fn invalid_mailbox_results_never_report_success() {
    for raw in [6, 10, 11, 0x100, 0x107, 0x200, 0x8000_0000] {
        let mut target = Target {
            acknowledge: true,
            ..Default::default()
        };
        target
            .regs
            .extend([(ocm::MAIL + 12, 0x5a51_4301), (ocm::MAIL + 8, raw)]);
        let mut dap = Dap::connect(&mut target).unwrap();
        let error =
            loader::test_sector_request(&mut dap, &mut ocm::Loan::default(), Sector::Verify(&[1]))
                .unwrap_err();
        assert!(error.contains("Invalid OCM mailbox result"), "{error}");
    }
}

#[test]
fn malformed_write_reply_keeps_sector_pending_without_replay() {
    for (action, raw) in [
        (Sector::Erase, loader::SECTOR_MODIFIED),
        (Sector::Program(&[1]), 6),
        (Sector::Erase, 7),
    ] {
        let mut target = Target {
            acknowledge: true,
            ..Default::default()
        };
        target
            .regs
            .extend([(ocm::MAIL + 12, 0x5a51_4301), (ocm::MAIL + 8, raw)]);
        let mut dap = Dap::connect(&mut target).unwrap();
        let error =
            loader::test_sector_request(&mut dap, &mut ocm::Loan::default(), action).unwrap_err();
        assert!(error.contains("completion unconfirmed"), "{error}");
        assert_eq!(dap.pending_sector, Some(BASE));
        assert_eq!(target.doorbells, 1);
        let mut next = Dap::connect(&mut target).unwrap();
        assert!(loader::check_previous(&mut next)
            .unwrap_err()
            .contains("unconfirmed"));
    }
}

#[test]
fn failed_write_reports_the_entire_sector_and_does_not_replay() {
    for (action, status, reason) in [
        (Sector::Program(&[1]), 2, "Flash or FIFO timeout"),
        (Sector::Program(&[1]), 3, "FIFO fault"),
        (Sector::Program(&[1]), 5, "Flash busy or protected"),
        (Sector::Program(&[1]), 6, "write command rejected"),
        (Sector::Program(&[1]), 7, "verify mismatch at 0xfc000123"),
        (Sector::Erase, 7, "verify mismatch at 0xfc000123"),
        (Sector::Program(&[1]), 10, "keep power on until idle"),
    ] {
        let mut target = Target {
            acknowledge: true,
            ..Default::default()
        };
        target.regs.extend([
            (ocm::MAIL + 12, 0x5a51_4301),
            (ocm::MAIL + 8, loader::SECTOR_MODIFIED | status),
            (ocm::MAIL + 56, 0x123),
        ]);
        let mut dap = Dap::connect(&mut target).unwrap();
        let err =
            loader::test_sector_request(&mut dap, &mut ocm::Loan::default(), action).unwrap_err();
        assert!(
            err.contains(reason) && err.contains(&format!("status {status}")),
            "{err}"
        );
        assert!(err.contains("0xfc000000–0xfc000fff") && err.contains("partially written"));
        assert!(err.contains("Verify the entire sector") && err.contains("full-sector image"));
        assert!(dap.pending_sector.is_none());
        assert_eq!(target.doorbells, 1);
    }
}

#[test]
fn pre_write_protection_failure_does_not_warn_of_sector_damage() {
    let mut target = Target {
        acknowledge: true,
        ..Default::default()
    };
    target
        .regs
        .extend([(ocm::MAIL + 12, 0x5a51_4301), (ocm::MAIL + 8, 5)]);
    let mut dap = Dap::connect(&mut target).unwrap();
    let err =
        loader::test_sector_request(&mut dap, &mut ocm::Loan::default(), Sector::Program(&[1]))
            .unwrap_err();
    assert!(
        err.contains("Flash busy or protected") && err.contains("status 5"),
        "{err}"
    );
    assert!(!err.contains("partially written") && !err.contains("restore"));
}

#[test]
fn verify_only_mismatch_does_not_warn_of_sector_damage() {
    let mut target = Target {
        acknowledge: true,
        ..Default::default()
    };
    target
        .regs
        .extend([(ocm::MAIL + 12, 0x5a51_4301), (ocm::MAIL + 8, 7)]);
    let mut dap = Dap::connect(&mut target).unwrap();
    let err =
        loader::test_sector_request(&mut dap, &mut ocm::Loan::default(), Sector::Verify(&[1]))
            .unwrap_err();
    assert!(err.contains("verify mismatch at 0xfc000000"));
    assert!(!err.contains("partially written") && !err.contains("restore"));
}

#[test]
fn ocm_cleanup_failure_preserves_the_operation_error_and_reports_no_restore() {
    let mut target = Target::default();
    target.regs.extend([(0x8009_0088, 0xc1), (ocm::SCRATCH, 0)]);
    let mut dap = Dap::connect(&mut target).unwrap();
    let error = dap
        .with_ocm(&[(ocm::SCRATCH, 4)], |dap, _| -> Result<()> {
            dap.write(ocm::SCRATCH, 0x1234)?;
            Err("operation failed".into())
        })
        .unwrap_err();
    assert!(
        error.contains("operation failed")
            && error.contains("OCM cleanup failed")
            && error.contains("DBGDSCR")
            && error.contains("OCM not restored")
            && error.contains("power-cycle before retry"),
        "{error}"
    );
    assert_eq!(target.regs[&ocm::SCRATCH], 0x1234);
}

#[test]
fn ocm_restore_failure_preserves_the_operation_error() {
    let mut target = Target {
        fail_after_write: Some(ocm::SCRATCH),
        ..Default::default()
    };
    target.regs.insert(ocm::SCRATCH, 0);
    let mut dap = Dap::connect(&mut target).unwrap();
    let error = dap
        .with_ocm(&[(ocm::SCRATCH, 4)], |_, _| -> Result<()> {
            Err("operation failed".into())
        })
        .unwrap_err();
    assert!(
        error.contains("operation failed")
            && error.contains("OCM recovery: lost reply")
            && error.contains("borrowed OCM may remain modified")
            && error.contains("power-cycle before retry"),
        "{error}"
    );
}

#[test]
fn lost_write_ack_is_never_replayed_or_interrupted() {
    for acknowledge in [true, false] {
        let mut target = Target {
            acknowledge,
            fail_after_write: Some(ocm::MAIL),
            ..Default::default()
        };
        target
            .regs
            .extend([(0x8009_0088, 0x0100_0001), (ocm::MAIL + 12, 0x5a51_4301)]);
        let mut dap = Dap::connect(&mut target).unwrap();
        let result = dap.with_ocm(&[(ocm::SCRATCH, 4)], |dap, loan| {
            dap.write(ocm::SCRATCH, 0x1234)?;
            loader::test_sector_request(dap, loan, Sector::Program(&[1]))
        });
        assert_eq!(target.doorbells, 1);
        if acknowledge {
            result.unwrap();
            assert_eq!(target.regs[&ocm::SCRATCH], 0);
        } else {
            assert!(result.unwrap_err().contains("state unknown"));
            assert!(!target.regs.contains_key(&0x8009_0090));
            assert_eq!(target.regs[&ocm::SCRATCH], 0x1234);
            target.regs.insert(0xf800_0910, 8);
            let mut next = Dap::connect(&mut target).unwrap();
            let err = next.inspect_cpu(|_, _| Ok(())).unwrap_err();
            assert!(err.contains("still unconfirmed"), "{err}");
            assert!(!target.regs.contains_key(&0x8009_0090));
        }
    }
}
