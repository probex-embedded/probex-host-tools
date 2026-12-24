// SPDX-License-Identifier: BSD-3-Clause

use probex_desktop_ui::fpga;
use probex_desktop_ui::fpga_app::{load_preferences, FpgaApp};
use probex_desktop_ui::shared::standalone::StandaloneLauncher;

fn main() -> std::process::ExitCode {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if probex_desktop_ui::shared::print_version_if_requested(env!("CARGO_BIN_NAME"), &args) {
        return std::process::ExitCode::SUCCESS;
    }
    if !args.is_empty()
        && std::env::var_os("PROBEX_DEV_TOOL_BRIDGE").as_deref() != Some(std::ffi::OsStr::new("1"))
    {
        eprintln!("probex-fpga-programmer developer commands moved to `probex-cli dev ...`");
        return std::process::ExitCode::FAILURE;
    }
    let result = match args.as_slice() {
        [flag] if flag == "--fpga-catalog" => {
            use std::io::Write;
            std::io::stdout()
                .lock()
                .write_all(fpga::CATALOG_JSON.as_bytes())
                .map_err(|e| e.to_string())
        }
        [flag] if flag == "--check-fpga-backend" => fpga::check_backend(),
        [] => {
            let prefs = load_preferences();
            let native = prefs.use_native_decorations;
            let language = prefs.language;
            let theme = prefs.theme;
            let title = language.t("ProbeX FPGA Programmer", "ProbeX FPGA 烧录器");
            eframe::run_native(
                "ProbeX FPGA Programmer",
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
                        move |ctx, daemon| FpgaApp::build_shell(ctx, prefs, daemon),
                    )))
                }),
            )
            .map_err(|err| err.to_string())
        }
        _ => Err("Usage: probex-fpga-programmer [--fpga-catalog | --check-fpga-backend]".into()),
    };
    if let Err(error) = result {
        eprintln!("{error}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
