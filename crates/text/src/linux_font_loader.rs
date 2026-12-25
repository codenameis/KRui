//! Selective Linux / BSD font loader with minimal core boot and on-demand family fallback.

use crate::font_presets::{env_full_system_fonts_enabled, is_font_file_extension};
use cosmic_text::fontdb;
use std::path::{Path, PathBuf};

const MIN_CORE_FACES: usize = 2;

const CORE_LINUX_PREFIXES: &[&str] = &[
    "dejavusans",
    "dejavusansmono",
    "dejavuserif",
    "liberationsans",
    "liberationmono",
    "liberationserif",
    "notosans-regular",
    "notosansmono-regular",
    "nanumgothic",
    "ubuntu-r",
    "ubuntu-b",
];

fn linux_font_directories() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/usr/share/fonts"),
        PathBuf::from("/usr/local/share/fonts"),
    ];
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
        dirs.push(PathBuf::from(xdg).join("fonts"));
    } else if let Some(home) = std::env::var_os("HOME") {
        let home_path = PathBuf::from(&home);
        dirs.push(home_path.join(".local").join("share").join("fonts"));
        dirs.push(home_path.join(".fonts"));
    }
    dirs
}

fn is_core_linux_font_file(path: &Path) -> Option<bool> {
    let (stem, _) = is_font_file_extension(path)?;
    let alnum: String = stem
        .bytes()
        .filter(|b| b.is_ascii_alphanumeric())
        .map(|b| b.to_ascii_lowercase() as char)
        .collect();
    let is_core = CORE_LINUX_PREFIXES.iter().any(|p| {
        let p_alnum: String = p
            .bytes()
            .filter(|b| b.is_ascii_alphanumeric())
            .map(|b| b as char)
            .collect();
        alnum.starts_with(&p_alnum)
    }) || alnum.starts_with("notosanscjkkr")
        || alnum.starts_with("notosanscjkregular");
    Some(is_core)
}

const MAX_FONT_DIR_WALK_DEPTH: usize = 16;

fn collect_font_files_recursive(
    dir: &Path,
    depth: usize,
    core: &mut Vec<PathBuf>,
    remaining: &mut Vec<PathBuf>,
) {
    if depth >= MAX_FONT_DIR_WALK_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            collect_font_files_recursive(&path, depth + 1, core, remaining);
        } else if ft.is_file() {
            if let Some(is_core) = is_core_linux_font_file(&path) {
                if is_core {
                    core.push(path);
                } else {
                    remaining.push(path);
                }
            }
        }
    }
}

fn configure_generic_families(db: &mut fontdb::Database) {
    let pick = |names: &[&str]| {
        names.iter().find_map(|&w| {
            db.faces()
                .flat_map(|f| f.families.iter())
                .find(|(fam, _)| fam.eq_ignore_ascii_case(w))
                .map(|(fam, _)| fam.clone())
        })
    };
    if let Some(sans) = pick(&["Noto Sans", "DejaVu Sans", "Liberation Sans", "Ubuntu"]) {
        db.set_sans_serif_family(sans);
    }
    if let Some(serif) = pick(&["Noto Serif", "DejaVu Serif", "Liberation Serif"]) {
        db.set_serif_family(serif);
    }
    if let Some(mono) = pick(&["Noto Sans Mono", "DejaVu Sans Mono", "Liberation Mono"]) {
        db.set_monospace_family(mono);
    }
}

/// Loads minimal core Linux fonts on boot unless `KRUI_FULL_SYSTEM_FONTS=1`.
pub(crate) fn load_core_linux_font_db() -> (fontdb::Database, bool, Vec<PathBuf>) {
    let mut db = fontdb::Database::new();
    if env_full_system_fonts_enabled() {
        db.load_system_fonts();
        return (db, true, Vec::new());
    }
    let (mut core, mut remaining) = (Vec::new(), Vec::new());
    for dir in linux_font_directories() {
        collect_font_files_recursive(&dir, 0, &mut core, &mut remaining);
    }
    for path in core {
        drop(db.load_font_file(&path));
    }
    if db.faces().count() < MIN_CORE_FACES {
        db.load_system_fonts();
        return (db, true, Vec::new());
    }
    configure_generic_families(&mut db);
    (db, false, remaining)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_font_files_respects_depth_cap_and_picks_deferred_files() {
        let root =
            std::env::temp_dir().join(format!("krui_linux_font_walk_{}", std::process::id()));
        let nested = root.join("sub");
        let too_deep =
            (0..=MAX_FONT_DIR_WALK_DEPTH).fold(root.clone(), |p, i| p.join(format!("d{i}")));
        std::fs::create_dir_all(&nested).expect("create nested dir");
        std::fs::create_dir_all(&too_deep).expect("create deep dir");
        let f1 = nested.join("custom_test.ttf");
        let f2 = too_deep.join("ignored_deep.ttf");
        std::fs::write(&f1, b"").expect("write f1");
        std::fs::write(&f2, b"").expect("write f2");
        let (mut core, mut rem) = (Vec::new(), Vec::new());
        collect_font_files_recursive(&root, 0, &mut core, &mut rem);
        drop(std::fs::remove_dir_all(&root));
        assert!(rem.iter().any(|p| p.ends_with("custom_test.ttf")));
        assert!(!rem.iter().any(|p| p.ends_with("ignored_deep.ttf")));
    }
}
