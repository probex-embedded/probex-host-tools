// SPDX-License-Identifier: BSD-3-Clause

use super::{
    async_ops::Operation,
    jtag_dialog::JtagDialog,
    jtag_profile::{self, JtagProfile},
    *,
};
use crate::task_manager::{CancelToken, TaskKind};
use probex_runtime::{jtag_chain::JtagChain, JtagAction, RuntimeClient};

fn supports_chain(tunnels: &[(u8, u8, u8)]) -> bool {
    tunnels
        .iter()
        .any(|&(id, major, minor)| id == 1 && major == 1 && minor >= 32)
}

fn automatic(chain: &JtagChain, profile: Option<JtagProfile>) -> Option<JtagAction> {
    let expected = profile.map(JtagProfile::expected_idcode);
    if chain.layout == 0 {
        // A package layout is a hint. A board may add TAPs on either side.
        return profile?.matching_layout(chain).map(JtagAction::Verify);
    }
    match chain.verified().as_slice() {
        &[index] if expected.is_none_or(|id| id == chain.taps[index].idcode) => {
            Some(JtagAction::Select(index))
        }
        _ => None,
    }
}

/// Snapshot the selected probe and chip at task start. Only the worker owns the session.
pub(crate) struct JtagUi {
    tx: Sender<Message>,
    label: String,
    profile: Option<JtagProfile>,
}

impl JtagUi {
    pub(super) fn new(
        tx: &Sender<Message>,
        hardware: Option<&Hardware>,
        probe: &str,
        picker: &Picker,
        catalog: Option<&Catalog>,
        boards: &Boards,
    ) -> Option<Self> {
        if !supports_chain(&hardware?.tunnels) {
            return None;
        }
        let profile = picker
            .target()
            .and_then(|target| jtag_profile::for_target(target, catalog?, boards));
        let label = match picker.label() {
            Some(name) => format!("{probe} · {name}"),
            None => probe.to_owned(),
        };
        Some(Self {
            tx: tx.clone(),
            label,
            profile,
        })
    }

    pub(crate) fn bind(self, runtime: &RuntimeClient, cancel: &CancelToken) -> RuntimeClient {
        let cancel = cancel.clone();
        runtime
            .clone()
            .with_jtag_selector(move |chain, error| self.choose(chain, error, &cancel))
    }

    fn choose(
        &self,
        chain: &JtagChain,
        error: Option<&str>,
        cancel: &CancelToken,
    ) -> Result<JtagAction, String> {
        cancel.check()?;
        if error.is_none() {
            if let Some(action) = automatic(chain, self.profile) {
                return Ok(action);
            }
        }
        let (answer, rx) = mpsc::channel();
        let dialog = JtagDialog::new(
            chain.clone(),
            self.label.clone(),
            error.map(str::to_owned),
            self.profile.map(JtagProfile::expected_idcode),
            answer,
            cancel.clone(),
        );
        self.tx
            .send(Message::Jtag(Box::new(dialog)))
            .map_err(|_| "Desktop closed")?;
        loop {
            let result = rx.recv_timeout(Duration::from_millis(100));
            cancel.check()?;
            match result {
                Ok(action) => return Ok(action),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(JtagAction::Cancel),
                Err(mpsc::RecvTimeoutError::Timeout) => (),
            }
        }
    }
}

impl App {
    pub(crate) fn jtag_runtime(&self, picker: &Picker, cancel: &CancelToken) -> RuntimeClient {
        JtagUi::new(
            &self.tx,
            self.hardware.as_ref(),
            &self.selected,
            picker,
            self.cortex.catalog.as_deref(),
            &self.boards,
        )
        .map_or_else(|| self.runtime.clone(), |ui| ui.bind(&self.runtime, cancel))
    }

    pub(crate) fn jtag_profile_hint(&self, ui: &mut egui::Ui) {
        let (Some(target), Some(catalog)) =
            (self.program_target.target(), self.cortex.catalog.as_deref())
        else {
            return;
        };
        let Some(JtagProfile::Chain { active, taps }) =
            jtag_profile::for_target(target, catalog, &self.boards)
        else {
            return;
        };
        let bits: Vec<_> = taps.iter().map(|tap| tap.1).collect();
        let id = taps[active].0;
        kit::caption(
            ui,
            self.prefs
                .language
                .t("Chip profile · TDO → TDI", "芯片档案 · TDO → TDI"),
        );
        ui.monospace(format!("TAP {active} · 0x{id:08X} · IR {bits:?}"));
    }

    fn scan_clock(&self) -> Option<u32> {
        let info = self.hardware.as_ref()?;
        if !supports_chain(&info.tunnels) {
            return None;
        }
        let rates = Link::Riscv(TransportType::Jtag4Wire).clocks(&info.support);
        rates
            .iter()
            .copied()
            .min_by_key(|hz| hz.abs_diff(1_000_000))
    }

