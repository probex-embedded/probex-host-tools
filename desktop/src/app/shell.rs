// SPDX-License-Identifier: BSD-3-Clause

use super::*;
use crate::shared::prefs::desktop_sidebar_colors;
use kit::icons::{nav_button, Icon, NavInk};

fn paint_brand(ui: &egui::Ui, rect: egui::Rect) {
    let key = egui::Id::new("probex-brand-texture");
    let texture: egui::TextureHandle = ui.ctx().data(|d| d.get_temp(key)).unwrap_or_else(|| {
        let icon = crate::brand_icon();
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [icon.width as usize, icon.height as usize],
            &icon.rgba,
        );
        let texture = ui
            .ctx()
            .load_texture("ProbeX", image, egui::TextureOptions::LINEAR);
        ui.ctx().data_mut(|d| d.insert_temp(key, texture.clone()));
        texture
    });
    ui.painter().image(
        texture.id(),
        rect,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        Color32::WHITE,
    );
}

// Calm monochrome navigation taxonomy; activity/approval dots carry the only status color.
fn navigation_inks(v: &egui::Visuals, marker: Color32) -> [NavInk; 3] {
    let (text, muted) = (v.text_color(), v.weak_text_color());
    let ink = |glyph, label| NavInk {
        glyph,
        label,
        marker,
    };
    [ink(muted, text), ink(muted, text), ink(muted, muted)]
}

fn toolbar_divider(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(1., 16.), egui::Sense::hover());
    ui.painter()
        .vline(rect.center().x, rect.y_range(), ui.visuals().window_stroke);
}

