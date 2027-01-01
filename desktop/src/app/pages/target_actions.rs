// SPDX-License-Identifier: BSD-3-Clause

mod readback;
mod riscv;

use super::super::*;
use super::{programmer_map::FlashBankGeometry, zynq};
use crate::{
    app::async_ops::Operation,
    task_manager::{CancelToken, TaskKind},
};
use probex_proto::{ResetDelay, ResetKind, ResetRequest};
use probex_runtime::{RuntimeClient, TargetLink};
use readback::{cortex_readback, validate_readback_range};
use riscv::riscv_operation;

const READ_BATCH: u32 = 4096;
const AIRCR: u32 = 0xe000_ed0c;

#[derive(Default)]
pub(crate) struct TargetActions {
    address: String,
    length: String,
}

#[derive(PartialEq)]
pub(crate) struct ActionContext {
    probe: String,
    target: Option<Selection>,
    device: usize,
    bank: usize,
    sequence: Option<usize>,
    mode: ProgrammerMode,
    loader_generation: u64,
    base_address: String,
    script: String,
    alternate: Option<usize>,
    ap: u8,
    hpm_hart: u32,
    hpm_params: Option<[String; 5]>,
}

enum TargetAction {
    Identify,
    Reset,
    Erase(Option<Range>),
    Readback(Range, PathBuf),
}

pub(super) struct Work<'a> {
    pub(super) cancel: &'a CancelToken,
    pub(super) tx: &'a Sender<Message>,
    pub(super) task: u64,
    pub(super) language: Language,
}

impl Work<'_> {
    pub(super) fn report(&self, progress: programmer::Progress) {
        let _ = self.tx.send(Message::TaskProgress(self.task, progress));
    }
}

enum Backend {
    Cortex { form: Box<CortexForm>, clock: u32 },
    Riscv(RiscvBackend),
}

struct RiscvBackend {
    transport: TransportType,
    clock: u32,
    hart: u32,
    flash: RiscvFlash,
}

enum RiscvFlash {
    Xpi {
        board: String,
        parameters: Option<[String; 5]>,
        address: String,
    },
    Code(RiscvCodeFlash),
}

impl App {
    fn target_operation_ready(&self) -> bool {
        if self.program_mode == ProgrammerMode::Zynq {
            return self.zynq_ready();
        }
        !self.transfer_busy() && !self.pending && self.hardware.is_some()
    }

    pub(crate) fn action_context(&self) -> ActionContext {
        ActionContext {
            probe: self.selected.clone(),
            target: self.program_target.selection(),
            device: self.cortex.device,
            bank: self.cortex.bank,
            sequence: self.cortex.dfp_sequence,
            mode: self.program_mode,
            loader_generation: self.loader_generation,
            base_address: if self.program_mode == ProgrammerMode::Hpm {
                self.hpm_address.clone()
            } else {
                self.cortex.address.clone()
            },
            script: self.cortex.script_path.clone(),
            alternate: self.cortex.script_alternate,
            ap: self.cortex.ap,
            hpm_hart: self.hpm_hart,
            hpm_params: self.hpm_params.clone(),
        }
    }

    pub(crate) fn request_bank_erase(&mut self) {
        self.run_target_action(TargetAction::Erase(None));
    }

    pub(crate) fn set_target_action_range(&mut self, start: u32, size: u32) {
        self.target_actions.address = format!("{start:#010x}");
        self.target_actions.length = format!("{size:#x}");
    }

    pub(crate) fn current_action_range(&self) -> Option<Range> {
        self.action_range().ok()
    }

    pub(crate) fn target_quick_buttons(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let idle = self.target_operation_ready();
        let identify = if self.program_mode == ProgrammerMode::Zynq {
            l.t("Detect Flash", "探测 Flash")
        } else {
            l.t("Connect / Read ID", "连接并读 ID")
        };
        if ui.add_enabled(idle, egui::Button::new(identify)).clicked() {
            self.run_target_action(TargetAction::Identify);
        }
        if !self.program_mode.programming_only()
            && ui
                .add_enabled(idle, egui::Button::new(l.t("Reset & Run", "复位并运行")))
                .clicked()
        {
            self.request_target_reset();
        }
    }

