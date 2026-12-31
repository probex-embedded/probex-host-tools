// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use std::{
    collections::BTreeMap,
    io::{self, Write},
    sync::Mutex,
};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub(crate) language: Language,
    pub(crate) theme: Theme,
    pub(crate) last_tcp_address: String,
    #[serde(default)]
    pub(crate) device_packs: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) led_brightness: BTreeMap<String, u8>,
    #[serde(default)]
    pub(crate) program_target: Option<Selection>,
    #[serde(default)]
    pub(crate) gdb_target: Option<Selection>,
    #[serde(default)]
    pub(crate) rtt_target: Option<RttTargetChoice>,
    #[serde(default)]
    pub(crate) shared_target: Option<Selection>,
    #[serde(default)]
    pub(crate) recent_targets: Vec<Selection>,
    #[serde(default)]
    pub(crate) target_profiles: BTreeMap<String, TargetWorkspace>,
    #[serde(default)]
    pub(crate) use_native_decorations: bool,
    #[serde(default)]
    pub(crate) nav_collapsed: bool,
    pub(crate) console_dock_open: bool,
    pub(crate) console_dock_height: f32,
    pub(crate) show_uart: bool,
    pub(crate) console_macros: Vec<crate::rtt_ui::terminal::CommandMacro>,
    #[serde(default)]
    pub(crate) mcp_http_port: u16,
    #[serde(default)]
    pub(crate) mcp_http_require_auth: bool,
    #[serde(default)]
    pub(crate) mcp_http_token: String,
}

impl Preferences {
    #[cfg(feature = "embedded-mcp-http")]
    pub(crate) fn mcp_http_port_or_default(&self) -> u16 {
        if self.mcp_http_port == 0 {
            8765
        } else {
            self.mcp_http_port
        }
    }

    pub(crate) fn restore_brightness_for_compact_serials(&mut self) {
        let compact: Vec<_> = self
            .led_brightness
            .iter()
            .filter_map(|(serial, &percent)| compact_probe_serial(serial).map(|key| (key, percent)))
            .collect();
        for (serial, percent) in compact {
            self.led_brightness.entry(serial).or_insert(percent);
        }
    }

