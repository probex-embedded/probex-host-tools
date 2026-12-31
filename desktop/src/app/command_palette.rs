// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use egui::{Key, KeyboardShortcut, Modifiers};

#[derive(Default)]
pub(crate) struct Palette {
    open: bool,
    focus: bool,
    query: String,
    selected: usize,
}

#[derive(Clone, Copy)]
enum Command {
    Palette,
    Dismiss,
    Dock,
    Target,
    OpenProject,
    SaveProject,
    ExportDiagnostics,
    Refresh,
    Program,
    Validate,
    Page(Page),
    Uart,
    Reset,
    Uf2,
    Recent(usize),
    Theme(Theme),
    Language(Language),
}

const SHORTCUTS: &[(Modifiers, Key, Command)] = &[
    (Modifiers::COMMAND, Key::K, Command::Palette),
    (Modifiers::COMMAND, Key::Backtick, Command::Dock),
    (
        Modifiers::COMMAND.plus(Modifiers::SHIFT),
        Key::T,
        Command::Target,
    ),
    (Modifiers::COMMAND, Key::R, Command::Refresh),
    (Modifiers::NONE, Key::F5, Command::Program),
    (
        Modifiers::COMMAND.plus(Modifiers::SHIFT),
        Key::B,
        Command::Validate,
    ),
    (Modifiers::COMMAND, Key::Num1, Command::Page(Page::Debugger)),
    (
        Modifiers::COMMAND,
        Key::Num2,
        Command::Page(Page::Programmer),
    ),
    (Modifiers::COMMAND, Key::Num3, Command::Page(Page::Gdb)),
    (Modifiers::COMMAND, Key::Num4, Command::Page(Page::Rtt)),
    (Modifiers::COMMAND, Key::Num5, Command::Page(Page::View)),
    (
        Modifiers::COMMAND,
        Key::Num6,
        Command::Page(Page::MissionControl),
    ),
    (Modifiers::NONE, Key::Escape, Command::Dismiss),
];

impl Command {
    fn title(self, l: Language) -> &'static str {
        match self {
            Self::Palette => l.t("Command palette", "命令面板"),
            Self::Dismiss => l.t("Close dialog", "关闭弹窗"),
            Self::Dock => l.t("Toggle docked console", "展开或收起停靠控制台"),
            Self::OpenProject => l.t("Open project file…", "打开项目文件…"),
            Self::SaveProject => l.t("Export project file…", "导出项目文件…"),
            Self::ExportDiagnostics => l.t("Export diagnostic bundle…", "导出诊断包…"),
            Self::Target => l.t("Choose target", "选择目标"),
            Self::Refresh => l.t("Refresh probes", "刷新探针"),
            Self::Program => l.t("Program & Verify", "烧录并校验"),
            Self::Validate => l.t("Validate image", "校验镜像"),
            Self::Page(page) => page.title(l),
            Self::Uart => l.t("Open UART console", "打开 UART 串口"),
            Self::Reset => l.t("Reset & Run", "复位并运行"),
            Self::Uf2 => l.t("Enter UF2 Bootloader…", "进入 UF2 Bootloader…"),
            Self::Theme(theme) => theme.name(l),
            Self::Language(Language::English) => "English",
            Self::Language(Language::Chinese) => "简体中文",
            Self::Recent(_) => l.t("Recent target", "最近使用的目标"),
        }
    }

    fn available(self, app: &App) -> bool {
        match self {
            Self::Program => app.page == Page::Programmer && app.can_program_image(),
            Self::Validate => app.page == Page::Programmer && app.can_validate_program_image(),
            Self::Reset => {
                app.page == Page::Programmer
                    && !app.program_mode.programming_only()
                    && app.program_target.target().is_some()
                    && app.hardware.is_some()
                    && !app.busy()
                    && !app.pending
            }
            Self::Uf2 => {
                app.hardware.is_some()
                    && !app.selected.starts_with("tcp://")
                    && !app.busy()
                    && !app.pending
            }
            Self::Target => app.can_select_target(),
            Self::Recent(_) => app.can_select_target() && !app.mission.tasks.is_any_probe_busy(),
            Self::Language(Language::Chinese) => app.cjk,
            _ => true,
        }
    }
}

