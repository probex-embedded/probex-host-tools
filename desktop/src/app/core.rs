// SPDX-License-Identifier: BSD-3-Clause

use super::*;

impl App {
    pub(crate) fn with_daemon(
        ctx: &egui::Context,
        mut prefs: Preferences,
        daemon_session: crate::daemon_control::DaemonSession,
        settings: Option<PathBuf>,
    ) -> Self {
        prefs.restore_brightness_for_compact_serials();
        prefs.console_macros.truncate(12);
        let cjk = add_cjk_font(ctx);
        kit::configure(ctx, prefs.theme.visuals());
        let (tx, rx) = mpsc::channel();
        let mcp_path = std::env::current_exe()
            .ok()
            .and_then(|path| {
                path.parent().map(|parent| {
                    parent.join(if cfg!(windows) {
                        "probex-mcp.exe"
                    } else {
                        "probex-mcp"
                    })
                })
            })
            .filter(|path| path.is_file())
            .map_or_else(|| "probex-mcp".into(), |path| path.display().to_string());
        let (store, pack_error) = Self::load_saved_packs(&prefs.device_packs);
        let catalog = store.catalog;
        let boards = Boards::bundled();
        let rtt_is_generic = matches!(prefs.rtt_target, Some(RttTargetChoice::Generic));
        let shared_target = prefs
            .shared_target
            .clone()
            .or_else(|| prefs.program_target.clone())
            .or_else(|| prefs.gdb_target.clone())
            .or_else(|| match &prefs.rtt_target {
                Some(RttTargetChoice::Device(selection)) => Some(selection.clone()),
                _ => None,
            });
        prefs.shared_target = shared_target.clone();
        if let Some(selection) = &shared_target {
            prefs.program_target = Some(selection.clone());
            prefs.gdb_target = Some(selection.clone());
            if !rtt_is_generic {
                prefs.rtt_target = Some(RttTargetChoice::Device(selection.clone()));
            }
        }
        let mut gdb_target = Picker::default();
        gdb_target.rebuild(&catalog, &boards, false);
        let mut rtt_target = gdb_target.clone();
        gdb_target.restore(shared_target.as_ref());
        rtt_target.restore(
            (!rtt_is_generic)
                .then_some(shared_target.as_ref())
                .flatten(),
        );
        let mut program_target = Picker::default();
        program_target.rebuild(&catalog, &boards, true);
        program_target.restore(shared_target.as_ref());
        let runtime = daemon_session.client.clone();
        #[cfg(unix)]
        let daemon_policy = runtime.daemon_policy();
        #[cfg(not(unix))]
        let daemon_policy = None;
        let mission = crate::mission_control::MissionControlState::new(
            daemon_session.status.clone(),
            daemon_policy,
        );
        let mut app = Self {
            page: Page::Debugger,
            commands: Default::default(),
            inspector: Default::default(),
            file_watch: Default::default(),
            window_display: None,
            target_dialog: None,
            tcp_mode: false,
            last_usb: String::new(),
            lan: Default::default(),
            tcp_address: prefs.last_tcp_address.clone(),
            focus_tcp: false,
            prefs,
            prefs_writer: super::persistence::PreferenceWriter::new(settings, tx.clone()),
            next_workspace_save: Instant::now(),
            cjk,
            devices: vec![],
            selected: String::new(),
            hardware: None,
            hardware_cache: Default::default(),
            probe_selection_revision: 0,
            pinout: None,
            pending: false,
            flash_owners: Default::default(),
            shutting_down: false,
            led_write_pending: false,
            rtt: crate::rtt_ui::State::with_runtime(runtime.clone()),
            uart: Default::default(),
            runtime,
            async_ops: super::async_ops::AsyncOps::with_context(ctx.clone()),
            _daemon_session: daemon_session,
            mission,
            discovery_task: None,
            next_discovery: Instant::now(),
            rediscover_at: None,
            inspection_task: None,
            led_task: None,
            gdb_task: None,
            rtt_task: None,
            #[cfg(feature = "embedded-mcp-http")]
            embedded_mcp: None,
            preset: VoltagePreset::Auto,
            target_actions: Default::default(),
            workbench: Default::default(),
            dfp_inspector: Default::default(),
            direct_watch: Default::default(),
            voltage_confirmation: None,
            bootloader_confirmation: None,
            next_vtref: Instant::now(),
            usb_diagnostics: None,
            error: None,
            note: String::new(),
            toast: None,
            gdb_event_filter: String::new(),
            cortex: CortexForm {
                catalog: Some(catalog),
                clock_hz: 1_000_000,
                cpu_hz: "0".into(),
                stack: 1024,
                ..Default::default()
            },
            loader_generation: 0,
            loader_pending: false,
            program_mode: ProgrammerMode::Hpm,
            program_target,
            zynq: Default::default(),
            hpm_board: String::new(),
            hpm_hart: 0,
            hpm_clock: 1_000_000,
            hpm_image: String::new(),
            hpm_address: "0x80000000".into(),
            hpm_params: None,
            transfer: None,
            jtag_queries: VecDeque::new(),
            jtag_result: None,
            dfp_queries: VecDeque::new(),
            tx,
            rx,
            boards,
            gdb_target,
            gdb: None,
            gdb_arm: CortexForm::default(),
            gdb_port: 3333,
            gdb_hart: None,
            gdb_dual_attach: false,
            gdb_hz: 0,
            gdb_link: None,
            code_flash_transport: TransportType::WchSdi,
            code_flash_clock: 0,
            gdb_flash: true,
            gdb_flash_journal: String::new(),
            gdb_flash_choice: None,
            gdb_events: vec![],
            gdb_script: String::new(),
            svd: String::new(),
            memory_visible: false,
            mcp_path,
            mcp_check_key: None,
            mcp_test: None,
            mcp_checking: false,
            mcp_task: None,
            rtt_target,
        };
        if !cjk {
            app.prefs.language = Language::English;
        }
        app.error = app.apply_program_target().err().or(pack_error);
        app.apply_gdb_target();
        app.apply_rtt_target();
        app.restore_target_workspace();
        app.reset_target_action_range();
        app.refresh();
        app.start_broker_events();
        app
    }

