// SPDX-License-Identifier: BSD-3-Clause

use super::super::super::*;
use super::super::inspector_backend::Inspect;
use crate::fault_decode::{decode_cortex_m, decode_riscv, format_report};
pub(in super::super) use crate::fault_decode::{
    CortexMFaults, FaultArch, FaultSnapshot, RiscvFaults, CORTEX_SCB_FAULT_BASE,
    CORTEX_SCB_FAULT_BYTES,
};

#[derive(Default)]
pub(super) struct FaultState {
    pub arch: FaultArch,
    pub cfsr: String,
    pub hfsr: String,
    pub dfsr: String,
    pub mmfar: String,
    pub bfar: String,
    pub afsr: String,
    pub rv64: bool,
    pub mcause: String,
    pub mepc: String,
    pub mtval: String,
    pub mstatus: String,
    pub dcsr: String,
    pub last_live: Option<FaultSnapshot>,
}

impl FaultState {
    pub(super) fn apply_live(&mut self, snapshot: FaultSnapshot) {
        self.last_live = Some(snapshot);
        match snapshot {
            FaultSnapshot::CortexM(regs) => {
                self.arch = FaultArch::CortexM;
                self.cfsr = format!("{:#010X}", regs.cfsr);
                self.hfsr = format!("{:#010X}", regs.hfsr);
                self.dfsr = format!("{:#010X}", regs.dfsr);
                self.mmfar = format!("{:#010X}", regs.mmfar);
                self.bfar = format!("{:#010X}", regs.bfar);
                self.afsr = format!("{:#010X}", regs.afsr);
            }
            FaultSnapshot::Riscv(regs) => {
                self.arch = FaultArch::Riscv;
                self.rv64 = regs.xlen == 64;
                let fmt = |v: u64| {
                    if regs.xlen == 64 {
                        format!("{v:#018X}")
                    } else {
                        format!("{:#010X}", v as u32)
                    }
                };
                self.mcause = fmt(regs.mcause);
                self.mepc = fmt(regs.mepc);
                self.mtval = fmt(regs.mtval);
                self.mstatus = fmt(regs.mstatus);
                self.dcsr = format!("{:#010X}", regs.dcsr as u32);
            }
        }
    }

    pub(super) fn clear_live(&mut self) {
        self.last_live = None;
    }

    fn parse_u32(raw: &str) -> Result<u32, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(0);
        }
        let digits = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"))
            .unwrap_or(trimmed)
            .replace('_', "");
        u32::from_str_radix(&digits, 16).map_err(|_| format!("Invalid hex value: {trimmed}"))
    }

    fn parse_u64(raw: &str) -> Result<u64, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(0);
        }
        let digits = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"))
            .unwrap_or(trimmed)
            .replace('_', "");
        u64::from_str_radix(&digits, 16).map_err(|_| format!("Invalid hex value: {trimmed}"))
    }

    fn current_cortex(&self) -> Result<CortexMFaults, String> {
        Ok(CortexMFaults {
            cfsr: Self::parse_u32(&self.cfsr)?,
            hfsr: Self::parse_u32(&self.hfsr)?,
            dfsr: Self::parse_u32(&self.dfsr)?,
            mmfar: Self::parse_u32(&self.mmfar)?,
            bfar: Self::parse_u32(&self.bfar)?,
            afsr: Self::parse_u32(&self.afsr)?,
        })
    }

    fn current_riscv(&self) -> Result<RiscvFaults, String> {
        Ok(RiscvFaults {
            xlen: if self.rv64 { 64 } else { 32 },
            mcause: Self::parse_u64(&self.mcause)?,
            mepc: Self::parse_u64(&self.mepc)?,
            mtval: Self::parse_u64(&self.mtval)?,
            mstatus: Self::parse_u64(&self.mstatus)?,
            dcsr: Self::parse_u64(&self.dcsr)?,
        })
    }
}

impl App {
    fn target_fault_arch(&self) -> Option<FaultArch> {
        let links = self.gdb_links();
        let link = self
            .gdb_link
            .filter(|link| links.contains(link))
            .or_else(|| links.into_iter().next())?;
        Some(if link.is_arm() {
            FaultArch::CortexM
        } else {
            FaultArch::Riscv
        })
    }

