// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Best-effort CJK font loading.
//!
//! The egui default fonts have no Chinese glyphs, so bilingual labels like
//! "安装 Install" would render as tofu boxes. We pick one system font per
//! platform and register it as a fallback for the Proportional and
//! Monospace families; if none is found, the UI falls back to tofu rather
//! than aborting startup.

use std::path::{Path, PathBuf};

use eframe::egui;

/// Candidate CJK font paths, searched in order.
///
/// Each platform ships at least one of these on a stock install; a missing
/// list is not fatal, so we read the first file that opens.
fn candidate_paths() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        vec![
            PathBuf::from("/System/Library/Fonts/PingFang.ttc"),
            PathBuf::from("/System/Library/Fonts/Hiragino Sans GB.ttc"),
            PathBuf::from("/Library/Fonts/Arial Unicode.ttf"),
        ]
    }
    #[cfg(target_os = "windows")]
    {
        vec![
            PathBuf::from(r"C:\Windows\Fonts\msyh.ttc"),
            PathBuf::from(r"C:\Windows\Fonts\msyh.ttf"),
            PathBuf::from(r"C:\Windows\Fonts\simhei.ttf"),
        ]
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        vec![
            PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
            PathBuf::from("/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc"),
            PathBuf::from("/usr/share/fonts/truetype/wqy/wqy-microhei.ttc"),
            PathBuf::from("/usr/share/fonts/wqy-zenhei/wqy-zenhei.ttc"),
        ]
    }
}

fn read_first(paths: &[PathBuf]) -> Option<(PathBuf, Vec<u8>)> {
    for p in paths {
        if let Ok(bytes) = std::fs::read(p) {
            return Some((p.clone(), bytes));
        }
    }
    None
}

/// Attempt to load a CJK fallback font into `ctx`.
///
/// Silently returns when no candidate opens; the UI will show missing
/// Chinese glyphs as tofu boxes but will still function.
pub fn install_cjk_fallback(ctx: &egui::Context) {
    let paths = candidate_paths();
    let Some((picked, bytes)) = read_first(&paths) else {
        tracing::warn!("no CJK system font found; Chinese labels may render as tofu boxes");
        return;
    };
    tracing::info!(path = %picked.display(), "loaded CJK fallback font");

    let mut fonts = egui::FontDefinitions::default();
    let name: String = "cjk_fallback".into();
    fonts.font_data.insert(
        name.clone(),
        std::sync::Arc::new(egui::FontData::from_owned(bytes)),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.entry(family).or_default().push(name.clone());
    }
    ctx.set_fonts(fonts);
}

/// Lightweight helper: file name of a path if any (for tests).
#[cfg(test)]
pub(crate) fn file_name_of(p: &Path) -> Option<&str> {
    p.file_name().and_then(|s| s.to_str())
}

// Keep clippy satisfied on non-test builds where the helper is unused.
#[cfg(not(test))]
#[allow(dead_code)]
fn _file_name_of_shim(_: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_are_platform_nonempty() {
        assert!(!candidate_paths().is_empty());
    }

    #[test]
    fn file_name_of_round_trips() {
        let p = Path::new("/tmp/foo.ttc");
        assert_eq!(file_name_of(p), Some("foo.ttc"));
    }
}
