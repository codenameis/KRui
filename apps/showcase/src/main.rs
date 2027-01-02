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

fn parse_flag_value(args: &[String], flag: &str) -> Option<String> {
    let prefix = format!("{flag}=");
    let mut i = 1_usize;
    while let Some(arg) = args.get(i) {
        if let Some(val) = arg.strip_prefix(&prefix) {
            return (!val.trim().is_empty()).then(|| val.to_string());
        } else if arg == flag
            && let Some(val) = args.get(i + 1)
        {
            return (!val.trim().is_empty()).then(|| val.to_string());
        }
        i += 1;
    }
    None
}

fn click_showcase_tab(
    session: &mut krui::HeadlessSession<'_, MainPage, ShowcaseApp>,
    label: &str,
    ts_ms: u64,
) -> Result<(), String> {
    use krui::{ColdBudget, HostInputEvent, HostedApp, Mods, PointerButton, Timestamp};
    let app = session.app_mut();
    let sem = app.semantics();
    let btn = sem
        .nodes
        .iter()
        .find(|n| n.label.as_deref().is_some_and(|l| l.trim() == label))
        .ok_or_else(|| format!("showcase tab `{label}` not found in semantics"))?;
    let (cx, cy) = (
        btn.bounds.x + btn.bounds.width * 0.5,
        btn.bounds.y + btn.bounds.height * 0.5,
    );
    drop(app.input(HostInputEvent::PointerButton {
        x: cx,
        y: cy,
        button: PointerButton::Primary,
        pressed: true,
        mods: Mods::NONE,
        now: Timestamp::from_millis(ts_ms),
    }));
    drop(app.input(HostInputEvent::PointerButton {
        x: cx,
        y: cy,
        button: PointerButton::Primary,
        pressed: false,
        mods: Mods::NONE,
        now: Timestamp::from_millis(ts_ms.saturating_add(16)),
    }));
    let _ = app.run_cold(ColdBudget::idle());
    Ok(())
}

fn capture_theme_screenshots(out_dir: &Path, city_file: Option<String>) -> Result<(), String> {
    std::fs::create_dir_all(out_dir)
        .map_err(|e| format!("failed to create screenshot dir {}: {e}", out_dir.display()))?;
    let app = ShowcaseApp::with_options(false, city_file);
    let cfg = krui::renderer_config_from_env();
    let mut session = krui::HeadlessSession::<MainPage, ShowcaseApp>::new(&app, 1280, 840, cfg)?;
    let mut ts_ms = 0_u64;
    for _ in 0..3 {
        session.step_frame(0.016);
        ts_ms += 16;
    }
    let targets = [
        ("2. Material 3 Expressive", "showcase-material3.png"),
        ("3. Tailwind CSS", "showcase-tailwind.png"),
        ("4. Glassmorphism", "showcase-glassmorphism.png"),
    ];
    for (tab, filename) in targets {
        click_showcase_tab(&mut session, tab, ts_ms)?;
        ts_ms += 32;
        for _ in 0..4 {
            session.step_frame(0.016);
            ts_ms += 16;
        }
        let dest = out_dir.join(filename);
        session.save_framebuffer_png(&dest)?;
        println!("[krui-showcase] saved {}", dest.display());
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    configure_icon_pack_from_args(&args);
    let city_file = parse_flag_value(&args, "--city-file");
    if let Some(out_dir) = parse_flag_value(&args, "--capture-screenshots") {
        if let Err(err) = capture_theme_screenshots(Path::new(&out_dir), city_file) {
            eprintln!("[krui-showcase --capture-screenshots] {err}");
            return std::process::ExitCode::FAILURE;
        }
        return std::process::ExitCode::SUCCESS;
    }
    if args.iter().any(|arg| arg == "--headless") {
        let app = ShowcaseApp::with_options(false, city_file);
        if let Err(err) = krui::run_headless::<MainPage, _>(&app, 120) {
            eprintln!("[krui-showcase --headless] {err}");
            return std::process::ExitCode::FAILURE;
        }
        return std::process::ExitCode::SUCCESS;
    }
    let want_gpu_3d = krui::renderer_config_from_env().backend_preference
        != krui::RenderBackendPreference::ForceTinySkia;
    let app = ShowcaseApp::with_options(want_gpu_3d, city_file);
    krui::launch_with_title_and_hooks::<MainPage, _, _>(
        "KRui Multi-Theme Showcase",
        app,
        krui_showcase::gpu3d_hook::ShowcaseGpu3dHooks::new(),
    );
    std::process::ExitCode::SUCCESS
}
