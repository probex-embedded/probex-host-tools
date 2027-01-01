// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;
use crate::task_manager::{CancelToken, TaskKind};
use probex_cortex::development_boards::Board;
use probex_runtime::RuntimeClient;

struct CortexConfig {
    form: CortexForm,
    device: usize,
    bank: Option<usize>,
    board: Option<&'static Board>,
    choice: Option<GdbFlashChoice>,
    choices: Vec<GdbFlashChoice>,
    flash_enabled: bool,
    journal: String,
}

impl CortexConfig {
    fn target(
        &self,
        probe: &str,
        clock_hz: u32,
        script: Option<&Script>,
    ) -> Result<probex_gdbserver::cortex_gdb::Target, String> {
        let catalog = self
            .form
            .catalog
            .as_deref()
            .ok_or("Missing Cortex-M catalog")?;
        let device = catalog
            .devices
            .get(self.device)
            .ok_or("Missing Cortex-M target")?;
        let bank = self.bank;
        let target_script = match script {
            Some(script) => Some(script.clone()),
            None => device.default_script()?,
        };
        let choices = &self.choices;
        let needs_sequence = target_script.as_ref().is_some_and(|script| {
            script.has("DfpFlashEraseSetup") || script.has("DfpFlashProgramSetup")
        });
        let automatic = || {
            if needs_sequence {
                choices
                    .iter()
                    .copied()
                    .find(|choice| matches!(choice, GdbFlashChoice::Sequence(_)))
            } else {
                choices.first().copied()
            }
        };
        let choice = self
            .choice
            .filter(|choice| choices.contains(choice))
            .or_else(automatic);
        let mut memory_ap = device
            .banks
            .get(bank.unwrap_or(0))
            .filter(|bank| bank.is_psoc6())
            .and_then(|bank| catalog.loader(bank).ok())
            .and_then(|loader| loader.fixed.map(|fixed| fixed.memory_ap));
        let mut protected = device.flash_regions.clone();
        let renesas_dual = match choice.filter(|_| self.flash_enabled) {
            Some(GdbFlashChoice::Flm(index)) => device.banks[index].renesas_faci_dual(),
            _ => None,
        };
        if renesas_dual.is_some() {
            protected.retain(|range| {
                !device
                    .banks
                    .iter()
                    .any(|bank| bank.renesas_faci_dual().is_some() && bank.start == range.start)
            });
        }
        protected.extend(device.banks.iter().filter_map(|bank| {
            if renesas_dual
                .zip(bank.renesas_faci_dual())
                .is_some_and(|(selected, candidate)| selected != candidate)
            {
                return None;
            }
            Range::new(bank.start, bank.size?).ok()
        }));
        protected.extend(device.dfp_flash.iter().map(|sequence| sequence.region));
        let (method, default_ram) = match choice.filter(|_| self.flash_enabled) {
            Some(GdbFlashChoice::Flm(index)) => {
                let bank = &device.banks[index];
                let loader = catalog.loader(bank)?;
                memory_ap = loader.fixed.map(|fixed| fixed.memory_ap).or(memory_ap);
                protected.push(loader.flash);
                (Some(CortexProgram::Flm(loader, bank.clone())), bank.ram)
            }
            Some(GdbFlashChoice::Sequence(index)) => {
                let sequence = &device.dfp_flash[index];
                let ram = choices.iter().find_map(|choice| match choice {
                    GdbFlashChoice::Flm(index)
                        if device.banks[*index].start == sequence.region.start =>
                    {
                        device.banks[*index].ram
                    }
                    _ => None,
                });
                (Some(CortexProgram::Sequence(sequence.clone())), ram)
            }
            None => (None, None),
        };
        let ram = match method.as_ref() {
            Some(_)
                if !self.form.ram_start.trim().is_empty()
                    || !self.form.ram_size.trim().is_empty() =>
            {
                Some(Range::new(
                    number(&self.form.ram_start)?,
                    number(&self.form.ram_size)?,
                )?)
            }
            _ => default_ram,
        };
        let stack_bytes = match (self.form.stack, method.as_ref()) {
            (0, Some(CortexProgram::Flm(loader, bank))) => bank
                .stack_bytes
                .unwrap_or_else(|| programmer::default_stack(loader, ram)),
            (0, _) => 1024,
            (stack, _) => stack,
        };
        let algorithm_catalog =
            matches!(method, Some(CortexProgram::Sequence(_))).then_some((catalog, self.board));
        let settings = programmer::Settings {
            security_state: self.form.security_state(),
            debugger: probe.to_owned(),
            clock_hz,
            link: self.form.link(),
            ap: self.form.ap,
            core: device.core.clone(),
            script: target_script,
            cpu_hz: if method.is_none() || self.form.cpu_hz.trim().is_empty() {
                device.clock_hz.unwrap_or(0)
            } else {
                number(&self.form.cpu_hz)?
            },
            ram,
            stack_bytes,
            dfp_inputs: self.form.dfp_inputs(device, algorithm_catalog)?,
        };
        let bindings = method
            .map(|method| device.bind_flash(method, &settings))
            .transpose()?
            .map(|binding| vec![binding]);
        let target = probex_gdbserver::cortex_gdb::Target::from_bindings(
            settings,
            memory_ap,
            bindings,
            protected,
            Some(device),
        )?;
        if self.flash_enabled && !self.journal.is_empty() {
            let base = match choice {
                Some(GdbFlashChoice::Flm(index)) => device.banks[index].start,
                _ => return Err("Select a bundled FLM bank for Flash breakpoints".into()),
            };
            return target.with_flash_breakpoints(device, self.journal.clone().into(), Some(base));
        }
        Ok(target)
    }
}

