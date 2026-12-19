// SPDX-License-Identifier: BSD-3-Clause

use super::*;

pub(super) fn cortex_readback(
    runtime: &RuntimeClient,
    probe: &str,
    form: &CortexForm,
    range: Range,
    path: &Path,
    work: &Work<'_>,
) -> Result<String, String> {
    work.cancel.check()?;
    let settings = form.settings(probe.to_owned())?;
    let bank = form
        .catalog
        .as_ref()
        .and_then(|catalog| catalog.devices.get(form.device))
        .and_then(|device| device.banks.get(form.bank));
    let known = if let Some(region) = form.sequence_flash() {
        Some(region.region)
    } else if let (Some(loader), Some(bank)) = (form.loader.as_ref(), bank) {
        Some(programmer::flm_geometry(loader, bank, &settings)?)
    } else {
        form.loader.as_ref().map(|loader| loader.flash)
    };
    if !range.start.is_multiple_of(4)
        || !range.size.is_multiple_of(4)
        || !known.is_some_and(|flash| flash.contains(range))
    {
        return Err("Readback must be word-aligned and within the selected flash region".into());
    }
    let memory_ap = form
        .loader
        .as_ref()
        .and_then(|loader| loader.fixed)
        .map(|fixed| fixed.memory_ap);
    let wire = runtime.open_cortex_wire(probe).map_err(format_error)?;
    work.cancel.check()?;
    let mut arm = programmer::Arm::from_wire(
        wire,
        settings.clock_hz,
        settings.link,
        settings.ap,
        memory_ap,
    );
    arm.set_cancel_check(|| work.cancel.check());
    arm.set_dfp_inputs(settings.dfp_inputs.clone());
    let script = settings.script.as_ref();
    let mut globals = None;
    let mut report = |event| work.report(event);
    let mut note = None;
    let result = (|| {
        let dpidr = arm.attach(script, &mut globals, &mut report)?;
        if let Some(loader) = form.loader.as_ref().filter(|loader| loader.external_flash) {
            let bank = bank.ok_or("Select a Flash bank")?;
            arm.read_attached_flm(
                loader,
                bank,
                &settings,
                dpidr,
                programmer::FlashHooks {
                    script,
                    globals: &mut globals,
                    report: &mut report,
                },
                |read| {
                    let message = readback_to_file(path, range.size, work, |offset, size| {
                        read(range.start + offset, size as usize)
                    })?;
                    note = Some(message);
                    Ok(())
                },
            )
        } else {
            arm.read_with_flash_hooks(script, &mut globals, &mut report, |arm| {
                let message = readback_to_file(path, range.size, work, |offset, size| {
                    arm.read_bytes(range.start + offset, size as usize)
                })?;
                note = Some(message);
                Ok(())
            })
        }
    })();
    arm.disconnect(script, &mut globals, &mut report, result)?;
    Ok(note.unwrap_or_default())
}