    pub(crate) fn saved_led_brightness(&self, serial: &str, hslink: bool) -> Option<u8> {
        self.led_brightness.get(serial).copied().or_else(|| {
            // Earlier HSLink Pro builds used a Pro prefix for the Lite product.
            let suffix = serial.strip_prefix("PXLITE-").filter(|_| hslink)?;
            self.led_brightness.get(&format!("PXPRO-{suffix}")).copied()
        })
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct TargetWorkspace {
    #[serde(skip_serializing_if = "Option::is_none")]
    ps_clock: Option<probex_devices::zynq::PsClock>,
    firmware_path: String,
    bin_base_address: String,
    clock_hz: Option<u32>,
    link: Option<Link>,
    code_flash_clock: Option<u32>,
    code_flash_transport: Option<TransportType>,
    gdb_port: u16,
    gdb_clock: Option<u32>,
    gdb_link: Option<Link>,
    gdb_script: String,
    target_script: String,
    svd_path: String,
    rtt: crate::rtt_ui::Workspace,
    hpm_image: String,
    hpm_address: String,
    hpm_clock: Option<u32>,
}

impl Preferences {
    pub(crate) fn remember_recent(&mut self, selection: Selection) {
        self.recent_targets.retain(|saved| saved != &selection);
        self.recent_targets.insert(0, selection);
        self.recent_targets.truncate(5);
    }
}

pub(crate) fn read_preferences() -> Preferences {
    preference_path()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default()
}

pub(crate) struct PreferenceWriter {
    pending: Arc<Mutex<Option<Preferences>>>,
    wake: Option<mpsc::SyncSender<()>>,
    done: mpsc::Receiver<()>,
}

impl PreferenceWriter {
    pub(crate) fn new(path: Option<PathBuf>, messages: Sender<Message>) -> Self {
        let pending = Arc::new(Mutex::new(None));
        let worker_pending = pending.clone();
        let (wake, requests) = mpsc::sync_channel(1);
        let (complete, done) = mpsc::channel();
        thread::spawn(move || {
            while requests.recv().is_ok() {
                let prefs = worker_pending.lock().expect("preferences mailbox").take();
                if let Some(prefs) = prefs {
                    let result = path
                        .as_deref()
                        .ok_or_else(|| {
                            io::Error::new(io::ErrorKind::NotFound, "Settings directory not found")
                        })
                        .and_then(|path| write_preferences(path, &prefs));
                    if let Err(error) = result {
                        let _ = messages.send(Message::PreferencesFailed(error.to_string()));
                    }
                }
            }
            let _ = complete.send(());
        });
        Self {
            pending,
            wake: Some(wake),
            done,
        }
    }

    fn schedule(&self, prefs: Preferences) {
        if let Some(wake) = &self.wake {
            *self.pending.lock().expect("preferences mailbox") = Some(prefs);
            let _ = wake.try_send(());
        }
    }

    pub(crate) fn finish(&mut self) {
        // Tests reopen the settings file immediately after shutdown. Wait for
        // the writer's completion signal even when sync_all exceeds the UI budget.
        #[cfg(test)]
        if self.wake.take().is_some() {
            self.done
                .recv_timeout(Duration::from_secs(15))
                .expect("preferences writer did not finish before reopening settings");
        }
        #[cfg(not(test))]
        {
            self.wake.take();
            let _ = self.done.recv_timeout(Duration::from_millis(500));
        }
    }
}

fn write_preferences(path: &Path, prefs: &Preferences) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(parent)?;
    let mut file = tempfile::Builder::new()
        .prefix("desktop.json.tmp.")
        .tempfile_in(parent)?;
    serde_json::to_writer_pretty(file.as_file_mut(), prefs)?;
    file.as_file_mut().flush()?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

impl App {
    pub(crate) fn save_prefs(&self) {
        self.prefs_writer.schedule(self.prefs.clone());
    }

    pub(crate) fn remember_workspace_if_due(&mut self) {
        if Instant::now() >= self.next_workspace_save {
            self.next_workspace_save = Instant::now() + Duration::from_millis(500);
            if self.record_target_workspace() {
                self.save_prefs();
            }
        }
    }

    pub(crate) fn record_target_workspace(&mut self) -> bool {
        if self.program_target.selection().is_none() {
            return false;
        }
        let Some(target) = &self.prefs.shared_target else {
            return false;
        };
        let workspace = if self.program_mode == ProgrammerMode::Zynq {
            TargetWorkspace {
                firmware_path: self.zynq.image.clone(),
                bin_base_address: self.zynq.address.clone(),
                clock_hz: Some(self.zynq.tck),
                link: Some(Link::ArmJtag),
                ps_clock: Some(self.zynq.ps_clock),
                ..Default::default()
            }
        } else {
            TargetWorkspace {
                firmware_path: self.cortex.firmware.clone(),
                bin_base_address: self.cortex.address.clone(),
                clock_hz: Some(self.cortex.clock_hz),
                link: Some(if self.cortex.jtag {
                    Link::ArmJtag
                } else {
                    Link::ArmSwd
                }),
                code_flash_clock: Some(self.code_flash_clock),
                code_flash_transport: Some(self.code_flash_transport),
                gdb_port: self.gdb_port,
                gdb_clock: Some(self.gdb_hz),
                gdb_link: self.gdb_link,
                gdb_script: self.gdb_script.clone(),
                target_script: self.cortex.script_path.clone(),
                svd_path: self.svd.clone(),
                rtt: self.rtt.workspace(),
                hpm_image: self.hpm_image.clone(),
                hpm_address: self.hpm_address.clone(),
                hpm_clock: Some(self.hpm_clock),
                ..Default::default()
            }
        };
        let key = target.workspace_key();
        if self.prefs.target_profiles.get(&key) == Some(&workspace) {
            return false;
        }
        self.prefs.target_profiles.insert(key, workspace);
        true
    }

    pub(crate) fn restore_target_workspace(&mut self) {
        let Some(workspace) = self
            .prefs
            .shared_target
            .as_ref()
            .and_then(|target| self.prefs.target_profiles.get(&target.workspace_key()))
            .cloned()
        else {
            return;
        };
        if self.program_mode == ProgrammerMode::Zynq {
            self.zynq.restore(
                workspace.firmware_path,
                workspace.bin_base_address,
                workspace.clock_hz,
                workspace.ps_clock,
            );
            return;
        }
        self.cortex.firmware = workspace.firmware_path;
        if !workspace.bin_base_address.trim().is_empty() {
            self.cortex.address = workspace.bin_base_address;
        }
        if let Some(clock) = workspace.clock_hz {
            self.cortex.clock_hz = clock;
        }
        if let Some(link) = workspace.link {
            self.cortex.jtag = link == Link::ArmJtag && self.cortex.supports_jtag();
        }
        self.cortex.script_path = workspace.target_script;
        if let Some(clock) = workspace.code_flash_clock {
            self.code_flash_clock = clock;
        }
        if let Some(transport) = workspace.code_flash_transport {
            self.code_flash_transport = transport;
        }
        if workspace.gdb_port != 0 {
            self.gdb_port = workspace.gdb_port;
        }
        if let Some(clock) = workspace.gdb_clock {
            self.gdb_hz = clock;
        }
        self.gdb_link = workspace.gdb_link;
        self.gdb_script = workspace.gdb_script;
        self.svd = workspace.svd_path;
        self.rtt.restore_workspace(workspace.rtt);
        self.hpm_image = workspace.hpm_image;
        if !workspace.hpm_address.trim().is_empty() {
            self.hpm_address = workspace.hpm_address;
        }
        if let Some(clock) = workspace.hpm_clock {
            self.hpm_clock = clock;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zynq_workspace_round_trips_alongside_other_targets() {
        let prefs: Preferences = serde_json::from_value(serde_json::json!({
            "target_profiles": {
                "ps": {
                    "firmware_path": "app.mcs",
                    "bin_base_address": "0xFC012000",
                    "clock_hz": 0,
                    "ps_clock": "Mhz50"
                },
                "arm": {"firmware_path": "other.axf", "clock_hz": 2_000_000}
            }
        }))
        .unwrap();
        let saved = serde_json::to_value(&prefs).unwrap();
        let ps = &saved["target_profiles"]["ps"];
        assert_eq!(ps["firmware_path"], "app.mcs");
        assert_eq!(ps["bin_base_address"], "0xFC012000");
        assert_eq!(ps["clock_hz"], 0);
        assert_eq!(ps["ps_clock"], "Mhz50");
        assert!(saved["target_profiles"]["arm"].get("ps_clock").is_none());
        let restored: Preferences = serde_json::from_value(saved).unwrap();
        assert!(prefs.target_profiles == restored.target_profiles);
        assert_eq!(restored.target_profiles["arm"].firmware_path, "other.axf");
    }

    #[test]
    fn sparse_workspace_preserves_addresses_and_distinguishes_automatic_clocks() {
        let ctx = egui::Context::default();
        let runtime = probex_runtime::RuntimeClient::with_responder(|_, _| IpcResponse::Probes {
            probes: vec![],
        });
        let mut app = App::with_daemon(
            &ctx,
            Preferences::default(),
            crate::daemon_control::DaemonSession::for_test(runtime),
            None,
        );
        let selection: Selection = serde_json::from_value(serde_json::json!({
            "vendor": "Test", "label": "Chip", "board": false, "arm": true,
        }))
        .unwrap();
        let key = selection.workspace_key();
        app.prefs.shared_target = Some(selection);
        app.cortex.address = "0x08000000".into();
        app.hpm_address = "0x80000000".into();
        app.cortex.clock_hz = 1_000_000;
        app.hpm_clock = 1_000_000;
        let sparse =
            serde_json::from_str(r#"{"bin_base_address":" ","hpm_clock":4000000}"#).unwrap();
        app.prefs.target_profiles.insert(key.clone(), sparse);
        app.restore_target_workspace();
        assert_eq!(app.cortex.address, "0x08000000");
        assert_eq!(app.hpm_address, "0x80000000");
        assert_eq!((app.cortex.clock_hz, app.hpm_clock), (1_000_000, 4_000_000));

        let automatic = serde_json::from_str(r#"{"clock_hz":0,"hpm_clock":0}"#).unwrap();
        app.prefs.target_profiles.insert(key, automatic);
        app.restore_target_workspace();
        assert_eq!((app.cortex.clock_hz, app.hpm_clock), (0, 0));
    }

    #[test]
    fn older_desktop_json_restores_without_new_fields() {
        let prefs: Preferences =
            serde_json::from_str(r#"{"language":"Chinese","theme":"Warm"}"#).unwrap();
        assert!(prefs.language == Language::Chinese);
        assert!(prefs.target_profiles.is_empty());
        assert!(prefs.recent_targets.is_empty());
        assert!(!prefs.use_native_decorations);
    }

    #[test]
    fn atomic_replace_persists_all_saved_workspace_options() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ProbeX").join("desktop.json");
        write_preferences(&path, &Preferences::default()).unwrap();
        let workspace = TargetWorkspace {
            firmware_path: "firmware.elf".into(),
            bin_base_address: "0x08000000".into(),
            gdb_port: 3339,
            svd_path: "part.svd".into(),
            rtt: crate::rtt_ui::Workspace {
                elf: Some("running.elf".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let prefs = Preferences {
            target_profiles: BTreeMap::from([("target".into(), workspace.clone())]),
            ..Default::default()
        };
        write_preferences(&path, &prefs).unwrap();
        let restored: Preferences = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(restored.target_profiles["target"] == workspace);
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
    }
}
