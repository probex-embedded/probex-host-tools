// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;
use super::{
    programmer_map::FlashBankGeometry,
    target_actions::{readback_file, save_readback, Work},
};
use crate::{app::async_ops::Operation as Job, task_manager::TaskKind};
use probex_devices::zynq::{Connection, Operation, PsClock, Segment, BASE, MAX_TCK, WINDOW};
use std::io::{Read, Write};

pub(crate) const EXTENSIONS: &[&str] = &["bin", "hex", "ihex", "mcs", "elf", "axf"];

#[derive(Clone)]
pub(crate) struct ZynqForm {
    pub(crate) image: String,
    pub(crate) address: String,
    pub(crate) tck: u32,
    pub(crate) ps_clock: PsClock,
}

impl Default for ZynqForm {
    fn default() -> Self {
        Self {
            image: String::new(),
            address: format!("{BASE:#010X}"),
            tck: 1_000_000,
            ps_clock: PsClock::default(),
        }
    }
}

pub(super) enum Action {
    Detect,
    Program,
    Verify,
    Read(PathBuf, Range),
    Erase(Range),
}

impl ZynqForm {
    pub(crate) fn restore(
        &mut self,
        image: String,
        address: String,
        tck: Option<u32>,
        ps_clock: Option<PsClock>,
    ) {
        *self = Self::default();
        self.image = image;
        // A cleared BIN address must stay invalid across target switches.
        self.address = address;
        if let Some(tck) = tck {
            self.tck = tck;
        }
        self.ps_clock = ps_clock.unwrap_or_default();
    }

    fn extension(&self) -> Option<&'static str> {
        let ext = Path::new(self.image.trim()).extension()?;
        EXTENSIONS
            .iter()
            .copied()
            .find(|e| ext.eq_ignore_ascii_case(e))
    }

    fn bin_offset(&self, bank: Option<&FlashBankGeometry>) -> Option<u32> {
        number(&self.address)
            .ok()?
            .checked_sub(BASE)
            .filter(|&offset| offset < bank.map_or(WINDOW as u32, |b| b.size))
    }

    // Only invoked by an explicit Program or Verify task, never by the UI preview.
    fn load_image(&self) -> Result<Vec<Segment>, String> {
        let path = Path::new(self.image.trim());
        let ext = self.extension().ok_or("Unsupported PS QSPI image format")?;
        let base = if ext == "bin" {
            number(&self.address)?
        } else {
            0
        };
        let meta = path.metadata().map_err(format_error)?;
        if !meta.is_file() || meta.len() > (8 * WINDOW) as u64 {
            return Err("Expected a regular image file up to 128 MiB".into());
        }
        let loaded = if ext == "mcs" {
            // Xilinx MCS uses Intel HEX records. The shared parser selects its
            // decoder by suffix; keep the original path and contents untouched.
            let mut copy = tempfile::Builder::new()
                .suffix(".hex")
                .tempfile()
                .map_err(format_error)?;
            let mut source = std::fs::File::open(path)
                .map_err(format_error)?
                .take(meta.len() + 1);
            if std::io::copy(&mut source, &mut copy).map_err(format_error)? != meta.len() {
                return Err("MCS length changed during read".into());
            }
            image::load(copy.path(), 0, WINDOW)?
        } else {
            image::load(path, base, WINDOW)?
        };
        // A HEX/MCS file may use offsets OR mapped addresses. Never rebase
        // low ELF addresses: on Zynq those can refer to OCM or DDR.
        let first = loaded.first().ok_or("Empty PS QSPI image")?;
        let origin = if matches!(ext, "hex" | "ihex" | "mcs") && first.region.start < WINDOW as u32
        {
            0
        } else {
            BASE
        };
        loaded
            .into_iter()
            .map(|part| {
                let address = part.region.start;
                if address < origin || part.region.end() > u64::from(origin) + WINDOW as u64 {
                    let end = origin + WINDOW as u32;
                    return Err(format!("Invalid PS QSPI segment at {address:#010x}. Expected {origin:#010x}..{end:#010x}"));
                }
                Ok(Segment {
                    address: BASE + (address - origin),
                    bytes: part.bytes,
                })
            })
            .collect()
    }

    fn operation<'a>(action: &Action, parts: &'a [Segment]) -> Result<Operation<'a>, String> {
        match action {
            Action::Detect => Ok(Operation::Detect),
            Action::Program | Action::Verify => match parts {
                [] => Err("Empty PS QSPI image".into()),
                [part] if matches!(action, Action::Program) => Ok(Operation::Program {
                    address: part.address,
                    bytes: &part.bytes,
                }),
                [part] => Ok(Operation::Verify {
                    address: part.address,
                    bytes: &part.bytes,
                }),
                _ if matches!(action, Action::Program) => Ok(Operation::ProgramSegments(parts)),
                _ => Ok(Operation::VerifySegments(parts)),
            },
            Action::Read(_, r) => Ok(Operation::Read {
                address: r.start,
                length: r.size as usize,
            }),
            Action::Erase(r) => Ok(Operation::Erase {
                address: r.start,
                length: r.size as usize,
            }),
        }
    }
}

