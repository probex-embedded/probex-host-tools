// SPDX-License-Identifier: BSD-3-Clause

use std::collections::BTreeSet;

use probex_cortex::catalog::Device;

use super::super::*;
use super::programmer_map::format_bytes;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum DfpFilter {
    #[default]
    All,
    TrustZone,
    Script,
    Protected,
}

#[derive(Default)]
pub(crate) struct DfpInspectorState {
    pub(crate) vendor: Option<String>,
    pub(crate) query: String,
    pub(crate) filter: DfpFilter,
    pub(crate) selected: usize,
}

struct DeviceFlags {
    trustzone: bool,
    has_script: bool,
    has_flm: bool,
    protected_tag: Option<&'static str>,
    guard_notice: Option<(&'static str, &'static str)>,
    nvm_tag: &'static str,
}

fn inspect_device(device: &Device) -> DeviceFlags {
    let name_up = device.name.to_ascii_uppercase();
    let family_up = device.family.to_ascii_uppercase();
    let has_sec_bank = device.banks.iter().any(|b| {
        let lower = b.name.to_ascii_lowercase();
        lower.contains("secure") || lower.contains("trustzone")
    });
    let trustzone = has_sec_bank
        || !device.flash_aliases.is_empty()
        || matches!(
            device.core.as_str(),
            "Cortex-M33" | "Cortex-M23" | "Cortex-M55" | "Cortex-M85"
        ) && (name_up.starts_with("LPC55S")
            || name_up.starts_with("R7FA4")
            || name_up.starts_with("R7FA6")
            || name_up.starts_with("R7FA8")
            || name_up.starts_with("R7KA8")
            || name_up.starts_with("GD32W515")
            || name_up.starts_with("STM32L5")
            || name_up.starts_with("STM32U5")
            || name_up.starts_with("STM32H5"));
    let has_script =
        device.script.is_some() || device.script_file.is_some() || !device.dfp_flash.is_empty();
    let has_flm = !device.banks.is_empty();
    let is_mram = device
        .banks
        .iter()
        .any(|b| b.name.to_ascii_uppercase().contains("MRAM"));
    let is_lpc55 = name_up.starts_with("LPC55");
    let is_kinetis = device.vendor == "NXP"
        && (family_up.contains("KINETIS")
            || name_up.starts_with("MK")
            || name_up.starts_with("K32L"));
    let is_renesas = device.vendor == "Renesas";
    let has_opt_bank = device
        .banks
        .iter()
        .any(|b| b.name.to_ascii_uppercase().contains("OPT"));

    let (protected_tag, guard_notice) = if is_lpc55 && name_up.starts_with("LPC55S") {
        (
            Some("CMPA/CFPA"),
            Some((
                "OTP / PFR Guard: CMPA seal and CFPA monotonic version writes are irreversible.",
                "OTP / PFR 保护：CMPA 熔断与 CFPA 单调版本号写入不可逆，擦写前需显式确认。",
            )),
        )
    } else if is_kinetis {
        (
            Some("FCF 0x400"),
            Some((
                "Kinetis FTFE/FTFA Guard: Sector 0 contains 16-byte FCF (0x0400..0x040F). Unsafe FSEC can lock SWD; leave HSRUN before FTFE commands.",
                "Kinetis FTFE/FTFA 保护：Sector 0 含 16 字节 FCF（0x0400..0x040F），错误 FSEC 可能锁死 SWD；FTFE 编程需退出 HSRUN。",
            )),
        )
    } else if is_renesas && (is_mram || trustzone) {
        (
            Some("OFS / IDAU"),
            Some((
                "Renesas OFS & DLM Guard: Invalid OFS/OSIS or DLM lock blocks SWD; IDAU TrustZone boundaries require SCI/USB Boot Mode.",
                "瑞萨 OFS / DLM 保护：错误 OFS/OSIS 或 DLM 锁死会禁用 SWD；IDAU TrustZone 边界需通过 SCI/USB Boot 模式配置。",
            )),
        )
    } else if has_opt_bank {
        (
            Some("OPT"),
            Some((
                "Option Bytes Guard: Verify RDP / readout protection bits before programming option bytes.",
                "选项字节保护：烧写 Option Bytes 前请核对 RDP 读保护位，避免永久锁片。",
            )),
        )
    } else {
        (None, None)
    };

    let nvm_tag = if is_mram {
        "MRAM"
    } else if is_kinetis {
        "FTFE/FTFA"
    } else if device
        .banks
        .iter()
        .any(|b| b.name.to_ascii_lowercase().contains("dual"))
    {
        "Dual-Bank"
    } else if !device.banks.is_empty() {
        "Flash"
    } else {
        "Meta"
    };

    DeviceFlags {
        trustzone,
        has_script,
        has_flm,
        protected_tag,
        guard_notice,
        nvm_tag,
    }
}