impl App {
    pub(crate) fn navigation(&mut self, ctx: &egui::Context, radius: u8) {
        let l = self.prefs.language;
        let compact = self.prefs.nav_collapsed || ctx.screen_rect().width() < 600.;
        let style = ctx.style();
        let v = &style.visuals;
        let (chrome, marker) = desktop_sidebar_colors(self.prefs.theme, v);
        let hairline = v.window_stroke;
        egui::SidePanel::left("main-navigation")
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(chrome)
                    .corner_radius(egui::CornerRadius {
                        sw: radius,
                        ..egui::CornerRadius::ZERO
                    })
                    .inner_margin(egui::Margin {
                        left: 0,
                        right: 0,
                        top: 4,
                        bottom: 4,
                    }),
            )
            .exact_width(if compact { 46. } else { 168. })
            .resizable(false)
            .show(ctx, |ui| {
                ui.visuals_mut().window_fill = chrome;
                ui.spacing_mut().item_spacing.y = 1.;
                let panel_rect = ui.max_rect();
                let full_x = panel_rect.left()..=panel_rect.right();
                ui.painter().vline(
                    panel_rect.right() - 0.5,
                    (panel_rect.top() - 4.)..=(panel_rect.bottom() + 4.),
                    hairline,
                );

                let [debug, observe, utilities] = navigation_inks(v, marker);
                let groups: &[(&str, NavInk, &[Page])] = &[
                    (
                        l.t("DEBUG", "核心调试"),
                        debug,
                        &[
                            Page::Debugger,
                            Page::Programmer,
                            Page::DfpPacks,
                            Page::Gdb,
                            Page::Rtt,
                        ],
                    ),
                    (
                        l.t("OBSERVE", "观测与协同"),
                        observe,
                        &[Page::View, Page::Inspector, Page::MissionControl],
                    ),
                ];
                for (index, &(group, ink, pages)) in groups.iter().enumerate() {
                    if index != 0 {
                        ui.add_space(6.);
                    }
                    if !compact {
                        ui.horizontal(|ui| {
                            ui.add_space(10.);
                            ui.label(
                                egui::RichText::new(group)
                                    .size(9.5)
                                    .strong()
                                    .color(v.weak_text_color()),
                            );
                        });
                    }
                    for &page in pages {
                        self.nav_item(ui, page, compact, ink);
                    }
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    self.nav_item(ui, Page::About, compact, utilities);
                    self.nav_item(ui, Page::Help, compact, utilities);
                    self.nav_item(ui, Page::Settings, compact, utilities);
                    ui.add_space(3.);
                    let sep_y = ui.cursor().bottom() - 2.;
                    ui.painter().hline(full_x, sep_y, hairline);
                    ui.add_space(3.);
                });
            });
    }

    fn nav_item(&mut self, ui: &mut egui::Ui, page: Page, compact: bool, ink: NavInk) {
        let palette = kit::SemanticPalette::from_visuals(ui.visuals());
        let approvals =
            (!self.mission.pending_approvals.is_empty()).then(|| self.mission.approvals_allowed());
        let badge = sidebar_badge(
            page,
            self.gdb.as_ref().is_some_and(|server| !server.stopped()),
            self.rtt.connected() || self.uart.active(),
            self.direct_watch.task.is_some()
                || (self.mission.agent_online && !self.mission.view_samples.is_empty()),
            approvals,
            palette,
        );
        if nav_button(
            ui,
            page.icon(),
            page.title(self.prefs.language),
            compact,
            self.page == page,
            badge,
            ink,
        )
        .clicked()
        {
            self.page = page;
        }
    }

    pub(crate) fn connection_header(&mut self, ctx: &egui::Context) {
        let l = self.prefs.language;
        let width = ctx.available_rect().width();
        let compact = width < 700.;
        let narrow = width < 820.;
        let probe_width = if compact {
            106.
        } else if narrow {
            114.
        } else if width < 960. {
            152.
        } else {
            208.
        };
        let radius = if self.prefs.use_native_decorations {
            0
        } else {
            kit::window_radius(ctx)
        };
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let v = ctx.style().visuals.clone();
        egui::TopBottomPanel::top("devices")
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(v.faint_bg_color)
                    .corner_radius(egui::CornerRadius {
                        nw: radius,
                        ne: radius,
                        ..egui::CornerRadius::ZERO
                    })
                    .inner_margin(egui::Margin::symmetric(8, 5)),
            )
            .show(ctx, |ui| {
                let mut selection = self.selected.clone();
                let mut mode = None;
                let colors = kit::SemanticPalette::from_visuals(ui.visuals());
                let inactive = self
                    .async_ops
                    .in_flight(super::async_ops::Operation::DaemonBinding);
                ui.spacing_mut().item_spacing = egui::vec2(5., 0.);
                let row = ui
                    .horizontal(|ui| {
                        ui.set_height(kit::CONTROL_HEIGHT);
                        let (logo_rect, logo_resp) = ui.allocate_exact_size(
                            egui::vec2(22., 22.),
                            egui::Sense::click_and_drag(),
                        );
                        paint_brand(ui, logo_rect);
                        if !self.prefs.use_native_decorations {
                            kit::handle_window_drag(ui, &logo_resp, maximized);
                        }
                        if logo_resp
                            .on_hover_text(l.t("Toggle sidebar", "展开或收起侧栏"))
                            .clicked()
                        {
                            self.prefs.nav_collapsed = !self.prefs.nav_collapsed;
                            self.save_prefs();
                        }
                        if !compact {
                            ui.label(
                                egui::RichText::new("ProbeX")
                                    .strong()
                                    .size(12.5)
                                    .color(v.strong_text_color()),
                            );
                        }
                        toolbar_divider(ui);
                        let name = self.selected_debugger().map_or_else(
                            || {
                                if self.tcp_mode {
                                    l.t("TCP · Connect", "TCP · 连接")
                                } else {
                                    l.t("USB · Select", "USB · 选择")
                                }
                                .to_owned()
                            },
                            super::tcp::label,
                        );
                        ui.add_enabled_ui(!inactive, |ui| {
                            ComboBox::from_id_salt("device")
                                .width(probe_width)
                                .truncate()
                                .selected_text(&name)
                                .show_ui(ui, |ui| {
                                    let mut tcp = self.tcp_mode;
                                    if ui
                                        .add_enabled_ui(!self.busy() && !self.pending, |ui| {
                                            kit::segmented(
                                                ui,
                                                &mut tcp,
                                                &[(false, "USB"), (true, "TCP")],
                                            )
                                        })
                                        .inner
                                    {
                                        mode = Some(tcp);
                                        ui.close();
                                    }
                                    ui.separator();
                                    let discovered = self.discovered_probes();
                                    let mut visible = self
                                        .devices
                                        .iter()
                                        .chain(&discovered)
                                        .filter(|d| d.id.starts_with("tcp://") == self.tcp_mode)
                                        .peekable();
                                    if !tcp && visible.peek().is_none() {
                                        ui.label(l.t("No USB probes found", "未找到 USB 探针"));
                                    }
                                    for device in visible {
                                        ui.selectable_value(
                                            &mut selection,
                                            device.id.clone(),
                                            super::tcp::label(device),
                                        );
                                    }
                                    if self.tcp_mode
                                        && ui
                                            .button(
                                                l.t(
                                                    "Address or LAN scan…",
                                                    "输入地址或扫描局域网…",
                                                ),
                                            )
                                            .clicked()
                                    {
                                        mode = Some(true);
                                        ui.close();
                                    }
                                })
                                .response
                                .on_hover_text(name);
                        });
                        if ui
                            .add_enabled_ui(!inactive && !self.manual_refresh_pending(), |ui| {
                                icon_button(
                                    ui,
                                    Icon::Refresh,
                                    l.t("Refresh probes", "刷新探针"),
                                    false,
                                )
                            })
                            .inner
                            .clicked()
                        {
                            self.refresh();
                        }
                        let (status_text, status_color) = match &self.hardware {
                            Some(hw) => match hw.voltage.filter(|v| v.vref_valid) {
                                Some(v) => (
                                    format!("VTref {:.2} V", f32::from(v.vref_mv) / 1000.),
                                    colors.success,
                                ),
                                None => (l.t("Connected", "已连接").to_owned(), colors.success),
                            },
                            None if self.pending => {
                                (l.t("Checking", "检测中").to_owned(), colors.warning)
                            }
                            None => (l.t("Offline", "未连接").to_owned(), v.weak_text_color()),
                        };
                        egui::Frame::new()
                            .fill(v.window_fill)
                            .stroke(v.window_stroke)
                            .corner_radius(egui::CornerRadius::same(kit::RADIUS_SM))
                            .inner_margin(egui::Margin::symmetric(7, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(status_text)
                                        .monospace()
                                        .size(11.5)
                                        .color(status_color),
                                );
                            });
                        if self.target_picker().is_some() {
                            toolbar_divider(ui);
                            self.target_header(ui);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !self.prefs.use_native_decorations {
                                ui.scope(|ui| {
                                    ui.spacing_mut().item_spacing.x = 2.;
                                    kit::window_controls(
                                        ui,
                                        maximized,
                                        self.window_close_allowed(),
                                        [
                                            l.t("Minimize", "最小化"),
                                            if maximized {
                                                l.t("Restore", "还原")
                                            } else {
                                                l.t("Maximize or restore", "最大化或还原")
                                            },
                                            if self.window_close_allowed() {
                                                l.t("Close", "关闭")
                                            } else {
                                                l.t(
                                                    "Cancel the running operation before closing.",
                                                    "请先取消正在运行的操作，再关闭窗口。",
                                                )
                                            },
                                        ],
                                    );
                                });
                                toolbar_divider(ui);
                            }
                            if icon_button(
                                ui,
                                Icon::Dock,
                                l.t("Toggle docked console", "展开或收起停靠控制台"),
                                self.prefs.console_dock_open,
                            )
                            .clicked()
                            {
                                self.toggle_console_dock();
                            }
                            let ai_label = if narrow {
                                "AI"
                            } else if self.mission.recent_agent_activity(Instant::now()) {
                                l.t("AI activity", "AI 活动")
                            } else {
                                l.t("AI Control", "AI 控制")
                            };
                            ui.menu_button(ai_label, |ui| {
                                if ui.button(l.t("AI Control", "AI 控制中心")).clicked() {
                                    self.page = Page::MissionControl;
                                    ui.close();
                                }
                                ui.checkbox(
                                    &mut self.mission.drawer_open,
                                    l.t("AI activity", "AI 活动"),
                                );
                                let mut read_only = self.mission.ai_read_only;
                                if ui
                                    .toggle_value(&mut read_only, l.t("AI read-only", "AI 只读锁"))
                                    .changed()
                                {
                                    self.set_ai_read_only(read_only);
                                }
                                let control = if self.mission.human_control {
                                    l.t("Return control to AI", "交还控制")
                                } else {
                                    l.t("Take control", "接管控制")
                                };
                                if ui.button(control).clicked() {
                                    self.toggle_human_control();
                                }
                                if ui
                                    .add(kit::danger_button(ui, l.t("Emergency stop", "紧急中止")))
                                    .clicked()
                                {
                                    self.emergency_stop();
                                    ui.close();
                                }
                            });
                            let approvals = self.mission.pending_approvals.len();
                            if approvals != 0 && self.mission.approvals_allowed() {
                                let label = approvals.to_string();
                                if ui
                                    .add(kit::warning_button(ui, &label))
                                    .on_hover_text(l.t("Pending approvals", "待审批"))
                                    .clicked()
                                {
                                    self.page = Page::MissionControl;
                                }
                            }
                            if (self.mission.tasks.is_any_probe_busy() || self.mission.agent_online)
                                && ui
                                    .add(kit::danger_button(
                                        ui,
                                        if compact {
                                            "■"
                                        } else {
                                            l.t("Stop", "急停")
                                        },
                                    ))
                                    .on_hover_text(l.t("Emergency stop", "紧急中止"))
                                    .clicked()
                            {
                                self.emergency_stop();
                            }
                            if !self.prefs.use_native_decorations {
                                let drag_w = ui.available_width().max(0.);
                                if drag_w > 4. {
                                    let (_, drag) = ui.allocate_exact_size(
                                        egui::vec2(drag_w, kit::CONTROL_HEIGHT),
                                        egui::Sense::click_and_drag(),
                                    );
                                    kit::handle_window_drag(ui, &drag, maximized);
                                }
                            }
                        });
                    })
                    .response
                    .rect;
                let full_x = (row.left() - 8.)..=(row.right() + 8.);
                ui.painter()
                    .hline(full_x, row.bottom() + 4.5, v.window_stroke);
                if let Some(tcp) = mode {
                    self.switch_transport(tcp);
                    if tcp {
                        self.page = Page::Debugger;
                    }
                } else {
                    self.select_probe(selection);
                }
            });
        let blocked = self.mission.blocked_approval_count();
        if blocked > 0 {
            egui::TopBottomPanel::top("blocked-approvals").show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let message = if l == Language::Chinese {
                        format!("外部 Daemon 未核验，有 {blocked} 项审批已拦截")
                    } else {
                        let count = if blocked == 1 {
                            "approval"
                        } else {
                            "approvals"
                        };
                        format!("External daemon unverified · {blocked} {count} blocked")
                    };
                    ui.colored_label(ui.visuals().warn_fg_color, message);
                    if ui.button(l.t("Verify…", "前往核验…")).clicked() {
                        self.page = Page::MissionControl;
                        self.mission.focus_external_challenge = true;
                    }
                });
            });
        }
    }

    pub(crate) fn status_bar(&self, ctx: &egui::Context, corners: egui::CornerRadius) {
        let l = self.prefs.language;
        let v = ctx.style().visuals.clone();
        let (bar_bg, bar_fg, sep_color) = if self.prefs.theme == Theme::Contrast {
            (
                Color32::BLACK,
                Color32::WHITE,
                Color32::from_rgb(136, 136, 136),
            )
        } else {
            (
                Color32::from_rgb(0, 122, 204),
                Color32::WHITE,
                Color32::from_rgba_unmultiplied(255, 255, 255, 64),
            )
        };
        egui::TopBottomPanel::bottom("instrument-status-bar")
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(bar_bg)
                    .corner_radius(corners)
                    .inner_margin(egui::Margin::symmetric(10, 3)),
            )
            .show(ctx, |ui| {
                let div = |ui: &mut egui::Ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(1., 12.), egui::Sense::hover());
                    ui.painter().vline(
                        r.center().x,
                        r.y_range(),
                        egui::Stroke::new(1_f32, sep_color),
                    );
                };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    let probe = self.selected_debugger().map_or_else(
                        || l.t("No probe", "未连接探针").to_owned(),
                        super::tcp::label,
                    );
                    ui.label(egui::RichText::new(probe).monospace().small().color(bar_fg));
                    div(ui);
                    let vtref = self
                        .hardware
                        .as_ref()
                        .and_then(|h| h.voltage.filter(|v| v.vref_valid))
                        .map_or_else(
                            || "VTref —".to_owned(),
                            |v| format!("VTref {:.2} V", f32::from(v.vref_mv) / 1000.),
                        );
                    ui.label(egui::RichText::new(vtref).monospace().small().color(bar_fg));
                    if let Some(target) = self.program_target.label() {
                        div(ui);
                        ui.label(
                            egui::RichText::new(target)
                                .monospace()
                                .small()
                                .color(bar_fg),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let state = if self.busy() {
                            l.t("Busy", "运行中")
                        } else if self.pending {
                            l.t("Scanning…", "扫描中…")
                        } else {
                            l.t("Idle", "空闲")
                        };
                        ui.label(egui::RichText::new(state).small().color(bar_fg));
                    });
                });
            });
        let _ = v;
    }

    pub(crate) fn mission_drawer(&mut self, ctx: &egui::Context, radius: u8) {
        let l = self.prefs.language;
        let max_width = (ctx.screen_rect().width() * 0.40).clamp(240., 460.);
        egui::SidePanel::right("ai-mission-drawer")
            .frame(
                egui::Frame::side_top_panel(&ctx.style()).corner_radius(egui::CornerRadius {
                    se: radius,
                    ..egui::CornerRadius::ZERO
                }),
            )
            .resizable(true)
            .default_width(320.0_f32.min(max_width))
            .max_width(max_width)
            .show_animated(ctx, self.mission.drawer_open, |ui| {
                ui.horizontal(|ui| {
                    ui.heading(l.t("AI activity", "AI 活动"));
                    if ui.small_button("×").clicked() {
                        self.mission.drawer_open = false;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    let recent = self.mission.recent_agent_activity(Instant::now());
                    kit::status(
                        ui,
                        if recent {
                            l.t("Recent agent activity", "近期有 Agent 活动")
                        } else {
                            l.t("No recent agent activity", "近期无 Agent 活动")
                        },
                        if recent {
                            kit::SemanticPalette::from_visuals(ui.visuals()).success
                        } else {
                            ui.visuals().weak_text_color()
                        },
                    );
                    ui.label(format!(
                        "{} {}",
                        self.mission.pending_approvals.len(),
                        l.t("pending approvals", "项待审批")
                    ));
                });
                if let Some(task) = self.mission.tasks.active() {
                    ui.separator();
                    kit::caption(ui, l.t("Active task", "活动任务"));
                    ui.label(task.label);
                    ui.label(format!("{:.1}s", task.elapsed.as_secs_f64()));
                    if !task.detail.is_empty() {
                        ui.weak(task.detail);
                    }
                }
                if let Some(session) = self.mission.latest_session() {
                    ui.separator();
                    kit::caption(ui, l.t("Latest session", "最近会话"));
                    ui.monospace(format!("#{} · {:?}", session.session.0, session.probe));
                    ui.label(format!("{:?} · {} Hz", session.transport, session.clock_hz));
                }
                ui.separator();
                ui.label(l.t("Recent broker activity", "最近 Daemon 活动"));
                let footer_height = kit::CONTROL_HEIGHT + 18.;
                egui::ScrollArea::vertical()
                    .max_height((ui.available_height() - footer_height).max(72.))
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for entry in &self.mission.activity {
                            ui.horizontal_wrapped(|ui| {
                                match agent_phase_label(l, &entry.kind, ui.visuals()) {
                                    Some((label, color)) => {
                                        ui.label(
                                            egui::RichText::new(label)
                                                .small()
                                                .strong()
                                                .color(color),
                                        )
                                        .on_hover_text(&entry.kind);
                                    }
                                    None => {
                                        ui.monospace(&entry.kind);
                                    }
                                }
                                ui.strong(&entry.tool);
                                if entry.ok {
                                    ui.label(&entry.summary);
                                } else {
                                    ui.colored_label(ui.visuals().error_fg_color, &entry.summary);
                                }
                            });
                        }
                    });
                ui.separator();
                if ui
                    .add(kit::danger_button(ui, l.t("Emergency stop", "紧急中止")))
                    .clicked()
                {
                    self.emergency_stop();
                }
            });
    }
}

