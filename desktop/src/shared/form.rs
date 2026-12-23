// SPDX-License-Identifier: BSD-3-Clause

use std::collections::BTreeSet;

use eframe::egui::{self, ComboBox};

use super::prefs::Language;
use crate::{fpga, ui_kit as kit};

pub fn compact_probe_serial(serial: &str) -> Option<String> {
    let identity = serial.strip_prefix("PROBEX")?;
    let (kind, uid) = ["LITE", "PLUS", "PRO"]
        .into_iter()
        .find_map(|kind| identity.strip_prefix(kind).map(|uid| (kind, uid)))?;
    if !matches!(uid.len(), 8 | 16 | 24 | 32) || !uid.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut crc = crc32fast::Hasher::new();
    for i in (0..uid.len()).step_by(8) {
        let word = u32::from_str_radix(&uid[i..i + 8], 16).ok()?;
        crc.update(&word.to_be_bytes());
    }
    Some(format!("PX{kind}-{:08X}", crc.finalize()))
}

pub fn format_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub fn clock_label(hz: u32) -> String {
    if hz < 1_000_000 {
        format!("{} kHz", f64::from(hz) / 1_000.)
    } else {
        format!("{} MHz", f64::from(hz) / 1_000_000.)
    }
}

pub fn parse_u32(text: &str) -> Result<u32, String> {
    let text = text.trim();
    text.strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .map_or_else(|| text.parse(), |hex| u32::from_str_radix(hex, 16))
        .map_err(|_| format!("Invalid number: {text}"))
}

pub fn flash_size(bytes: u32) -> String {
    if bytes.is_multiple_of(1024 * 1024) {
        format!("{} MiB", bytes / (1024 * 1024))
    } else if bytes.is_multiple_of(1024) {
        format!("{} KiB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

pub fn manufacturer_label(language: Language, vendor: &str) -> &str {
    match vendor {
        "HPMicro" => language.t("HPMicro", "先楫半导体 · HPMicro"),
        "ArteryTek" => language.t("ArteryTek", "雅特力 · ArteryTek"),
        "NSING" => language.t("NSING", "国民技术 · NSING"),
        "XHSC" => language.t("XHSC", "小华半导体 · XHSC"),
        "WCH" => language.t("WCH", "沁恒 · WCH"),
        "GigaDevice" => language.t("GigaDevice", "兆易创新 · GigaDevice"),
        "Geehy" => language.t("Geehy", "极海 · Geehy"),
        "MindMotion" => language.t("MindMotion", "灵动微 · MindMotion"),
        "Puya" => language.t("Puya", "普冉 · Puya"),
        "XMC" => language.t("XMC", "武汉新芯 · XMC"),
        "XTX" => language.t("XTX", "芯天下 · XTX"),
        "Giantec" => language.t("Giantec", "聚辰 · Giantec"),
        "Macronix" => language.t("Macronix", "旺宏 · Macronix"),
        "Winbond" => language.t("Winbond", "华邦 · Winbond"),
        "ISSI" => language.t("ISSI", "矽成 · ISSI"),
        other => other,
    }
}

pub fn manufacturer_matches(vendor: &str, query: &str) -> bool {
    let aliases = match vendor {
        "Analog Devices" | "Analog Devices (Maxim)" | "Maxim" => "ADI 美信 亚德诺",
        "Cypress" => "赛普拉斯",
        "Giantec" => "Gitech GT",
        "Infineon" | "Infineon (Cypress)" => "英飞凌 赛普拉斯",
        "Microchip" => "微芯 Atmel",
        "Micron" => "美光",
        "Nordic Semiconductor" => "北欧半导体",
        "NSING" => "Nations Nationstech",
        "Nuvoton" => "新唐",
        "NXP" => "恩智浦",
        "Renesas" => "瑞萨",
        "Silicon Labs" => "Silabs 芯科",
        "ST" | "STMicroelectronics" => "ST STM 意法半导体",
        "Texas Instruments" => "TI 德州仪器",
        "Toshiba" => "东芝",
        "XHSC" => "HDSC",
        _ => "",
    };
    let label = manufacturer_label(Language::Chinese, vendor).to_lowercase();
    let aliases = aliases.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| label.contains(word) || aliases.contains(word))
}

pub fn manufacturer_select(
    ui: &mut egui::Ui,
    id: &'static str,
    l: Language,
    mut vendors: BTreeSet<&str>,
    selected: &mut Option<String>,
    all: &str,
) -> bool {
    kit::caption(ui, l.t("Manufacturer", "厂商"));
    let search_id = ui.make_persistent_id(id).with("search");
    let width = ui.available_width();
    let response = ComboBox::from_id_salt(id)
        .width(width)
        .height(340.)
        .truncate()
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .selected_text(
            selected
                .as_deref()
                .map_or(all, |vendor| manufacturer_label(l, vendor)),
        )
        .show_ui(ui, |ui| {
            let previous = ui.data(|data| data.get_temp::<String>(search_id));
            let opening = previous.is_none();
            let mut search = previous.unwrap_or_default();
            let input = ui.add(
                kit::input(&mut search, ui.available_width())
                    .id(search_id)
                    .hint_text(l.t("Search manufacturers", "搜索厂商")),
            );
            if opening {
                input.request_focus();
            }
            let mut choice = None;
            if ui.selectable_label(selected.is_none(), all).clicked() {
                choice = Some(None);
            }
            let preferred = vendors.remove("HPMicro").then_some("HPMicro");
            let mut matches = preferred
                .into_iter()
                .chain(vendors)
                .filter(|vendor| manufacturer_matches(vendor, &search))
                .peekable();
            if matches.peek().is_none() {
                ui.label(l.t("No matching manufacturers", "没有匹配的厂商"));
            } else {
                egui::ScrollArea::vertical()
                    .max_height(225.)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for vendor in matches {
                            if ui
                                .selectable_label(
                                    selected.as_deref() == Some(vendor),
                                    manufacturer_label(l, vendor),
                                )
                                .clicked()
                            {
                                choice = Some(Some(vendor));
                            }
                        }
                    });
            }
            if let Some(choice) = choice {
                ui.close();
                ui.data_mut(|data| data.remove::<String>(search_id));
                let changed = selected.as_deref() != choice;
                *selected = choice.map(str::to_owned);
                changed
            } else {
                ui.data_mut(|data| data.insert_temp(search_id, search));
                false
            }
        });
    if response.inner.is_none() {
        ui.data_mut(|data| data.remove::<String>(search_id));
    }
    response.inner.unwrap_or(false)
}