pub(super) fn shortcut_help(ui: &mut egui::Ui, language: Language) {
    kit::card(ui, language.t("Keyboard shortcuts", "快捷键"), |ui| {
        egui::Grid::new("keyboard-shortcuts")
            .striped(true)
            .show(ui, |ui| {
                for &(modifiers, key, command) in SHORTCUTS {
                    ui.monospace(
                        ui.ctx()
                            .format_shortcut(&KeyboardShortcut::new(modifiers, key)),
                    );
                    ui.label(command.title(language));
                    ui.end_row();
                }
            });
    });
}

fn score(query: &str, text: &str) -> Option<usize> {
    if query.is_empty() || query == text {
        return Some(0);
    }
    if let Some(start) = text.find(query) {
        return Some(1 + start + text.len() - query.len());
    }
    let mut rest = text.chars();
    let mut skipped = 0;
    for letter in query.chars() {
        skipped += rest.position(|candidate| candidate == letter)?;
    }
    Some(100 + skipped)
}

fn shortcut_allowed(command: Command, typing: bool, terminal: bool) -> bool {
    if terminal {
        return matches!(command, Command::Palette | Command::Dock);
    }
    !typing
        || !matches!(
            command,
            Command::Program | Command::Validate | Command::Dismiss
        )
}

impl App {
    pub(super) fn modal_is_pending(&self) -> bool {
        self.commands.open
            || self.target_dialog.is_some()
            || self.transfer.is_some()
            || !self.dfp_queries.is_empty()
            || !self.jtag_queries.is_empty()
            || (self.mission.approvals_allowed() && !self.mission.pending_approvals.is_empty())
            || self.voltage_confirmation.is_some()
            || self.bootloader_confirmation.is_some()
            || self.inspector.has_confirmation()
    }

