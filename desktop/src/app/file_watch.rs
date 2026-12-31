// SPDX-License-Identifier: BSD-3-Clause

use super::async_ops::Operation;
use super::pages::target_actions::ActionContext;
use super::*;
use std::{
    io::{Read, Write},
    time::SystemTime,
};

const SCAN: Duration = Duration::from_millis(600);
const DEBOUNCE: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    modified: SystemTime,
    len: u64,
}

fn stamp(path: &Path) -> std::io::Result<Stamp> {
    let metadata = std::fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(std::io::Error::other(
            "Watch & Flash requires a regular file",
        ));
    }
    Ok(Stamp {
        modified: metadata.modified()?,
        len: metadata.len(),
    })
}

fn scan(path: &Path, candidate: Option<Stamp>) -> std::io::Result<(Stamp, Option<u32>)> {
    let current = stamp(path)?;
    if candidate != Some(current) {
        return Ok((current, None));
    }
    let mut file = std::fs::File::open(path)?;
    let mut hash = crc32fast::Hasher::new();
    let mut bytes = [0; 64 * 1024];
    loop {
        let size = file.read(&mut bytes)?;
        if size == 0 {
            break;
        }
        hash.update(&bytes[..size]);
    }
    let after = stamp(path)?;
    Ok((after, (after == current).then(|| hash.finalize())))
}

fn stage_image(
    path: &Path,
    stable: Stamp,
    expected: u32,
) -> std::io::Result<Option<tempfile::NamedTempFile>> {
    if stamp(path)? != stable {
        return Ok(None);
    }
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("bin");
    let mut copy = tempfile::Builder::new()
        .suffix(&format!(".{extension}"))
        .tempfile()?;
    let mut source = std::fs::File::open(path)?;
    let mut hash = crc32fast::Hasher::new();
    let mut buffer = [0; 65536];
    let mut count = 0;
    loop {
        let read = source.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        count += read as u64;
        if count > stable.len {
            return Ok(None);
        }
        hash.update(&buffer[..read]);
        copy.write_all(&buffer[..read])?;
    }
    copy.flush()?;
    Ok(
        (count == stable.len && stamp(path)? == stable && hash.finalize() == expected)
            .then_some(copy),
    )
}

#[derive(Default)]
pub(crate) struct FileWatch {
    enabled: bool,
    automatic: bool,
    reset: bool,
    path: PathBuf,
    generation: u64,
    next: Option<Instant>,
    stable: Option<Stamp>,
    candidate: Option<Stamp>,
    crc: Option<u32>,
    update: Option<i128>,
    accepted: Option<(u32, u64)>,
    program_requested: bool,
    armed_for: Option<ActionContext>,
    watched_job: Option<WatchedTransfer>,
    staged: Option<(u32, tempfile::NamedTempFile)>,
}

struct WatchedTransfer {
    id: u64,
    image: (u32, u64),
    automatic: bool,
    reset: bool,
}

#[derive(Debug, PartialEq)]
enum Completion {
    Manual,
    Automatic { reset: bool },
    Failed,
}

impl FileWatch {
    pub(super) fn enable(&mut self, path: PathBuf) {
        self.disarm();
        self.enabled = true;
        self.path = path;
    }

    #[cfg(test)]
    pub(super) fn update_delta(&self) -> Option<i128> {
        self.update
    }

    pub(crate) fn current_crc(&self) -> Option<u32> {
        self.crc
    }

    pub(crate) fn request_program(&mut self, image: &Path, context: ActionContext) -> bool {
        if self.enabled && self.path == image {
            if self.armed_for.as_ref().is_some_and(|old| *old != context) {
                self.pause_automatic();
            }
            self.armed_for = Some(context);
            self.program_requested = true;
            return true;
        }
        false
    }

    pub(crate) fn pause_automatic(&mut self) {
        self.automatic = false;
        self.armed_for = None;
        self.program_requested = false;
        self.reset = false;
        self.staged = None;
        if let Some(job) = &mut self.watched_job {
            job.reset = false;
        }
        self.generation = self.generation.wrapping_add(1);
    }

    pub(crate) fn disarm(&mut self) {
        self.pause_automatic();
        self.enabled = false;
        self.watched_job = None;
        self.accepted = None;
        self.next = None;
        self.invalidate_image();
    }