// Detection is optional; the device engine always rechecks the actual geometry.
pub(super) fn range_allowed(range: Range, bank: Option<&FlashBankGeometry>, erase: bool) -> bool {
    let end = bank.map_or(u64::from(BASE) + WINDOW as u64, FlashBankGeometry::end);
    let sector = bank
        .and_then(|b| b.groups.first())
        .map_or(4096, |g| g.sector_size);
    range.start >= BASE
        && range.size > 0
        && range.end() <= end
        && (!erase || (range.start.is_multiple_of(sector) && range.size.is_multiple_of(sector)))
}

impl App {
    fn zynq_loading(&self) -> bool {
        self.async_ops.in_flight(Job::ProjectOpen)
            || self.async_ops.in_flight(Job::PackImport)
            || self.async_ops.in_flight(Job::DfpImport)
    }

    pub(super) fn zynq_ready(&self) -> bool {
        !self.pending
            && !self.selected.is_empty()
            && self.transfer.is_none()
            && !self.transfer_busy()
            && !self.zynq_loading()
            && !self.async_ops.in_flight(Job::TargetAction)
            && self.zynq_connection().is_some()
    }

    fn zynq_clocks(&self) -> Vec<u32> {
        let Some(hw) = self
            .hardware
            .as_ref()
            .filter(|hw| hw.tunnels.iter().any(|t| t.0 == probex_core::TUNNEL_JTAG))
        else {
            return Vec::new();
        };
        hw.support
            .frequencies_hz
            .iter()
            .copied()
            .filter(|hz| (1..=MAX_TCK).contains(hz))
            .collect()
    }

    pub(super) fn zynq_connection(&self) -> Option<Connection> {
        let Target::Zynq(device) = self.program_target.target()? else {
            return None;
        };
        let clocks = self.zynq_clocks();
        let tck = match self.zynq.tck {
            0 => kit::selected_clock(0, &clocks)?,
            hz if clocks.contains(&hz) => hz,
            _ => return None,
        };
        Some(Connection {
            device: *device,
            clock: self.zynq.ps_clock,
            tck,
        })
    }

    pub(super) fn zynq_image_ready(&self) -> bool {
        self.zynq
            .extension()
            .is_some_and(|ext| ext != "bin" || self.zynq.bin_offset(self.detected_bank()).is_some())
    }

