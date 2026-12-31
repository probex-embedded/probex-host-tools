// SPDX-License-Identifier: BSD-3-Clause

#[path = "target_picker.rs"]
mod target_picker;
pub(crate) use probex_desktop_ui::pinout;
pub(crate) use target_picker::{clock_label, Link, Picker, Selection, Target};
#[path = "target_selection.rs"]
mod target_selection;
pub(crate) use target_selection::RttTargetChoice;

mod flash_owner;
mod helpers;
mod helpers_hardware;
pub(crate) use helpers_hardware::*;
pub(crate) mod i18n;
mod jtag;
mod jtag_dialog;
mod jtag_profile;
pub(crate) use jtag::JtagUi;
mod launch;
pub(crate) use launch::Desktop;
mod prelude;
mod state;
pub(crate) use helpers::*;
pub(crate) use prelude::*;
pub(crate) use state::*;

mod async_ops;
mod command_palette;
mod console_dock;
mod core;
mod diagnostics;
mod discovery;
#[cfg(test)]
pub(crate) mod e2e_tests;
mod file_watch;
mod modals;
mod pages;
mod persistence;
mod project;
pub(crate) use persistence::{read_preferences, Preferences};
mod shell;
mod tasks;
mod tcp;
mod update;
mod workspace_import;

impl Drop for App {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::{compact_probe_serial, riscv_interface_features, Language, Preferences};

    #[test]
    fn brightness_is_carried_to_the_compact_usb_serial() {
        let previous = "PROBEXPRO0123456789ABCDEF";
        let current = "PXPRO-28C7D1AE";
        let mut prefs = Preferences::default();
        prefs.led_brightness.insert(previous.into(), 2);
        prefs.restore_brightness_for_compact_serials();
        assert_eq!(prefs.led_brightness.get(current), Some(&2));

        prefs.led_brightness.insert(current.into(), 5);
        prefs.restore_brightness_for_compact_serials();
        assert_eq!(prefs.led_brightness.get(current), Some(&5));
        assert_eq!(prefs.saved_led_brightness("PXLITE-28C7D1AE", true), Some(5));
        assert_eq!(prefs.saved_led_brightness("PXLITE-28C7D1AE", false), None);
        prefs.led_brightness.insert("PXLITE-28C7D1AE".into(), 7);
        assert_eq!(prefs.saved_led_brightness("PXLITE-28C7D1AE", true), Some(7));
        assert_eq!(compact_probe_serial("PROBEXPRO0001"), None);
    }

    #[test]
    fn riscv_interface_features_follow_the_debug_tunnel_and_transport() {
        let l = Language::English;
        let current = [(0x01, 1, 31)];
        assert_eq!(
            riscv_interface_features(l, &current, false),
            ["DMI", "DM", "Registers", "Memory", "SEGGER RTT"],
        );
        assert_eq!(
            riscv_interface_features(l, &current, true),
            ["DMI", "DM", "Registers", "Memory"],
        );
        assert_eq!(
            riscv_interface_features(l, &[(0x01, 1, 30)], false),
            ["DMI"]
        );
        assert!(riscv_interface_features(l, &[(0x02, 1, 1)], false).is_empty());
    }
}