    fn observe(&mut self, current: Stamp, crc: Option<u32>, now: Instant) {
        if let Some(crc) = crc {
            self.crc = Some(crc);
            self.accepted.get_or_insert((crc, current.len));
            self.stable = Some(current);
            self.candidate = None;
            self.update_notice();
        } else if self.stable != Some(current) {
            if self.stable.is_some() {
                self.program_requested = false;
            }
            self.staged = None;
            self.candidate = Some(current);
            self.next = Some(now + DEBOUNCE);
        } else {
            self.candidate = None;
        }
    }

    fn update_notice(&mut self) {
        self.update = self
            .stable
            .zip(self.crc)
            .zip(self.accepted)
            .filter(|((_, crc), (accepted, _))| crc != accepted)
            .map(|((stamp, _), (_, size))| i128::from(stamp.len) - i128::from(size));
    }

    fn invalidate_image(&mut self) {
        self.stable = None;
        self.candidate = None;
        self.crc = None;
        self.update = None;
        self.staged = None;
        self.program_requested = false;
    }

    fn completed(&mut self, task: Option<u64>, ok: bool) -> Option<Completion> {
        if Some(self.watched_job.as_ref()?.id) != task {
            return None;
        }
        let job = self.watched_job.take()?;
        if ok {
            self.accepted = Some(job.image);
        } else {
            self.pause_automatic();
        }
        self.update_notice();
        Some(if !ok {
            Completion::Failed
        } else if job.automatic && self.automatic {
            Completion::Automatic { reset: job.reset }
        } else {
            Completion::Manual
        })
    }
}

impl App {
    pub(super) fn poll_file_watch(&mut self, ctx: &egui::Context) {
        if !self.file_watch.enabled {
            return;
        }
        if Path::new(self.current_program_image().trim()) != self.file_watch.path {
            self.file_watch.disarm();
            return;
        }
        // A snapshot may have been queued before the destination was edited.
        if (self.file_watch.automatic || self.file_watch.program_requested)
            && self.file_watch.armed_for.as_ref() != Some(&self.action_context())
        {
            self.file_watch.pause_automatic();
            self.note = self
                .prefs
                .language
                .t(
                    "Programming paused because the destination changed.",
                    "烧录目标或配置已变更，已暂停烧录。",
                )
                .into();
        }
        let now = Instant::now();
        if !self.async_ops.in_flight(Operation::FileWatch)
            && self.file_watch.next.is_none_or(|next| now >= next)
        {
            let path = self.file_watch.path.clone();
            let candidate = self.file_watch.candidate;
            let generation = self.file_watch.generation;
            self.file_watch.next = Some(now + SCAN);
            self.run_async(
                Operation::FileWatch,
                move || match scan(&path, candidate) {
                    Ok(value) => Ok(Some(value)),
                    // Atomic linker replacement may briefly remove the file.
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                    Err(error) => Err(error.to_string()),
                },
                move |app, result| {
                    if app.file_watch.generation != generation || !app.file_watch.enabled {
                        return;
                    }
                    match result {
                        Ok(Some((current, crc))) => {
                            app.file_watch.observe(current, crc, Instant::now())
                        }
                        Ok(None) => app.file_watch.invalidate_image(),
                        Err(error) => {
                            app.file_watch.disarm();
                            app.error = Some(error);
                        }
                    }
                },
            );
        }
        if (self.file_watch.program_requested
            || (self.file_watch.automatic && self.file_watch.update.is_some()))
            && !self.async_ops.in_flight(Operation::FileWatch)
            && !self.async_ops.in_flight(Operation::ProjectOpen)
            && !self.async_ops.in_flight(Operation::PackImport)
            && !self.async_ops.in_flight(Operation::DfpImport)
            && self.file_watch.candidate.is_none()
            && self.transfer.is_none()
            && !self.modal_is_pending()
            && !ctx.memory(|memory| memory.top_modal_layer().is_some())
            && (self.file_watch.program_requested || self.auto_probe_available())
            && self.can_program_image()
        {
            if let Some((crc, image)) = self.file_watch.staged.take() {
                if let Some(stamp) = self
                    .file_watch
                    .stable
                    .filter(|_| self.file_watch.crc == Some(crc))
                {
                    let manual = std::mem::take(&mut self.file_watch.program_requested);
                    if let Some(id) = self.program_staged_image(image) {
                        self.file_watch.watched_job = Some(WatchedTransfer {
                            id,
                            image: (crc, stamp.len),
                            automatic: !manual,
                            reset: self.file_watch.reset,
                        });
                        self.file_watch.update = None;
                    } else {
                        self.file_watch.pause_automatic();
                    }
                }
            } else if let Some((stamp, crc)) = self.file_watch.stable.zip(self.file_watch.crc) {
                let generation = self.file_watch.generation;
                let path = self.file_watch.path.clone();
                self.run_async(
                    Operation::FileSnapshot,
                    move || stage_image(&path, stamp, crc).map_err(format_error),
                    move |app, result| {
                        if app.file_watch.generation != generation
                            || !(app.file_watch.automatic || app.file_watch.program_requested)
                            || app.file_watch.stable != Some(stamp)
                            || app.file_watch.crc != Some(crc)
                        {
                            return;
                        }
                        match result {
                            Ok(Some(image)) => app.file_watch.staged = Some((crc, image)),
                            Ok(None) => {
                                // Force a fresh stabilization pass even if metadata precision hid the change.
                                app.file_watch.invalidate_image();
                                app.file_watch.next = None;
                            }
                            Err(err) => {
                                app.file_watch.pause_automatic();
                                app.error = Some(err);
                            }
                        }
                    },
                );
            }
        }
    }