    pub(crate) fn jtag_scan_button(&self, ui: &mut egui::Ui, enabled: bool) -> bool {
        let l = self.prefs.language;
        let ready = self.scan_clock().is_some();
        let clicked = ui
            .add_enabled(
                ready && enabled && !self.async_ops.in_flight(Operation::TargetAction),
                egui::Button::new(l.t("Scan RISC-V JTAG chain", "扫描 RISC-V JTAG 链")),
            )
            .on_hover_text(l.t(
                "Connect to the selected DTM and release the probe after the test.",
                "测试与选定 DTM 的连接，完成后释放探针。",
            ))
            .clicked();
        if !ready {
            ui.weak(l.t(
                "Requires four-wire JTAG and RISC-V tunnel 1.32 or later.",
                "需要支持四线 JTAG 和 RISC-V 隧道 1.32 及以上版本的探针。",
            ));
        }
        if let Some((key, result)) = &self.jtag_result {
            if *key == self.identify_key() {
                match result {
                    Ok(message) => {
                        ui.monospace(message);
                    }
                    Err(error) => {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                }
            }
        }
        clicked
    }

    pub(crate) fn start_jtag_scan(&mut self) {
        let Some(clock) = self.scan_clock() else {
            return;
        };
        if self.async_ops.in_flight(Operation::TargetAction) {
            return;
        }
        let Some((task, cancel)) =
            self.begin_probe_task(TaskKind::TargetAction, "RISC-V JTAG", true)
        else {
            return;
        };
        self.jtag_result = None;
        let key = self.identify_key();
        let runtime = self.jtag_runtime(&self.program_target, &cancel);
        let probe = self.selected.clone();
        self.run_async(
            Operation::TargetAction,
            move || {
                cancel.check()?;
                identify_jtag(&runtime, &probe, clock)
            },
            move |app, result| {
                app.finish_task(
                    Some(task),
                    result.as_ref().map(|_| ()).map_err(Clone::clone),
                );
                if key == app.identify_key() {
                    app.jtag_result = Some((key, result));
                }
            },
        );
    }
}

pub(crate) fn identify_jtag(
    runtime: &RuntimeClient,
    probe: &str,
    clock: u32,
) -> Result<String, String> {
    let opened = runtime
        .attach_raw(probe, TransportType::Jtag4Wire, clock)
        .map_err(format_error)?;
    let scan = runtime.select_jtag_dtm(opened.session);
    let release = runtime.clone().detach(opened.session, false);
    let (chain, index) = scan.map_err(format_error)?;
    release.map_err(format_error)?;
    let ids = chain
        .taps
        .iter()
        .map(|tap| {
            if tap.idcode == 0 {
                "BYPASS".to_owned()
            } else {
                format!("0x{:08X}", tap.idcode)
            }
        })
        .collect::<Vec<_>>();
    Ok(format!(
        "DTM · TAP {index} · {}\nTDO → TDI · IR {:?}\n{}",
        ids[index],
        chain.lengths(),
        ids.join(" · ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use probex_runtime::jtag_chain::JtagTap;

    #[test]
    fn automatic_selection_uses_physical_index_and_checks_chip_identity() {
        let mut chain = JtagChain {
            generation: 1,
            ir_bits: 12,
            capture: 0x11,
            layout: 1,
            taps: vec![
                JtagTap {
                    idcode: 0,
                    ir_bits: 4,
                    state: 0,
                },
                JtagTap {
                    idcode: 0xa1234567,
                    ir_bits: 8,
                    state: 1,
                },
            ],
        };
        assert!(matches!(
            automatic(&chain, None),
            Some(JtagAction::Select(1))
        ));
        assert!(automatic(&chain, Some(JtagProfile::Dtm(0x10307a6d))).is_none());
        chain.taps[1].state = 0;
        assert!(automatic(&chain, None).is_none());
        assert!(!supports_chain(&[(1, 1, 31), (2, 1, 32)]));
        assert!(supports_chain(&[(1, 1, 33)]));
    }

    #[test]
    fn chip_layout_is_only_tried_once_on_a_matching_chain() {
        let profile = JtagProfile::Chain {
            active: 0,
            taps: &[(0x10307a6d, 5), (0x790007a3, 5)],
        };
        let mut chain = JtagChain {
            generation: 1,
            ir_bits: 10,
            capture: 0x25,
            layout: 0,
            taps: vec![
                JtagTap {
                    idcode: 0x10307a6d,
                    ir_bits: 0,
                    state: 2,
                },
                JtagTap {
                    idcode: 0x790007a3,
                    ir_bits: 0,
                    state: 2,
                },
            ],
        };
        assert!(
            matches!(automatic(&chain, Some(profile)), Some(JtagAction::Verify(bits)) if bits == [5, 5])
        );
        let (_, cancel) = crate::task_manager::ProbeTaskManager::default()
            .begin_probe("test", TaskKind::Identify, "JTAG", true)
            .unwrap();
        let (tx, rx) = mpsc::channel();
        let ui = JtagUi {
            tx,
            label: "test".into(),
            profile: Some(profile),
        };
        let retry = chain.clone();
        let stop = cancel.clone();
        let worker = thread::spawn(move || ui.choose(&retry, Some("rejected"), &stop));
        let _dialog = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        cancel.request_cancel();
        assert!(worker.join().unwrap().is_err());
        chain.taps[1].idcode = 0x10307a6d;
        assert!(automatic(&chain, Some(profile)).is_none());
        chain.taps[1].idcode = 0x790007a3;
        chain.capture = 0x05;
        assert!(automatic(&chain, Some(profile)).is_none());
    }
}
