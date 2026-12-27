// SPDX-License-Identifier: BSD-3-Clause

use std::{
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
};

const FALLBACKS: &[&str] = &[
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
];

pub(super) fn load_cjk_font() -> Option<(Vec<u8>, u32)> {
    let custom = std::env::var_os("PROBEX_CJK_FONT");
    resolve(
        custom.as_deref().map(Path::new),
        &mut Command::new("fc-match"),
        FALLBACKS,
    )
}

fn resolve(
    custom: Option<&Path>,
    matcher: &mut Command,
    fallbacks: &[&str],
) -> Option<(Vec<u8>, u32)> {
    custom
        .and_then(|path| read_font(path, None))
        .or_else(|| {
            let (path, index) = fontconfig_match(matcher)?;
            read_font(&path, Some(index))
        })
        .or_else(|| {
            fallbacks
                .iter()
                .find_map(|path| read_font(Path::new(path), None))
        })
}

fn fontconfig_match(command: &mut Command) -> Option<(PathBuf, u32)> {
    // Request the characters in 简体中文. Fontconfig may still return a near
    // match, so check the chosen face before handing it to egui.
    let output = command
        .args([
            "--format",
            "%{index}\t%{file}",
            r"sans\-serif:lang=zh-cn:charset=7b80 4f53 4e2d 6587",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut fields = output.stdout.splitn(2, |&b| b == b'\t');
    let index = std::str::from_utf8(fields.next()?).ok()?.parse().ok()?;
    let path = PathBuf::from(OsStr::from_bytes(fields.next()?));
    path.is_absolute().then_some((path, index))
}

fn read_font(path: &Path, index: Option<u32>) -> Option<(Vec<u8>, u32)> {
    if !path.is_file() {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let chinese_face = |i| {
        let face = ttf_parser::Face::parse(&bytes, i).ok()?;
        "简体中文"
            .chars()
            .all(|ch| face.glyph_index(ch).is_some())
            .then_some(face)
    };
    if let Some(i) = index {
        chinese_face(i)?;
        return Some((bytes, i));
    }

    // A manually specified collection has no Fontconfig index. Noto and
    // Source Han ship regional variants with shared Han coverage.
    let count = ttf_parser::fonts_in_collection(&bytes).unwrap_or(1);
    let mut first = None;
    // Bound the search even if a corrupt collection reports a huge face count.
    for i in 0..count.min(256) {
        let Some(face) = chinese_face(i) else {
            continue;
        };
        first.get_or_insert(i);
        if count == 1
            || face.names().into_iter().any(|name| {
                name.name_id == ttf_parser::name_id::FAMILY
                    && name
                        .to_string()
                        .is_some_and(|family| family.ends_with(" SC") || family.ends_with(" CN"))
            })
        {
            return Some((bytes, i));
        }
    }
    Some((bytes, first?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_matcher_and_unusable_fonts_leave_chinese_disabled() {
        let dir = tempfile::tempdir().unwrap();
        let mut missing = Command::new(dir.path().join("missing"));
        let bad = dir.path().join("bad.ttf");
        std::fs::write(&bad, b"corrupt").unwrap();
        let latin = dir.path().join("latin.ttf");
        let fonts = eframe::egui::FontDefinitions::default();
        std::fs::write(&latin, &fonts.font_data.values().next().unwrap().font).unwrap();
        assert!(resolve(Some(&bad), &mut missing, &[latin.to_str().unwrap()]).is_none());
    }

    #[test]
    #[ignore = "requires Fontconfig and the Ubuntu fonts-noto-cjk package"]
    fn discovers_a_collection_outside_the_fallback_paths() {
        let dir = tempfile::tempdir().unwrap();
        let font = dir.path().join("system font.ttc");
        std::fs::copy(
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            &font,
        )
        .unwrap();
        let config = dir.path().join("fonts.conf");
        std::fs::write(
            &config,
            format!(
                "<fontconfig><dir>{0}</dir><cachedir>{0}/cache</cachedir>
                 <alias><family>sans-serif</family>
                 <prefer><family>Noto Sans Mono CJK SC</family></prefer></alias></fontconfig>",
                dir.path().display()
            ),
        )
        .unwrap();
        let mut matcher = Command::new("fc-match");
        matcher.env("FONTCONFIG_FILE", config);
        let bad = dir.path().join("missing.ttf");
        let (_, index) = resolve(Some(&bad), &mut matcher, &[]).unwrap();
        // Fontconfig selected the mono SC face (7). A path alone selects SC (2).
        assert_eq!(index, 7);
        assert_eq!(resolve(Some(&font), &mut matcher, &[]).unwrap().1, 2);
        assert!(read_font(&font, Some(99)).is_none());
        let mut missing = Command::new(&bad);
        assert_eq!(
            resolve(None, &mut missing, &[font.to_str().unwrap()])
                .unwrap()
                .1,
            2
        );
    }
}