    fn probe_task_active(&self) -> bool {
        self.async_ops
            .in_flight(super::async_ops::Operation::DaemonBinding)
            || self.mission.tasks.is_probe_busy(&self.selected)
    }

    pub(crate) fn busy(&self) -> bool {
        self.selected_flash_loan().is_some() || self.probe_task_active()
    }

    // A retained loader session blocks hardware, not local edits to a future session.
    pub(crate) fn can_edit_programmer(&self) -> bool {
        !self.probe_task_active() && self.transfer.as_ref().is_none_or(|job| !job.running)
    }

    pub(crate) fn transfer_busy(&self) -> bool {
        self.selected_flash_loan().is_some() || !self.can_edit_programmer()
    }

    pub(crate) fn begin_task(
        &mut self,
        kind: crate::task_manager::TaskKind,
        label: impl Into<String>,
        cancellable: bool,
    ) -> Option<u64> {
        if kind.probe_exclusive() {
            self.begin_probe_task(kind, label, cancellable)
                .map(|(id, _)| id)
        } else {
            Some(self.mission.tasks.begin_background(kind, label))
        }
    }

    pub(crate) fn begin_probe_task(
        &mut self,
        kind: crate::task_manager::TaskKind,
        label: impl Into<String>,
        cancellable: bool,
    ) -> Option<(u64, crate::task_manager::CancelToken)> {
        if let Some(status) = self.selected_flash_loan() {
            self.error = Some(super::flash_owner::description(
                self.prefs.language,
                &status,
            ));
            return None;
        }
        if self.shutting_down
            || self.selected.is_empty()
            || self
                .async_ops
                .in_flight(super::async_ops::Operation::DaemonBinding)
        {
            return None;
        }
        match self
            .mission
            .tasks
            .begin_probe(&self.selected, kind, label, cancellable)
        {
            Ok(reservation) => Some(reservation),
            Err(active) => {
                let label = self.prefs.language.t("Probe is busy", "探针正忙");
                self.error = Some(format!("{label} · {}", active.label));
                None
            }
        }
    }

    pub(crate) fn finish_task(&mut self, task_id: Option<u64>, result: Result<(), String>) {
        if let Some(task_id) = task_id {
            self.mission.tasks.finish(task_id, result);
        }
    }

    pub(crate) fn selected_serial(&self) -> Option<&str> {
        self.selected_debugger()
            .and_then(|device| device.serial_number.as_deref())
            .filter(|serial| !serial.is_empty())
    }

    pub(crate) fn selected_debugger(&self) -> Option<&ProbeInfo> {
        self.devices
            .iter()
            .find(|device| device.id == self.selected)
    }

