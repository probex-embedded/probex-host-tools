// SPDX-License-Identifier: BSD-3-Clause

use super::*;

#[test]
fn sidebar_uses_the_original_window_logo_at_every_size_and_theme() {
    use crate::shared::prefs::Theme;
    let ctx = egui::Context::default();
    let mut app = crate::app::e2e_tests::mock_app(&ctx);
    let mut seen = std::collections::HashSet::new();
    let contrast = |a: Color32, b: Color32| {
        let lum = |c: Color32| {
            let c = egui::Rgba::from(c);
            c.r() * 0.2126 + c.g() * 0.7152 + c.b() * 0.0722
        };
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    };
    let mut cached = None;
    for theme in [
        Theme::Warm,
        Theme::Graphite,
        Theme::Navy,
        Theme::Forest,
        Theme::Contrast,
    ] {
        app.prefs.theme = theme;
        ctx.set_visuals(theme.visuals());
        for (width, collapsed) in [(900., false), (900., true), (380., false)] {
            app.prefs.nav_collapsed = collapsed;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 650.),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    app.connection_header(ctx);
                    app.navigation(ctx, 0);
                },
            );
            let v = theme.visuals();
            let (surface, marker) = desktop_sidebar_colors(theme, &v);
            let [debug, observe, tools] = navigation_inks(&v, marker);
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape, egui::Shape::Rect(r)
                if r.fill == surface && r.rect.height() >= 600. && r.rect.width() >= 45.)),
                "active sidebar has a stale background: {theme:?}"
            );
            let light = matches!(theme, Theme::Warm | Theme::Forest);
            assert_eq!(egui::Rgba::from(surface).r() > 0.6, light);
            for color in [
                debug.glyph,
                observe.glyph,
                tools.glyph,
                debug.label,
                tools.label,
            ] {
                assert!(
                    contrast(color, surface) >= 4.5,
                    "sidebar ink {color:?} against {theme:?}"
                );
            }
            if width == 900. && !collapsed {
                assert!(
                    seen.insert(surface),
                    "themes must have distinct sidebar surfaces"
                );
            }
            let selected_fill =
                surface.lerp_to_gamma(marker, if v.dark_mode { 0.19 } else { 0.11 });
            assert!(
                contrast(marker, selected_fill) >= 3.,
                "selection marker: {theme:?}"
            );
            assert!(
                contrast(v.strong_text_color(), selected_fill) >= 4.5,
                "selection text: {theme:?}"
            );
            assert!(output.shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Rect(r) if r.fill == selected_fill && (r.rect.height()-26.).abs() < 1.
            )), "missing active navigation background: {theme:?}");
            let selected_rails = output
                .shapes
                .iter()
                .filter(|s| {
                    matches!(&s.shape, egui::Shape::Rect(r)
                        if r.fill == debug.marker && (r.rect.width() - 3.).abs() < 0.5 && (r.rect.height() - 26.).abs() < 1.)
                })
                .count();
            assert_eq!(
                selected_rails, 1,
                "selection must be identifiable with or without text"
            );
            let texture: egui::TextureHandle = ctx
                .data(|d| d.get_temp(egui::Id::new("probex-brand-texture")))
                .unwrap();
            let id = texture.id();
            let upload = output.textures_delta.set.iter().find(|(t, _)| *t == id);
            if let Some(previous) = cached {
                assert_eq!(id, previous);
                assert!(upload.is_none(), "brand texture was uploaded again");
            } else {
                let egui::ImageData::Color(uploaded) = &upload.unwrap().1.image;
                let icon = crate::brand_icon();
                assert_eq!(
                    uploaded.as_ref(),
                    &egui::ColorImage::from_rgba_unmultiplied([128, 128], &icon.rgba)
                );
                cached = Some(id);
            }
            let mut matching = output.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Mesh(m) if m.texture_id == id => Some(m),
                _ => None,
            });
            let mesh = matching.next().expect("brand not painted in this sidebar");
            assert!(matching.next().is_none());
            let bounds = mesh.calc_bounds();
            assert_eq!(bounds.size(), egui::vec2(22., 22.));
            assert!(bounds.max.x <= 48. && bounds.max.y <= 41.);
            assert!(
                mesh.vertices.iter().all(|v| v.color == Color32::WHITE),
                "brand was tinted"
            );
        }
    }
}

#[test]
fn ai_box_activity_labels_distinguish_start_completion_and_failure() {
    let v = egui::Visuals::dark();
    assert_eq!(
        agent_phase_label(Language::English, "agent:4:started", &v),
        Some(("Started", v.weak_text_color()))
    );
    assert_eq!(
        agent_phase_label(Language::English, "agent:4:completed", &v),
        Some(("Completed", kit::SemanticPalette::from_visuals(&v).success))
    );
    assert_eq!(
        agent_phase_label(Language::Chinese, "agent:4:failed", &v),
        Some(("失败", v.error_fg_color))
    );
    assert_eq!(
        agent_phase_label(Language::Chinese, "approval:resolved", &v),
        None
    );
}

#[test]
fn changing_theme_in_appearance_repaints_sidebar_next_frame() {
    use crate::shared::prefs::Theme;
    let ctx = egui::Context::default();
    let mut app = crate::app::e2e_tests::mock_app(&ctx);
    app.prefs.language = Language::English;
    let draw = |app: &mut App, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1300., 1200.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                app.navigation(ctx, 0);
                egui::CentralPanel::default().show(ctx, |ui| app.settings(ui));
            },
        )
    };
    for theme in [Theme::Graphite, Theme::Forest, Theme::Warm] {
        let output = draw(&mut app, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == theme.name(Language::English) => {
                    Some(t.pos + egui::vec2(3., 5.))
                }
                _ => None,
            })
            .expect("appearance control");
        for pressed in [true, false] {
            draw(
                &mut app,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        assert_eq!(app.prefs.theme, theme);
        let v = theme.visuals();
        let (surface, _) = desktop_sidebar_colors(theme, &v);
        let output = draw(&mut app, vec![]);
        assert!(output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Rect(r)
            if r.rect.height() >= 1190. && r.rect.width() < 200. && r.fill == surface)));
    }
}

#[test]
fn sidebar_badges_reflect_active_gdb_console_watch_and_approvals() {
    let colors = kit::SemanticPalette::from_visuals(&egui::Visuals::light());
    for page in [Page::Gdb, Page::Rtt, Page::View] {
        assert_eq!(
            sidebar_badge(page, true, true, true, None, colors),
            Some(colors.success)
        );
        assert_eq!(sidebar_badge(page, false, false, false, None, colors), None);
    }
    assert_eq!(
        sidebar_badge(
            Page::MissionControl,
            false,
            false,
            false,
            Some(true),
            colors
        ),
        Some(colors.warning)
    );
    assert_eq!(
        sidebar_badge(
            Page::MissionControl,
            false,
            false,
            false,
            Some(false),
            colors
        ),
        Some(colors.danger)
    );
}
