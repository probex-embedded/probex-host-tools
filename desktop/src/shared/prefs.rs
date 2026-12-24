// SPDX-License-Identifier: BSD-3-Clause

use std::{
    collections::BTreeMap,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{task_manager::TaskState, ui_kit as kit};

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub enum Language {
    #[default]
    English,
    Chinese,
}

impl Language {
    pub fn t(self, english: &'static str, chinese: &'static str) -> &'static str {
        match self {
            Self::English => english,
            Self::Chinese => chinese,
        }
    }
}

pub fn copied(l: Language) -> &'static str {
    l.t("Copied ✓", "已复制 ✓")
}

pub fn task_state_label(l: Language, state: TaskState) -> &'static str {
    match state {
        TaskState::Running => l.t("Running", "运行中"),
        TaskState::Completed => l.t("Completed", "已完成"),
        TaskState::Failed => l.t("Failed", "失败"),
        TaskState::Cancelled => l.t("Cancelled", "已取消"),
    }
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub enum Theme {
    #[default]
    Warm,
    Graphite,
    Navy,
    Forest,
    Contrast,
}

impl Theme {
    pub fn name(self, lang: Language) -> &'static str {
        match self {
            Self::Warm => lang.t("Warm white", "暖白"),
            Self::Graphite => lang.t("Graphite", "石墨"),
            Self::Navy => lang.t("Navy", "海军蓝"),
            Self::Forest => lang.t("Forest", "森林绿"),
            Self::Contrast => lang.t("High contrast", "高对比"),
        }
    }

    pub fn visuals(self) -> egui::Visuals {
        let rgb = Color32::from_rgb;
        let (canvas, surface, header, field, line, foreground, muted, accent) = match self {
            Self::Warm => (
                rgb(235, 240, 246),
                Color32::WHITE,
                rgb(242, 246, 251),
                rgb(246, 248, 252),
                rgb(206, 217, 231),
                rgb(21, 32, 49),
                rgb(88, 103, 124),
                rgb(26, 92, 184),
            ),
            Self::Graphite => (
                rgb(17, 20, 27),
                rgb(25, 30, 40),
                rgb(31, 37, 50),
                rgb(14, 17, 23),
                rgb(46, 54, 70),
                rgb(234, 238, 247),
                rgb(148, 161, 184),
                rgb(110, 168, 254),
            ),
            Self::Navy => (
                rgb(13, 21, 37),
                rgb(20, 32, 54),
                rgb(26, 41, 68),
                rgb(10, 17, 30),
                rgb(43, 65, 98),
                rgb(230, 239, 254),
                rgb(151, 174, 208),
                rgb(99, 203, 224),
            ),
            Self::Forest => (
                rgb(234, 242, 238),
                Color32::WHITE,
                rgb(242, 248, 245),
                rgb(244, 249, 246),
                rgb(200, 218, 208),
                rgb(18, 42, 33),
                rgb(74, 104, 89),
                rgb(20, 112, 74),
            ),
            Self::Contrast => (
                Color32::BLACK,
                rgb(12, 12, 12),
                rgb(24, 24, 24),
                rgb(20, 20, 20),
                rgb(136, 136, 136),
                Color32::WHITE,
                rgb(218, 218, 218),
                rgb(255, 225, 64),
            ),
        };
        let dark = matches!(self, Self::Graphite | Self::Navy | Self::Contrast);
        let mut visuals = if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        visuals.panel_fill = canvas;
        visuals.window_fill = surface;
        visuals.window_stroke = egui::Stroke::new(1_f32, line);
        visuals.window_corner_radius = egui::CornerRadius::same(kit::RADIUS_MD);
        visuals.menu_corner_radius = egui::CornerRadius::same(kit::RADIUS_SM + 1);
        visuals.slider_trailing_fill = true;
        visuals.window_shadow = egui::Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(if dark { 96 } else { 28 }),
        };
        visuals.popup_shadow = egui::Shadow {
            offset: [0, 4],
            blur: 12,
            spread: 0,
            color: Color32::from_black_alpha(if dark { 84 } else { 22 }),
        };
        visuals.faint_bg_color = header;
        visuals.extreme_bg_color = field;
        visuals.text_edit_bg_color = Some(if dark { field } else { surface });
        visuals.override_text_color = Some(foreground);
        visuals.weak_text_color = Some(muted);
        visuals.hyperlink_color = accent;
        visuals.selection.bg_fill = accent.linear_multiply(if dark { 0.24 } else { 0.13 });
        visuals.selection.stroke = egui::Stroke::new(1_f32, accent);
        let widgets = &mut visuals.widgets;
        for widget in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
            &mut widgets.open,
        ] {
            widget.corner_radius = egui::CornerRadius::same(kit::RADIUS_SM);
            widget.expansion = 0.;
            widget.fg_stroke.color = foreground;
            widget.bg_stroke = egui::Stroke::new(1_f32, line);
        }
        widgets.noninteractive.fg_stroke.color = foreground;
        widgets.noninteractive.bg_stroke.color = line;
        widgets.inactive.weak_bg_fill = surface;
        widgets.inactive.bg_fill = field;
        widgets.hovered.weak_bg_fill =
            surface.lerp_to_gamma(accent, if dark { 0.12 } else { 0.06 });
        widgets.hovered.bg_fill = field;
        widgets.hovered.bg_stroke.color = accent;
        widgets.active.weak_bg_fill = surface.lerp_to_gamma(accent, if dark { 0.18 } else { 0.11 });
        widgets.active.bg_stroke.color = accent;
        widgets.open.weak_bg_fill = field;
        visuals
    }
}