    pub(crate) fn target_range_controls(
        &mut self,
        ui: &mut egui::Ui,
        image_span: Option<(u32, u32)>,
        bank: Option<&FlashBankGeometry>,
    ) {
        let l = self.prefs.language;
        let idle = self.target_operation_ready() && !self.loader_pending;
        let has_erase = self.has_programmer_backend();
        let ps = self.program_mode == ProgrammerMode::Zynq;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            ui.label(egui::RichText::new(l.t("Address", "地址")).small().weak());
            ui.add(
                kit::input(&mut self.target_actions.address, 102.)
                    .font(egui::TextStyle::Monospace)
                    .hint_text("0x"),
            );
            ui.label(egui::RichText::new(l.t("Bytes", "字节")).small().weak());
            ui.add(
                kit::input(&mut self.target_actions.length, 76.)
                    .font(egui::TextStyle::Monospace)
                    .hint_text("0x1000"),
            );
            if let Some((start, size)) = image_span {
                if ui
                    .small_button(l.t("= Image", "= 镜像"))
                    .on_hover_text(l.t(
                        "Fill address and length from the loaded image span",
                        "使用当前镜像的起止范围填充地址与字节数",
                    ))
                    .clicked()
                {
                    self.set_target_action_range(start, size);
                }
            }
            if let Some(bank) = bank {
                if ui
                    .small_button(l.t("= Bank", "= 整区"))
                    .on_hover_text(l.t(
                        "Fill address and length from the selected Flash bank",
                        "使用当前 Flash 分区范围填充地址与字节数",
                    ))
                    .clicked()
                {
                    self.set_target_action_range(bank.start, bank.size);
                }
            }
        });
        let range = self.current_action_range();
        let can_read = !ps || range.is_some_and(|r| zynq::range_allowed(r, bank, false));
        let can_erase =
            has_erase && (!ps || range.is_some_and(|r| zynq::range_allowed(r, bank, true)));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            if ui
                .add_enabled(
                    idle && can_read,
                    egui::Button::new(l.t("Readback…", "回读…")),
                )
                .clicked()
            {
                match self.action_range() {
                    Ok(range) => {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name("readback.bin")
                            .save_file()
                        {
                            self.run_target_action(TargetAction::Readback(range, path));
                        }
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            if ui
                .add_enabled(
                    idle && can_erase,
                    kit::soft_warning_button(ui, l.t("Erase sectors", "擦除扇区")),
                )
                .clicked()
            {
                match self.action_range() {
                    Ok(range) => self.run_target_action(TargetAction::Erase(Some(range))),
                    Err(error) => self.error = Some(error),
                }
            }
            if !ps
                && ui
                    .add_enabled(
                        idle && has_erase,
                        kit::soft_danger_button(ui, l.t("Erase chip / bank", "擦除整片或整区")),
                    )
                    .clicked()
            {
                self.request_bank_erase();
            }
        });
        if ps {
            ui.weak(if bank.is_some() {
                l.t("Erase immediately · Align address and length to the detected sector size.",
                    "点击即擦除，地址和长度须按探测到的扇区大小对齐。")
            } else {
                l.t("Flash geometry unconfirmed. 4 KiB is only the minimum alignment. Erase starts after the device checks capacity and alignment.",
                    "尚未确认 Flash 布局，4 KiB 仅为最小对齐单位。点击擦除后将核对实际容量和扇区对齐，通过后立即擦除。")
            });
        }
    }

    pub(crate) fn reset_target_action_range(&mut self) {
        use probex_targets::xpi;

        if self.program_mode == ProgrammerMode::Zynq {
            self.target_actions.address = format!("{:#010X}", probex_devices::zynq::BASE);
            self.target_actions.length.clear();
            return;
        }
        let base = if self.program_mode == ProgrammerMode::Hpm {
            number(&self.hpm_address)
                .ok()
                .and_then(|address| {
                    xpi::bank_for_range(&self.hpm_board, u64::from(address), 1).ok()
                })
                .map(|bank| bank.config.flash_base)
        } else if self.cortex.code_flash().is_some() {
            Some(RiscvCodeFlash::BASE)
        } else if let Some(region) = self.cortex.sequence_flash() {
            Some(region.region.start)
        } else {
            self.cortex
                .catalog
                .as_ref()
                .and_then(|catalog| catalog.devices.get(self.cortex.device))
                .and_then(|device| device.banks.get(self.cortex.bank))
                .map(|bank| bank.start)
        };
        self.target_actions.address = base.map_or_else(String::new, |base| format!("{base:#010x}"));
        self.target_actions.length = "0x1000".into();
    }

    fn action_range(&self) -> Result<Range, String> {
        Range::new(
            number(&self.target_actions.address)?,
            number(&self.target_actions.length)?,
        )
    }

    pub(crate) fn request_target_reset(&mut self) {
        self.run_target_action(TargetAction::Reset);
    }

    fn action_backend(&self) -> Result<Backend, String> {
        let hardware = self.hardware.as_ref().ok_or("Connect a probe first")?;
        let (link, rate, hart, flash) = if self.program_mode == ProgrammerMode::Hpm {
            (
                Link::Riscv(TransportType::Jtag4Wire),
                self.hpm_clock,
                self.hpm_hart,
                Some(RiscvFlash::Xpi {
                    board: self.hpm_board.clone(),
                    parameters: self.hpm_params.clone(),
                    address: self.hpm_address.clone(),
                }),
            )
        } else if let Some(profile) = self.cortex.code_flash() {
            let transport = if profile.transports().contains(&self.code_flash_transport) {
                self.code_flash_transport
            } else {
                profile.transports()[0]
            };
            (
                Link::Riscv(transport),
                self.code_flash_clock,
                0,
                Some(RiscvFlash::Code(profile)),
            )
        } else {
            let link = if self.cortex.jtag {
                Link::ArmJtag
            } else {
                Link::ArmSwd
            };
            (link, self.cortex.clock_hz, 0, None)
        };
        let clocks = link.clocks(&hardware.support);
        let clock = if self.program_mode == ProgrammerMode::Hpm {
            super::hpm::flash_clock(&self.hpm_board, rate, clocks)
        } else {
            link.selected_clock(rate, clocks)
        }
        .ok_or("No supported target clock for this debug interface")?;
        Ok(match (link, flash) {
            (Link::Riscv(transport), Some(flash)) => Backend::Riscv(RiscvBackend {
                transport,
                clock,
                hart,
                flash,
            }),
            _ => {
                let mut form = self.cortex.clone();
                form.clock_hz = clock;
                Backend::Cortex {
                    form: Box::new(form),
                    clock,
                }
            }
        })
    }

    pub(crate) fn identify_key(&self) -> egui::Id {
        if self.program_mode == ProgrammerMode::Zynq {
            return egui::Id::new((
                self.selected.as_str(),
                self.probe_selection_revision,
                self.async_ops.generation(),
                self.hardware.is_some(),
                self.program_target.label(),
                self.zynq.ps_clock,
                self.zynq.tck,
            ));
        }
        egui::Id::new((
            self.selected.as_str(),
            self.async_ops.generation(),
            self.hardware.is_some(),
            self.program_target.label(),
            self.program_mode == ProgrammerMode::Hpm,
            self.cortex.device,
            self.cortex.jtag,
            self.hpm_hart,
            self.hpm_clock,
            self.code_flash_clock,
            probex_runtime::kind_byte_of(self.code_flash_transport),
        ))
    }

    pub(crate) fn finish_identify(&mut self, key: egui::Id, result: Result<String, String>) {
        self.finish_identify_with_bank(key, result, None);
    }

    fn run_target_action(&mut self, action: TargetAction) {
        if self.program_mode == ProgrammerMode::Zynq {
            return self.start_zynq(match action {
                TargetAction::Identify => zynq::Action::Detect,
                TargetAction::Readback(range, path) => zynq::Action::Read(path, range),
                TargetAction::Erase(Some(range)) => zynq::Action::Erase(range),
                TargetAction::Erase(None) | TargetAction::Reset => return,
            });
        }
        if self.loader_pending
            && matches!(&action, TargetAction::Readback(..) | TargetAction::Erase(_))
        {
            let l = self.prefs.language;
            self.error = Some(
                l.t(
                    "Wait for the Flashloader to finish loading",
                    "等待 Flashloader 加载完成",
                )
                .to_owned(),
            );
            return;
        }
        if self.async_ops.in_flight(Operation::TargetAction) {
            return;
        }
        let is_identify = matches!(action, TargetAction::Identify);
        let key = self.identify_key();
        let backend = match self.action_backend() {
            Ok(backend) => backend,
            Err(error) => {
                if is_identify {
                    self.finish_identify(key, Err(error));
                } else {
                    self.error = Some(error);
                }
                return;
            }
        };
        let transfer = match &action {
            TargetAction::Erase(_) => Some(TransferKind::TargetErase),
            TargetAction::Readback(..) => Some(TransferKind::TargetReadback),
            _ => None,
        };
        let l = self.prefs.language;
        let label = match transfer {
            Some(TransferKind::TargetErase) => l.t("Erase target flash", "擦除目标 Flash"),
            Some(TransferKind::TargetReadback) => l.t("Read target flash", "回读目标 Flash"),
            _ => l.t("Target operation", "目标操作"),
        };
        let Some((task, cancel)) =
            self.begin_probe_task(TaskKind::TargetAction, label, transfer.is_some())
        else {
            return;
        };
        if is_identify {
            self.workbench.last_identify = None;
        }
        if let Some(kind) = transfer {
            self.transfer = Some(Transfer {
                task_id: Some(task),
                running: true,
                step: "Attach".into(),
                kind,
                ..Default::default()
            });
        }
        let probe = self.selected.clone();
        let owner = self.flash_scope();
        let runtime = self.jtag_runtime(&self.program_target, &cancel);
        let tx = self.tx.clone();
        self.run_async(
            Operation::TargetAction,
            move || {
                let work = Work {
                    cancel: &cancel,
                    tx: &tx,
                    task,
                    language: l,
                };
                work.cancel.check()?;
                match backend {
                    Backend::Cortex { form, clock } => {
                        cortex_operation(&runtime, &probe, &form, clock, action, &work)
                    }
                    Backend::Riscv(config) => {
                        riscv_operation(&runtime, &probe, config, action, &work, &owner)
                    }
                }
            },
            move |app, result| {
                if transfer.is_some() {
                    if let Ok(note) = &result {
                        if let Some(job) = &mut app.transfer {
                            job.events.push(note.clone());
                        }
                    }
                    app.complete_transfer(result.map(|_| ()));
                } else {
                    app.finish_task(
                        Some(task),
                        result.as_ref().map(|_| ()).map_err(Clone::clone),
                    );
                    if is_identify {
                        app.finish_identify(key, result);
                    } else {
                        match result {
                            Ok(note) => app.note = note,
                            Err(error) => app.error = Some(error),
                        }
                    }
                }
            },
        );
    }
}