fn total_flash_bytes(device: &Device) -> u64 {
    let from_regions: u64 = device.flash_regions.iter().map(|r| u64::from(r.size)).sum();
    if from_regions > 0 {
        return from_regions;
    }
    device
        .banks
        .iter()
        .filter_map(|b| b.size.map(u64::from))
        .sum()
}

fn total_ram_bytes(device: &Device) -> u64 {
    device.ram_regions.iter().map(|r| u64::from(r.size)).sum()
}

impl App {
    pub(crate) fn dfp_packs(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let catalog = self
            .cortex
            .catalog
            .clone()
            .unwrap_or_else(|| Arc::new(Catalog::bundled()));

        let mut import_clicked = false;
        kit::page_header(
            ui,
            l.t("DFP Pack Inspector", "DFP 设备包检视"),
            "",
            |ui| {
                if ui
                    .button(l.t("Import .pack / .pdsc…", "导入 .pack / .pdsc…"))
                    .clicked()
                {
                    import_clicked = true;
                }
            },
        );
        if import_clicked {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("CMSIS DFP", &["pack", "pdsc", "zip", "flm", "FLM"])
                .pick_file()
            {
                self.load_cortex_pack(&path, None);
            }
        }

        let vendors: Vec<String> = catalog
            .devices
            .iter()
            .map(|d| d.vendor.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();

        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(l.t("Vendor", "厂商"))
                    .small()
                    .color(ui.visuals().weak_text_color()),
            );
            let selected_vendor = self
                .dfp_inspector
                .vendor
                .as_deref()
                .unwrap_or(l.t("All vendors", "全部厂商"));
            ComboBox::from_id_salt("dfp-vendor-select")
                .width(180.)
                .selected_text(selected_vendor)
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.dfp_inspector.vendor,
                        None,
                        l.t("All vendors", "全部厂商"),
                    );
                    for vendor in &vendors {
                        ui.selectable_value(
                            &mut self.dfp_inspector.vendor,
                            Some(vendor.clone()),
                            vendor,
                        );
                    }
                });
            ui.add(
                kit::input(&mut self.dfp_inspector.query, 200.)
                    .hint_text(l.t("Filter device, family or core…", "搜索型号、系列或内核…")),
            );
            kit::segmented(
                ui,
                &mut self.dfp_inspector.filter,
                &[
                    (DfpFilter::All, l.t("All", "全部")),
                    (DfpFilter::TrustZone, "TrustZone"),
                    (DfpFilter::Script, l.t("Script", "需脚本")),
                    (DfpFilter::Protected, l.t("OTP / Guard", "受保护区")),
                ],
            );
        });
        ui.add_space(6.);

        let scope: Vec<(usize, &Device, DeviceFlags)> = catalog
            .devices
            .iter()
            .enumerate()
            .filter(|(_, d)| {
                self.dfp_inspector
                    .vendor
                    .as_deref()
                    .is_none_or(|v| d.vendor == v)
            })
            .map(|(i, d)| (i, d, inspect_device(d)))
            .collect();

        let family_count = scope
            .iter()
            .map(|(_, d, _)| d.family.as_str())
            .collect::<BTreeSet<_>>()
            .len();
        let mem_count = scope
            .iter()
            .filter(|(_, d, _)| !d.flash_regions.is_empty() || !d.ram_regions.is_empty())
            .count();
        let tz_count = scope.iter().filter(|(_, _, f)| f.trustzone).count();
        let protected_count = scope
            .iter()
            .filter(|(_, _, f)| f.protected_tag.is_some())
            .count();
        let script_count = scope.iter().filter(|(_, _, f)| f.has_script).count();
        let flm_count = scope.iter().filter(|(_, _, f)| f.has_flm).count();

        let colors = kit::SemanticPalette::from_visuals(ui.visuals());
        egui::Frame::new()
            .fill(ui.visuals().window_fill)
            .stroke(ui.visuals().window_stroke)
            .corner_radius(egui::CornerRadius::same(kit::RADIUS_SM))
            .inner_margin(egui::Margin::symmetric(10, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.;
                    ui.label(
                        egui::RichText::new(format!(
                            "{} {} ({family_count} {})",
                            scope.len(),
                            l.t("devices", "款设备"),
                            l.t("families", "系列")
                        ))
                        .monospace()
                        .strong()
                        .small(),
                    );
                    ui.label(
                        egui::RichText::new(format!("MEM {mem_count}/{}", scope.len()))
                            .monospace()
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                    ui.label(
                        egui::RichText::new(format!(
                            "TZ {tz_count} · {} {protected_count}",
                            l.t("Guarded", "受保护")
                        ))
                        .monospace()
                        .small()
                        .color(colors.warning),
                    );
                    ui.label(
                        egui::RichText::new(format!(
                            "FLM {flm_count} · {} {script_count}",
                            l.t("Scripts", "脚本")
                        ))
                        .monospace()
                        .small()
                        .color(colors.primary),
                    );
                });
            });
        ui.add_space(6.);

        let query = self.dfp_inspector.query.trim().to_ascii_lowercase();
        let filtered: Vec<(usize, &Device, DeviceFlags)> = scope
            .into_iter()
            .filter(|(_, d, f)| {
                let filter_ok = match self.dfp_inspector.filter {
                    DfpFilter::All => true,
                    DfpFilter::TrustZone => f.trustzone,
                    DfpFilter::Script => f.has_script,
                    DfpFilter::Protected => f.protected_tag.is_some(),
                };
                filter_ok
                    && (query.is_empty()
                        || d.name.to_ascii_lowercase().contains(&query)
                        || d.family.to_ascii_lowercase().contains(&query)
                        || d.core.to_ascii_lowercase().contains(&query)
                        || d.vendor.to_ascii_lowercase().contains(&query))
            })
            .collect();

        if !filtered
            .iter()
            .any(|(idx, _, _)| *idx == self.dfp_inspector.selected)
        {
            if let Some((first, _, _)) = filtered.first() {
                self.dfp_inspector.selected = *first;
            }
        }

        let mut use_target_idx = None;
        kit::columns(ui, 0.50, 760., |col, ui| {
            if col == 0 {
                let title = format!("{} ({})", l.t("Devices", "设备列表"), filtered.len());
                kit::card(ui, &title, |ui| {
                    if filtered.is_empty() {
                        ui.weak(l.t(
                            "No devices match the current filter.",
                            "没有匹配当前筛选条件的设备。",
                        ));
                        return;
                    }
                    let row_h = 24.;
                    egui::ScrollArea::vertical()
                        .id_salt("dfp-device-list")
                        .max_height(460.)
                        .auto_shrink([false, false])
                        .show_rows(ui, row_h, filtered.len(), |ui, range| {
                            for (dev_idx, device, flags) in &filtered[range] {
                                let selected = *dev_idx == self.dfp_inspector.selected;
                                let label = if let Some(proc_name) = &device.processor {
                                    format!("{} · {proc_name}", device.name)
                                } else {
                                    device.name.clone()
                                };
                                let mut meta = format!("{} · {}", device.core, flags.nvm_tag);
                                if flags.trustzone {
                                    meta.push_str(" · TZ");
                                }
                                if flags.has_script {
                                    meta.push_str(" · Script");
                                }
                                if let Some(tag) = flags.protected_tag {
                                    meta.push_str(" · ");
                                    meta.push_str(tag);
                                }
                                let resp = ui
                                    .horizontal(|ui| {
                                        let clicked = ui
                                            .selectable_label(
                                                selected,
                                                egui::RichText::new(&label).monospace(),
                                            )
                                            .clicked();
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(&meta)
                                                            .small()
                                                            .monospace()
                                                            .color(ui.visuals().weak_text_color()),
                                                    )
                                                    .truncate(),
                                                );
                                            },
                                        );
                                        clicked
                                    })
                                    .inner;
                                if resp {
                                    self.dfp_inspector.selected = *dev_idx;
                                }
                            }
                        });
                });
            } else if let Some((dev_idx, device, flags)) = filtered
                .iter()
                .find(|(idx, _, _)| *idx == self.dfp_inspector.selected)
            {
                let heading = if let Some(proc_name) = &device.processor {
                    format!("{} · {proc_name}", device.name)
                } else {
                    device.name.clone()
                };
                kit::card(ui, &heading, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let proto = if device.jtag_debug == Some(true) {
                            "SWD · JTAG"
                        } else {
                            "SWD"
                        };
                        kit::badge(
                            ui,
                            &format!("{} · AP {} · {proto}", device.core, device.ap),
                            colors.primary,
                        );
                        if flags.trustzone {
                            kit::badge(ui, "TrustZone", colors.warning);
                        }
                        if let Some(tag) = flags.protected_tag {
                            kit::badge(ui, tag, colors.danger);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(kit::primary(ui, l.t("Use as Target", "设为烧录目标")))
                                .clicked()
                            {
                                use_target_idx = Some(*dev_idx);
                            }
                        });
                    });

                    ui.add_space(4.);
                    let script_label = if let Some(file) = &device.script_file {
                        file.clone()
                    } else if device.script.is_some() {
                        l.t("Bundled init script", "内置初始化脚本").to_owned()
                    } else if !device.dfp_flash.is_empty() {
                        format!(
                            "{} {}",
                            device.dfp_flash.len(),
                            l.t("DFP flash sequences", "个 DFP 烧录序列")
                        )
                    } else {
                        l.t("None (Standard SWD)", "无（标准 SWD）").to_owned()
                    };
                    kit::kv_pair(
                        ui,
                        l.t("Vendor / Family", "厂商 / 系列"),
                        format!("{} · {}", device.vendor, device.family),
                    );
                    kit::kv_pair(
                        ui,
                        l.t("Init / Flash Script", "初始化 / 烧录脚本"),
                        script_label,
                    );
                    kit::kv_pair(
                        ui,
                        l.t("Total Flash / RAM", "总 Flash / RAM"),
                        format!(
                            "{} / {}",
                            format_bytes(total_flash_bytes(device)),
                            format_bytes(total_ram_bytes(device))
                        ),
                    );
                    if let Some((en, zh)) = flags.guard_notice {
                        ui.add_space(4.);
                        egui::Frame::new()
                            .fill(ui.visuals().faint_bg_color)
                            .stroke(egui::Stroke::new(1_f32, colors.danger))
                            .corner_radius(egui::CornerRadius::same(kit::RADIUS_SM))
                            .inner_margin(egui::Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(l.t(en, zh))
                                            .small()
                                            .color(colors.danger),
                                    )
                                    .wrap(),
                                );
                            });
                    }
                });

                if device.script.is_some() || !device.dfp_flash.is_empty() {
                    let script_title = device.script_file.as_deref().map_or_else(
                        || {
                            l.t(
                                "Init / Flash Script (.hpscript)",
                                "初始化 / 烧录脚本 (.hpscript)",
                            )
                            .to_owned()
                        },
                        |path| format!("{} · {path}", l.t("Script", "脚本")),
                    );
                    kit::card(ui, &script_title, |ui| {
                        match device.script.as_ref() {
                            Some(Ok(source)) => {
                                ui.horizontal(|ui| {
                                    let lines = source.lines().count();
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{lines} {}",
                                            l.t("lines", "行")
                                        ))
                                        .small()
                                        .monospace()
                                        .color(ui.visuals().weak_text_color()),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            kit::copy_button(
                                                ui,
                                                "dfp-copy-script",
                                                l.t("Copy script", "复制脚本"),
                                                l.t("Copied", "已复制"),
                                                source,
                                            );
                                        },
                                    );
                                });
                                egui::ScrollArea::vertical()
                                    .id_salt(("dfp-script-src", *dev_idx))
                                    .max_height(220.)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        kit::code(ui, source);
                                    });
                            }
                            Some(Err(err)) => {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(err.as_ref())
                                            .small()
                                            .color(colors.danger),
                                    )
                                    .wrap(),
                                );
                            }
                            None => {}
                        }
                        if !device.dfp_flash.is_empty() {
                            for seq in &device.dfp_flash {
                                kit::kv_pair(
                                    ui,
                                    &format!("DFP Seq · {}", seq.name),
                                    format!(
                                        "{:#010x} · {}",
                                        seq.region.start,
                                        format_bytes(u64::from(seq.region.size))
                                    ),
                                );
                            }
                        }
                    });
                }

                kit::card(ui, l.t("Memory Regions", "内存区间"), |ui| {
                    if device.flash_regions.is_empty()
                        && device.ram_regions.is_empty()
                        && device.flash_aliases.is_empty()
                    {
                        ui.weak(l.t(
                            "No explicit memory regions declared.",
                            "未声明显式内存区间。",
                        ));
                    } else {
                        for (i, region) in device.flash_regions.iter().enumerate() {
                            kit::kv_pair(
                                ui,
                                &format!("FLASH_{i}"),
                                format!(
                                    "{:#010x} · {}",
                                    region.start,
                                    format_bytes(u64::from(region.size))
                                ),
                            );
                        }
                        for (i, (alias, backing)) in device.flash_aliases.iter().enumerate() {
                            kit::kv_pair(
                                ui,
                                &format!("ALIAS_{i} (S/NS)"),
                                format!(
                                    "{:#010x} → {backing:#010x} · {}",
                                    alias.start,
                                    format_bytes(u64::from(alias.size))
                                ),
                            );
                        }
                        for (i, region) in device.ram_regions.iter().enumerate() {
                            kit::kv_pair(
                                ui,
                                &format!("RAM_{i}"),
                                format!(
                                    "{:#010x} · {}",
                                    region.start,
                                    format_bytes(u64::from(region.size))
                                ),
                            );
                        }
                    }
                });

                kit::card(
                    ui,
                    l.t("Flash Algorithms (FLM)", "烧录算法 (FLM)"),
                    |ui| {
                        if device.banks.is_empty() {
                            ui.weak(l.t(
                                "No FLM algorithm bound (metadata-only / GDB debug).",
                                "未绑定 FLM 算法（仅元数据 / GDB 调试）。",
                            ));
                        } else {
                            for bank in &device.banks {
                                let lower = bank.name.to_ascii_lowercase();
                                let own = if lower.contains("non-secure")
                                    || lower.contains("nonsecure")
                                {
                                    " [NS]"
                                } else if lower.contains("secure") {
                                    " [Secure]"
                                } else {
                                    ""
                                };
                                let ram = bank.ram.map_or_else(String::new, |r| {
                                    format!(" · RAM {:#010x}", r.start)
                                });
                                let size = bank.size.map_or_else(
                                    || "auto".to_owned(),
                                    |s| format_bytes(u64::from(s)),
                                );
                                kit::kv_pair(
                                    ui,
                                    &format!("{}{own}", bank.name),
                                    format!("{:#010x} · {size}{ram}", bank.start),
                                );
                            }
                        }
                    },
                );
            }
        });

        if let Some(index) = use_target_idx {
            self.program_target.select_device(index);
            if let Err(err) = self.sync_target_selection(self.program_target.selection()) {
                self.error = Some(err);
            } else {
                self.page = Page::Programmer;
            }
        }
    }
}
