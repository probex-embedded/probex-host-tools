// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use crate::task_manager::TaskKind;
use probex_proto::{BrokerEvent, ProbeKey};

const PROBE_POLL_INTERVAL: Duration = Duration::from_secs(2);
const DISCONNECT_DEBOUNCE: Duration = Duration::from_millis(300);

#[derive(Default)]
pub(crate) struct DiscoveryScan {
    manual_task: Option<u64>,
}

impl App {
    pub(crate) fn refresh(&mut self) {
        if self.tcp_mode {
            if self.selected.is_empty() {
                self.page = Page::Debugger;
                self.refresh_interfaces();
            } else if !self.pending {
                self.inspect();
            }
            return;
        }
        self.discover_probes();
        if let Some(scan) = &mut self.discovery_task {
            scan.manual_task.get_or_insert_with(|| {
                self.mission
                    .tasks
                    .begin_background(TaskKind::Discovery, "Discover USB probes")
            });
            self.pending = true;
        }
    }

    pub(crate) fn manual_refresh_pending(&self) -> bool {
        self.discovery_task
            .as_ref()
            .is_some_and(|scan| scan.manual_task.is_some())
    }

    fn discover_probes(&mut self) {
        if self.shutting_down
            || self.discovery_task.is_some()
            || self
                .async_ops
                .in_flight(super::async_ops::Operation::DaemonBinding)
        {
            return;
        }
        self.discovery_task = Some(DiscoveryScan::default());
        self.next_discovery = Instant::now() + PROBE_POLL_INTERVAL;
        let tx = self.tx.clone();
        let mut runtime = self.runtime.clone();
        thread::spawn(move || {
            let result =
                crate::task_manager::run_worker(|| runtime.list_probes().map_err(format_error));
            let _ = tx.send(Message::Debuggers(result));
        });
    }

    pub(crate) fn poll_usb_if_due(&mut self, focused: bool) {
        if self.shutting_down
            || self.discovery_task.is_some()
            || self
                .async_ops
                .in_flight(super::async_ops::Operation::DaemonBinding)
        {
            return;
        }
        let now = Instant::now();
        if self.rediscover_at.is_some_and(|at| now >= at) {
            self.rediscover_at = None;
            self.discover_probes();
        } else if now >= self.next_discovery
            && (!self.runtime.is_daemon() || (focused && !self.mission.tasks.is_any_probe_busy()))
        {
            self.discover_probes();
        }
    }

    pub(crate) fn apply_probe_inventory(&mut self, result: Result<Vec<ProbeInfo>, String>) {
        let Some(scan) = self.discovery_task.take() else {
            return;
        };
        let manual = scan.manual_task.is_some();
        self.finish_task(
            scan.manual_task,
            result.as_ref().map(|_| ()).map_err(Clone::clone),
        );
        if self.rediscover_at.is_some() {
            return;
        }
        match result {
            Ok(mut devices) => {
                // USB discovery cannot report the presence or absence of TCP probes.
                devices.extend(
                    self.devices
                        .iter()
                        .filter(|d| d.id.starts_with("tcp://"))
                        .cloned(),
                );
                let missing = self
                    .devices
                    .iter()
                    .filter(|old| {
                        !devices.iter().any(|probe| {
                            probe.id == old.id
                                && probe.vendor_id == old.vendor_id
                                && probe.product_id == old.product_id
                                && probe.serial_number == old.serial_number
                                && probe.port_path == old.port_path
                        })
                    })
                    .map(|probe| probe.id.clone())
                    .collect::<Vec<_>>();
                for id in missing {
                    self.probe_disappeared(&id);
                }
                self.devices = devices;
                if self.selected.is_empty() && !self.tcp_mode {
                    if let Some(id) = self.usb_selection() {
                        self.select_probe(id);
                    }
                } else if manual
                    || (self.hardware.is_none()
                        && self.inspection_task.is_none()
                        && !self.selected.is_empty()
                        && !self.selected.starts_with("tcp://"))
                {
                    self.inspect();
                }
            }
            Err(error) if manual => self.error = Some(error),
            Err(_) => {}
        }
    }

    pub(crate) fn selected_probe_key(&self) -> Option<ProbeKey> {
        self.devices
            .iter()
            .zip(probex_runtime::probe_keys(&self.devices))
            .find_map(|(device, key)| (device.id == self.selected).then_some(key))
    }

    pub(crate) fn handle_broker_event(&mut self, event: BrokerEvent) {
        if let BrokerEvent::ProbeDisconnected { probe, .. } = &event {
            if let Some(id) = inventory_id(&self.devices, probe).map(str::to_owned) {
                self.probe_disappeared(&id);
            }
            self.rediscover_at
                .get_or_insert_with(|| Instant::now() + DISCONNECT_DEBOUNCE);
        }
        self.mission.apply_event(event);
    }

    pub(crate) fn probe_disappeared(&mut self, id: &str) {
        if let Some(task) = self.mission.tasks.active_for(id) {
            self.cancel_probe_task(task.id);
        }
        self.hardware_cache.remove(id);
        self.devices.retain(|device| device.id != id);
        if self.selected == id {
            self.select_probe(String::new());
            self.note = self
                .prefs
                .language
                .t("Probe disconnected.", "探针已断开。")
                .into();
        }
    }
}

fn inventory_id<'a>(devices: &'a [ProbeInfo], key: &ProbeKey) -> Option<&'a str> {
    devices
        .iter()
        .zip(probex_runtime::probe_keys(devices))
        .find_map(|(device, probe)| (&probe == key).then_some(device.id.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disconnect_resolves_to_the_correct_inventory_id() {
        let device = ProbeInfo {
            id: "1:9".into(),
            label: "ProbeX".into(),
            vendor_id: 0x34b7,
            product_id: 0x8003,
            bus_id: "1".into(),
            port_path: vec![4],
            address: 9,
            serial_number: Some("PXPRO-12345678".into()),
            speed: None,
            manufacturer: None,
            product: None,
        };
        assert_eq!(
            inventory_id(&[device], &ProbeKey::Serial("PXPRO-12345678".into()),),
            Some("1:9")
        );
        assert_eq!(inventory_id(&[], &ProbeKey::Serial("other".into())), None);
    }
}
