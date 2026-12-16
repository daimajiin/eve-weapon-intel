use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use std::path::PathBuf;

/// Add system fallback fonts for CJK logs, preserving the existing UI font.
/// Missing optional font packs never prevent the application from starting.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "windows")]
    {
        if let Some(windows) = std::env::var_os("WINDIR") {
            let dir = PathBuf::from(windows).join("Fonts");
            for file in ["msyh.ttc", "meiryo.ttc", "malgun.ttf", "msgothic.ttc"] {
                candidates.push(dir.join(file));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        for file in [
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
            "/System/Library/Fonts/AppleSDGothicNeo.ttc",
        ] {
            candidates.push(PathBuf::from(file));
        }
    }
    #[cfg(target_os = "linux")]
    {
        for file in [
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
        ] {
            candidates.push(PathBuf::from(file));
        }
    }
    for (index, path) in candidates.iter().enumerate() {
        let Ok(bytes) = std::fs::read(path) else { continue; };
        // OpenType/TrueType signatures only; don't hand an arbitrary file to the font parser.
        if !(bytes.starts_with(b"ttcf") || bytes.starts_with(b"OTTO") || bytes.starts_with(&[0, 1, 0, 0])) { continue; }
        let name = format!("system-fallback-{index}");
        fonts.font_data.insert(name.clone(), FontData::from_owned(bytes).into());
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(name.clone());
        }
    }
    ctx.set_fonts(fonts);
}