    pub(super) fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let focused = ctx.memory(|memory| memory.focused());
        let terminal = matches!(
            focused,
            Some(id) if id == egui::Id::new("rtt-console") || id == egui::Id::new("uart-console")
        );
        let typing =
            focused.is_some_and(|id| egui::text_edit::TextEditState::load(ctx, id).is_some());
        let modal =
            ctx.memory(|memory| memory.top_modal_layer().is_some()) || self.modal_is_pending();
        for &(modifiers, key, command) in SHORTCUTS {
            let palette_toggle = matches!(command, Command::Palette);
            if (self.commands.open && !palette_toggle)
                || (!self.commands.open && modal)
                || !shortcut_allowed(command, typing, terminal)
                || !command.available(self)
            {
                continue;
            }
            let pressed = ctx.input_mut(|input| {
                let index = input.events.iter().position(|event| matches!(event,
                    egui::Event::Key { key: actual, pressed: true, repeat: false, modifiers: actual_mods, .. }
                        if *actual == key && actual_mods.matches_exact(modifiers)));
                index.is_some_and(|index| { input.events.remove(index); true })
            });
            if pressed {
                self.execute_command(ctx, command);
                break;
            }
        }
    }

    fn execute_command(&mut self, ctx: &egui::Context, command: Command) {
        match command {
            Command::Palette => {
                self.commands.open = !self.commands.open;
                if self.commands.open {
                    self.commands.focus = true;
                    self.commands.query.clear();
                    self.commands.selected = 0;
                }
            }
            Command::Dismiss => self.commands.open = false,
            Command::Dock => self.toggle_console_dock(),
            Command::OpenProject => self.pick_project(),
            Command::SaveProject => self.export_project(),
            Command::ExportDiagnostics => self.export_diagnostics(),
            Command::Target => {
                if !matches!(
                    self.page,
                    Page::Programmer | Page::Gdb | Page::Rtt | Page::Inspector
                ) {
                    self.page = Page::Programmer;
                }
                self.open_target_dialog();
            }
            Command::Refresh => self.refresh(),
            Command::Program => self.program_image(),
            Command::Validate => self.validate_program_image(),
            Command::Page(page) => self.page = page,
            Command::Uart => {
                self.prefs.show_uart = true;
                self.page = Page::Rtt;
                self.save_prefs();
            }
            Command::Reset => self.request_target_reset(),
            Command::Uf2 => self.bootloader_confirmation = Some(self.selected.clone()),
            Command::Recent(index) => {
                if let Some(target) = self.prefs.recent_targets.get(index).cloned() {
                    self.page = Page::Programmer;
                    self.error = self.sync_target_selection(Some(target)).err();
                    self.save_prefs();
                }
            }
            Command::Theme(theme) => {
                self.prefs.theme = theme;
                kit::configure(ctx, theme.visuals());
                self.save_prefs();
            }
            Command::Language(language) => {
                self.prefs.language = language;
                self.save_prefs();
            }
        }
    }

    pub(super) fn command_palette(&mut self, ctx: &egui::Context) {
        if !self.commands.open {
            return;
        }
        let l = self.prefs.language;
        let commands = SHORTCUTS
            .iter()
            .map(|entry| entry.2)
            .filter(|command| !matches!(command, Command::Palette | Command::Dismiss))
            .chain([
                Command::Page(Page::Inspector),
                Command::Page(Page::Settings),
                Command::Page(Page::Help),
                Command::Page(Page::About),
                Command::Uart,
                Command::OpenProject,
                Command::SaveProject,
                Command::ExportDiagnostics,
                Command::Reset,
                Command::Uf2,
                Command::Language(Language::English),
                Command::Language(Language::Chinese),
            ])
            .chain(
                [
                    Theme::Warm,
                    Theme::Graphite,
                    Theme::Navy,
                    Theme::Forest,
                    Theme::Contrast,
                ]
                .map(Command::Theme),
            )
            .chain((0..self.prefs.recent_targets.len()).map(Command::Recent))
            .filter(|command| command.available(self))
            .map(|command| {
                let label = match command {
                    Command::Recent(index) => self.prefs.recent_targets[index].label().to_owned(),
                    Command::Theme(_) => format!("{} · {}", l.t("Theme", "主题"), command.title(l)),
                    _ => command.title(l).to_owned(),
                };
                (command, label)
            })
            .collect::<Vec<_>>();
        let mut execute = None;
        let modal = kit::window_modal(ctx, "command-palette").show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 36.).clamp(200., 480.));
            let (down, up, enter) = ui.input_mut(|input| {
                (
                    input.consume_key(Modifiers::NONE, Key::ArrowDown),
                    input.consume_key(Modifiers::NONE, Key::ArrowUp),
                    input.consume_key(Modifiers::NONE, Key::Enter),
                )
            });
            let input = ui.add(
                egui::TextEdit::singleline(&mut self.commands.query)
                    .desired_width(f32::INFINITY)
                    .hint_text(l.t(
                        "Search commands and recent targets",
                        "搜索命令和最近使用的目标",
                    )),
            );
            if std::mem::take(&mut self.commands.focus) {
                input.request_focus();
            }
            if input.changed() {
                self.commands.selected = 0;
            }
            let query = self.commands.query.trim().to_lowercase();
            let mut matched = commands
                .iter()
                .filter_map(|(command, label)| {
                    let best = [
                        label.as_str(),
                        command.title(Language::English),
                        command.title(Language::Chinese),
                    ]
                    .iter()
                    .filter_map(|name| score(&query, &name.to_lowercase()))
                    .min()?;
                    Some((best, *command, label))
                })
                .collect::<Vec<_>>();
            matched.sort_by_key(|hit| hit.0);
            let current = &mut self.commands.selected;
            if down {
                *current = current.saturating_add(1);
            }
            if up {
                *current = current.saturating_sub(1);
            }
            let scroll = down || up;
            *current = (*current).min(matched.len().saturating_sub(1));
            if enter {
                execute = matched.get(*current).map(|entry| entry.1);
            }
            egui::ScrollArea::vertical()
                .max_height(300.)
                .min_scrolled_height((matched.len().min(10) as f32 * 23.).max(55.))
                .show(ui, |ui| {
                    for (index, &(_, command, label)) in matched.iter().enumerate() {
                        let item = ui.selectable_label(index == *current, label);
                        if index == *current && scroll {
                            item.scroll_to_me(None);
                        }
                        if item.clicked() {
                            execute = Some(command);
                        }
                    }
                });
        });
        if let Some(command) = execute {
            self.commands.open = false;
            self.execute_command(ctx, command);
        } else if modal.should_close() {
            self.commands.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_search_ranks_exact_and_bilingual_matches_first() {
        assert!(score("gdb", "gdb") < score("gdb", "gdb server"));
        assert!(score("复位", "复位并运行") < score("复位", "复芯片位"));
        assert_eq!(score("uart", "usb"), None);
    }

    #[test]
    fn shortcuts_are_suppressed_while_text_edit_or_rtt_terminal_has_focus() {
        for (typing, terminal) in [(true, false), (false, true)] {
            assert!(!shortcut_allowed(Command::Program, typing, terminal));
            assert!(shortcut_allowed(Command::Palette, typing, terminal));
        }
        assert!(shortcut_allowed(Command::Program, false, false));
    }
}
