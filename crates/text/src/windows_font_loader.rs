//! Fast selective Windows font loader with prefix filtering and on-demand full-DB fallback.

use cosmic_text::fontdb;
use std::path::{Path, PathBuf};

const MIN_CORE_FACES: usize = 4;

const CORE_WINDOWS_FONT_PREFIXES: &[&str] = &[
    "sego",
    "segui",
    "malgun",
    "consola",
    "cascadia",
    "arial",
    "georgia",
    "times",
    "cambria",
    "yugoth",
    "msyh",
    "batang",
    "calibri",
    "verdana",
    "trebuc",
    "cour",
    "tahoma",
    "pretendard",
    "inter",
    "roboto",
    "noto",
    "nanum",
    "d2coding",
    "jetbrains",
    "meiryo",
    "simsun",
    "simhei",
    "mingliu",
    "gulim",
    "dotum",
];

const FONT_EXTENSIONS: &[&str] = &["ttf", "otf", "ttc", "otc"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum FontScanSet {
    CoreOnly,
    RemainingOnly,
}

fn env_flag_enabled(name: &str) -> bool {
    std::env::var(name).is_ok_and(|raw| {
        matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

fn windows_font_directories() -> Vec<PathBuf> {
    let mut dirs = Vec::with_capacity(2);
    if let Some(root) = std::env::var_os("WINDIR").or_else(|| std::env::var_os("SystemRoot")) {
        dirs.push(PathBuf::from(root).join("Fonts"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(
            PathBuf::from(local)
                .join("Microsoft")
                .join("Windows")
                .join("Fonts"),
        );
    }
    dirs
}

fn is_core_windows_font_file(path: &Path) -> Option<bool> {
    let name = path.file_name()?.to_str()?;
    let (stem, ext) = name.rsplit_once('.')?;
    let ext_low = ext.to_ascii_lowercase();
    if !FONT_EXTENSIONS.contains(&ext_low.as_str()) {
        return None;
    }
    let stem_low = stem.to_ascii_lowercase();
    let is_core = CORE_WINDOWS_FONT_PREFIXES
        .iter()
        .any(|prefix| stem_low.starts_with(prefix));
    Some(is_core)
}

fn scan_windows_font_files(scan_set: FontScanSet) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in windows_font_directories() {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|ft| ft.is_file()) {
                continue;
            }
            let path = entry.path();
            let Some(is_core) = is_core_windows_font_file(&path) else {
                continue;
            };
            if (scan_set == FontScanSet::CoreOnly) == is_core {
                out.push(path);
            }
        }
    }
    out
}

fn pick_loaded_family(db: &fontdb::Database, candidates: &[&str]) -> Option<String> {
    candidates.iter().find_map(|&wanted| {
        db.faces()
            .flat_map(|f| f.families.iter())
            .find(|(fam, _)| fam.eq_ignore_ascii_case(wanted))
            .map(|(fam, _)| fam.clone())
    })
}

fn configure_core_generic_families(db: &mut fontdb::Database) {
    let sans = pick_loaded_family(db, &["Segoe UI", "Arial"]);
    let serif = pick_loaded_family(db, &["Times New Roman", "Georgia"]);
    let mono = pick_loaded_family(db, &["Consolas", "Courier New"]);
    if let Some(sans) = sans {
        db.set_sans_serif_family(sans);
    }
    if let Some(serif) = serif {
        db.set_serif_family(serif);
    }
    if let Some(mono) = mono {
        db.set_monospace_family(mono);
    }
}

/// Loads core UI/CJK/Serif/Mono/Emoji fonts on Windows unless `KRUI_FULL_SYSTEM_FONTS=1`,
/// returning `(db, loaded_all_system_fonts)`.
pub(crate) fn load_core_windows_font_db() -> (fontdb::Database, bool) {
    let mut db = fontdb::Database::new();
    if env_flag_enabled("KRUI_FULL_SYSTEM_FONTS") {
        db.load_system_fonts();
        return (db, true);
    }
    for path in scan_windows_font_files(FontScanSet::CoreOnly) {
        let _ = db.load_font_file(&path);
    }
    if db.faces().count() < MIN_CORE_FACES {
        db.load_system_fonts();
        return (db, true);
    }
    configure_core_generic_families(&mut db);
    (db, false)
}

/// Loads remaining non-core Windows system font files on demand after initial fast boot.
pub(crate) fn load_remaining_windows_fonts(db: &mut fontdb::Database) {
    for path in scan_windows_font_files(FontScanSet::RemainingOnly) {
        let _ = db.load_font_file(&path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_font_prefix_filter_classifies_core_vs_extra_fonts() {
        assert_eq!(
            is_core_windows_font_file(Path::new("segoeui.ttf")),
            Some(true)
        );
        assert_eq!(
            is_core_windows_font_file(Path::new("seguiemj.ttf")),
            Some(true)
        );
        assert_eq!(
            is_core_windows_font_file(Path::new("seguisym.ttf")),
            Some(true)
        );
        assert_eq!(
            is_core_windows_font_file(Path::new("malgun.ttf")),
            Some(true)
        );
        assert_eq!(
            is_core_windows_font_file(Path::new("Consolas.TTF")),
            Some(true)
        );
        assert_eq!(
            is_core_windows_font_file(Path::new("comic.ttf")),
            Some(false)
        );
        assert_eq!(is_core_windows_font_file(Path::new("notes.txt")), None);
    }
}
