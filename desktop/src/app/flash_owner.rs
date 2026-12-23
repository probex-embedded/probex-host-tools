// SPDX-License-Identifier: BSD-3-Clause

//! A failed loader loan lives inside its original Session, not inside a task's error string.
use super::App;
use crate::shared::prefs::Language;
use probex_proto::{LoaderLoanPhase, LoaderLoanStatus, ProbeKey};
use probex_runtime::RiscvFlashSession;
use std::sync::{Arc, Mutex};

struct Held<S> {
    id: String,
    key: Option<ProbeKey>,
    status: LoaderLoanStatus,
    _session: S,
}

// Only failed jobs live here. A healthy job releases the transport immediately.
struct Owners<S>(Mutex<Vec<Held<S>>>);
impl<S> Default for Owners<S> {
    fn default() -> Self {
        Self(Mutex::new(Vec::new()))
    }
}

impl<S> Owners<S> {
    fn status(&self, id: &str, key: impl FnOnce() -> Option<ProbeKey>) -> Option<LoaderLoanStatus> {
        let held = self.0.lock().unwrap();
        if held.is_empty() {
            return None;
        }
        let key = key();
        held.iter()
            .find(|h| match (&key, &h.key) {
                (Some(ProbeKey::Serial(a)), Some(ProbeKey::Serial(b))) => a == b,
                _ => (key.is_some() && key == h.key) || h.id == id,
            })
            .map(|h| h.status.clone())
    }

    fn open(
        &self,
        id: &str,
        key: &Option<ProbeKey>,
        language: Language,
        open: impl FnOnce() -> Result<S, String>,
    ) -> Result<S, String> {
        if let Some(status) = self.status(id, || key.clone()) {
            return Err(description(language, &status));
        }
        open()
    }

    fn retain_if_needed(
        &self,
        id: &str,
        key: &Option<ProbeKey>,
        session: S,
        loan: Option<LoaderLoanStatus>,
    ) -> Result<S, LoaderLoanStatus> {
        if let Some(status) = loan {
            self.0.lock().unwrap().push(Held {
                id: id.to_owned(),
                key: key.clone(),
                status: status.clone(),
                _session: session,
            });
            Err(status)
        } else {
            Ok(session)
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct FlashOwners(
    Arc<Owners<RiscvFlashSession>>,
    // UI tests inject the reported status only; a release build always queries the real owner.
    #[cfg(test)] pub(super) Option<(String, LoaderLoanStatus)>,
);

pub(super) struct FlashScope {
    owners: FlashOwners,
    id: String,
    key: Option<ProbeKey>,
    language: Language,
}

pub(super) fn description(l: Language, status: &LoaderLoanStatus) -> String {
    use LoaderLoanPhase::*;
    let phase = match status.failure_phase {
        Some(Setup) => l.t("setup", "加载器准备"),
        Some(Execution) => l.t("loader execution", "加载器执行"),
        Some(HaltConfirmation) => l.t("halt confirmation", "确认内核暂停"),
        Some(RamRestore) => l.t("RAM restoration", "恢复 RAM"),
        Some(RamVerification) => l.t("RAM verification", "校验 RAM"),
        Some(InstructionFence) => l.t("instruction fence", "指令同步"),
        Some(ContextRestore) => l.t("register restoration", "恢复寄存器"),
        None => l.t("stage unknown", "阶段未知"),
    };
    format!("Hart {} · {phase}. {}", status.owner_hart, l.t(
        "Desktop is holding the original Flash session and its RAM/register backup. Target operations on this probe are blocked. Exiting Desktop discards the backup; it does not restore the target.",
        "Desktop 已保留原 Flash 会话及 RAM/寄存器备份，这个探针的目标操作已暂停。退出 Desktop 会丢弃备份，不会恢复目标状态。"))
}

impl FlashOwners {
    pub(super) fn scope(
        &self,
        id: String,
        key: Option<ProbeKey>,
        language: Language,
    ) -> FlashScope {
        FlashScope {
            owners: self.clone(),
            id,
            key,
            language,
        }
    }
}

impl App {
    pub(super) fn flash_scope(&self) -> FlashScope {
        self.flash_owners.scope(
            self.selected.clone(),
            self.selected_probe_key(),
            self.prefs.language,
        )
    }

    pub(super) fn selected_flash_loan(&self) -> Option<LoaderLoanStatus> {
        #[cfg(test)]
        if let Some((_, status)) = self
            .flash_owners
            .1
            .as_ref()
            .filter(|(id, _)| id == &self.selected)
        {
            return Some(status.clone());
        }
        self.flash_owners
            .0
            .status(&self.selected, || self.selected_probe_key())
    }
}

impl FlashScope {
    pub(super) fn run<T>(
        &self,
        open: impl FnOnce() -> Result<RiscvFlashSession, String>,
        work: impl FnOnce(&mut RiscvFlashSession) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut session = self
            .owners
            .0
            .open(&self.id, &self.key, self.language, open)?;
        let result = crate::task_manager::run_worker(|| work(&mut session));
        let pending = session.pending_loader_loan();
        match self
            .owners
            .0
            .retain_if_needed(&self.id, &self.key, session, pending)
        {
            Ok(session) => {
                let value = result?;
                session.finish().map_err(super::format_error)?;
                Ok(value)
            }
            Err(status) => {
                let detail = description(self.language, &status);
                Err(match result {
                    Err(error) => format!("{error}\n{detail}"),
                    Ok(_) => detail,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct ProbeClaim(Arc<AtomicUsize>);
    impl Drop for ProbeClaim {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn loan() -> LoaderLoanStatus {
        LoaderLoanStatus {
            owner_hart: 0,
            borrowed_base: 0,
            borrowed_length: 4096,
            backup_session_only: true,
            failure_phase: Some(LoaderLoanPhase::RamVerification),
            last_observed_target_may_be_running: Some(false),
        }
    }

    #[test]
    fn failed_loan_keeps_the_claim_across_jobs_and_blocks_reopening_the_probe() {
        let owners = Arc::new(Owners::default());
        let dropped = Arc::new(AtomicUsize::new(0));
        let key = Some(ProbeKey::Serial("PX-1".into()));
        {
            let worker = owners.clone();
            let session = worker
                .open("USB 1:5", &key, Language::English, || {
                    Ok(ProbeClaim(dropped.clone()))
                })
                .unwrap();
            assert!(worker
                .retain_if_needed("USB 1:5", &key, session, Some(loan()))
                .is_err());
        }
        assert_eq!(dropped.load(Ordering::SeqCst), 0);
        let err = owners
            .open("USB 1:9", &key, Language::Chinese, || {
                panic!("must not open another claim")
            })
            .err()
            .unwrap();
        assert!(err.contains("校验 RAM") && err.contains("退出 Desktop"));
        assert!(owners.status("USB 1:5", || None).is_some());
        assert_eq!(
            owners.status("USB 1:20", || Some(ProbeKey::Serial("PX-2".into()))),
            None
        );
        drop(owners); // deliberate application close; no resume, reset, or retry
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn no_pending_loan_leaves_normal_release_and_next_job_unchanged() {
        let owners = Owners::default();
        let dropped = Arc::new(AtomicUsize::new(0));
        for _ in 0..2 {
            let claim = owners
                .open("usb", &None, Language::English, || {
                    Ok(ProbeClaim(dropped.clone()))
                })
                .unwrap();
            let released = owners.retain_if_needed("usb", &None, claim, None).unwrap();
            drop(released);
        }
        assert_eq!(dropped.load(Ordering::SeqCst), 2);
        assert!(owners.status("usb", || None).is_none());
    }
}
