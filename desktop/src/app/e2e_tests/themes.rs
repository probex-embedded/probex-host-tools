// SPDX-License-Identifier: BSD-3-Clause

use super::fixtures::{
    collect_overflows, full_hardware, full_probe_info, render_settled, test_ctx,
};
use super::*;

#[test]
fn debugger_and_programmer_keep_themed_headings_and_fit_in_both_languages() {
    use crate::shared::prefs::Theme;
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    let probe = full_probe_info();
    app.selected = probe.id.clone();
    app.devices = vec![probe];
    app.hardware = Some(full_hardware());
    app.sync_target_selection(Some(hpm_selection())).unwrap();
    for theme in [
        Theme::Warm,
        Theme::Graphite,
        Theme::Navy,
        Theme::Forest,
        Theme::Contrast,
    ] {
        app.prefs.theme = theme;
        kit::configure(&ctx, theme.visuals());
        let accent = theme.visuals().hyperlink_color;
        for lang in [Language::English, Language::Chinese] {
            app.prefs.language = lang;
            for page in [Page::Debugger, Page::Programmer] {
                app.page = page;
                for size in [[1220., 790.], [936., 476.]] {
                    let shapes = render_settled(&mut app, &ctx, size);
                    let errors = collect_overflows(&shapes, size[0]);
                    assert!(errors.is_empty(), "{theme:?} {lang:?} {size:?}: {errors:?}");
                    assert!(shapes.iter().any(|cs| matches!(&cs.shape,
                        egui::Shape::Rect(r) if r.fill==accent && r.rect.size()==egui::vec2(3.,14.)
                    )), "{theme:?} {lang:?} {size:?}: no heading accent");
                }
            }
        }
    }
}
