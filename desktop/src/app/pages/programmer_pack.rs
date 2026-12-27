// SPDX-License-Identifier: BSD-3-Clause

use super::super::*;
use crate::app::async_ops::Operation;
use probex_cortex::{development_boards::Board, pack_store::PackStore};

impl App {
    pub(crate) fn select_flash_method(&mut self, sequence: Option<usize>) {
        if let Some(index) = sequence {
            self.cortex.select_sequence(index);
        } else {
            self.error = self
                .select_cortex_device(self.cortex.device, Some(self.cortex.bank))
                .err();
        }
        self.reset_target_action_range();
    }

    pub(crate) fn select_cortex_device(
        &mut self,
        device: usize,
        bank: Option<usize>,
    ) -> Result<(), String> {
        self.target_actions.invalidate_confirmation();
        self.loader_generation = self.loader_generation.wrapping_add(1);
        self.loader_pending = false;
        let Some(bank) = self.cortex.select(device, bank)? else {
            return Ok(());
        };
        let catalog = self
            .cortex
            .catalog
            .clone()
            .ok_or("Missing target catalog")?;
        let generation = self.loader_generation;
        let tx = self.tx.clone();
        self.loader_pending = true;
        thread::spawn(move || {
            let _ = tx.send(Message::CortexLoader(
                generation,
                crate::task_manager::run_worker(|| catalog.loader(&bank).map(Box::new)),
            ));
        });
        Ok(())
    }

    pub(crate) fn apply_cortex_loader(
        &mut self,
        generation: u64,
        result: Result<Box<probex_cortex::flm::Loader>, String>,
    ) {
        if generation != self.loader_generation {
            return;
        }
        self.loader_pending = false;
        if self.cortex.dfp_sequence.is_some() {
            return;
        }
        match result {
            Ok(loader) => {
                let bank = self
                    .cortex
                    .catalog
                    .as_ref()
                    .and_then(|catalog| catalog.devices.get(self.cortex.device))
                    .and_then(|device| device.banks.get(self.cortex.bank));
                self.cortex.stack = bank.and_then(|b| b.stack_bytes).unwrap_or_else(|| {
                    programmer::default_stack(&loader, bank.and_then(|b| b.ram))
                });
                self.cortex.loader = Some(*loader);
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub(crate) fn load_saved_packs(paths: &[PathBuf]) -> (PackStore, Option<String>) {
        let mut store = PackStore::with_bundled();
        let mut errors = Vec::new();
        for path in paths {
            if let Err(error) = store.load_path(path) {
                errors.push(format!("{}: {error}", path.display()));
            }
        }
        (store, (!errors.is_empty()).then(|| errors.join("\n")))
    }

    pub(crate) fn load_cortex_pack(
        &mut self,
        path: &Path,
        target: Option<(&str, &str, Option<&str>, u8)>,
    ) {
        let mut paths = self.prefs.device_packs.clone();
        let path = if path.file_name().is_some_and(|n| n == "pack.json") {
            path.parent().unwrap_or(path)
        } else {
            path
        }
        .to_owned();
        let board = target
            .and(self.program_target.development_board())
            .filter(|board| board.allows_local_pack());
        let target = target.map(|(name, core, processor, ap)| {
            (
                name.to_owned(),
                core.to_owned(),
                processor.map(str::to_owned),
                ap,
            )
        });
        let selection = self.program_target.selection();
        self.run_async(
            Operation::PackImport,
            move || {
                let path = path.canonicalize().map_err(format_error)?;
                // Rebuild in preference order so replacing a file also removes its old rules.
                paths.retain(|old| old != &path);
                let (mut store, warning) = Self::load_saved_packs(&paths);
                let first = store.packs.len();
                store.load_path(&path)?;
                // Imported profiles are appended after replacing any earlier identities.
                let start = store.packs[first..]
                    .iter()
                    .rev()
                    .find(|p| p.device_count != 0)
                    .map(|p| store.catalog.devices.len() - p.device_count);
                let selected = if let Some((name, core, processor, ap)) = &target {
                    let first = start.ok_or("No devices in definition")?;
                    Some(pack_device(
                        &store.catalog,
                        first,
                        &path,
                        (name, core, processor.as_deref(), *ap),
                        board,
                    )?)
                } else {
                    start
                };
                paths.push(path);
                Ok::<_, String>((paths, store.catalog, selected, warning))
            },
            move |app, result| match result {
                Ok((paths, catalog, selected, warning)) => {
                    if !app.can_select_target() {
                        app.error =
                            Some("Finish the active target operation before loading a pack".into());
                        return;
                    }
                    let select_import = app.program_target.selection() == selection;
                    app.gdb_target.rebuild(&catalog, &app.boards, false);
                    app.program_target.rebuild(&catalog, &app.boards, true);
                    app.rtt_target.rebuild(&catalog, &app.boards, false);
                    app.cortex.catalog = Some(catalog);
                    if let Some(index) = selected.filter(|_| select_import) {
                        app.cortex.script_path.clear();
                        app.cortex.dfp_override = None;
                        if let Some(board) = board {
                            app.program_target.select_board_device(board, index);
                        } else {
                            app.program_target.select_device(index);
                        }
                    }
                    app.prefs.device_packs = paths;
                    app.error = app
                        .sync_target_selection(app.program_target.selection())
                        .err()
                        .or(warning);
                    app.save_prefs();
                }
                Err(error) => app.error = Some(error),
            },
        );
    }
}

fn pack_device(
    catalog: &Catalog,
    first: usize,
    path: &Path,
    (name, core, processor, ap): (&str, &str, Option<&str>, u8),
    board: Option<&Board>,
) -> Result<usize, String> {
    let selected = if let Some(board) = board {
        catalog
            .devices
            .iter()
            .enumerate()
            .skip(first)
            .filter(|(_, device)| {
                board.matches(device)
                    && device.core == core
                    && board.preferred_bank(device).is_some()
            })
            .max_by_key(|(_, device)| {
                (
                    device.processor.as_deref() == processor,
                    device.ap == ap,
                    device.name.eq_ignore_ascii_case(name),
                )
            })
            .map(|(index, _)| index)
    } else {
        catalog.devices[first..]
            .iter()
            .position(|d| {
                d.name.eq_ignore_ascii_case(name)
                    && d.core == core
                    && d.processor.as_deref() == processor
                    && d.ap == ap
            })
            .map(|offset| first + offset)
            .or_else(|| {
                catalog
                    .match_pack_device(name, core, processor)
                    .filter(|&i| i >= first && catalog.devices[i].ap == ap)
            })
    }
    .ok_or_else(|| {
        format!(
            "{} has no compatible Flashloader for {name} {core}",
            path.display()
        )
    })?;
    let device = catalog
        .devices
        .get(selected)
        .ok_or("No devices in definition")?;
    let bank = board
        .and_then(|board| board.preferred_bank(device))
        .unwrap_or(0);
    if let Some(bank) = device.banks.get(bank) {
        catalog.loader(bank)?;
    } else if board.is_none()
        && !device.dfp_flash.is_empty()
        && device.script.as_ref().is_some_and(Result::is_ok)
    {
        // DFP-sequence-only device without a separate FLM algorithm.
    } else {
        return Err("The selected definition has no Flashloader".into());
    }
    Ok(selected)
}