pub fn path_field(ui: &mut egui::Ui, label: &str, path: &mut String, tip: &str) {
    kit::caption(ui, label);
    ui.add(kit::input(path, ui.available_width().min(260.)).hint_text(tip));
}

pub fn file_field(
    ui: &mut egui::Ui,
    lang: Language,
    label: &str,
    path: &mut String,
    hint: &str,
    extensions: &[&str],
) -> bool {
    kit::caption(ui, label);
    file_input(ui, lang, label, path, hint, extensions)
}

/// Input and browse button for callers that draw their own caption.
pub fn file_input(
    ui: &mut egui::Ui,
    lang: Language,
    label: &str,
    path: &mut String,
    hint: &str,
    extensions: &[&str],
) -> bool {
    ui.horizontal(|ui| {
        let button_width = 88.;
        let height = ui.spacing().interact_size.y;
        let width = (ui.available_width() - button_width - ui.spacing().item_spacing.x).max(0.);
        ui.add_sized(
            [width, height],
            kit::input(path, f32::INFINITY).hint_text(hint),
        );
        if ui
            .add_sized(
                [button_width, height],
                egui::Button::new(lang.t("Browse…", "浏览…")),
            )
            .clicked()
        {
            let mut dialog = rfd::FileDialog::new().set_title(label);
            if !extensions.is_empty() {
                dialog = dialog.add_filter(label, extensions);
            }
            if let Some(file) = dialog.pick_file() {
                *path = file.display().to_string();
                return true;
            }
        }
        false
    })
    .inner
}