    pub(crate) fn write_led_brightness(&mut self) {
        if self.pending || self.busy() {
            return;
        }
        let Some(brightness) = self
            .hardware
            .as_ref()
            .and_then(|info| info.led_brightness.as_ref())
        else {
            return;
        };
        if brightness.requested == brightness.current {
            return;
        }
        let percent = brightness.requested;
        let Some(task_id) = self.begin_task(
            crate::task_manager::TaskKind::LedWrite,
            "Update status LED",
            false,
        ) else {
            return;
        };
        let id = self.selected.clone();
        let tx = self.tx.clone();
        let runtime = self.runtime.clone();
        self.led_write_pending = true;
        self.led_task = Some(task_id);
        thread::spawn(move || {
            let result = crate::task_manager::run_worker(|| {
                runtime
                    .set_status_led_brightness(&id, percent)
                    .map_err(format_error)
            });
            let _ = tx.send(Message::LedBrightness(id, result));
        });
    }

    pub(crate) fn select_probe(&mut self, id: String) {
        if id == self.selected {
            return;
        }
        if let Some(addr) = id.strip_prefix("tcp://") {
            if !self.devices.iter().any(|p| p.id == id) {
                let scanned = self.discovered_probes().into_iter().find(|p| p.id == id);
                if let Some(probe) = scanned.or_else(|| super::tcp::endpoint(&id)) {
                    self.devices.push(probe);
                }
            }
            self.tcp_mode = true;
            self.tcp_address = addr.to_owned();
        } else if !id.is_empty() {
            self.tcp_mode = false;
            self.last_usb = id.clone();
        }
        self.jtag_result = None;
        let previous = std::mem::replace(&mut self.selected, id);
        if self.devices.iter().any(|probe| probe.id == previous) {
            if let Some(hardware) = self
                .hardware
                .take()
                .filter(|_| !previous.starts_with("tcp://"))
            {
                self.hardware_cache.insert(previous, hardware);
            }
        }
        self.hardware = self.hardware_cache.remove(&self.selected);
        if self.program_mode == ProgrammerMode::Zynq {
            self.workbench.clear_target_results();
            self.reset_target_action_range();
        }
        self.probe_selection_revision = self.probe_selection_revision.wrapping_add(1);
        self.inspector.clear_readings();
        self.file_watch.disarm();
        self.pinout = None;
        self.voltage_confirmation = None;
        self.bootloader_confirmation = None;
        self.usb_diagnostics = None;
        self.preset = self
            .hardware
            .as_ref()
            .and_then(hardware_preset)
            .unwrap_or(VoltagePreset::Auto);
        if let Some(task) = self.inspection_task.take() {
            self.finish_task(Some(task), Err("Probe selection changed".into()));
        }
        self.pending = self.manual_refresh_pending();
        self.inspect();
    }

    pub(crate) fn inspect(&mut self) {
        if self.shutting_down || self.busy() || self.selected.is_empty() {
            return;
        }
        self.pinout = None;
        self.error = None;
        let id = self.selected.clone();
        if id.is_empty() {
            return;
        }
        if let Some(task_id) = self.inspection_task.take() {
            self.mission.tasks.finish(
                task_id,
                Err("superseded by another probe inspection".into()),
            );
        }
        let Some(task_id) = self.begin_task(
            crate::task_manager::TaskKind::Inspection,
            format!("Inspect {id}"),
            false,
        ) else {
            return;
        };
        self.inspection_task = Some(task_id);
        self.pending = true;
        let tx = self.tx.clone();
        let runtime = self.runtime.clone();
        thread::spawn(move || {
            let result = crate::task_manager::run_worker(|| inspect(&runtime, &id).map(Box::new));
            let _ = tx.send(Message::Hardware(task_id, id, result));
        });
    }

