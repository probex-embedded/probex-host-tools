// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use super::{async_ops::Operation, pages::live_view_setup::WatchWorkspace};
use std::path::Component;

const MAX_PROJECT_BYTES: usize = 1024 * 1024;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Programmer {
    #[serde(skip_serializing_if = "Option::is_none")]
    ps_clock: Option<probex_devices::zynq::PsClock>,
    image: Option<PathBuf>,
    script: Option<PathBuf>,
    base_address: String,
    clock_hz: Option<u32>,
    link: Option<Link>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Gdb {
    port: u16,
    script: Option<PathBuf>,
    svd: Option<PathBuf>,
    clock_hz: Option<u32>,
    link: Option<Link>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Project {
    schema_version: u32,
    target: Selection,
    #[serde(default)]
    programmer: Programmer,
    #[serde(default)]
    gdb: Gdb,
    #[serde(default)]
    rtt: crate::rtt_ui::Workspace,
    #[serde(default)]
    direct_watch: WatchWorkspace,
    #[serde(default)]
    console_macros: Vec<crate::rtt_ui::terminal::CommandMacro>,
}

fn relative_path(dir: &Path, file: &Path) -> Result<PathBuf, String> {
    let base: Vec<_> = dir.components().collect();
    let path: Vec<_> = file.components().collect();
    let shared = base.iter().zip(&path).take_while(|(a, b)| a == b).count();
    if shared == 0
        || base[shared..]
            .iter()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(format!(
            "Cannot make {} relative to {}",
            file.display(),
            dir.display()
        ));
    }
    let mut parts = vec![".."; base.len() - shared];
    for part in &path[shared..] {
        parts.push(
            part.as_os_str()
                .to_str()
                .ok_or("Project file paths must be UTF-8")?,
        );
    }
    Ok(PathBuf::from(parts.join("/")))
}

fn resolve_for_export(file: &Path) -> std::io::Result<PathBuf> {
    // Canonicalize the existing prefix even if an optional file is missing.
    // This also gives both paths the same volume prefix on Windows.
    let absolute = std::path::absolute(file)?;
    for ancestor in absolute.ancestors() {
        match ancestor.canonicalize() {
            Ok(base) => {
                return Ok(base.join(absolute.strip_prefix(ancestor).expect("ancestor of path")))
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        absolute.display().to_string(),
    ))
}

impl Project {
    // Skip debug-only paths when resolving a programming-only project.
    fn for_target(mut self) -> Self {
        if self.target.programming_only() {
            self.programmer.script = None;
            self.gdb = Default::default();
            self.rtt = Default::default();
            self.direct_watch = Default::default();
        }
        self
    }

    fn paths(&mut self) -> [(&'static str, &mut Option<PathBuf>); 6] {
        [
            ("programmer.image", &mut self.programmer.image),
            ("programmer.script", &mut self.programmer.script),
            ("gdb.script", &mut self.gdb.script),
            ("gdb.svd", &mut self.gdb.svd),
            ("rtt.elf", &mut self.rtt.elf),
            ("direct_watch.elf", &mut self.direct_watch.elf),
        ]
    }

    fn write(mut self, path: &Path) -> Result<(), String> {
        use std::io::Write as _;
        let dir = project_dir(path)?.canonicalize().map_err(format_error)?;
        for (_, field) in self.paths() {
            if let Some(file) = field {
                let resolved = resolve_for_export(file).map_err(format_error)?;
                *file = relative_path(&dir, &resolved)?;
            }
        }
        let mut output = tempfile::NamedTempFile::new_in(&dir).map_err(format_error)?;
        serde_json::to_writer_pretty(&mut output, &self).map_err(format_error)?;
        output.write_all(b"\n").map_err(format_error)?;
        if output.as_file().metadata().map_err(format_error)?.len() > MAX_PROJECT_BYTES as u64 {
            return Err("Project exceeds the 1 MiB import limit".into());
        }
        output.persist(path).map_err(format_error)?;
        Ok(())
    }

    fn read(path: &Path) -> Result<(Self, Vec<String>), String> {
        let dir = project_dir(path)?.canonicalize().map_err(format_error)?;
        let bytes =
            probex_core::util::read_bounded_file(path, MAX_PROJECT_BYTES).map_err(format_error)?;
        let mut project = serde_json::from_slice::<Self>(&bytes)
            .map_err(format_error)?
            .for_target();
        if project.schema_version != 1 {
            return Err(format!(
                "Unsupported ProbeX project version {}",
                project.schema_version
            ));
        }
        let mut missing = Vec::new();
        for (name, field) in project.paths() {
            if let Some(file) = field.take() {
                let resolved = if file.is_absolute() {
                    file
                } else {
                    let native = dir.join(&file);
                    if cfg!(unix) && !native.is_file() {
                        // Projects exported by older Windows builds used native separators.
                        dir.join(file.to_string_lossy().replace('\\', "/"))
                    } else {
                        native
                    }
                };
                if resolved.is_file() {
                    *field = Some(resolved.canonicalize().unwrap_or(resolved));
                } else {
                    missing.push(format!("{name} · {}", resolved.display()));
                }
            }
        }
        project.console_macros.truncate(12);
        Ok((project, missing))
    }
}

fn project_dir(path: &Path) -> Result<&Path, String> {
    path.parent()
        .map(|dir| {
            if dir.as_os_str().is_empty() {
                Path::new(".")
            } else {
                dir
            }
        })
        .ok_or_else(|| "Choose a project file inside a directory".into())
}

fn path(value: &str) -> Option<PathBuf> {
    (!value.trim().is_empty()).then(|| PathBuf::from(value.trim()))
}

fn display(value: Option<PathBuf>) -> String {
    value.map_or_else(String::new, |path| path.display().to_string())
}

impl App {
    fn project_snapshot(&self) -> Option<Project> {
        let target = self.prefs.shared_target.clone()?;
        let hpm = self.program_mode == ProgrammerMode::Hpm;
        let zynq = self.program_mode == ProgrammerMode::Zynq;
        let code_flash = self.cortex.code_flash().is_some();
        let programmer = Programmer {
            ps_clock: zynq.then_some(self.zynq.ps_clock),
            image: path(self.current_program_image()),
            script: path(&self.cortex.script_path),
            base_address: if zynq {
                self.zynq.address.clone()
            } else if hpm {
                self.hpm_address.clone()
            } else {
                self.cortex.address.clone()
            },
            clock_hz: Some(if zynq {
                self.zynq.tck
            } else if hpm {
                self.hpm_clock
            } else if code_flash {
                self.code_flash_clock
            } else {
                self.cortex.clock_hz
            }),
            link: Some(if zynq {
                Link::ArmJtag
            } else if hpm {
                Link::Riscv(TransportType::Jtag4Wire)
            } else if code_flash {
                Link::Riscv(self.code_flash_transport)
            } else if self.cortex.jtag {
                Link::ArmJtag
            } else {
                Link::ArmSwd
            }),
        };
        let project = Project {
            schema_version: 1,
            target,
            programmer,
            gdb: Gdb {
                port: self.gdb_port,
                script: path(&self.gdb_script),
                svd: path(&self.svd),
                clock_hz: Some(self.gdb_hz),
                link: self.gdb_link,
            },
            rtt: self.rtt.workspace(),
            direct_watch: self.watch_workspace(),
            console_macros: self.prefs.console_macros.clone(),
        };
        Some(project.for_target())
    }

    fn apply_project(&mut self, project: Project, missing: Vec<String>) -> Result<(), String> {
        let mut picker = self.program_target.clone();
        picker.restore(Some(&project.target));
        if picker.selection().as_ref() != Some(&project.target) {
            return Err(format!(
                "Project target unavailable · {}",
                project.target.label()
            ));
        }
        if self.mission.tasks.is_any_probe_busy()
            || self.pending
            || (self.transfer.is_some()
                && (self.program_mode == ProgrammerMode::Zynq || project.target.programming_only()))
            || self.transfer_busy()
        {
            return Err(self
                .prefs
                .language
                .t(
                    "Finish the current probe operation before loading a project.",
                    "请先完成当前探针操作，再打开项目。",
                )
                .into());
        }
        self.file_watch.disarm();
        self.inspector.clear_target();
        self.sync_target_selection(Some(project.target))?;
        let form = project.programmer;
        if self.program_mode == ProgrammerMode::Zynq {
            self.workbench.clear_target_results();
            self.zynq.restore(
                display(form.image),
                form.base_address,
                form.clock_hz,
                form.ps_clock,
            );
        } else if self.program_mode == ProgrammerMode::Hpm {
            self.hpm_image = display(form.image);
            if !form.base_address.trim().is_empty() {
                self.hpm_address = form.base_address;
            }
            if let Some(clock) = form.clock_hz {
                self.hpm_clock = clock;
            }
        } else {
            self.cortex.firmware = display(form.image);
            self.cortex.script_path = display(form.script);
            self.cortex.prepared = None;
            if !form.base_address.trim().is_empty() {
                self.cortex.address = form.base_address;
            }
            if self.cortex.code_flash().is_some() {
                if let Some(clock) = form.clock_hz {
                    self.code_flash_clock = clock;
                }
                if let Some(Link::Riscv(transport)) = form.link {
                    self.code_flash_transport = transport;
                }
            } else {
                if let Some(clock) = form.clock_hz {
                    self.cortex.clock_hz = clock;
                }
                if let Some(link) = form.link {
                    self.cortex.jtag = link == Link::ArmJtag;
                }
            }
        }
        if !self.program_mode.programming_only() {
            if project.gdb.port != 0 {
                self.gdb_port = project.gdb.port;
            }
            if let Some(clock) = project.gdb.clock_hz {
                self.gdb_hz = clock;
            }
            if let Some(link) = project
                .gdb
                .link
                .filter(|link| self.gdb_links().contains(link))
            {
                self.gdb_link = Some(link);
            }
            self.gdb_script = display(project.gdb.script);
            self.svd = display(project.gdb.svd);
            if !self.svd.is_empty() {
                self.load_inspector_svd(PathBuf::from(&self.svd));
            }
            self.apply_rtt_target();
            self.rtt.restore_workspace(project.rtt);
            self.restore_watch_workspace(project.direct_watch);
        } else {
            self.direct_watch.reset_target();
        }
        self.prefs.console_macros = project.console_macros;
        self.reset_target_action_range();
        self.page = Page::Programmer;
        self.record_target_workspace();
        self.save_prefs();
        let l = self.prefs.language;
        self.note = l.t("Project loaded.", "已载入项目。").into();
        if !missing.is_empty() {
            self.error = Some(format!(
                "{}\n{}",
                l.t("Missing project files", "项目文件缺失"),
                missing.join("\n")
            ));
        }
        Ok(())
    }

    pub(crate) fn load_project(&mut self, path: PathBuf) {
        self.read_latest(
            Operation::ProjectOpen,
            move || Project::read(&path),
            |app, result| {
                if let Err(error) =
                    result.and_then(|(project, missing)| app.apply_project(project, missing))
                {
                    app.error = Some(error);
                }
            },
        );
    }

    pub(crate) fn pick_project(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("ProbeX project", &["json"])
            .pick_file()
        {
            self.load_project(path);
        }
    }

    pub(crate) fn export_project(&mut self) {
        let Some(project) = self.project_snapshot() else {
            self.error = Some(
                self.prefs
                    .language
                    .t("Choose a project target first.", "请先选择项目目标。")
                    .into(),
            );
            return;
        };
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("ProbeX project", &["json"])
            .set_file_name(".probex-project.json")
            .save_file()
        {
            self.run_async(
                Operation::ProjectSave,
                move || project.write(&path),
                |app, result| match result {
                    Ok(()) => {
                        app.note = app
                            .prefs
                            .language
                            .t("Project exported.", "已导出项目。")
                            .into()
                    }
                    Err(error) => app.error = Some(error),
                },
            );
        }
    }

    pub(crate) fn project_buttons(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        if ui.button(l.t("Open project…", "打开项目…")).clicked() {
            self.pick_project();
        }
        if ui.button(l.t("Export project…", "导出项目…")).clicked() {
            self.export_project();
        }
    }
}

#[cfg(test)]
mod tests;