/// The main workbench and its appearance preview share this sidebar surface and marker.
pub fn desktop_sidebar_colors(theme: Theme, v: &egui::Visuals) -> (Color32, Color32) {
    let surface = match theme {
        Theme::Warm => v.window_fill.lerp_to_gamma(v.panel_fill, 0.30),
        Theme::Forest => v.panel_fill.lerp_to_gamma(v.hyperlink_color, 0.045),
        Theme::Graphite | Theme::Navy => v.faint_bg_color,
        Theme::Contrast => v.panel_fill,
    };
    let marker = if theme == Theme::Contrast {
        v.hyperlink_color
    } else {
        kit::SemanticPalette::from_visuals(v).warning
    };
    (surface, marker)
}

pub fn chrome_palette(theme: Theme) -> (Color32, Color32, Color32, Color32) {
    let rgb = Color32::from_rgb;
    match theme {
        Theme::Warm => (
            rgb(21, 34, 51),
            rgb(227, 236, 247),
            rgb(138, 160, 186),
            rgb(99, 203, 224),
        ),
        Theme::Forest => (
            rgb(18, 40, 34),
            rgb(226, 242, 235),
            rgb(134, 170, 156),
            rgb(84, 214, 158),
        ),
        Theme::Graphite => (
            rgb(12, 15, 21),
            rgb(232, 237, 246),
            rgb(136, 150, 172),
            rgb(110, 168, 254),
        ),
        Theme::Navy => (
            rgb(9, 15, 28),
            rgb(227, 236, 247),
            rgb(136, 160, 192),
            rgb(99, 203, 224),
        ),
        Theme::Contrast => (
            Color32::BLACK,
            Color32::WHITE,
            rgb(206, 206, 206),
            rgb(255, 225, 64),
        ),
    }
}