fn cortex_operation(
    runtime: &RuntimeClient,
    probe: &str,
    form: &CortexForm,
    clock: u32,
    action: TargetAction,
    work: &Work<'_>,
) -> Result<String, String> {
    let l = work.language;
    form.check_jtag_supported()?;
    if let TargetAction::Erase(range) = action {
        return cortex_erase(runtime, probe, form, range, work)
            .map(|()| l.t("Erase complete.", "擦除完成。").into());
    }
    if let TargetAction::Readback(range, path) = action {
        let external = form
            .loader
            .as_ref()
            .is_some_and(|loader| loader.external_flash);
        let custom_bus = !form.swd_targets.trim().is_empty() || !form.jtag_ir.trim().is_empty();
        if external || custom_bus || form.trustzone_disabled || form.target_script()?.is_some() {
            return cortex_readback(runtime, probe, form, range, &path, work);
        }
        validate_readback_range(form, range)?;
        let link = if form.jtag {
            Link::ArmJtag
        } else {
            Link::ArmSwd
        };
        let memory_ap = form
            .loader
            .as_ref()
            .and_then(|loader| loader.fixed)
            .map_or(form.ap, |fixed| fixed.memory_ap);
        let session = runtime
            .open_target(
                probe,
                link.target_link(memory_ap, form.bypass_ir_bits, 0),
                clock,
            )
            .map_err(format_error)?;
        return session_readback(session, range, &path, work);
    }
    if matches!(action, TargetAction::Identify) {
        let mut client = runtime.clone();
        if form.jtag {
            let opened = client
                .attach_arm_jtag(probe, clock, form.bypass_ir_bits, false)
                .map_err(format_error)?;
            client.detach(opened.session, false).map_err(format_error)?;
            return Ok(format!("IDCODE {:#010X}", opened.idcode));
        }
        let opened = client
            .attach_arm_swd(probe, clock, false)
            .map_err(format_error)?;
        let release = client.detach(opened.session, false);
        if opened.ack != 1 {
            return Err(format!("SWD ACK {:#x}", opened.ack));
        }
        release.map_err(format_error)?;
        return Ok(format!("DPIDR {:#010X}", opened.dpidr));
    }
    if form
        .catalog
        .as_ref()
        .and_then(|catalog| catalog.devices.get(form.device))
        .is_some_and(|device| device.banks.iter().any(|bank| bank.is_psoc6()))
    {
        let wire = runtime.open_cortex_wire(probe).map_err(format_error)?;
        let mut arm = programmer::Arm::from_wire(wire, clock, form.link(), form.ap, Some(0));
        arm.reset_psoc6(false, std::time::Duration::from_secs(3))?;
        return Ok(l
            .t("PSoC 6 reset and running.", "PSoC 6 已复位并运行。")
            .into());
    }
    let link = if form.jtag {
        Link::ArmJtag
    } else {
        Link::ArmSwd
    };
    let session = runtime
        .open_target(
            probe,
            link.target_link(form.ap, form.bypass_ir_bits, 0),
            clock,
        )
        .map_err(format_error)?;
    session
        .write_register(AIRCR, &0x05fa_0004u32.to_le_bytes())
        .map_err(format_error)?;
    session.finish().map_err(format_error)?;
    Ok(l.t("Target reset requested.", "已发出目标复位请求。")
        .to_owned())
}