    pub(crate) fn poll(&mut self) {
        #[cfg(feature = "embedded-mcp-http")]
        self.poll_embedded_mcp();
        if let Some(result) = self.rtt.poll() {
            let task_id = self.rtt_task.take();
            self.finish_task(task_id, result);
        }
        self.uart.poll();
        while let Ok(message) = self.rx.try_recv() {
            match message {
                Message::Debuggers(result) => self.apply_probe_inventory(result),
                Message::Hardware(task_id, id, result)
                    if self.inspection_task == Some(task_id) && id == self.selected =>
                {
                    self.inspection_task = None;
                    self.finish_task(
                        Some(task_id),
                        result.as_ref().map(|_| ()).map_err(Clone::clone),
                    );
                    match result {
                        Ok(mut hardware) => {
                            if let Some(preset) = hardware_preset(&hardware) {
                                self.preset = preset;
                            }
                            self.cortex.match_clock(&hardware.support);
                            let hslink = hardware
                                .build
                                .as_ref()
                                .is_some_and(|build| build.profile_name == "hslink_pro_v121");
                            let saved = self
                                .selected_serial()
                                .and_then(|serial| self.prefs.saved_led_brightness(serial, hslink))
                                .filter(|&percent| percent <= 100);
                            if let Some((brightness, saved)) =
                                hardware.led_brightness.as_mut().zip(saved)
                            {
                                brightness.requested = saved;
                            }
                            if let Some(addr) = id.strip_prefix("tcp://") {
                                if let Some(probe) = self.devices.iter_mut().find(|p| p.id == id) {
                                    super::tcp::identify(
                                        probe,
                                        hardware.build.as_ref().map(|fw| fw.profile_id),
                                    );
                                }
                                if addr != self.prefs.last_tcp_address {
                                    self.prefs.last_tcp_address = addr.into();
                                    self.save_prefs();
                                }
                            }
                            self.hardware = Some(*hardware);
                        }
                        Err(err) => {
                            self.hardware = None;
                            self.error = Some(err);
                        }
                    }
                }
                Message::Hardware(task_id, _, result) => {
                    self.finish_task(Some(task_id), result.map(|_| ()));
                }
                Message::LedBrightness(id, result) => {
                    self.led_write_pending = false;
                    let task_id = self.led_task.take();
                    self.finish_task(task_id, result.as_ref().map(|_| ()).map_err(Clone::clone));
                    let current = id == self.selected;
                    let hardware = if current {
                        self.hardware.as_mut()
                    } else {
                        self.hardware_cache.get_mut(&id)
                    };
                    let Some(brightness) = hardware.and_then(|info| info.led_brightness.as_mut())
                    else {
                        continue;
                    };
                    match result {
                        Ok(percent) => {
                            brightness.current = percent;
                            if brightness.requested == percent {
                                if let Some(serial) = self
                                    .devices
                                    .iter()
                                    .find(|probe| probe.id == id)
                                    .and_then(|probe| probe.serial_number.as_ref())
                                    .filter(|serial| !serial.is_empty())
                                    .cloned()
                                {
                                    if self.prefs.led_brightness.insert(serial, percent)
                                        != Some(percent)
                                    {
                                        self.save_prefs();
                                    }
                                }
                            }
                        }
                        Err(error) => {
                            brightness.requested = brightness.current;
                            let label = self
                                .prefs
                                .language
                                .t("Could not set LED brightness", "无法设置状态灯亮度");
                            self.error = Some(format!("{label} · {error}"));
                        }
                    }
                }
                Message::Progress(progress) => {
                    let task = self.transfer.as_ref().and_then(|job| job.task_id);
                    self.apply_progress(task, progress);
                }
                Message::TaskProgress(task, progress) => self.apply_progress(Some(task), progress),
                Message::TransferBytes(bytes) => {
                    if let Some(job) = &mut self.transfer {
                        job.bytes = Some(job.bytes.unwrap_or(0).max(bytes));
                    }
                }
                Message::ProgramDone(result) => {
                    self.complete_transfer(result);
                }
                Message::GdbStarted(task, server) => {
                    if self.gdb_task == Some(task) && !self.mission.tasks.cancel_requested(task) {
                        self.gdb = Some(server);
                    } else {
                        server.stop();
                    }
                }
                Message::Gdb(event) => {
                    if self.gdb_events.len() >= 200 {
                        self.gdb_events.remove(0);
                    }
                    self.gdb_events.push(match event {
                        Event::Activity {
                            level,
                            category,
                            message,
                            hart,
                        } => {
                            match category.as_str() {
                                "flash-loader-start"
                                    if self.transfer.as_ref().is_none_or(|job| !job.running) =>
                                {
                                    self.transfer = Some(Transfer {
                                        task_id: self.gdb_task,
                                        running: true,
                                        started: Some(Instant::now()),
                                        step: "Program".into(),
                                        events: vec![message.clone()],
                                        ..Default::default()
                                    });
                                }
                                "flash-loader-done" | "flash-loader-failed" => {
                                    if let Some(job) = self
                                        .transfer
                                        .as_mut()
                                        .filter(|job| job.running && job.task_id == self.gdb_task)
                                    {
                                        if category == "flash-loader-done" {
                                            job.done = 1;
                                            job.total = 1;
                                            job.events.push(message.clone());
                                            job.finish(Ok(()));
                                        } else {
                                            job.finish(Err(message.clone()));
                                        }
                                    }
                                }
                                _ => {}
                            }
                            format!("{level} · {category} · Hart {hart} · {message}")
                        }
                        other => format!("{other:?}"),
                    });
                }
                Message::GdbDone(result) => {
                    self.gdb = None;
                    let task_id = self.gdb_task.take();
                    if let Some(job) = self
                        .transfer
                        .as_mut()
                        .filter(|job| job.running && task_id.is_some() && job.task_id == task_id)
                    {
                        job.finish(Err("GDB server stopped during flash programming".into()));
                    }
                    self.finish_task(task_id, result.as_ref().map(|_| ()).map_err(Clone::clone));
                    if let Err(e) = result {
                        self.error = Some(e);
                    }
                }
                Message::McpDone(result) => {
                    self.mcp_checking = false;
                    let task_id = self.mcp_task.take();
                    self.finish_task(task_id, result.as_ref().map(|_| ()).map_err(Clone::clone));
                    if self.mcp_check_key == Some(self.stdio_check_key()) {
                        self.mcp_test = Some(result);
                    }
                }
                Message::CortexIdentified(key, task, result) => {
                    self.finish_task(
                        Some(task),
                        result.as_ref().map(|_| ()).map_err(Clone::clone),
                    );
                    self.finish_identify(key, result);
                }
                Message::Broker(generation, event) => {
                    if self.async_ops.generation() == generation {
                        self.handle_broker_event(event);
                    }
                }
                Message::Jtag(query) => self.jtag_queries.push_back(*query),
                Message::Async(result) => self.apply_async_result(result),
                Message::PreferencesFailed(error) => self.error = Some(error),
                Message::Watch(event) => self.handle_watch_event(event),
                Message::CortexLoader(generation, result) => {
                    self.apply_cortex_loader(generation, result)
                }
            }
        }
        self.pending = self.manual_refresh_pending() || self.inspection_task.is_some();
    }
    pub(crate) fn complete_transfer(&mut self, result: Result<(), String>) {
        let task_result = result.clone();
        let task_id = self.transfer.as_mut().and_then(|job| {
            job.finish(result);
            self.workbench.record_transfer(job, &task_result);
            job.task_id.take()
        });
        let completed = task_result.is_ok()
            && !task_id.is_some_and(|id| self.mission.tasks.cancel_requested(id));
        self.finish_task(task_id, task_result);
        self.watch_flash_finished(task_id, completed);
    }

