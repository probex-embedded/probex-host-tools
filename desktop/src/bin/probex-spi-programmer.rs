// SPDX-License-Identifier: BSD-3-Clause

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use probex_desktop_ui::shared::standalone::StandaloneLauncher;
use probex_desktop_ui::spi_app::{load_preferences, SpiApp};

fn main() -> std::process::ExitCode {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if probex_desktop_ui::shared::print_version_if_requested(env!("CARGO_BIN_NAME"), &args) {
        return std::process::ExitCode::SUCCESS;
    }
    let prefs = load_preferences();
    let native = prefs.use_native_decorations;
    let language = prefs.language;
    let theme = prefs.theme;
    let title = language.t("ProbeX SPI NOR Programmer", "ProbeX SPI NOR 烧录器");
    let result = eframe::run_native(
        "ProbeX SPI NOR Programmer",
        eframe::NativeOptions {
            vsync: !cfg!(target_os = "windows"),
            viewport: eframe::egui::ViewportBuilder::default()
                .with_app_id(env!("CARGO_BIN_NAME"))
                .with_icon(probex_desktop_ui::shared::brand_icon())
                .with_inner_size([1040., 700.])
                .with_min_inner_size([640., 460.])
                .with_decorations(native)
                .with_transparent(!native),
            ..Default::default()
        },
        Box::new(move |cc| {
            Ok(Box::new(StandaloneLauncher::launch(
                &cc.egui_ctx,
                native,
                language,
                theme,
                title,
                move |ctx, daemon| SpiApp::build_shell(ctx, prefs, daemon),
            )))
        }),
    )
    .map_err(|err| err.to_string());
    if let Err(error) = result {
        eprintln!("{error}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