    pub(super) fn faults_panel(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let detected_arch = self.target_fault_arch();
        if let Some(arch) = detected_arch {
            self.inspector.faults.arch = arch;
        }
        let idle = self.inspector_idle();
        let live_link = self.gdb_link;
        let mut request = None;
        let palette = kit::SemanticPalette::from_visuals(ui.visuals());

        kit::card(
            ui,
            l.t("Core fault readout", "内核故障读取与离线解码"),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    if let Some(target_arch) = detected_arch {
                        let label = match target_arch {
                            FaultArch::CortexM => "Arm Cortex-M (SCB)",
                            FaultArch::Riscv => "RISC-V (CSR)",
                        };
                        kit::badge(ui, label, palette.primary);
                    } else {
                        kit::segmented(
                            ui,
                            &mut self.inspector.faults.arch,
                            &[
                                (FaultArch::CortexM, "Arm Cortex-M (SCB)"),
                                (FaultArch::Riscv, "RISC-V (CSR)"),
                            ],
                        );
                    }
                    if self.inspector.faults.arch == FaultArch::Riscv {
                        ui.checkbox(&mut self.inspector.faults.rv64, "RV64");
                    }
                    let can_read = idle
                        && match self.inspector.faults.arch {
                            FaultArch::CortexM => live_link.is_some_and(|link| link.is_arm()),
                            FaultArch::Riscv => live_link.is_some_and(|link| !link.is_arm()),
                        };
                    if kit::primary_enabled(
                        ui,
                        can_read,
                        l.t("Read fault registers", "读取故障寄存器"),
                    )
                    .clicked()
                    {
                        request = Some(match self.inspector.faults.arch {
                            FaultArch::CortexM => Inspect::CortexMFaults,
                            FaultArch::Riscv => Inspect::RiscvFaults,
                        });
                    }
                });
                if detected_arch.is_none() {
                    let note = if self.gdb_target.target().is_some() {
                        l.t(
                            "Current target has no supported live fault profile; offline decoding mode is active.",
                            "当前目标暂无受支持的在线故障读取档案，已切换为离线解码模式。",
                        )
                    } else {
                        l.t(
                            "No target selected — choose an architecture for offline hex decoding.",
                            "未选择目标芯片，可手动切换架构进行离线十六进制解码。",
                        )
                    };
                    ui.weak(note);
                }
                ui.weak(match self.inspector.faults.arch {
                FaultArch::CortexM => l.t(
                    "Reads SCB CFSR..AFSR (0xE000ED28..0xE000ED3F) non-intrusively via MEM-AP, or paste hex values below for offline decoding.",
                    "通过 MEM-AP 无侵入读取 SCB CFSR..AFSR（0xE000ED28..0xE000ED3F）；也可直接在下方粘贴十六进制值离线解码。",
                ),
                FaultArch::Riscv => l.t(
                    "Reads mcause, mepc, mtval, mstatus and dcsr (requires the hart to be halted), or paste hex values below for offline decoding.",
                    "读取 mcause、mepc、mtval、mstatus 与 dcsr（需要目标核处于停机状态）；也可直接在下方粘贴十六进制值离线解码。",
                ),
            });

                let height = ui.spacing().interact_size.y;
                let gap = ui.spacing().item_spacing.x;
                let input_w = 152_f32.min(ui.available_width());
                let cols =
                    (((ui.available_width() + gap) / (input_w + gap)).floor() as usize).max(1);
                match self.inspector.faults.arch {
                    FaultArch::CortexM => {
                        let mut fields = [
                            ("CFSR", &mut self.inspector.faults.cfsr, "0x00008200"),
                            ("HFSR", &mut self.inspector.faults.hfsr, "0x40000000"),
                            ("DFSR", &mut self.inspector.faults.dfsr, "0x00000000"),
                            ("MMFAR", &mut self.inspector.faults.mmfar, "0x00000000"),
                            ("BFAR", &mut self.inspector.faults.bfar, "0x00000000"),
                            ("AFSR", &mut self.inspector.faults.afsr, "0x00000000"),
                        ];
                        for chunk in fields.chunks_mut(cols) {
                            ui.horizontal(|ui| {
                                for (label, value, hint) in chunk {
                                    ui.vertical(|ui| {
                                        kit::caption(ui, label);
                                        ui.add_sized(
                                            [input_w, height],
                                            kit::input(value, f32::INFINITY).hint_text(*hint),
                                        );
                                    });
                                }
                            });
                        }
                    }
                    FaultArch::Riscv => {
                        let mut fields = [
                            ("mcause", &mut self.inspector.faults.mcause, "0x00000005"),
                            ("mepc", &mut self.inspector.faults.mepc, "0x80000000"),
                            ("mtval", &mut self.inspector.faults.mtval, "0x00000000"),
                            ("mstatus", &mut self.inspector.faults.mstatus, "0x00001880"),
                            ("dcsr", &mut self.inspector.faults.dcsr, "0x400000C3"),
                        ];
                        for chunk in fields.chunks_mut(cols) {
                            ui.horizontal(|ui| {
                                for (label, value, hint) in chunk {
                                    ui.vertical(|ui| {
                                        kit::caption(ui, label);
                                        ui.add_sized(
                                            [input_w, height],
                                            kit::input(value, f32::INFINITY).hint_text(*hint),
                                        );
                                    });
                                }
                            });
                        }
                    }
                }
            },
        );

        let decoded = match self.inspector.faults.arch {
            FaultArch::CortexM => self
                .inspector
                .faults
                .current_cortex()
                .map(|regs| decode_cortex_m(regs, l)),
            FaultArch::Riscv => self
                .inspector
                .faults
                .current_riscv()
                .map(|regs| decode_riscv(regs, l)),
        };

        kit::card(
            ui,
            l.t("Decoded diagnosis", "异常解码结果"),
            |ui| match decoded {
                Err(error) => {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                Ok(findings) => {
                    let report = format_report(self.inspector.faults.arch, &findings, l);
                    ui.horizontal_wrapped(|ui| {
                        kit::copy_button(
                            ui,
                            "fault-summary-copy",
                            l.t("Copy summary", "复制诊断摘要"),
                            crate::app::i18n::copied(l),
                            &report,
                        );
                    });
                    if findings.is_empty() {
                        ui.weak(l.t(
                            "No active fault bits detected in the entered registers.",
                            "当前寄存器值中未检测到置位的故障标志。",
                        ));
                    } else {
                        let palette = kit::SemanticPalette::from_visuals(ui.visuals());
                        for finding in &findings {
                            let color = if finding.critical {
                                palette.danger
                            } else {
                                palette.warning
                            };
                            ui.separator();
                            ui.horizontal_wrapped(|ui| {
                                kit::status(
                                    ui,
                                    &format!("{} · {}", finding.register, finding.code),
                                    color,
                                );
                            });
                            ui.add(egui::Label::new(&finding.summary).wrap());
                            if !finding.hint.is_empty() {
                                ui.add(
                                    egui::Label::new(egui::RichText::new(&finding.hint).weak())
                                        .wrap(),
                                );
                            }
                        }
                    }
                }
            },
        );

        if let Some(inspect) = request {
            self.inspect_request(inspect);
        }
    }
}