    fn auto_probe_available(&self) -> bool {
        !self.mission.agent_online
            && !self
                .mission
                .sessions
                .values()
                .any(|session| session.control_holder.is_some())
            && (!self.runtime.is_daemon()
                || (self.mission.approvals_allowed()
                    && self.mission.sessions_valid
                    && self
                        .mission
                        .sessions_refreshed
                        .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
                    && !self.async_ops.in_flight(Operation::Sessions)))
    }

    pub(crate) fn watch_flash_finished(&mut self, task: Option<u64>, ok: bool) {
        let l = self.prefs.language;
        match self.file_watch.completed(task, ok) {
            Some(Completion::Automatic { reset }) => {
                // A successful automatic build must not block the next build.
                self.transfer = None;
                self.note = l
                    .t(
                        "Automatic programming and verification complete.",
                        "自动烧录与校验完成。",
                    )
                    .into();
                if reset && self.auto_probe_available() {
                    self.request_target_reset();
                }
            }
            Some(Completion::Failed) => {
                self.note = l
                    .t(
                        "Automatic programming paused after failure or cancellation.",
                        "烧录失败或已取消，已暂停自动模式。",
                    )
                    .into();
            }
            Some(Completion::Manual) | None => {}
        }
    }

    pub(crate) fn file_watch_controls(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let path = PathBuf::from(self.current_program_image().trim());
        ui.horizontal_wrapped(|ui| {
            let mut watching = self.file_watch.enabled;
            if ui
                .add_enabled(
                    !path.as_os_str().is_empty(),
                    egui::Checkbox::new(&mut watching, l.t("Watch file", "监视固件文件")),
                )
                .changed()
            {
                if watching {
                    self.file_watch.enable(path.clone());
                } else {
                    self.file_watch.disarm();
                }
            }
            if self.file_watch.enabled {
                if ui
                    .checkbox(
                        &mut self.file_watch.automatic,
                        l.t("Automatically program changed image", "镜像变更后自动烧录"),
                    )
                    .changed()
                {
                    if self.file_watch.automatic {
                        self.file_watch.armed_for = Some(self.action_context());
                    } else {
                        self.file_watch.pause_automatic();
                    }
                }
                if self.file_watch.automatic {
                    ui.checkbox(
                        &mut self.file_watch.reset,
                        l.t("Reset after programming", "烧录后复位"),
                    );
                }
            }
        });
    }

    pub(super) fn file_watch_notice(&mut self, ctx: &egui::Context) {
        let Some(delta) = self.file_watch.update else {
            return;
        };
        let l = self.prefs.language;
        egui::TopBottomPanel::top("firmware-updated").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                let path = Path::new(&self.file_watch.path);
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                ui.label(format!(
                    "{} · {name} · {delta:+} B",
                    l.t("Firmware updated", "固件已更新")
                ));
                if kit::primary_enabled(
                    ui,
                    self.can_program_image()
                        && !self.modal_is_pending()
                        && !self.file_watch.program_requested
                        && self.file_watch.candidate.is_none(),
                    l.t("Program now", "立即烧录"),
                )
                .clicked()
                {
                    self.program_image();
                }
            });
        });
    }
}

#[cfg(test)]
mod tests;
