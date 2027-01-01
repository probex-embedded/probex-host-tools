// SPDX-License-Identifier: BSD-3-Clause

use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use eframe::egui;

use super::prefs::{copied, Language};
use crate::{task_manager::ProbeTaskManager, ui_kit as kit};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TransferKind {
    #[default]
    Programmer,
    TargetDetect,
    TargetErase,
    TargetReadback,
    TargetVerify,
    SpiNor,
    Fpga,
}

#[derive(Default)]
pub struct Transfer {
    pub staged_image: Option<tempfile::NamedTempFile>,
    pub task_id: Option<u64>,
    pub running: bool,
    pub step: String,
    pub started: Option<Instant>,
    pub elapsed: Option<Duration>,
    pub bytes: Option<usize>,
    pub done: usize,
    pub total: usize,
    /// Last data-phase sample in the current segment; cleanup has no byte counter.
    pub last_flash_work: Option<(&'static str, usize, usize)>,
    pub events: Vec<String>,
    pub outcome: Option<Result<(), String>>,
    pub kind: TransferKind,
    pub fpga_confirmation: Option<([String; 3], mpsc::Sender<()>)>,
}

impl Transfer {
    pub fn new(kind: TransferKind, task_id: u64, step: impl Into<String>) -> Self {
        Self {
            task_id: Some(task_id),
            running: true,
            step: step.into(),
            started: Some(Instant::now()),
            kind,
            ..Default::default()
        }
    }

    pub fn is_fpga(&self) -> bool {
        self.kind == TransferKind::Fpga
    }

    pub fn is_target_action(&self) -> bool {
        matches!(
            self.kind,
            TransferKind::TargetDetect
                | TransferKind::TargetErase
                | TransferKind::TargetReadback
                | TransferKind::TargetVerify
        )
    }

    fn set_stage(&mut self, label: &'static str, done: usize, total: usize) {
        match label {
            "Compare" | "Erase" | "Program" | "Verify" if total != 0 => {
                self.last_flash_work = Some((label, done, total));
            }
            "Cleanup" => {}
            _ => self.last_flash_work = None,
        }
        self.step.clear();
        self.step.push_str(label);
        // The backend sends (0, image.len()) for Cleanup. It is a phase marker,
        // not a count of either restored RAM or programmed Flash.
        (self.done, self.total) = if label == "Cleanup" {
            (0, 0)
        } else {
            (done, total)
        };
    }

    pub fn apply_progress(&mut self, event: probex_core::util::Progress) {
        use probex_core::util::Progress;
        match event {
            Progress::Stage(label, done, total) => {
                self.set_stage(label, done, total);
            }
            Progress::TransferredBytes(bytes) => {
                self.bytes = Some(self.bytes.unwrap_or(0) + bytes);
            }
            Progress::Message(message) => {
                self.events.push(message);
            }
            Progress::Query(_) => {}
        }
    }

    pub fn finish(&mut self, outcome: Result<(), String>) {
        self.running = false;
        self.fpga_confirmation = None;
        self.elapsed = self.started.map(|started| started.elapsed());
        self.outcome = Some(outcome);
    }

    pub fn step_label(&self, l: Language) -> &str {
        self.label_for(&self.step, l)
    }

    fn label_for<'a>(&self, step: &'a str, l: Language) -> &'a str {
        match step {
            "Attach" => l.t("Connect and initialize", "连接与初始化"),
            "Prepare" if self.is_fpga() => l.t("Check the image", "检查镜像"),
            "Prepare" => l.t("Prepare sectors", "准备扇区"),
            "LoaderSetup" => l.t("Set up Flash loader", "初始化 Flash 加载器"),
            "Execute" => l.t("Execute Flash operation", "执行 Flash 操作"),
            "Compare" => l.t("Compare Flash contents", "比较 Flash 内容"),
            "Cleanup" => l.t("Restore target RAM and registers", "恢复目标 RAM 和寄存器"),
            "FlashDone" => l.t("End of Flash segment", "当前 Flash 段处理结束"),
            "Confirm" => l.t("Review the Flash write", "确认 Flash 写入"),
            "Detect" => l.t("Identify JTAG chain", "识别 JTAG 链"),
            "Load JTAG bridge" => l.t("Load JTAG bridge", "加载 JTAG 桥接镜像"),
            "Replay Flash SVF" => l.t("Replay Flash SVF", "回放 Flash SVF"),
            "Erase" => l.t("Erase", "擦除"),
            "Readback" => l.t("Readback", "回读"),
            "Program" => l.t("Program", "烧录"),
            "Verify" => l.t("Verify", "校验"),
            _ => step,
        }
    }

    fn cleanup_work_text(&self, l: Language) -> Option<String> {
        if self.step != "Cleanup" {
            return None;
        }
        let (stage, done, total) = self.last_flash_work?;
        Some(format!(
            "{}: {} {done}/{total} ({:.0}%)",
            l.t("Last reported progress", "上一阶段已报告进度"),
            self.label_for(stage, l),
            100.0 * done as f64 / total as f64,
        ))
    }

    pub fn report(&self, l: Language, outcome: &Result<(), String>) -> String {
        let result = match outcome {
            Ok(()) => l.t("Operation complete.", "操作完成。"),
            Err(error) => error.as_str(),
        };
        format!(
            "{} · {result}\n{} · {}{}\n\n{}",
            l.t("Result", "结果"),
            l.t("Last stage", "最后阶段"),
            self.step_label(l),
            self.cleanup_work_text(l)
                .map(|s| format!("\n{s}"))
                .unwrap_or_default(),
            self.events.join("\n"),
        )
    }
}

