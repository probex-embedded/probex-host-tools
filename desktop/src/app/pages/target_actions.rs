// SPDX-License-Identifier: BSD-3-Clause

mod riscv;

use super::super::*;
use crate::{
    app::async_ops::Operation,
    task_manager::{CancelToken, TaskKind},
};
use probex_proto::{ResetDelay, ResetKind, ResetRequest};
use probex_runtime::{RuntimeClient, TargetLink};
use riscv::riscv_operation;

const READ_BATCH: u32 = 4096;
const AIRCR: u32 = 0xe000_ed0c;

#[derive(Default)]
pub(crate) struct TargetActions {
    address: String,
    length: String,
    confirm: Option<(ActionContext, TargetAction)>,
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

impl TargetActions {
    pub(crate) fn invalidate_confirmation(&mut self) {
        self.confirm = None;
    }

    pub(crate) fn has_confirmation(&self) -> bool {
        self.confirm.is_some()
    }
}

enum TargetAction {
    Identify,
    Reset,
    Erase(Option<Range>),
    Readback(Range, PathBuf),
}

struct Work<'a> {
    cancel: &'a CancelToken,
    tx: &'a Sender<Message>,
    task: u64,
    language: Language,
}

impl Work<'_> {
    fn report(&self, progress: programmer::Progress) {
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

    fn confirm_action(&mut self, action: TargetAction) {
        self.target_actions.confirm = Some((self.action_context(), action));
    }

    pub(crate) fn request_bank_erase(&mut self) {
        self.confirm_action(TargetAction::Erase(None));
    }

    pub(crate) fn set_target_action_range(&mut self, start: u32, size: u32) {
        self.target_actions.invalidate_confirmation();
        self.target_actions.address = format!("{start:#010x}");
        self.target_actions.length = format!("{size:#x}");
    }

    pub(crate) fn current_action_range(&self) -> Option<Range> {
        self.action_range().ok()
    }

    pub(crate) fn target_quick_buttons(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let idle = !self.transfer_busy() && !self.pending && self.hardware.is_some();
        if ui
            .add_enabled(
                idle,
                egui::Button::new(l.t("Connect / Read ID", "连接并读 ID")),
            )
            .clicked()
        {
            self.run_target_action(TargetAction::Identify);
        }
        if ui
            .add_enabled(idle, egui::Button::new(l.t("Reset & Run…", "复位并运行…")))
            .clicked()
        {
            self.request_target_reset();
        }
    }

    pub(crate) fn target_range_controls(
        &mut self,
        ui: &mut egui::Ui,
        image_span: Option<(u32, u32)>,
        bank_span: Option<(u32, u32)>,
    ) {
        let l = self.prefs.language;
        let idle = !self.transfer_busy() && !self.pending && self.hardware.is_some();
        let has_erase = self.program_mode == ProgrammerMode::Hpm
            || self.cortex.loader.is_some()
            || self.cortex.sequence_flash().is_some()
            || self.cortex.code_flash().is_some();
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
            if let Some((start, size)) = bank_span {
                if ui
                    .small_button(l.t("= Bank", "= 整区"))
                    .on_hover_text(l.t(
                        "Fill address and length from the selected Flash bank",
                        "使用当前 Flash 分区范围填充地址与字节数",
                    ))
                    .clicked()
                {
                    self.set_target_action_range(start, size);
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            if ui
                .add_enabled(idle, egui::Button::new(l.t("Readback…", "回读…")))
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
                    idle && has_erase,
                    kit::soft_warning_button(ui, l.t("Erase sectors…", "擦除扇区…")),
                )
                .clicked()
            {
                match self.action_range() {
                    Ok(range) => self.confirm_action(TargetAction::Erase(Some(range))),
                    Err(error) => self.error = Some(error),
                }
            }
            if ui
                .add_enabled(
                    idle && has_erase,
                    kit::soft_danger_button(ui, l.t("Erase chip / bank…", "擦除整片或整区…")),
                )
                .clicked()
            {
                self.request_bank_erase();
            }
        });
    }

    pub(crate) fn reset_target_action_range(&mut self) {
        use probex_targets::xpi;

        self.target_actions.invalidate_confirmation();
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

    pub(crate) fn reset_after_programming(&mut self) {
        self.run_target_action(TargetAction::Reset);
    }

    pub(crate) fn request_target_reset(&mut self) {
        self.confirm_action(TargetAction::Reset);
    }

    pub(crate) fn target_action_modal(&mut self, ctx: &egui::Context) {
        let Some((context, action)) = &self.target_actions.confirm else {
            return;
        };
        if *context != self.action_context() {
            self.target_actions.invalidate_confirmation();
            return;
        }
        let l = self.prefs.language;
        let mut run = false;
        let mut close = false;
        kit::window_modal(ctx, "target-action-confirmation").show(ctx, |ui| {
            ui.set_max_width(450.);
            ui.heading(match action {
                TargetAction::Reset => l.t("Reset and run the target?", "复位并运行目标？"),
                _ => l.t("Erase target flash?", "擦除目标 Flash？"),
            });
            ui.label(&context.probe);
            if let Some(target) = self.program_target.label() {
                ui.strong(target);
            }
            if let TargetAction::Erase(range) = action {
                if let Some(range) = range {
                    ui.monospace(format!("{:#X}..{:#X}", range.start, range.end()));
                    ui.label(l.t(
                        "All sectors overlapping this range will be erased.",
                        "与该范围重叠的整个扇区都会被擦除。",
                    ));
                } else {
                    ui.label(l.t(
                        "The selected flash chip or bank will be erased.",
                        "所选 Flash 芯片或区域将被整体擦除。",
                    ));
                }
            }
            ui.horizontal(|ui| {
                run = ui
                    .add(kit::danger_button(ui, l.t("Confirm", "确认")))
                    .clicked();
                close = ui.button(l.t("Cancel", "取消")).clicked();
            });
        });
        if run || close || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            if let Some((context, action)) = self.target_actions.confirm.take() {
                if run && context == self.action_context() {
                    self.run_target_action(action);
                }
            }
        }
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
        let clock = link
            .selected_clock(rate, link.clocks(&hardware.support))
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

    fn run_target_action(&mut self, action: TargetAction) {
        if self.async_ops.in_flight(Operation::TargetAction) {
            return;
        }
        let backend = match self.action_backend() {
            Ok(backend) => backend,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let is_identify = matches!(action, TargetAction::Identify);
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
        let runtime = self.runtime.clone();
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
                        riscv_operation(&runtime, &probe, config, action, &work)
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
                    match result {
                        Ok(note) => {
                            if is_identify {
                                app.workbench.last_identify = Some(note.clone());
                            }
                            app.note = note;
                        }
                        Err(error) => app.error = Some(error),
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
        if external || custom_bus || form.target_script()?.is_some() {
            return cortex_readback(runtime, probe, form, range, &path, work);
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
        let known = form
            .sequence_flash()
            .map(|region| region.region)
            .or_else(|| form.loader.as_ref().map(|loader| loader.flash));
        if !range.start.is_multiple_of(4)
            || !range.size.is_multiple_of(4)
            || !known.is_some_and(|flash| flash.contains(range))
        {
            let _ = session.finish();
            return Err(
                "Readback must be word-aligned and within the selected flash region".into(),
            );
        }
        let message = readback_to_file(&path, range.size, work, |offset, size| {
            session
                .read_memory(range.start + offset, size)
                .map_err(format_error)
        })?;
        session.finish().map_err(format_error)?;
        return Ok(message);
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
    let message = match action {
        TargetAction::Reset => {
            session
                .write_register(AIRCR, &0x05fa_0004u32.to_le_bytes())
                .map_err(format_error)?;
            l.t("Target reset requested.", "已发出目标复位请求。")
                .to_owned()
        }
        _ => unreachable!(),
    };
    session.finish().map_err(format_error)?;
    Ok(message)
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
    let memory_ap = form
        .loader
        .as_ref()
        .and_then(|loader| loader.fixed)
        .map(|fixed| fixed.memory_ap);
    let wire = runtime.open_cortex_wire(probe).map_err(format_error)?;
    work.cancel.check()?;
    let mut arm = programmer::Arm::from_wire(
        wire,
        settings.clock_hz,
        settings.link,
        settings.ap,
        memory_ap,
    );
    arm.set_cancel_check(|| work.cancel.check());
    arm.set_dfp_inputs(settings.dfp_inputs.clone());
    let script = settings.script.as_ref();
    let mut globals = None;
    let mut report = |event| work.report(event);
    let result = (|| {
        if let Some(flash) = form.sequence_flash() {
            let sectors = programmer::dfp_flash::plan(
                flash,
                &[],
                &[range.unwrap_or(flash.region)],
                &settings,
            )?;
            arm.attach(script, &mut globals, &mut report)?;
            programmer::dfp_flash::program_attached(
                &mut arm,
                flash,
                &[],
                &sectors,
                &settings,
                &mut globals,
                &mut report,
            )
        } else {
            let loader = form
                .loader
                .as_ref()
                .ok_or("Select a Flashloader to erase the target")?;
            let bank = form
                .catalog
                .as_ref()
                .and_then(|catalog| catalog.devices.get(form.device))
                .and_then(|device| device.banks.get(form.bank))
                .ok_or("Select a Flash bank")?;
            let range =
                range.map_or_else(|| programmer::flm_geometry(loader, bank, &settings), Ok)?;
            let plan = programmer::plan(loader, bank, &[], &[range], &settings)?;
            let dpidr = arm.attach(script, &mut globals, &mut report)?;
            arm.program_attached_flm(
                loader,
                &plan,
                &[],
                &settings,
                dpidr,
                programmer::FlashHooks {
                    script,
                    globals: &mut globals,
                    report: &mut report,
                },
            )
        }
    })();
    arm.disconnect(script, &mut globals, &mut report, result)
}

fn cortex_readback(
    runtime: &RuntimeClient,
    probe: &str,
    form: &CortexForm,
    range: Range,
    path: &Path,
    work: &Work<'_>,
) -> Result<String, String> {
    work.cancel.check()?;
    let settings = form.settings(probe.to_owned())?;
    let bank = form
        .catalog
        .as_ref()
        .and_then(|catalog| catalog.devices.get(form.device))
        .and_then(|device| device.banks.get(form.bank));
    let known = if let Some(region) = form.sequence_flash() {
        Some(region.region)
    } else if let (Some(loader), Some(bank)) = (form.loader.as_ref(), bank) {
        Some(programmer::flm_geometry(loader, bank, &settings)?)
    } else {
        form.loader.as_ref().map(|loader| loader.flash)
    };
    if !range.start.is_multiple_of(4)
        || !range.size.is_multiple_of(4)
        || !known.is_some_and(|flash| flash.contains(range))
    {
        return Err("Readback must be word-aligned and within the selected flash region".into());
    }
    let memory_ap = form
        .loader
        .as_ref()
        .and_then(|loader| loader.fixed)
        .map(|fixed| fixed.memory_ap);
    let wire = runtime.open_cortex_wire(probe).map_err(format_error)?;
    work.cancel.check()?;
    let mut arm = programmer::Arm::from_wire(
        wire,
        settings.clock_hz,
        settings.link,
        settings.ap,
        memory_ap,
    );
    arm.set_cancel_check(|| work.cancel.check());
    arm.set_dfp_inputs(settings.dfp_inputs.clone());
    let script = settings.script.as_ref();
    let mut globals = None;
    let mut report = |event| work.report(event);
    let mut note = None;
    let result = (|| {
        let dpidr = arm.attach(script, &mut globals, &mut report)?;
        if let Some(loader) = form.loader.as_ref().filter(|loader| loader.external_flash) {
            let bank = bank.ok_or("Select a Flash bank")?;
            arm.read_attached_flm(
                loader,
                bank,
                &settings,
                dpidr,
                programmer::FlashHooks {
                    script,
                    globals: &mut globals,
                    report: &mut report,
                },
                |read| {
                    let message = readback_to_file(path, range.size, work, |offset, size| {
                        read(range.start + offset, size as usize)
                    })?;
                    note = Some(message);
                    Ok(())
                },
            )
        } else {
            arm.read_with_flash_hooks(script, &mut globals, &mut report, |arm| {
                let message = readback_to_file(path, range.size, work, |offset, size| {
                    arm.read_bytes(range.start + offset, size as usize)
                })?;
                note = Some(message);
                Ok(())
            })
        }
    })();
    arm.disconnect(script, &mut globals, &mut report, result)?;
    Ok(note.unwrap_or_default())
}

fn readback_to_file(
    path: &Path,
    length: u32,
    work: &Work<'_>,
    mut read: impl FnMut(u32, u32) -> Result<Vec<u8>, String>,
) -> Result<String, String> {
    use std::io::{BufWriter, Write as _};

    work.cancel.check()?;
    let folder = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let file = tempfile::NamedTempFile::new_in(folder).map_err(format_error)?;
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
    let file = writer
        .into_inner()
        .map_err(|err| format_error(err.into_error()))?;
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