pub fn apply_chrome_visuals(
    ui: &mut egui::Ui,
    chrome: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
) {
    let visuals = ui.visuals_mut();
    visuals.dark_mode = true;
    visuals.override_text_color = Some(text);
    visuals.weak_text_color = Some(muted);
    visuals.hyperlink_color = accent;
    visuals.window_fill = chrome;
    visuals.window_stroke = egui::Stroke::new(1_f32, chrome.lerp_to_gamma(text, 0.22));
    visuals.selection.bg_fill = chrome.lerp_to_gamma(text, 0.13);
    visuals.selection.stroke = egui::Stroke::NONE;
    for (widget, mix) in [
        (&mut visuals.widgets.inactive, 0.),
        (&mut visuals.widgets.hovered, 0.09),
        (&mut visuals.widgets.active, 0.16),
        (&mut visuals.widgets.open, 0.12),
    ] {
        let fill = chrome.lerp_to_gamma(text, mix);
        widget.weak_bg_fill = fill;
        widget.bg_fill = fill;
        widget.bg_stroke = if mix == 0. {
            egui::Stroke::new(1_f32, chrome.lerp_to_gamma(text, 0.14))
        } else {
            egui::Stroke::new(1_f32, accent.linear_multiply(0.55))
        };
        widget.fg_stroke.color = text;
        widget.corner_radius = egui::CornerRadius::same(kit::RADIUS_SM);
    }
}

pub fn draw_appearance_controls(
    ui: &mut egui::Ui,
    l: Language,
    theme: &mut Theme,
    use_native_decorations: &mut bool,
    preview_sidebar: fn(Theme, &egui::Visuals) -> (Color32, Color32),
) -> (bool, bool) {
    let old_theme = *theme;
    let old_native = *use_native_decorations;
    ui.checkbox(
        use_native_decorations,
        l.t("Use system title bar", "使用系统原生标题栏"),
    );
    let card_w = 134_f32;
    let gap = ui.spacing().item_spacing.x;
    let cols = (((ui.available_width() + gap) / (card_w + gap)).floor() as usize).max(1);
    for chunk in [
        Theme::Warm,
        Theme::Graphite,
        Theme::Navy,
        Theme::Forest,
        Theme::Contrast,
    ]
    .chunks(cols)
    {
        ui.horizontal(|ui| {
            for &candidate in chunk {
                let preview = candidate.visuals();
                let active = *theme == candidate;
                ui.vertical(|ui| {
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(card_w, 71.), egui::Sense::click());
                    if response
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        *theme = candidate;
                    }
                    let painter = ui.painter();
                    let (chrome, chrome_accent) = preview_sidebar(candidate, &preview);
                    painter.rect_filled(rect, 8., preview.panel_fill);
                    let sidebar_rect = egui::Rect::from_min_size(
                        rect.left_top() + egui::vec2(4., 4.),
                        egui::vec2(28., 63.),
                    );
                    painter.rect_filled(sidebar_rect, 5., chrome);
                    painter.rect_filled(
                        egui::Rect::from_min_size(
                            rect.left_top() + egui::vec2(9., 9.),
                            egui::vec2(7., 7.),
                        ),
                        2.,
                        chrome_accent,
                    );
                    painter.rect_filled(
                        egui::Rect::from_min_size(
                            rect.left_top() + egui::vec2(8., 24.),
                            egui::vec2(20., 7.),
                        ),
                        3.,
                        chrome_accent,
                    );
                    let topbar_rect = egui::Rect::from_min_size(
                        rect.left_top() + egui::vec2(36., 4.),
                        egui::vec2(rect.width() - 40., 13.),
                    );
                    painter.rect_filled(topbar_rect, 3., preview.window_fill);
                    let card_rect = egui::Rect::from_min_size(
                        rect.left_top() + egui::vec2(38., 22.),
                        egui::vec2(rect.width() - 44., 43.),
                    );
                    painter.rect_filled(card_rect, 5., preview.window_fill);
                    painter.rect_filled(
                        egui::Rect::from_min_size(
                            card_rect.left_top(),
                            egui::vec2(card_rect.width(), 12.),
                        ),
                        egui::CornerRadius {
                            nw: 5,
                            ne: 5,
                            sw: 0,
                            se: 0,
                        },
                        preview.faint_bg_color,
                    );
                    painter.rect_stroke(
                        card_rect,
                        5.,
                        preview.window_stroke,
                        egui::StrokeKind::Inside,
                    );
                    for (y, width) in [(26_f32, 34_f32), (40., 62.), (52., 46.)] {
                        painter.rect_filled(
                            egui::Rect::from_min_size(
                                rect.left_top() + egui::vec2(45., y),
                                egui::vec2(width.min(card_rect.width() - 14.), 6.),
                            ),
                            3.,
                            if y == 26. {
                                preview.hyperlink_color
                            } else {
                                preview.window_stroke.color
                            },
                        );
                    }
                    let line = if active {
                        egui::Stroke::new(2_f32, ui.visuals().hyperlink_color)
                    } else {
                        ui.visuals().window_stroke
                    };
                    painter.rect_stroke(rect, 8., line, egui::StrokeKind::Inside);
                    ui.selectable_value(theme, candidate, candidate.name(l));
                });
            }
        });
    }
    (*theme != old_theme, *use_native_decorations != old_native)
}

