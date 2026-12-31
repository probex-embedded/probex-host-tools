// SPDX-License-Identifier: BSD-3-Clause

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::*;
use super::programmer_map::FlashBankGeometry;
use crate::app::async_ops::Operation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImageFormat {
    Bin,
    Hex,
    Elf,
}

impl ImageFormat {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Bin => "BIN",
            Self::Hex => "HEX",
            Self::Elf => "ELF",
        }
    }

    fn from_path(path: &Path) -> Option<Self> {
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .map(str::to_ascii_lowercase)?;
        match ext.as_str() {
            "bin" => Some(Self::Bin),
            "hex" | "ihex" => Some(Self::Hex),
            "elf" | "axf" => Some(Self::Elf),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ImageSegmentSummary {
    pub(crate) start: u32,
    pub(crate) size: u32,
    pub(crate) crc32: u32,
}

impl ImageSegmentSummary {
    pub(crate) fn end(&self) -> u64 {
        u64::from(self.start) + u64::from(self.size)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ImageInspection {
    pub(crate) format: ImageFormat,
    pub(crate) file_size: u64,
    pub(crate) total_bytes: u64,
    pub(crate) crc32: u32,
    pub(crate) segments: Vec<ImageSegmentSummary>,
}

impl ImageInspection {
    pub(crate) fn span(&self) -> Option<(u32, u32)> {
        let first = self.segments.first()?;
        let last = self.segments.last()?;
        let span = last.end().saturating_sub(u64::from(first.start));
        u32::try_from(span).ok().map(|size| (first.start, size))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImageArch {
    Arm { binary_limit: usize },
    Riscv,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ImageInspectKey {
    path: String,
    base_address: String,
    arch: ImageArch,
    watch_crc: Option<u32>,
}

#[derive(Clone, Debug)]
pub(crate) struct TransferSummary {
    pub(crate) kind: TransferKind,
    pub(crate) ok: bool,
    pub(crate) elapsed: Duration,
    pub(crate) bytes: Option<usize>,
    pub(crate) detail: String,
}

impl TransferSummary {
    pub(super) fn badge_text(&self, l: Language) -> String {
        if !self.ok {
            return match self.kind {
                TransferKind::Programmer => l.t("Programming failed", "烧录失败"),
                TransferKind::TargetErase => l.t("Erase failed", "擦除失败"),
                TransferKind::TargetReadback => l.t("Readback failed", "回读失败"),
                TransferKind::TargetVerify => l.t("Verification failed", "校验失败"),
                _ => l.t("Transfer failed", "传输失败"),
            }
            .into();
        }
        let label = match self.kind {
            TransferKind::Programmer => l.t("Program", "烧录"),
            TransferKind::TargetErase => l.t("Erase", "擦除"),
            TransferKind::TargetReadback => l.t("Readback", "回读"),
            TransferKind::TargetVerify => l.t("Verify", "校验"),
            _ => l.t("Transfer", "传输"),
        };
        let rate = self
            .throughput_kib_s()
            .map(|r| format!(" · {r:.1} KiB/s"))
            .unwrap_or_default();
        format!("{label} · {:.1}s{rate}", self.elapsed.as_secs_f64())
    }

    fn throughput_kib_s(&self) -> Option<f64> {
        let secs = self.elapsed.as_secs_f64();
        let bytes = self.bytes?;
        (secs > 0.05 && bytes > 0).then(|| bytes as f64 / (1024. * secs))
    }
}

pub(crate) struct Identification {
    pub key: egui::Id,
    pub result: Result<String, String>,
    pub bank: Option<FlashBankGeometry>,
}

#[derive(Default)]
pub(crate) struct ProgrammerWorkbench {
    inspect_key: Option<ImageInspectKey>,
    pub(super) image_check: Option<super::programmer_actions::ImageCheck>,
    pub(crate) inspection: Option<Result<ImageInspection, String>>,
    pub(crate) last_identify: Option<Identification>,
    pub(crate) last_transfer: Option<TransferSummary>,
    pub(crate) sectors_open: bool,
}

impl ProgrammerWorkbench {
    pub(crate) fn clear_target_results(&mut self) {
        self.last_identify = None;
        self.last_transfer = None;
    }

    pub(crate) fn invalidate_image(&mut self) {
        self.inspect_key = None;
        self.inspection = None;
        self.image_check = None;
    }

    pub(crate) fn inspected(&self) -> Option<&ImageInspection> {
        self.inspection.as_ref().and_then(|res| res.as_ref().ok())
    }

    pub(crate) fn record_transfer(&mut self, job: &Transfer, outcome: &Result<(), String>) {
        if !matches!(
            job.kind,
            TransferKind::Programmer
                | TransferKind::TargetErase
                | TransferKind::TargetReadback
                | TransferKind::TargetVerify
        ) {
            return;
        }
        let elapsed = job
            .elapsed
            .or_else(|| job.started.map(|s| s.elapsed()))
            .unwrap_or_default();
        let detail = match outcome {
            Ok(()) => job.events.last().cloned().unwrap_or_default(),
            Err(err) => err.clone(),
        };
        self.last_transfer = Some(TransferSummary {
            kind: job.kind,
            ok: outcome.is_ok(),
            elapsed,
            bytes: job.bytes,
            detail,
        });
    }
}

pub(crate) fn inspect_image_file(
    path: &Path,
    base_address: &str,
    arch: ImageArch,
) -> Result<ImageInspection, String> {
    let format = ImageFormat::from_path(path).ok_or_else(|| {
        "Unsupported image extension (expected .bin, .hex, .ihex, .elf, or .axf)".to_owned()
    })?;
    let meta = std::fs::metadata(path).map_err(format_error)?;
    if !meta.is_file() {
        return Err("Selected path is not a regular file".into());
    }
    let file_size = meta.len();
    let base = if format == ImageFormat::Bin {
        number(base_address)?
    } else {
        0
    };
    let loaded = match arch {
        ImageArch::Arm { binary_limit } => image::load(path, base, binary_limit)?,
        ImageArch::Riscv => image::load_for(path, base, image::EM_RISCV)?,
    };
    let mut overall = crc32fast::Hasher::new();
    let mut total_bytes = 0u64;
    let mut segments = Vec::with_capacity(loaded.len());
    for seg in loaded {
        let mut seg_hash = crc32fast::Hasher::new();
        seg_hash.update(&seg.bytes);
        overall.update(&seg.bytes);
        total_bytes = total_bytes.saturating_add(u64::from(seg.region.size));
        segments.push(ImageSegmentSummary {
            start: seg.region.start,
            size: seg.region.size,
            crc32: seg_hash.finalize(),
        });
    }
    Ok(ImageInspection {
        format,
        file_size,
        total_bytes,
        crc32: overall.finalize(),
        segments,
    })
}

impl App {
    pub(super) fn detected_bank(&self) -> Option<&FlashBankGeometry> {
        self.workbench
            .last_identify
            .as_ref()
            .filter(|info| info.key == self.identify_key())
            .and_then(|info| info.bank.as_ref())
    }

    pub(crate) fn finish_identify_with_bank(
        &mut self,
        key: egui::Id,
        result: Result<String, String>,
        bank: Option<FlashBankGeometry>,
    ) {
        if self.identify_key() == key {
            self.workbench.last_identify = Some(Identification { key, result, bank });
        }
    }

    pub(crate) fn sync_programmer_image_inspection(&mut self) {
        if self.program_mode == ProgrammerMode::Zynq {
            self.workbench.invalidate_image();
            return;
        }
        let (path_str, base_address, arch) = if self.program_mode == ProgrammerMode::Hpm {
            (
                self.hpm_image.trim().to_owned(),
                self.hpm_address.trim().to_owned(),
                ImageArch::Riscv,
            )
        } else if self.cortex.code_flash().is_some() {
            (
                self.cortex.firmware.trim().to_owned(),
                self.cortex.address.trim().to_owned(),
                ImageArch::Riscv,
            )
        } else {
            (
                self.cortex.firmware.trim().to_owned(),
                self.cortex.address.trim().to_owned(),
                ImageArch::Arm {
                    binary_limit: self.cortex.binary_limit(),
                },
            )
        };

        if path_str.is_empty() {
            self.workbench.invalidate_image();
            return;
        }

        let path = PathBuf::from(&path_str);
        let key = ImageInspectKey {
            path: path_str,
            base_address: base_address.clone(),
            arch,
            watch_crc: self.file_watch.current_crc(),
        };
        if self.workbench.inspect_key.as_ref() == Some(&key) {
            return;
        }
        self.workbench.inspect_key = Some(key.clone());
        self.workbench.inspection = None;

        self.read_latest(
            Operation::InspectImage,
            move || inspect_image_file(&path, &base_address, arch),
            move |app, result| {
                if app.workbench.inspect_key.as_ref() == Some(&key) {
                    app.workbench.inspection = Some(result);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_flash_is_explicit_and_has_no_throughput() {
        let mut transfer = TransferSummary {
            kind: TransferKind::Programmer,
            ok: false,
            elapsed: Duration::from_secs(1),
            bytes: Some(4096),
            detail: "Could not restore target RAM".into(),
        };
        assert_eq!(transfer.badge_text(Language::English), "Programming failed");
        assert_eq!(transfer.badge_text(Language::Chinese), "烧录失败");
        transfer.ok = true;
        assert!(transfer.badge_text(Language::English).contains("4.0 KiB/s"));
    }

    #[test]
    fn inspection_tracks_binary_limit_when_xspi_boards_share_a_base() {
        let catalog = Arc::new(Catalog::bundled());
        let device = catalog
            .devices
            .iter()
            .position(|device| device.name == "STM32N657X0HxQ" && device.ap == 1)
            .unwrap();
        let mut form = CortexForm {
            catalog: Some(catalog.clone()),
            ..Default::default()
        };
        let file = tempfile::Builder::new().suffix(".bin").tempfile().unwrap();
        let small = catalog.devices[device]
            .banks
            .iter()
            .find(|bank| bank.name.starts_with("NUCLEO-N657X0-Q"))
            .unwrap();
        let length = programmer::flash_transaction_limit(small) + 1;
        file.as_file().set_len(length).unwrap();
        for (board, fits) in [("STM32N6570-DK", true), ("NUCLEO-N657X0-Q", false)] {
            let bank = catalog.devices[device]
                .banks
                .iter()
                .position(|bank| bank.name.starts_with(board))
                .unwrap();
            form.select(device, Some(bank)).unwrap();
            let arch = ImageArch::Arm {
                binary_limit: form.binary_limit(),
            };
            let inspection = inspect_image_file(file.path(), &form.address, arch);
            if fits {
                assert_eq!(inspection.unwrap().total_bytes, length);
            } else {
                assert!(inspection.unwrap_err().contains("File exceeds"));
            }
        }
    }

    #[test]
    fn inspects_bin_and_hex_segments_with_crc32() {
        let dir = tempfile::tempdir().unwrap();
        let bin_path = dir.path().join("app.bin");
        let payload = b"probex-flash-test";
        std::fs::write(&bin_path, payload).unwrap();

        let arch = ImageArch::Arm {
            binary_limit: payload.len(),
        };
        let info = inspect_image_file(&bin_path, "0x08000000", arch).unwrap();
        assert_eq!(info.format, ImageFormat::Bin);
        assert_eq!(info.total_bytes, payload.len() as u64);
        assert_eq!(info.segments.len(), 1);
        assert_eq!(info.segments[0].start, 0x0800_0000);
        assert_eq!(info.segments[0].size, payload.len() as u32);
        assert_eq!(info.crc32, crc32fast::hash(payload));
        assert_eq!(info.span(), Some((0x0800_0000, payload.len() as u32)));

        let hex_path = dir.path().join("app.hex");
        let hex = ":020000040800F2\n:040000001122334452\n:04010000AABBCCDDED\n:00000001FF\n";
        std::fs::write(&hex_path, hex).unwrap();
        let hex_info = inspect_image_file(&hex_path, "", arch).unwrap();
        assert_eq!(hex_info.format, ImageFormat::Hex);
        assert_eq!(hex_info.segments.len(), 2);
        assert_eq!(hex_info.segments[0].start, 0x0800_0000);
        assert_eq!(hex_info.segments[1].start, 0x0800_0100);
        assert_eq!(hex_info.total_bytes, 8);
        assert_eq!(hex_info.span(), Some((0x0800_0000, 0x104)));
    }
}