fn cortex_erase(
    runtime: &RuntimeClient,
    probe: &str,
    form: &CortexForm,
    range: Option<Range>,
    work: &Work<'_>,
) -> Result<(), String> {
    work.cancel.check()?;
    let settings = form.settings(probe.to_owned())?;
    let binding = form.selected_binding(&settings)?;
    let range = match (range, &binding.method) {
        (Some(range), _) => range,
        (None, CortexProgram::Sequence(flash)) => flash.region,
        (None, CortexProgram::Flm(loader, bank)) => {
            programmer::flm_geometry(loader, bank, &settings)?
        }
    };
    let bindings = [binding];
    let plan = programmer::batch::prepare(&bindings, &[], &[range], &settings)?;
    work.cancel.check()?;
    let wire = runtime.open_cortex_wire(probe).map_err(format_error)?;
    plan.program(wire, |event| work.report(event), || work.cancel.check())
}

fn session_readback(
    session: probex_runtime::TargetSession,
    range: Range,
    path: &Path,
    work: &Work<'_>,
) -> Result<String, String> {
    let file = stage_readback(path, range.size, work, |offset, size| {
        session
            .read_memory(range.start + offset, size)
            .map_err(format_error)
    })?;
    session.finish().map_err(format_error)?;
    save_readback(file, path, work)
}