struct Launch {
    repaint: egui::Context,
    runtime: RuntimeClient,
    cortex: Option<CortexConfig>,
    config: Config,
    options: RuntimeOptions,
    script_path: String,
    secondary_endpoint: bool,
    dual_attach: bool,
}

impl App {
    pub(crate) fn start_gdb(&mut self, ctx: &egui::Context) -> Result<(), String> {
        if self.gdb_task.is_some() {
            return Err("GDB Server is already starting or running".into());
        }
        if !self.has_gdb_profile() {
            return Err("GDB target profile unavailable".into());
        }
        let (link, clock_hz) = self
            .gdb_connection()
            .ok_or("Select a supported target, debug interface and clock")?;
        let cortex = match self.gdb_target.target() {
            Some(Target::Catalog { device, bank }) if self.gdb_device().is_some() => {
                let mut form = self.gdb_arm.clone();
                form.trustzone_disabled = self.cortex.trustzone_disabled;
                form.jtag = link == Link::ArmJtag;
                form.catalog = self.cortex.catalog.clone();
                Some(CortexConfig {
                    form,
                    device: *device,
                    bank: *bank,
                    board: self.gdb_target.development_board(),
                    choice: self.gdb_flash_choice,
                    choices: self.gdb_flash_choices(link),
                    flash_enabled: self.gdb_flash,
                    journal: self.gdb_flash_journal.trim().to_owned(),
                })
            }
            _ => None,
        };
        let dual_attach = self.gdb_dual_attach;
        if dual_attach && !self.can_attach_both_harts(link) {
            return Err(
                "Select HPM6E00EVK or HPM6E8Y, four-wire JTAG and Hart 0 for dual-hart attach"
                    .into(),
            );
        }
        let board = self.gdb_board().unwrap_or_default();
        let hart = if cortex.is_some() || self.boards.riscv_code_flash(&board).is_some() {
            0
        } else {
            self.gdb_hart.ok_or("Select a target core")?
        };
        // Hart 0 performs the default HPM6E00 reset sequence for Hart 1.
        let secondary_endpoint = matches!(board.as_str(), "hpm6e00evk" | "hpm6e8y")
            && hart == 1
            && self.gdb_script.trim().is_empty();
        let transport = match link {
            Link::Riscv(transport) => transport,
            _ => TransportType::Jtag4Wire,
        };
        let (task, cancel) = self
            .begin_probe_task(
                TaskKind::GdbServer,
                format!("GDB server :{}", self.gdb_port),
                true,
            )
            .ok_or("probe is busy")?;
        let launch = Launch {
            repaint: ctx.clone(),
            runtime: self.jtag_runtime(&self.gdb_target, &cancel),
            cortex,
            secondary_endpoint,
            dual_attach,
            script_path: if dual_attach {
                String::new()
            } else {
                self.gdb_script.trim().to_owned()
            },
            config: Config {
                bind: "127.0.0.1".into(),
                port: self.gdb_port,
                hart,
                harts: if dual_attach || secondary_endpoint {
                    vec![0, 1]
                } else {
                    vec![hart]
                },
                board,
                probe: self.selected.clone(),
                transport,
                clock_hz,
                script: None,
            },
            options: RuntimeOptions {
                flash_enabled: self.gdb_flash && !dual_attach,
                // Only an explicit GDB detach resumes a single-hart session.
                run_on_disconnect: !dual_attach && !secondary_endpoint,
            },
        };
        self.gdb_task = Some(task);
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = crate::task_manager::run_worker(|| launch.run(&tx, task, cancel));
            let _ = tx.send(Message::GdbDone(result));
            ctx.request_repaint();
        });
        Ok(())
    }
}