pub fn fpga_mode_label(l: Language, board: &fpga::Board, mode: fpga::Mode) -> &'static str {
    use fpga::Mode;

    match mode {
        Mode::JtagSram if board.formats(mode) == ["svf"] => {
            l.t("JTAG CRAM (SVF)", "JTAG 易失加载（SVF）")
        }
        Mode::JtagSram => l.t("JTAG SRAM", "JTAG 易失加载"),
        Mode::JtagFlash if board.embedded_flash() => {
            l.t("Internal configuration Flash", "片内配置 Flash")
        }
        Mode::JtagFlash if board.dual_nor(mode).is_some() => {
            l.t("Dual NOR via JTAG-SPI", "JTAG-SPI 双片 NOR")
        }
        Mode::JtagFlash => l.t("JTAG-SPI boot NOR", "JTAG-SPI 启动 NOR"),
        Mode::EfinityFlashSvf => l.t("Flash SVF with JTAG bridge", "桥接 Flash SVF"),
        Mode::SpiSram if board.family == fpga::Family::ForgeFpga => {
            l.t("SPI Target SRAM", "SPI Target 易失加载")
        }
        Mode::SpiSram if matches!(board.family, fpga::Family::Efinix | fpga::Family::GateMate) => {
            l.t("SPI Passive x1 SRAM", "SPI Passive x1 易失加载")
        }
        Mode::SpiSram => l.t("SPI Slave SRAM", "SPI 从模式易失加载"),
        Mode::SlaveSerial => l.t("Slave Serial SRAM", "从串行易失加载"),
        Mode::SpiFlash if board.family == fpga::Family::Arria10 => {
            l.t("J23 HPS boot NOR", "J23 HPS 启动 NOR")
        }
        Mode::SpiFlash if board.family == fpga::Family::SpartanUltraScale => {
            l.t("Configuration QSPI", "配置 QSPI")
        }
        Mode::SpiFlash if board.versal_qspi.is_some() => "Versal QSPI32",
        Mode::SpiFlash if board.family == fpga::Family::QuickLogicQorc => {
            l.t("QORC app FPGA", "QORC 应用 FPGA")
        }
        Mode::SpiFlash if board.dual_nor(mode).is_some() => {
            l.t("Direct SPI user image", "直连 SPI 用户镜像")
        }
        Mode::SpiFlash => l.t("Direct SPI boot NOR", "直连 SPI 启动 NOR"),
    }
}

pub fn fpga_preview_lines(l: Language, preview: &fpga::FlashPreview) -> [String; 3] {
    use fpga::{FlashLocation, FlashVerification};

    let location = match &preview.location {
        FlashLocation::Linear(image) => format!(
            "{} · [{:#010x}, {:#010x})",
            l.t("Image range", "镜像范围"),
            image.start,
            image.end,
        ),
        FlashLocation::Qorc { image, metadata } => format!(
            "{} · [{:#010x}, {:#010x})\n{} · [{:#010x}, {:#010x})",
            l.t("App image", "应用镜像"),
            image.start,
            image.end,
            l.t("Boot record", "启动记录"),
            metadata.start,
            metadata.end,
        ),
        FlashLocation::Paired { span, ranges } => format!(
            "{} · {ranges} · [{:#010x}, {:#010x})",
            l.t(
                "Regions per NOR and address span",
                "每片 NOR 的区间数与地址跨度"
            ),
            span.start,
            span.end,
        ),
        FlashLocation::Offset(offset) => format!(
            "{} · {offset:#010x}",
            l.t(
                "Start offset (end determined by decoder)",
                "起始偏移（结束地址由解码器确定）"
            ),
        ),
        FlashLocation::ImageLayout => l
            .t("Layout defined by the image", "写入布局由镜像定义")
            .to_owned(),
    };
    let verification = match preview.verification {
        FlashVerification::Readback => l.t("Readback", "读回校验").into(),
        FlashVerification::ReadbackAndReload => l
            .t("Readback and reload status", "读回与重载状态校验")
            .into(),
        FlashVerification::ReloadStatus => l
            .t("Reload status and USERCODE", "重载状态与 USERCODE 校验")
            .into(),
        FlashVerification::Configuration => l
            .t("Configuration Flash verification", "配置 Flash 校验")
            .into(),
        FlashVerification::Svf(Some(checks)) => {
            format!("{checks} {}", l.t("SVF DR comparisons", "个 SVF DR 比较项"))
        }
        FlashVerification::Svf(None) => l.t("SVF comparisons", "SVF 比较").into(),
    };
    [
        format!("{} · {}", l.t("Target medium", "目标介质"), preview.medium),
        location,
        format!("{} · {verification}", l.t("Verification", "校验方式")),
    ]
}