// The raw event ID remains available on hover; a start is not a successful result.
fn agent_phase_label(
    l: Language,
    kind: &str,
    visuals: &egui::Visuals,
) -> Option<(&'static str, Color32)> {
    let (_, phase) = kind.strip_prefix("agent:")?.split_once(':')?;
    match phase {
        "started" => Some((l.t("Started", "已开始"), visuals.weak_text_color())),
        "completed" => Some((
            l.t("Completed", "已完成"),
            kit::SemanticPalette::from_visuals(visuals).success,
        )),
        "failed" => Some((l.t("Failed", "失败"), visuals.error_fg_color)),
        _ => None,
    }
}

fn icon_button(ui: &mut egui::Ui, icon: Icon, label: &str, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(28., 24.), egui::Sense::click());
    let visuals = ui.style().interact_selectable(&response, selected);
    ui.painter().rect(
        rect,
        f32::from(kit::RADIUS_SM),
        visuals.weak_bg_fill,
        visuals.bg_stroke,
        egui::StrokeKind::Inside,
    );
    icon.paint(
        ui.painter(),
        egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(16.)),
        visuals.text_color(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), selected, label)
    });
    response.on_hover_text(label)
}

fn sidebar_badge(
    page: Page,
    gdb: bool,
    console: bool,
    watch: bool,
    approvals: Option<bool>,
    colors: kit::SemanticPalette,
) -> Option<Color32> {
    match page {
        Page::Gdb if gdb => Some(colors.success),
        Page::Rtt if console => Some(colors.success),
        Page::View if watch => Some(colors.success),
        Page::MissionControl => approvals.map(|verified| {
            if verified {
                colors.warning
            } else {
                colors.danger
            }
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
