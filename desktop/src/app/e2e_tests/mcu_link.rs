// SPDX-License-Identifier: BSD-3-Clause
use super::fixtures::{collect_overflows, full_hardware, render_settled, test_ctx, text_shapes};
use super::*;

#[test]
fn debugger_shows_mcu_link_pa6_profile() {
    let ctx = test_ctx();
    let mut app = mock_app(&ctx);
    await_frame(&mut app, &ctx, |app| !app.pending);
    app.page = Page::Debugger;
    let mut hardware = full_hardware();
    let fw = hardware.build.as_mut().unwrap();
    fw.profile_id = 18;
    fw.profile_name = probex_core::FirmwareBuildInfo::profile_name_for(fw.profile_id);
    app.hardware = Some(hardware);
    for language in [Language::English, Language::Chinese] {
        app.prefs.language = language;
        let shapes = render_settled(&mut app, &ctx, [1220., 790.]);
        assert!(text_shapes(&shapes)
            .iter()
            .any(|(text, rect, clip)| text == "MCU-Link PA6" && clip.intersects(*rect)));
        use pinout::Mode::*;
        for (mode, signal) in [
            (Jtag, "TDO ←"),
            (Cjtag, "TMSC ↔"),
            (Swd, "SWO ←"),
            (Uart, "RXD ←"),
            (Controls, "ISP / LED1"),
        ] {
            app.pinout = Some(mode);
            for size in [[1220., 790.], [936., 476.]] {
                let shapes = render_settled(&mut app, &ctx, size);
                let overflow = collect_overflows(&shapes, size[0]);
                assert!(overflow.is_empty(), "{signal}: {overflow:?}");
                assert!(
                    text_shapes(&shapes)
                        .iter()
                        .any(|(text, rect, clip)| { text == signal && clip.intersects(*rect) }),
                    "{signal} missing at {size:?}"
                );
            }
        }
        app.pinout = None;
    }
}