pub fn apply_window_decorations(ctx: &egui::Context, native: bool) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(native));
    ctx.send_viewport_cmd(egui::ViewportCommand::Transparent(!native));
}

pub fn preference_path(file_name: &str) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base =
        std::env::var_os("HOME").map(|p| PathBuf::from(p).join("Library/Application Support"));
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")));
    Some(base?.join("ProbeX").join(file_name))
}

pub fn desktop_preference_path() -> Option<PathBuf> {
    preference_path("desktop.json")
}

#[cfg(target_os = "macos")]
fn macos_cjk_font() -> Option<(Vec<u8>, u32)> {
    // Core Text also resolves fonts installed under versioned MobileAsset paths.
    ["PingFangSC-Regular", "HiraginoSansGB-W3", "STHeitiSC-Light"]
        .into_iter()
        .find_map(|name| {
            let font = core_text::font::new_from_name(name, 14.0).ok()?;
            let path = font.copy_descriptor().font_path()?;
            let bytes = std::fs::read(path).ok()?;
            // A TTC can contain multiple regions and weights in any order.
            let count = ttf_parser::fonts_in_collection(&bytes).unwrap_or(1);
            let index = (0..count).find(|&index| {
                let Ok(face) = ttf_parser::Face::parse(&bytes, index) else {
                    return false;
                };
                face.names().into_iter().any(|record| {
                    record.name_id == ttf_parser::name_id::POST_SCRIPT_NAME
                        && record.to_string().as_deref() == Some(name)
                }) && "简体中文".chars().all(|ch| face.glyph_index(ch).is_some())
            })?;
            Some((bytes, index))
        })
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn resolves_chinese_system_font_without_fixed_path() {
    assert!(macos_cjk_font().is_some());
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::load_cjk_font;

#[cfg(not(target_os = "linux"))]
fn load_cjk_font() -> Option<(Vec<u8>, u32)> {
    if let Some(bytes) =
        std::env::var_os("PROBEX_CJK_FONT").and_then(|path| std::fs::read(path).ok())
    {
        return Some((bytes, 0));
    }
    #[cfg(target_os = "macos")]
    if let Some(font) = macos_cjk_font() {
        return Some(font);
    }
    let candidates = [
        (
            PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
            2,
        ),
        (
            PathBuf::from("/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf"),
            0,
        ),
        (PathBuf::from("/System/Library/Fonts/PingFang.ttc"), 0),
        (
            std::env::var_os("WINDIR").map_or_else(PathBuf::new, |dir| {
                PathBuf::from(dir).join("Fonts/msyh.ttc")
            }),
            0,
        ),
    ];
    candidates
        .into_iter()
        .find_map(|(path, index)| std::fs::read(path).ok().map(|bytes| (bytes, index)))
}

pub fn add_cjk_font(ctx: &egui::Context) -> bool {
    let Some((bytes, index)) = load_cjk_font() else {
        return false;
    };
    let mut definitions = FontDefinitions::default();
    let mut font = FontData::from_owned(bytes);
    font.index = index;
    definitions
        .font_data
        .insert("system-cjk".to_owned(), Arc::new(font));
    // Use a single face for Latin and Han text so they share a baseline.
    definitions
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "system-cjk".to_owned());
    definitions
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .push("system-cjk".to_owned());
    ctx.set_fonts(definitions);
    true
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct LegacyTargetWorkspaceSeed {
    pub spi_image: String,
    pub spi_address: String,
    pub spi_clock: Option<u32>,
    pub fpga_image: String,
    pub fpga_clock: u32,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct DesktopSeed {
    pub language: Language,
    pub theme: Theme,
    pub use_native_decorations: bool,
    pub target_profiles: BTreeMap<String, LegacyTargetWorkspaceSeed>,
}

impl DesktopSeed {
    pub fn load(path: Option<&Path>) -> Option<Self> {
        read_json_preferences(path)
    }

    pub fn first_non_empty_spi(&self) -> Option<&LegacyTargetWorkspaceSeed> {
        self.target_profiles.values().find(|entry| {
            !entry.spi_image.trim().is_empty()
                || !entry.spi_address.trim().is_empty()
                || entry.spi_clock.is_some()
        })
    }

    pub fn first_non_empty_fpga(&self) -> Option<&LegacyTargetWorkspaceSeed> {
        self.target_profiles
            .values()
            .find(|entry| !entry.fpga_image.trim().is_empty() || entry.fpga_clock != 0)
    }
}

pub fn read_json_preferences<T: DeserializeOwned>(path: Option<&Path>) -> Option<T> {
    let path = path?;
    let data = std::fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

pub fn write_json_preferences<T: Serialize>(path: &Path, prefs: &T) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(parent)?;
    let prefix = path.file_name().and_then(|name| name.to_str()).map_or_else(
        || "prefs.json.tmp.".to_owned(),
        |name| format!("{name}.tmp."),
    );
    let mut file = tempfile::Builder::new()
        .prefix(&prefix)
        .tempfile_in(parent)?;
    serde_json::to_writer_pretty(file.as_file_mut(), prefs)?;
    file.as_file_mut().flush()?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|err| err.error)?;
    Ok(())
}

pub struct PreferenceWriter<T> {
    pending: Arc<Mutex<Option<T>>>,
    wake: Option<mpsc::SyncSender<()>>,
    done: mpsc::Receiver<()>,
}

impl<T: Serialize + Send + 'static> PreferenceWriter<T> {
    pub fn new(path: Option<PathBuf>, on_error: impl Fn(String) + Send + 'static) -> Self {
        let pending = Arc::new(Mutex::new(None));
        let worker_pending = pending.clone();
        let (wake, requests) = mpsc::sync_channel(1);
        let (complete, done) = mpsc::channel();
        thread::spawn(move || {
            while requests.recv().is_ok() {
                let prefs = worker_pending.lock().expect("preferences mailbox").take();
                if let Some(prefs) = prefs {
                    let result = path
                        .as_deref()
                        .ok_or_else(|| {
                            io::Error::new(io::ErrorKind::NotFound, "Settings directory not found")
                        })
                        .and_then(|path| write_json_preferences(path, &prefs));
                    if let Err(error) = result {
                        on_error(error.to_string());
                    }
                }
            }
            let _ = complete.send(());
        });
        Self {
            pending,
            wake: Some(wake),
            done,
        }
    }

    pub fn schedule(&self, prefs: T) {
        if let Some(wake) = &self.wake {
            *self.pending.lock().expect("preferences mailbox") = Some(prefs);
            let _ = wake.try_send(());
        }
    }

    pub fn finish(&mut self) {
        self.wake.take();
        let _ = self.done.recv_timeout(Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    struct SamplePrefs {
        language: Language,
        value: u32,
    }

    #[test]
    fn write_json_preferences_replaces_atomically_without_temp_leftovers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ProbeX").join("spi-programmer.json");
        let first = SamplePrefs {
            language: Language::English,
            value: 1,
        };
        let second = SamplePrefs {
            language: Language::Chinese,
            value: 42,
        };
        write_json_preferences(&path, &first).unwrap();
        write_json_preferences(&path, &second).unwrap();
        let loaded: SamplePrefs = read_json_preferences(Some(&path)).unwrap();
        assert_eq!(loaded, second);
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
    }
}
