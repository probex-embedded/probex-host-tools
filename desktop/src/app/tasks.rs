// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use crate::task_manager::TaskKind;

impl App {
    pub(crate) fn cancel_probe_task(&mut self, id: u64) {
        // The daemon connection is shared. Only emergency stop cancels every IPC request.
        self.dfp_queries.retain(|(task, _, _)| *task != Some(id));
        match self.mission.tasks.cancel(id) {
            Some(TaskKind::GdbServer) => {
                if let Some(server) = &self.gdb {
                    server.stop();
                }
            }
            Some(TaskKind::RttCapture) => self.rtt.stop(),
            Some(_) => {
                if let Some(job) = self.transfer.as_mut().filter(|job| job.task_id == Some(id)) {
                    job.fpga_confirmation = None;
                }
            }
            None => {}
        }
    }

    pub(crate) fn emergency_stop(&mut self) {
        self.file_watch.pause_automatic();
        self.cancel_probe_tasks();
        let runtime = self.runtime.clone();
        if runtime.is_daemon() {
            thread::spawn(move || {
                let _ = runtime.cancel_active_requests();
            });
        }
        self.note = self
            .prefs
            .language
            .t("Emergency stop requested.", "已请求紧急中止。")
            .into();
    }

    fn cancel_probe_tasks(&mut self) {
        let tasks = self
            .mission
            .tasks
            .probe_tasks()
            .map(|task| task.id)
            .collect::<Vec<_>>();
        for id in tasks {
            self.cancel_probe_task(id);
        }
    }

    pub(crate) fn shutdown(&mut self) {
        if std::mem::replace(&mut self.shutting_down, true) {
            return;
        }
        self.cancel_probe_tasks();
        self.jtag_queries.clear();
        self.uart.shutdown();
        self.rtt.recorder.finish();
        #[cfg(feature = "embedded-mcp-http")]
        if let Some(server) = &self.embedded_mcp {
            server.request_stop();
        }
        let deadline = Instant::now() + Duration::from_millis(800);
        while self.mission.tasks.is_any_probe_busy() && Instant::now() < deadline {
            self.poll();
            thread::park_timeout(Duration::from_millis(10));
        }
        if self.record_target_workspace() {
            self.save_prefs();
        }
        self.prefs_writer.finish();
    }
}
