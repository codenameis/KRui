//! Fast selective Windows font loader with minimal core boot and on-demand family fallback.

use crate::font_presets::{env_full_system_fonts_enabled, is_font_file_extension};
use cosmic_text::fontdb;
use std::path::{Path, PathBuf};

const MIN_CORE_FACES: usize = 4;

const CORE_WINDOWS_FONT_STEMS: &[&str] = &[
    "segoeui", "segoeuib", "segoeuii", "seguiemj", "seguisym", "malgun", "consola", "consolas",
];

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
    let (stem, _) = is_font_file_extension(path)?;
    let stem_low = stem.to_ascii_lowercase();
    let is_core = CORE_WINDOWS_FONT_STEMS.contains(&stem_low.as_str());
    Some(is_core)
}

fn partition_windows_font_files() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut core = Vec::new();
    let mut remaining = Vec::new();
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
            if is_core {
                core.push(path);
            } else {
                remaining.push(path);
            }
        }
    }
    (core, remaining)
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
    let serif = pick_loaded_family(db, &["Times New Roman", "Georgia", "Segoe UI"]);
    let mono = pick_loaded_family(db, &["Consolas", "Cascadia Mono", "Courier New"]);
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

/// Loads minimal core Windows fonts on boot unless `KRUI_FULL_SYSTEM_FONTS=1`,
/// returning `(db, loaded_all_system_fonts, deferred_remaining_paths)`.
pub(crate) fn load_core_windows_font_db() -> (fontdb::Database, bool, Vec<PathBuf>) {
    let mut db = fontdb::Database::new();
    if env_full_system_fonts_enabled() {
        db.load_system_fonts();
        return (db, true, Vec::new());
    }
    let (core_paths, remaining_paths) = partition_windows_font_files();
    for path in core_paths {
        let _ = db.load_font_file(&path);
    }
    if db.faces().count() < MIN_CORE_FACES {
        db.load_system_fonts();
        return (db, true, Vec::new());
    }
    configure_core_generic_families(&mut db);
    (db, false, remaining_paths)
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

    #[test]
    fn windows_font_exact_stem_filter_defers_heavy_variants_and_script_fonts() {
        assert_eq!(
            is_core_windows_font_file(Path::new("malgunbd.ttf")),
            Some(false)
        );
        assert_eq!(
            is_core_windows_font_file(Path::new("SegUIVar.ttf")),
            Some(false)
        );
        assert_eq!(
            is_core_windows_font_file(Path::new("segoepr.ttf")),
            Some(false)
        );
        assert_eq!(
            is_core_windows_font_file(Path::new("CascadiaCode.ttf")),
            Some(false)
        );
        assert_eq!(
            is_core_windows_font_file(Path::new("yugothr.ttc")),
            Some(false)
        );
    }
}
