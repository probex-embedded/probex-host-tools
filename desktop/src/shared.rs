// SPDX-License-Identifier: BSD-3-Clause

pub const APP_VERSION: &str = probex_proto::host_version(env!("CARGO_PKG_VERSION"));

pub fn brand_icon() -> eframe::egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/probex-128.png"))
        .expect("embedded ProbeX icon must be a valid PNG")
}

/// Handle version queries before opening a window or starting a probe session.
pub fn print_version_if_requested(name: &str, args: &[std::ffi::OsString]) -> bool {
    if matches!(args, [flag] if flag == "--version" || flag == "-V") {
        println!("{name} {APP_VERSION}");
        return true;
    }
    false
}

pub mod form;
pub mod prefs;
pub mod probe_host;
pub mod standalone;
pub mod transfer_ui;