pub struct ModalOutcome {
    pub close: bool,
    pub cancel_task: Option<u64>,
}

pub fn draw_transfer_modal(
    ctx: &egui::Context,
    l: Language,
    job: &mut Transfer,
    tasks: &ProbeTaskManager,
    mut extra_actions: impl FnMut(&mut egui::Ui, &Result<(), String>, TransferKind, &mut bool),
) -> ModalOutcome {
    let mut close = false;
    let mut confirmation = None;
    let mut cancel = None;
    let screen = ctx.screen_rect();
    let modal = kit::window_modal(ctx, "flash-progress").show(ctx, |ui| {
        ui.set_width((screen.width() - 36.).clamp(0., 460.));
        ui.heading(match job.kind {
            TransferKind::TargetDetect => l.t("Detect Flash", "探测 Flash"),
            TransferKind::TargetErase => l.t("Erase target flash", "擦除目标 Flash"),
            TransferKind::TargetReadback => l.t("Read target flash", "回读目标 Flash"),
            TransferKind::TargetVerify => l.t("Verify target flash", "校验目标 Flash"),
            TransferKind::Fpga => l.t("FPGA operation", "FPGA 操作"),
            TransferKind::SpiNor => l.t("SPI NOR operation", "SPI NOR 操作"),
            TransferKind::Programmer => l.t("Flash Program & Verify", "Flash 烧录与校验"),
        });
        ui.label(job.step_label(l));
        if let Some(last) = job.cleanup_work_text(l) {
            ui.weak(last);
        }
        let started = job.started.get_or_insert_with(Instant::now);
        let elapsed = job
            .elapsed
            .unwrap_or_else(|| started.elapsed())
            .as_secs_f64();
        ui.horizontal(|ui| {
            ui.weak(format!("{} {elapsed:.1} s", l.t("Elapsed", "耗时")));
            if let Some(bytes) = job.bytes.filter(|_| elapsed > 0.05) {
                ui.weak(format!("{:.1} KiB/s", bytes as f64 / (1024. * elapsed)));
            }
            if job.running && job.fpga_confirmation.is_none() {
                if let Some(id) = job.task_id {
                    let requested = tasks.cancel_requested(id);
                    let label = if requested {
                        l.t("Stopping…", "正在中止…")
                    } else {
                        l.t("Cancel", "取消")
                    };
                    if ui
                        .add_enabled(!requested, egui::Button::new(label))
                        .clicked()
                    {
                        cancel = Some(id);
                    }
                }
            }
        });
        if job.total != 0 {
            ui.add(
                egui::ProgressBar::new(job.done as f32 / job.total as f32)
                    .animate(job.running)
                    .show_percentage(),
            );
        } else if job.running && job.fpga_confirmation.is_none() {
            ui.spinner();
        }
        egui::ScrollArea::vertical()
            .max_height((screen.height() * 0.42).min(165.))
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for entry in &job.events {
                    ui.monospace(entry);
                }
            });
        if let Some((details, _)) = &job.fpga_confirmation {
            for line in details {
                ui.label(line);
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(kit::primary(ui, l.t("Program & Verify", "烧录并校验")))
                    .clicked()
                {
                    confirmation = Some(true);
                }
                if ui.button(l.t("Cancel", "取消")).clicked()
                    || ctx.input(|input| input.key_pressed(egui::Key::Escape))
                {
                    confirmation = Some(false);
                }
            });
        }
        if let Some(outcome) = &job.outcome {
            match outcome {
                Ok(()) => {
                    ui.label(if job.kind != TransferKind::Programmer {
                        l.t("Operation complete.", "操作完成。")
                    } else {
                        l.t("Programming and verification complete.", "烧录与校验完成。")
                    });
                }
                Err(error) => {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            }
            ui.horizontal_wrapped(|ui| {
                kit::copy_button(
                    ui,
                    "transfer-report",
                    l.t("Copy log", "复制日志"),
                    copied(l),
                    &job.report(l, outcome),
                );
                extra_actions(ui, outcome, job.kind, &mut close);
                close |= ui.button(l.t("Close", "关闭")).clicked();
            });
        }
    });
    if !job.running && job.outcome.is_some() && modal.is_top_modal && !modal.any_popup_open {
        close |= ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    }
    if confirmation == Some(false) {
        cancel = job.task_id;
    }
    if let Some(confirmed) = confirmation {
        if let Some((details, approve)) = job.fpga_confirmation.take() {
            if confirmed {
                job.events.extend(details);
                let _ = approve.send(());
            }
        }
    }
    ModalOutcome {
        close,
        cancel_task: cancel,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fpga_result_includes_the_operation_and_verification_log() {
        let events = [
            "Direct SPI boot NOR · iCEBreaker · iCE40UP5K",
            "ProbeX OB · PXOB-12345678 · Requested clock 1000000 Hz",
            "Image · blink.bin",
            "W25Q128JV [0x00000000, 0x0001a000) · Readback",
        ];
        let transfer = Transfer {
            step: "Verify".into(),
            events: events.iter().map(|entry| (*entry).into()).collect(),
            kind: TransferKind::Fpga,
            ..Default::default()
        };
        let report = transfer.report(Language::English, &Ok(()));
        assert_eq!(
            report,
            format!(
                "Result · Operation complete.\nLast stage · Verify\n\n{}",
                events.join("\n")
            )
        );
        assert!(transfer
            .report(Language::Chinese, &Ok(()))
            .starts_with("结果 · 操作完成。\n最后阶段 · 校验\n"));
        let failure = transfer.report(Language::English, &Err("Flash verify mismatch".into()));
        assert!(failure.contains("Flash verify mismatch"));
        assert!(failure.contains("W25Q128JV"));
    }
}
