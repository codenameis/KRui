//! Native desktop entrypoint for the KRui `.htmlx` + `Widget`/`View` showcase.

#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

use krui::controls::icons::{DirectoryIconPack, StrokeIconPack, set_active_icon_pack};
use krui_showcase::ShowcaseApp;
use krui_showcase::ui::pages::main_page::MainPage;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

fn configure_icon_pack_from_args(args: &[String]) {
    let mut i = 1_usize;
    while let Some(arg) = args.get(i) {
        if let Some(dir) = arg.strip_prefix("--icon-dir=") {
            install_directory_icon_pack(dir);
        } else if arg == "--icon-dir"
            && let Some(dir) = args.get(i + 1)
        {
            install_directory_icon_pack(dir);
            i += 1;
        } else if let Some(pack) = arg.strip_prefix("--icon-pack=") {
            if pack.eq_ignore_ascii_case("stroke") {
                set_active_icon_pack(Arc::new(StrokeIconPack));
            }
        } else if arg == "--icon-pack"
            && let Some(pack) = args.get(i + 1)
        {
            if pack.eq_ignore_ascii_case("stroke") {
                set_active_icon_pack(Arc::new(StrokeIconPack));
            }
            i += 1;
        }
        i += 1;
    }
}

fn install_directory_icon_pack(dir: &str) {
    let path = Path::new(dir);
    let mut available = HashSet::new();
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
                && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
            {
                available.insert(stem.to_ascii_lowercase());
            }
        }
    }
    set_active_icon_pack(Arc::new(
        DirectoryIconPack::new(dir).with_available_names(available),
    ));
}

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    configure_icon_pack_from_args(&args);
    if args.iter().any(|arg| arg == "--headless") {
        let app = ShowcaseApp::new();
        if let Err(err) = krui::run_headless::<MainPage, _>(&app, 120) {
            eprintln!("[krui-showcase --headless] {err}");
            return std::process::ExitCode::FAILURE;
        }
        return std::process::ExitCode::SUCCESS;
    }
    let app = ShowcaseApp::new();
    krui::launch_with_title::<MainPage, _>("KRui Multi-Theme Showcase", app);
    std::process::ExitCode::SUCCESS
}