impl Launch {
    fn run(mut self, tx: &Sender<Message>, task: u64, cancel: CancelToken) -> Result<(), String> {
        cancel.check()?;
        let script = (!self.script_path.is_empty())
            .then(|| Script::load(Path::new(&self.script_path)))
            .transpose()?;
        let cortex = self
            .cortex
            .as_ref()
            .map(|cortex| cortex.target(&self.config.probe, self.config.clock_hz, script.as_ref()))
            .transpose()?;
        if cortex.is_none() && !self.dual_attach {
            self.config.script = match script {
                Some(script) => Some(script),
                None => Script::default_board_source(&self.config.board)
                    .map(Script::parse)
                    .transpose()?,
            };
        }
        cancel.check()?;
        let server = if self.secondary_endpoint {
            let (hart, port) = (self.config.hart, self.config.port);
            Server::bind_group_with_runtime(
                self.config,
                self.options,
                &[(hart, port)],
                self.runtime.clone(),
            )?
            .pop()
            .ok_or("GDB Server did not create a Hart 1 endpoint")?
        } else {
            Server::bind_with_runtime(self.config, self.options, self.runtime.clone())?
        };
        let server = Arc::new(server);
        if tx.send(Message::GdbStarted(task, server.clone())).is_err() || cancel.is_cancelled() {
            return Ok(());
        }
        self.repaint.request_repaint();
        let repaint = self.repaint;
        let events = tx.clone();
        let report: Arc<dyn Fn(Event) + Send + Sync> = Arc::new(move |event| {
            // Keep high-volume packet logs on the normal UI cadence.
            let wake = !matches!(&event, Event::Activity { level, .. } if level == "debug" || level == "trace");
            if events.send(Message::Gdb(event)).is_ok() && wake {
                repaint.request_repaint();
            }
        });
        let Some(target) = cortex else {
            return server.run(report);
        };
        let progress_events = tx.clone();
        server.run_backend(report, move |stream, report| {
            let flashing = std::cell::Cell::new(false);
            let worker_cancel = cancel.clone();
            target.serve_with_runtime(
                stream,
                &self.runtime,
                move || worker_cancel.check(),
                |progress| {
                    if let programmer::Progress::Message(message) = &progress {
                        report(Event::Activity {
                            level: "info".into(),
                            category: "target-script".into(),
                            message: message.clone(),
                            hart: 0,
                        });
                    }
                    if flashing.get() || matches!(&progress, programmer::Progress::Query(_)) {
                        let _ = progress_events.send(Message::TaskProgress(task, progress));
                    }
                },
                |event| {
                    flashing.set(matches!(&event, GdbFlashEvent::Started(_)));
                    let (level, category, message) = match event {
                        GdbFlashEvent::Started(name) => ("info", "flash-loader-start", name),
                        GdbFlashEvent::Finished(Ok(())) => (
                            "info",
                            "flash-loader-done",
                            "Flash programming and verification complete".into(),
                        ),
                        GdbFlashEvent::Finished(Err(error)) => {
                            ("error", "flash-loader-failed", error)
                        }
                    };
                    report(Event::Activity {
                        level: level.into(),
                        category: category.into(),
                        message,
                        hart: 0,
                    });
                },
            )
        })
    }
}