fn stage_readback(
    path: &Path,
    length: u32,
    work: &Work<'_>,
    mut read: impl FnMut(u32, u32) -> Result<Vec<u8>, String>,
) -> Result<tempfile::NamedTempFile, String> {
    use std::io::{BufWriter, Write as _};

    work.cancel.check()?;
    let file = readback_file(path)?;
    let mut writer = BufWriter::new(file);
    let mut done = 0usize;
    work.report(programmer::Progress::Stage("Readback", 0, length as usize));
    for offset in (0..length).step_by(READ_BATCH as usize) {
        work.cancel.check()?;
        let size = (length - offset).min(READ_BATCH);
        let chunk = read(offset, size)?;
        if chunk.len() != size as usize {
            return Err(work
                .language
                .t("Short target readback", "目标回读数据不完整")
                .into());
        }
        writer.write_all(&chunk).map_err(format_error)?;
        done += chunk.len();
        work.report(programmer::Progress::TransferredBytes(chunk.len()));
        work.report(programmer::Progress::Stage(
            "Readback",
            done,
            length as usize,
        ));
    }
    writer
        .into_inner()
        .map_err(|err| format_error(err.into_error()))
}

pub(super) fn readback_file(path: &Path) -> Result<tempfile::NamedTempFile, String> {
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    tempfile::NamedTempFile::new_in(folder).map_err(format_error)
}

// Publish only after the loader, hooks and target session have all finished.
pub(super) fn save_readback(
    file: tempfile::NamedTempFile,
    path: &Path,
    work: &Work<'_>,
) -> Result<String, String> {
    work.cancel.check()?;
    file.persist(path).map_err(format_error)?;
    Ok(format!(
        "{} · {}",
        work.language.t("Saved readback", "已保存回读文件"),
        path.display()
    ))
}

#[cfg(test)]
mod tests;
