// SPDX-License-Identifier: BSD-3-Clause

use super::*;

impl App {
    pub(crate) fn handle_file_drop(&mut self, ctx: &egui::Context) {
        // A native drop bypasses egui's modal input capture.
        if self.program_mode == ProgrammerMode::Zynq && self.transfer.is_some() {
            return;
        }
        let (files, hovering) = ctx.input(|input| {
            (
                input.raw.dropped_files.clone(),
                !input.raw.hovered_files.is_empty(),
            )
        });
        if hovering {
            let l = self.prefs.language;
            let bounds = ctx.screen_rect().shrink(8.);
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("workspace-drop"),
            ));
            let tint = ctx.style().visuals.hyperlink_color;
            painter.rect_filled(bounds, 8., tint.gamma_multiply(0.15));
            painter.rect_stroke(
                bounds,
                8.,
                egui::Stroke::new(2_f32, tint),
                egui::StrokeKind::Inside,
            );
            painter.text(
                bounds.center_top() + egui::vec2(0., 40.),
                egui::Align2::CENTER_TOP,
                l.t(
                    "Drop a firmware, device pack, script or symbol file",
                    "拖入固件、设备包、脚本或符号文件",
                ),
                egui::FontId::proportional(16.),
                ctx.style().visuals.text_color(),
            );
        }
        for file in files {
            if let Some(path) = file.path {
                self.import_dropped_file(path);
            }
        }
    }

    fn import_dropped_file(&mut self, path: PathBuf) {
        let l = self.prefs.language;
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let value = path.display().to_string();
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".probex-project.json"))
        {
            self.load_project(path);
            return;
        }
        match (self.page, extension.as_str()) {
            _ if matches!(extension.as_str(), "pack" | "zip" | "pdsc" | "flm")
                || path.file_name().is_some_and(|n| n == "pack.json")
                || path.join("pack.json").is_file() =>
            {
                if self
                    .async_ops
                    .in_flight(super::async_ops::Operation::PackImport)
                {
                    self.error = Some(
                        l.t("A device pack is already loading.", "已有设备包正在载入。")
                            .into(),
                    );
                    return;
                }
                self.cortex.source = value.clone();
                self.load_cortex_pack(&path, None);
            }
            (Page::View, "elf" | "axf") if self.direct_watch.task.is_none() => {
                self.import_watch_elf(path)
            }
            (Page::Rtt, "elf" | "axf") if !self.rtt.active() => self.rtt.load_elf(path),
            (_, "svd") | (Page::Gdb | Page::Inspector, "xml") => {
                self.load_inspector_svd(path);
                self.inspector.show_peripherals();
                self.page = Page::Inspector;
            }
            (Page::Inspector, "elf" | "axf") => self.load_inspector_elf(path),
            (Page::Programmer, _) if self.program_mode == ProgrammerMode::Zynq => {
                if !super::pages::zynq::EXTENSIONS.contains(&extension.as_str()) {
                    self.error = Some(
                        l.t(
                            "Select a BIN, HEX, IHEX, MCS, ELF or AXF image",
                            "请选择 BIN、HEX、IHEX、MCS、ELF 或 AXF 镜像",
                        )
                        .into(),
                    );
                    return;
                }
                self.zynq.image = value.clone();
            }
            (Page::Programmer, "hpscript") => {
                self.cortex.script_path = value.clone();
                self.cortex.prepared = None;
            }
            (Page::Gdb, "hpscript") => self.gdb_script = value.clone(),
            (Page::Programmer, "elf" | "axf" | "hex" | "bin") => {
                if self.program_mode == ProgrammerMode::Hpm {
                    self.hpm_image = value.clone();
                } else {
                    self.cortex.firmware = value.clone();
                    self.cortex.prepared = None;
                }
            }
            _ => {
                self.error = Some(format!("{} · {value}", l.t(
                    "This page does not accept the file. Open its Programmer, RTT or GDB page first.",
                    "当前页面无法导入此文件。请先打开对应的烧录器、RTT 或 GDB 页面。",
                )));
                return;
            }
        }
        self.note = format!("{} · {value}", l.t("File selected", "已选文件"));
    }
}
