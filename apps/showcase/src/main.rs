//! Native desktop entrypoint for the KRui `.htmlx` + `Widget`/`View` showcase.

#![forbid(unsafe_code)]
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

use krui_showcase::stress_bench::{
    print_cli_report, run_ui_stress_benchmark, StressConfig, StressTheme,
};
use krui_showcase::ui::pages::main_page::MainPage;
use krui_showcase::ShowcaseApp;

fn main() -> std::process::ExitCode {
    if std::env::args().any(|arg| arg == "--bench") {
        let cfg = StressConfig::headless_default();
        let report = run_ui_stress_benchmark(&cfg, StressTheme::Obsidian);
        print_cli_report(&cfg, &report);
        return std::process::ExitCode::SUCCESS;
    }
    if std::env::args().any(|arg| arg == "--headless") {
        let app = ShowcaseApp::new();
        if let Err(err) = ::ui::run_headless::<MainPage, _>(&app, 120) {
            eprintln!("[krui-showcase --headless] {err}");
            return std::process::ExitCode::FAILURE;
        }
        return std::process::ExitCode::SUCCESS;
    }
    let app = ShowcaseApp::new();
    ::ui::launch::<MainPage, _>(&app);
    std::process::ExitCode::SUCCESS
}
