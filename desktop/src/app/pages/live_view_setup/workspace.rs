// SPDX-License-Identifier: BSD-3-Clause

use super::*;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct WatchWorkspace {
    pub(crate) elf: Option<PathBuf>,
    variables: Vec<Variable>,
    hz: Option<u32>,
    method: Method,
    riscv: Option<bool>,
    hart: Option<u32>,
    ap: Option<u8>,
}

fn read_watch_elf(path: &Path) -> Result<(Arc<ElfImage>, Vec<SymbolSummary>), String> {
    let elf = ElfImage::load(path).map_err(format_error)?;
    if elf.is_64bit() {
        return Err("Direct Watch requires a 32-bit Arm or RISC-V ELF".into());
    }
    let symbols = elf
        .list_symbols(None, usize::MAX)
        .into_iter()
        .filter(|symbol| {
            symbol.kind == SymbolKind::Object
                && matches!(symbol.size, 1 | 2 | 4 | 8)
                && symbol.address != 0
                && u32::try_from(symbol.address).is_ok()
        })
        .take(4096)
        .collect();
    Ok((Arc::new(elf), symbols))
}

impl App {
    pub(crate) fn watch_workspace(&self) -> WatchWorkspace {
        WatchWorkspace {
            elf: (!self.direct_watch.path.is_empty())
                .then(|| PathBuf::from(&self.direct_watch.path)),
            variables: self.direct_watch.variables.clone(),
            hz: Some(self.direct_watch.hz),
            method: self.direct_watch.method,
            riscv: self.direct_watch.architecture,
            hart: self.direct_watch.hart,
            ap: self.direct_watch.ap,
        }
    }

    pub(crate) fn restore_watch_workspace(&mut self, workspace: WatchWorkspace) {
        self.direct_watch.reset_target();
        if let Some(rate) = workspace.hz {
            self.direct_watch.hz = rate.clamp(4, Method::Firmware.max_hz());
        }
        self.direct_watch.method = workspace.method;
        self.direct_watch.architecture = workspace.riscv;
        self.direct_watch.hart = workspace.hart;
        self.direct_watch.ap = workspace.ap;
        let variables: Vec<_> = workspace.variables.into_iter().take(SIGNAL_LIMIT).collect();
        self.direct_watch.variables = variables
            .iter()
            .filter(|v| !v.expression)
            .cloned()
            .collect();
        if let Some(path) = workspace.elf {
            self.read_watch_project_elf(path, variables);
        }
    }

    pub(crate) fn import_watch_elf(&mut self, path: PathBuf) {
        self.read_watch_project_elf(path, Vec::new());
    }

    fn read_watch_project_elf(&mut self, path: PathBuf, variables: Vec<Variable>) {
        if self.direct_watch.task.is_some() {
            return;
        }
        self.direct_watch.file_revision = self.direct_watch.file_revision.wrapping_add(1);
        let revision = self.direct_watch.file_revision;
        self.direct_watch.path = path.display().to_string();
        self.direct_watch.elf = None;
        self.direct_watch.symbols.clear();
        self.direct_watch
            .variables
            .retain(|variable| !variable.expression);
        self.read_latest(
            Operation::WatchSymbols,
            move || {
                let (elf, symbols) = read_watch_elf(&path)?;
                let mut warnings = Vec::new();
                let variables = variables
                    .into_iter()
                    .filter_map(|mut variable| {
                        if variable.expression {
                            match elf.resolve_variable(&variable.name) {
                                Ok(location) => variable.location = location,
                                Err(error) => {
                                    warnings.push(format!("{} · {error}", variable.name));
                                    return None;
                                }
                            }
                        }
                        Some(variable)
                    })
                    .collect::<Vec<_>>();
                Ok::<_, String>((path, elf, symbols, variables, warnings))
            },
            move |app, result| {
                if app.direct_watch.file_revision != revision {
                    return;
                }
                match result {
                    Ok((path, elf, symbols, variables, warnings)) => {
                        app.direct_watch.path = path.display().to_string();
                        app.direct_watch.elf = Some(elf);
                        app.direct_watch.symbols = symbols;
                        app.direct_watch.variables = variables;
                        if !warnings.is_empty() {
                            app.error = Some(warnings.join("\n"));
                        }
                    }
                    Err(error) => app.error = Some(error),
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_restores_watch_route_and_accepts_legacy_settings() {
        let ctx = egui::Context::default();
        let mut app = crate::app::e2e_tests::mock_app(&ctx);
        for (riscv, hart, ap) in [(true, Some(3), None), (false, None, Some(2))] {
            app.direct_watch.architecture = Some(riscv);
            app.direct_watch.hart = hart;
            app.direct_watch.ap = ap;
            let json = serde_json::to_vec(&app.watch_workspace()).unwrap();
            app.direct_watch.reset_target();
            app.restore_watch_workspace(serde_json::from_slice(&json).unwrap());
            assert_eq!(app.direct_watch.architecture, Some(riscv));
            assert_eq!(app.direct_watch.hart, hart);
            assert_eq!(app.direct_watch.ap, ap);
        }
        app.restore_watch_workspace(serde_json::from_str(r#"{"method":"poll","hz":80}"#).unwrap());
        assert!(
            app.direct_watch.architecture.is_none()
                && app.direct_watch.ap.is_none()
                && app.direct_watch.hart.is_none()
        );
        assert_eq!(app.direct_watch.effective_hz(), 80);
    }

    #[test]
    fn changing_target_discards_the_old_capture_and_keeps_display_preferences() {
        let mut watch = DirectWatch {
            path: "before.elf".into(),
            address: "0x80000000".into(),
            ap: Some(1),
            hart: Some(2),
            paused_at: Some(1.0),
            firmware_error: true,
            show_local: true,
            window_ms: 500.,
            ..Default::default()
        };
        watch.samples.push_back(ViewSample {
            time_ms: 1.,
            values: vec![Some(9.)],
        });
        watch.trigger.arm(50);
        let revision = watch.file_revision;
        watch.reset_target();
        assert_ne!(watch.file_revision, revision);
        assert!(watch.samples.is_empty() && !watch.trigger.armed());
        assert!(watch.path.is_empty() && watch.address.is_empty());
        assert!(watch.paused_at.is_none() && !watch.firmware_error);
        assert!(watch.ap.is_none() && watch.hart.is_none());
        assert!(watch.show_local);
        assert_eq!(watch.window_ms, 500.);
    }
}