    pub(super) fn zynq_status(&self, l: Language) -> &'static str {
        if self.zynq_loading() {
            l.t("Loading target settings…", "正在载入目标配置…")
        } else if self.zynq_clocks().is_empty() {
            l.t("Select a Raw JTAG probe.", "请选择支持原始 JTAG 的探针。")
        } else if self.zynq_connection().is_none() {
            l.t(
                "Unsupported TCK. Choose Auto or a listed rate.",
                "不支持此 TCK，请选择自动或列表中的频率。",
            )
        } else if !self.zynq_image_ready() {
            l.t(
                "Select an image. BIN requires a valid base address.",
                "请选择镜像，BIN 需填写有效基址。",
            )
        } else if self.zynq.extension() != Some("bin") {
            l.t(
                "Uses image addresses and preserves gaps.",
                "按镜像地址写入，保留段间原有数据。",
            )
        } else {
            l.t(
                "Writes directly at the specified address.",
                "按指定地址直接写入。",
            )
        }
    }

    pub(super) fn zynq_programmer(&mut self, ui: &mut egui::Ui, bank: Option<&FlashBankGeometry>) {
        let l = self.prefs.language;
        ui.add_enabled_ui(self.can_edit_programmer(), |ui| {
            kit::columns(ui, 0.53, 660., |index, ui| {
                if index == 0 {
                    self.zynq_image_card(ui, l, bank);
                    self.programmer_memory_and_range_card(ui, bank);
                } else {
                    self.zynq_connection_card(ui, l);
                    kit::card(ui, "Zynq-7000 QSPI NOR Flashloader", |ui| {
                        ui.strong(l.t("Single QSPI Flash only (MIO 1–6, CS0).", "仅支持单片 QSPI Flash（MIO 1–6，CS0）。"));
                        kit::detail(ui, l.t("Mapped base", "映射基址"), "0xFC000000");
                        ui.label(l.t("Power-cycle in cascaded JTAG boot. CPU0 runs the loader from OCM. Detection configures PS clocks and pins.", "请选择级联 JTAG 启动并重新上电。CPU0 在 OCM 中运行烧录程序，探测会配置 PS 时钟和引脚。"));
                        ui.weak(l.t("Keep power connected until the operation finishes.", "操作完成前请保持供电和 JTAG 连接。"));
                    });
                }
            });
        });
    }

    fn zynq_image_card(
        &mut self,
        ui: &mut egui::Ui,
        l: Language,
        bank: Option<&FlashBankGeometry>,
    ) {
        kit::card(ui, l.t("Firmware image", "固件镜像"), |ui| {
            self.image_file_field(ui, EXTENSIONS);
            match self.zynq.extension() {
                Some("elf" | "axf") => {
                    ui.weak(l.t(
                        "ARM ELF: load addresses must be in PS QSPI (0xFC000000+).",
                        "ARM ELF：加载地址须位于 PS QSPI（0xFC000000 起）。",
                    ));
                    return;
                }
                Some("hex" | "ihex" | "mcs") => {
                    ui.weak(l.t(
                        "Use Flash offsets or PS QSPI addresses (0xFC000000+), not both.",
                        "使用 Flash 偏移或 PS QSPI 地址（0xFC000000 起），不可混用。",
                    ));
                    return;
                }
                _ => (),
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(l.t("BIN base address", "BIN 基址"));
                ui.add(kit::input(&mut self.zynq.address, 124.).font(egui::TextStyle::Monospace));
                if let Some(offset) = self.zynq.bin_offset(bank) {
                    ui.weak(format!("Flash +{offset:#x}"));
                } else {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        l.t("Outside PS QSPI", "超出 PS QSPI 地址范围"),
                    );
                }
            });
        });
    }

    fn zynq_connection_card(&mut self, ui: &mut egui::Ui, l: Language) {
        let clocks = self.zynq_clocks();
        kit::card(ui, l.t("Connection & clocks", "连接与时钟"), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("JTAG TCK");
                let auto = kit::selected_clock(0, &clocks)
                    .map(|hz| format!("{} · {}", l.t("Auto", "自动"), clock_label(hz)))
                    .unwrap_or_else(|| l.t("Automatic", "自动").to_owned());
                let tck = &mut self.zynq.tck;
                ComboBox::from_id_salt("zynq-tck")
                    .selected_text(if *tck == 0 {
                        auto.clone()
                    } else {
                        clock_label(*tck)
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(tck, 0, auto);
                        for hz in clocks {
                            ui.selectable_value(tck, hz, clock_label(hz));
                        }
                    });
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("PS_CLK");
                ComboBox::from_id_salt("zynq-ps-clock")
                    .selected_text(self.zynq.ps_clock.label())
                    .show_ui(ui, |ui| {
                        for clock in PsClock::PROFILES {
                            ui.selectable_value(&mut self.zynq.ps_clock, clock, clock.label());
                        }
                    });
            });
            ui.weak(l.t(
                "Default: 33.333 MHz · 50M: 50 MHz · NoPLLInit keeps the IO PLL settings. PS_CLK is required.",
                "Default：33.333 MHz · 50M：50 MHz · NoPLLInit 保留 IO PLL 设置，仍需有效的 PS_CLK。",
            ));
        });
    }

    pub(super) fn start_zynq(&mut self, action: Action) {
        if self.program_mode != ProgrammerMode::Zynq || !self.zynq_ready() {
            return;
        }
        let Some(connection) = self.zynq_connection() else {
            return;
        };
        let kind = match action {
            Action::Detect => TransferKind::TargetDetect,
            Action::Read(..) => TransferKind::TargetReadback,
            Action::Erase(_) => TransferKind::TargetErase,
            Action::Verify => TransferKind::TargetVerify,
            Action::Program => TransferKind::Programmer,
        };
        let title = format!("{} · PS QSPI", connection.device.name);
        let Some((task, cancel)) = self.begin_probe_task(TaskKind::TargetAction, &title, true)
        else {
            return;
        };
        let needs_image = matches!(action, Action::Program | Action::Verify);
        let step = if needs_image { "Prepare" } else { "Attach" };
        let mut transfer = Transfer::new(kind, task, step);
        transfer.events.push(title);
        self.transfer = Some(transfer);
        let key = self.identify_key();
        let runtime = self.runtime.clone();
        let probe = self.selected.clone();
        let tx = self.tx.clone();
        let language = self.prefs.language;
        let form = self.zynq.clone();
        self.run_async(
            Job::TargetAction,
            move || {
                let work = Work {
                    cancel: &cancel,
                    tx: &tx,
                    task,
                    language,
                };
                cancel.check()?;
                let parts = if needs_image {
                    form.load_image()?
                } else {
                    Vec::new()
                };
                let operation = ZynqForm::operation(&action, &parts)?;
                let result = connection.run(
                    &runtime,
                    &probe,
                    operation,
                    |event| work.report(event),
                    || work.cancel.check(),
                )?;
                if let Action::Read(path, _) = action {
                    work.cancel.check()?;
                    let mut file = readback_file(&path)?;
                    file.write_all(&result.readback).map_err(format_error)?;
                    work.report(programmer::Progress::Message(save_readback(
                        file, &path, &work,
                    )?));
                }
                let bank = result.geometry.map(|g| {
                    FlashBankGeometry::uniform(
                        "PS QSPI".into(),
                        BASE,
                        g.capacity as u32,
                        g.sector as u32,
                        Some(g.page as u32),
                    )
                });
                Ok::<_, String>((result.flash, bank))
            },
            move |app, result| {
                let outcome = result.map(|(flash, bank)| {
                    app.finish_identify_with_bank(key, Ok(flash), bank);
                });
                if kind == TransferKind::TargetDetect {
                    if let Err(error) = &outcome {
                        app.finish_identify(key, Err(error.clone()));
                    }
                }
                app.complete_transfer(outcome);
                if kind == TransferKind::TargetDetect {
                    app.transfer = None; // Detection reports its result inline.
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detected_geometry_limits_readback_and_erase_alignment() {
        let bank = FlashBankGeometry::uniform("PS QSPI".into(), BASE, 4 << 20, 65536, Some(256));
        let small = Range::new(BASE, 4096).unwrap();
        assert!(range_allowed(small, None, true));
        assert!(range_allowed(small, Some(&bank), false));
        assert!(!range_allowed(small, Some(&bank), true));
        assert!(!range_allowed(
            Range::new(BASE + 4096, 65536).unwrap(),
            Some(&bank),
            true
        ));
        assert!(range_allowed(
            Range::new(BASE + 0x3f0000, 65536).unwrap(),
            Some(&bank),
            true
        ));
        assert!(!range_allowed(
            Range::new(BASE + 0x400000, 1).unwrap(),
            Some(&bank),
            false
        ));
    }

    fn load(ext: &str, bytes: &[u8], base: &str) -> Result<Vec<Segment>, String> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("test.{ext}"));
        std::fs::write(&path, bytes).unwrap();
        let form = ZynqForm {
            image: path.display().to_string(),
            address: base.into(),
            ..Default::default()
        };
        let result = form.load_image();
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        result
    }

    #[test]
    fn bin_is_raw_and_requires_a_mapped_base() {
        let data = b":00000001FF\n";
        let parts = load("BIN", data, "0xFC001234").unwrap();
        assert_eq!(parts[0].bytes, data);
        assert!(matches!(
            ZynqForm::operation(&Action::Program, &parts),
            Ok(Operation::Program {
                address: 0xfc00_1234,
                ..
            })
        ));
        for base in ["", "0", "0xFCFFFFFF"] {
            assert!(load("bin", data, base).is_err());
        }
        assert!(load("bin", &[], "0xFC000000").is_err());
    }

    fn hex(high: u16, second: u16) -> Vec<u8> {
        use ihex::Record::*;
        ihex::create_object_file_representation(&[
            ExtendedLinearAddress(high),
            Data {
                offset: 3,
                value: vec![1, 2],
            },
            ExtendedLinearAddress(second),
            Data {
                offset: 10,
                value: vec![3],
            },
            EndOfFile,
        ])
        .unwrap()
        .into_bytes()
    }

    #[test]
    fn hex_ihex_mcs_accept_offsets_or_mapped_addresses_and_reject_mixed_files() {
        for ext in ["hex", "IHEX", "McS"] {
            for high in [1, 0xfc01] {
                let parts = load(ext, &hex(high, high), "unused").unwrap();
                assert_eq!(parts.len(), 2);
                assert_eq!(parts[0].address, BASE + 0x10003);
                assert_eq!(parts[0].bytes, [1, 2]);
                assert_eq!(parts[1].address, BASE + 0x1000a);
                assert_eq!(parts[1].bytes, [3]);
                assert!(matches!(
                    ZynqForm::operation(&Action::Program, &parts),
                    Ok(Operation::ProgramSegments(_))
                ));
                assert!(matches!(
                    ZynqForm::operation(&Action::Verify, &parts),
                    Ok(Operation::VerifySegments(_))
                ));
            }
            for bad in [
                hex(0, 0xfc00),
                hex(0, 0x100),
                hex(0xfc00, 0xfd00),
                b":0100000001FF\n:00000001FF\n".to_vec(),
                b":0100000001FE\n".to_vec(),
            ] {
                assert!(load(ext, &bad, "0xFC000000").is_err());
            }
        }
    }

    #[test]
    fn elf_and_axf_require_arm_and_mapped_physical_load_addresses() {
        let mut elf = [0u8; 86];
        elf[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
        for (at, value) in [(16, 2u16), (40, 52), (42, 32), (44, 1), (46, 40)] {
            elf[at..at + 2].copy_from_slice(&value.to_le_bytes());
        }
        for (at, value) in [
            (20, 1u32),
            (28, 52),
            (52, 1),
            (56, 84),
            (60, 0x100000),
            (68, 2),
            (72, 8),
        ] {
            elf[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        elf[84..].copy_from_slice(&[0xa5, 0x5a]);
        for ext in ["elf", "AXF"] {
            elf[18..20].copy_from_slice(&40u16.to_le_bytes()); // EM_ARM
            for addr in [0u32, 0x100000, 0x20000000, 0xfcffffff] {
                elf[64..68].copy_from_slice(&addr.to_le_bytes());
                assert!(load(ext, &elf, "0xFC000000").is_err());
            }
            elf[64..68].copy_from_slice(&(BASE + 4).to_le_bytes());
            let parts = load(ext, &elf, "unused").unwrap();
            assert_eq!(parts[0].address, BASE + 4);
            assert_eq!(parts[0].bytes, [0xa5, 0x5a]);
            elf[18..20].copy_from_slice(&image::EM_RISCV.to_le_bytes());
            assert!(load(ext, &elf, "").is_err());
        }
    }
}
