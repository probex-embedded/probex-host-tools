// SPDX-License-Identifier: BSD-3-Clause

#![cfg_attr(windows, windows_subsystem = "windows")]

pub(crate) use probex_desktop_ui::{daemon_control, shared, task_manager, ui_kit};

mod app;
#[cfg(feature = "embedded-mcp-http")]
mod embedded_mcp;
mod fault_decode;
mod mcp;
mod mission_control;
mod mission_view_model;
mod rtt;
mod rtt_ui;
mod uart;
mod uart_ui;
#[cfg(test)]
mod watch_test_runtime;

use std::path::Path;

fn brand_icon() -> eframe::egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/probex-128.png"))
        .expect("embedded ProbeX icon must be a valid PNG")
}

fn main() -> std::process::ExitCode {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if probex_desktop_ui::shared::print_version_if_requested(env!("CARGO_BIN_NAME"), &args) {
        return std::process::ExitCode::SUCCESS;
    }
    if !args.is_empty()
        && std::env::var_os("PROBEX_DEV_TOOL_BRIDGE").as_deref() != Some(std::ffi::OsStr::new("1"))
    {
        eprintln!("probex-desktop developer commands moved to `probex-cli dev ...`");
        return std::process::ExitCode::FAILURE;
    }
    let result = match args.as_slice() {
        [flag] if flag == "--list-debuggers" => list_debuggers(),
        [flag, id] if flag == "--identify-psoc6" => id.to_str().ok_or("Invalid debugger selector".to_owned())
            .and_then(|id| {
                let daemon = daemon_control::DaemonSession::open();
                let wire = daemon.client.open_cortex_wire(id).map_err(app::format_error)?;
                probex_cortex::programmer::identify_psoc6(wire)
            }).map(|info| println!("{info}")),
        [flag, program] if flag == "--check-mcp" => program.to_str().ok_or("Invalid MCP executable".to_owned())
            .and_then(|program| mcp::check(program, "any")).map(|catalog| println!("stdio handshake: {} tools", catalog.count)),
        [flag, path, rest @ ..] if flag == "--inspect-cortex" && rest.len() <= 2 => {
            inspect(Path::new(path), rest.first().and_then(|s| s.to_str()), rest.get(1).and_then(|s| s.to_str()))
        }
        [flag, path, device, rest @ ..] if flag == "--convert-dfp-script" && rest.len() <= 1 => {
            device.to_str().ok_or("Invalid DFP device name".to_owned())
                .and_then(|device| probex_cortex::catalog::export_dfp(Path::new(path), device, rest.first().and_then(|s| s.to_str())))
                .map(|script| print!("{script}"))
        }
        [flag, staging, output] if flag == "--compile-programmer-catalog" => {
            probex_cortex::catalog::compile_bundle(Path::new(staging), Path::new(output))
        }
        [flag, output, inputs @ ..] if flag == "--audit-dfp-scripts" && !inputs.is_empty() => {
            let inputs = inputs.iter().map(Path::new).collect::<Vec<_>>();
            probex_cortex::catalog::audit_scripts(Path::new(output), &inputs)
        }
        [] => {
            let prefs = app::read_preferences();
            let native = prefs.use_native_decorations;
            eframe::run_native(
                "ProbeX",
                eframe::NativeOptions {
                    // DWM already composites Windows frames. Keep input and
                    // completion events off the blocking swap interval.
                    vsync: !cfg!(target_os = "windows"),
                    viewport: eframe::egui::ViewportBuilder::default()
                        .with_app_id("probex-desktop")
                        .with_icon(brand_icon())
                        .with_inner_size([1220., 790.])
                        .with_min_inner_size([360., 270.])
                        .with_decorations(native)
                        .with_transparent(!native),
                    ..Default::default()
                },
                Box::new(move |cc| Ok(Box::new(app::Desktop::launch(&cc.egui_ctx, prefs)))),
            ).map_err(|e| e.to_string())
        }
        _ => Err("Usage: probex-desktop [--list-debuggers | --identify-psoc6 <debugger> | --check-mcp <executable> | --inspect-cortex <bundled|pack|pdsc|xml|flm> [device [bank index]] | --convert-dfp-script <pack|pdsc> <device> [processor] | --compile-programmer-catalog <staging directory> <output zip> | --audit-dfp-scripts <report.json> <DFP metadata directory>...]".into()),
    };
    if let Err(error) = result {
        eprintln!("{error}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

fn list_debuggers() -> Result<(), String> {
    for device in probex_transport_native::list_probes().map_err(|e| e.to_string())? {
        println!(
            "{} · {} · {:04x}:{:04x}",
            device.id, device.label, device.vendor_id, device.product_id
        );
    }
    Ok(())
}

fn inspect(path: &Path, device: Option<&str>, bank: Option<&str>) -> Result<(), String> {
    let catalog = if path == Path::new("bundled") {
        probex_cortex::catalog::Catalog::bundled_shared()
    } else {
        let mut store = probex_cortex::pack_store::PackStore::empty();
        store.load_path(path)?;
        store.catalog
    };
    if let Some(device) = device {
        let board = catalog.pack_board(device);
        let device = catalog
            .devices
            .iter()
            .filter(|d| board.map_or_else(|| d.name == device, |b| d.matches_pack_board(b)))
            .max_by_key(|d| !d.banks.is_empty())
            .ok_or_else(|| format!("Unknown Cortex-M device: {device}"))?;
        let index = match (bank, board) {
            (Some(value), _) => probex_cortex::number(value)? as usize,
            (None, Some(b)) => device
                .preferred_pack_bank(b)
                .ok_or("No matching board bank")?,
            _ => 0,
        };
        if board.is_some_and(|b| !device.board_allows_bank(b, index)) {
            return Err("Flash bank unavailable on this board".into());
        }
        if let Some(profile) = probex_core::RiscvCodeFlash::for_part(&device.name) {
            if index != 0 {
                return Err("Unknown Flash bank index".into());
            }
            let loader =
                probex_core::FlashLoader::with_bundled_image(&profile.manifest_reference())
                    .map_err(|e| e.to_string())?;
            let loan = loader.borrowed_range();
            let (size, sector, _) = profile.geometry();
            println!("{} · {} · ProbeX Code Flash", device.name, device.core);
            println!(
                "Flash {:#010x} ({size} bytes), sector {sector}, RAM {:#010x} + {:#x}",
                probex_core::RiscvCodeFlash::BASE,
                loan.base,
                loan.len
            );
            println!("Debug interfaces {:?}", profile.transports());
            return Ok(());
        }
        let bank = device.banks.get(index).ok_or("Unknown Flash bank index")?;
        let loader = catalog.loader(bank)?;
        let script = device.default_script()?;
        let settings = probex_cortex::programmer::Settings {
            security_state: None,
            debugger: String::new(),
            core: device.core.clone(),
            clock_hz: 1_000_000,
            link: probex_cortex::programmer::ArmLink::Swd,
            cpu_hz: device.clock_hz.unwrap_or(0),
            ap: device.ap,
            ram: bank.ram,
            stack_bytes: bank
                .stack_bytes
                .unwrap_or_else(|| probex_cortex::programmer::default_stack(&loader, bank.ram)),
            script,
            dfp_inputs: Default::default(),
        };
        let image = probex_cortex::image::Segment {
            region: probex_cortex::Range::new(bank.start, 16)?,
            bytes: vec![0; 16],
        };
        let binding = device.bind_flash(
            probex_cortex::programmer::FlashMethod::Flm(loader.clone(), bank.clone()),
            &settings,
        )?;
        probex_cortex::programmer::batch::prepare(&[binding], &[image], &[], &settings)?;
        println!(
            "{} · {} · {} · stack {} bytes",
            device.name, device.core, loader.name, settings.stack_bytes
        );
        println!(
            "Flash {:#010x} ({} bytes), page {}, RAM {:?}",
            bank.start,
            bank.size.unwrap_or(loader.flash.size),
            loader.page,
            bank.ram
        );
        println!(
            "Sectors {:?}, MEM-AP {}, script {}",
            loader.regions,
            device.ap,
            settings.script.is_some()
        );
    } else {
        for device in &catalog.devices {
            let native_code_flash = probex_core::RiscvCodeFlash::for_part(&device.name).is_some();
            println!(
                "{} · {} · {} · {} Flash banks",
                device.vendor,
                device.name,
                device.core,
                device.banks.len().max(usize::from(native_code_flash))
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires explicit PROBEX_PLUS_HANDLE and CH32X315, switches debug pins"]
fn desktop_plus_wch_hil() {
    app::e2e_tests::plus_wch_hil(probex_runtime::RuntimeClient::open());
}

#[test]
#[ignore = "requires PROBEX_TCP_HIL and a connected ProbeX Ethernet"]
fn desktop_tcp_inspect() {
    app::e2e_tests::tcp::desktop_tcp_inspect(probex_runtime::RuntimeClient::open());
}

#[test]
#[ignore = "requires PROBEX_TCP_HIL and a connected ProbeX Ethernet"]
fn desktop_lan_discovery_renders_real_probe() {
    app::e2e_tests::tcp::desktop_lan_discovery_renders_real_probe(
        probex_runtime::RuntimeClient::open(),
    );
}

#[test]
#[ignore = "requires PROBEX_TCP_HIL pointing at a ProbeX WiFi ESP32-C6"]
fn esp32c6_wifi_pinout_renders_real_probe() {
    app::e2e_tests::tcp::esp32c6_wifi_pinout_renders_real_probe(
        probex_runtime::RuntimeClient::open(),
    );
}
