// SPDX-License-Identifier: BSD-3-Clause

use super::*;
pub(crate) use crate::shared::{
    form::{
        compact_probe_serial, file_field, format_error, manufacturer_label, manufacturer_select,
    },
    prefs::add_cjk_font,
};

pub(crate) fn preference_path() -> Option<PathBuf> {
    crate::shared::prefs::desktop_preference_path()
}

pub(crate) fn device_label(device: &probex_cortex::catalog::Device) -> String {
    device.processor.as_ref().map_or_else(
        || device.name.clone(),
        |processor| format!("{} · {processor}", device.name),
    )
}

pub(crate) fn report_flash_progress(
    tx: &Sender<Message>,
    phase: probex_core::FlashPhase,
    done: usize,
    total: usize,
) {
    report_segment_progress(tx, phase, done, total, 0, usize::MAX);
}

pub(crate) fn report_segment_progress(
    tx: &Sender<Message>,
    phase: probex_core::FlashPhase,
    done: usize,
    total: usize,
    completed: usize,
    segment_len: usize,
) {
    use probex_core::FlashPhase::*;
    let label = match phase {
        LoaderSetup => "LoaderSetup",
        Execute => "Execute",
        Compare => "Compare",
        Erase => "Erase",
        Program => "Program",
        Verify => "Verify",
        Cleanup => "Cleanup",
        Done => "FlashDone",
    };
    let _ = tx.send(Message::Progress(programmer::Progress::Stage(
        label, done, total,
    )));
    if matches!(phase, Program | Verify | Done) {
        let _ = tx.send(Message::TransferBytes(completed + done.min(segment_len)));
    }
}

pub(crate) fn transport_name(transport: TransportType) -> &'static str {
    match transport {
        TransportType::Jtag4Wire => "RISC-V JTAG",
        TransportType::Cjtag2WireOscan1 => "RISC-V cJTAG",
        TransportType::WchSdi => "WCH SDI",
        TransportType::WchRvswd => "WCH RVSWD",
        TransportType::ArmMemapDmi => "ARM MEM-AP DMI",
    }
}