    fn apply_progress(&mut self, task: Option<u64>, progress: programmer::Progress) {
        // Attach may already be queued when the user cancels. Invalidate the
        // previous device snapshot even when suppressing further UI progress.
        if matches!(progress, programmer::Progress::Stage("Attach", ..))
            && self.program_mode == ProgrammerMode::Zynq
            && task.is_some()
            && self
                .transfer
                .as_ref()
                .is_some_and(|job| job.task_id == task && job.running)
        {
            self.workbench.last_identify = None;
        }
        if task.is_some_and(|id| self.mission.tasks.cancel_requested(id)) {
            return;
        }
        if let programmer::Progress::Query(query) = progress {
            let value = match query.kind {
                programmer::QueryKind::Value(default) => format!("{default:#x}"),
                programmer::QueryKind::Choices(_) => String::new(),
            };
            self.dfp_queries.push_back((task, query, value));
            return;
        }
        let Some(job) = self.transfer.as_mut().filter(|job| job.task_id == task) else {
            return;
        };
        let detail = match progress {
            programmer::Progress::Stage(step, done, total) => {
                job.apply_progress(programmer::Progress::Stage(step, done, total));
                if step == "Cleanup" {
                    step.to_owned()
                } else {
                    format!("{step} {done}/{total}")
                }
            }
            programmer::Progress::Message(text) => {
                job.events.push(text.clone());
                text
            }
            programmer::Progress::TransferredBytes(bytes) => {
                job.bytes = Some(job.bytes.unwrap_or(0).saturating_add(bytes));
                return;
            }
            programmer::Progress::Query(_) => unreachable!(),
        };
        if let Some(task) = task {
            self.mission.tasks.progress(task, detail);
        }
    }
}

fn hardware_preset(hardware: &Hardware) -> Option<VoltagePreset> {
    let capabilities = hardware.electrical.as_ref()?;
    hardware
        .voltage
        .and_then(|status| VoltagePreset::from_u8(status.preset))
        .filter(|preset| capabilities.supported_presets.contains(preset))
        .or_else(|| VoltagePreset::from_u8(capabilities.default_preset))
        .filter(|preset| capabilities.supported_presets.contains(preset))
        .or_else(|| capabilities.supported_presets.first().copied())
}

#[cfg(test)]
mod tests;
