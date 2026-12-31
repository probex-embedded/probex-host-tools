// SPDX-License-Identifier: BSD-3-Clause

use super::*;

pub(super) fn riscv_operation(
    runtime: &RuntimeClient,
    probe: &str,
    config: RiscvBackend,
    action: TargetAction,
    work: &Work<'_>,
    owner: &crate::app::flash_owner::FlashScope,
) -> Result<String, String> {
    let l = work.language;
    let RiscvBackend {
        transport,
        clock,
        hart,
        flash,
    } = config;
    if matches!(action, TargetAction::Identify)
        && matches!(
            transport,
            TransportType::Jtag4Wire | TransportType::Cjtag2WireOscan1
        )
    {
        if transport == TransportType::Jtag4Wire && runtime.has_jtag_selector() {
            return crate::app::jtag::identify_jtag(runtime, probe, clock);
        }
        let opened = runtime
            .attach_raw(probe, transport, clock)
            .map_err(format_error)?;
        let scan = runtime.jtag_scan_idcodes(opened.session, 16);
        let release = runtime.clone().detach(opened.session, false);
        let ids = scan.map_err(format_error)?;
        release.map_err(format_error)?;
        if ids.is_empty() {
            return Err("No JTAG IDCODE received".into());
        }
        return Ok(format!("IDCODE {ids:08X?}"));
    }
    if let TargetAction::Erase(range) = action {
        let start = range.map_or_else(|| flash.base(), |range| Ok(range.start))?;
        let len = range.map_or(1, |range| range.size);
        let (base, loader) = flash.loader(start, len)?;
        owner.run(
            || {
                runtime
                    .open_riscv_flash(probe, transport, clock, hart)
                    .map_err(format_error)
            },
            |session| {
                work.cancel.check()?;
                session.select_loader(loader).map_err(format_error)?;
                session
                    .erase(base, range.map(|range| range.size), |done, total| {
                        work.report(programmer::Progress::Stage("Erase", done, total));
                        work.cancel
                            .check()
                            .map_err(probex_core::ProberError::Protocol)
                    })
                    .map_err(format_error)?;
                Ok(())
            },
        )?;
        return Ok(l.t("Erase complete.", "擦除完成。").into());
    }
    let wch_target = match &flash {
        RiscvFlash::Code(profile) => probex_proto::WchTarget::from_board(profile.name()),
        _ => None,
    };
    let open = || {
        runtime
            .open_target_checked(
                probe,
                TargetLink::Riscv { transport, hart },
                clock,
                wch_target,
            )
            .map_err(format_error)
    };
    if let TargetAction::Readback(range, path) = action {
        let (base, _) = flash.loader(range.start, range.size)?;
        let mapped = Range::new(base, range.size)?;
        return session_readback(open()?, mapped, &path, work);
    }
    let session = open()?;
    let message = match action {
        TargetAction::Identify => {
            if let Some(link) = session.wch_link() {
                format!("{transport:?} · {} Hz · {link}", session.clock_hz())
            } else {
                let width = session.riscv_xlen().map_err(format_error)?;
                format!("RISC-V · Hart {hart} · RV{width}")
            }
        }
        TargetAction::Reset => {
            let request = ResetRequest {
                kind: ResetKind::Ndm,
                halt: false,
                delay: ResetDelay {
                    min_ms: 0,
                    default_ms: 10,
                    max_ms: 500,
                },
                gpcr: None,
                writes: vec![],
            };
            session.reset_and_run(request).map_err(format_error)?;
            l.t("Target reset and running.", "目标已复位并运行。")
                .to_owned()
        }
        TargetAction::Readback(..) | TargetAction::Erase(_) => unreachable!(),
    };
    session.finish().map_err(format_error)?;
    Ok(message)
}

impl RiscvFlash {
    fn base(&self) -> Result<u32, String> {
        match self {
            Self::Xpi { board, address, .. } => {
                Ok(
                    probex_targets::xpi::bank_for_range(board, u64::from(number(address)?), 1)?
                        .config
                        .flash_base,
                )
            }
            Self::Code(_) => Ok(RiscvCodeFlash::BASE),
        }
    }

    fn loader(&self, base: u32, len: u32) -> Result<(u32, probex_core::FlashLoader), String> {
        match self {
            Self::Xpi {
                board, parameters, ..
            } => Ok((
                base,
                super::super::hpm::xpi_loader(
                    board,
                    u64::from(base),
                    len as usize,
                    parameters.as_ref(),
                )?,
            )),
            Self::Code(profile) => {
                let mapped = profile
                    .flash_address(u64::from(base), len as usize)
                    .ok_or("Range is outside Code Flash")?;
                Ok((
                    mapped,
                    probex_core::FlashLoader::with_bundled_image(&profile.manifest_reference())
                        .map_err(format_error)?,
                ))
            }
        }
    }
}
