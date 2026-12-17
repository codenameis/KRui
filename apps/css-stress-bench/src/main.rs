//! Official `cssparser` ultimate CSS stress-test benchmark app (`krui-css-stress-bench`).
//!
//! Run interactively for GPU/CPU scrolling + hover + typing stress, or pass `--headless`
//! / `--bench` for controlled micro-benchmarks across `krui-css-engine` and `ViewTree`.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

mod app_view;
mod css_suite;
mod headless_bench;

use app_view::{mount_stress_app, StressBenchHooks};
use css_suite::{run_pure_css_engine_benchmarks, StressConfig};
use headless_bench::{run_headless_bench, run_headless_bench_with_backend, StressBenchBackend};
use krui::{
    run_app_window_with_options, EngineSession, FramePacingMode, RenderBackendPreference,
    WindowOptions,
};
use std::process::ExitCode;

const WINDOW_W: u32 = 1280;
const WINDOW_H: u32 = 840;

struct CliOptions {
    headless: bool,
    pacing: FramePacingMode,
    backend: StressBenchBackend,
    cfg: StressConfig,
}

fn parse_usize_flag(args: &[String], flag: &str) -> Option<usize> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&v| v > 0)
}

fn parse_pacing_flag(args: &[String]) -> FramePacingMode {
    let Some(raw) = args
        .iter()
        .position(|a| a == "--pacing")
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
    else {
        return FramePacingMode::default();
    };
    match raw.to_ascii_lowercase().as_str() {
        "display-native" | "display_native" => FramePacingMode::DisplayNative,
        "low-latency" | "low_latency" => FramePacingMode::LowLatency,
        "uncapped" => FramePacingMode::Uncapped,
        _ => FramePacingMode::default(),
    }
}

fn parse_backend_flag(args: &[String]) -> StressBenchBackend {
    let cli = args
        .iter()
        .position(|a| a == "--backend")
        .and_then(|i| args.get(i + 1))
        .cloned()
        .or_else(|| std::env::var("KRUI_BACKEND").ok());
    let Some(raw) = cli else {
        return StressBenchBackend::Auto;
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "hybrid" => StressBenchBackend::Hybrid,
        "gpu" | "wgpu" => StressBenchBackend::Gpu,
        "cpu" | "tinyskia" | "lite" => StressBenchBackend::Cpu,
        _ => StressBenchBackend::Auto,
    }
}

fn parse_cli(args: &[String]) -> CliOptions {
    let headless = args.iter().any(|a| a == "--headless" || a == "--bench");
    let mut cfg = if headless {
        StressConfig::headless_default()
    } else {
        StressConfig::default()
    };
    if let Some(cards) = parse_usize_flag(args, "--cards") {
        cfg.card_count = cards;
    }
    if let Some(vars) = parse_usize_flag(args, "--vars") {
        cfg.var_count = vars;
    }
    if let Some(rules) = parse_usize_flag(args, "--rules") {
        cfg.rule_count = rules;
    }
    CliOptions {
        headless,
        pacing: parse_pacing_flag(args),
        backend: parse_backend_flag(args),
        cfg,
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let opts = parse_cli(&args);
    if opts.headless {
        let ok = match opts.backend {
            StressBenchBackend::Auto => run_headless_bench(&opts.cfg),
            other => run_headless_bench_with_backend(&opts.cfg, other),
        };
        return if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    let initial_report = run_pure_css_engine_benchmarks(&opts.cfg);
    let pref = match opts.backend {
        StressBenchBackend::Auto => RenderBackendPreference::Auto,
        StressBenchBackend::Hybrid => RenderBackendPreference::Hybrid,
        StressBenchBackend::Gpu => RenderBackendPreference::ForceWgpu,
        StressBenchBackend::Cpu => RenderBackendPreference::ForceTinySkia,
    };
    let mut session = EngineSession::new(WINDOW_W, WINDOW_H, pref);
    let app = session
        .reactive_session
        .clone()
        .enter(|| mount_stress_app(&mut session.tree, opts.cfg, initial_report));
    let hooks = StressBenchHooks::new(opts.cfg, app);
    let win_opts = WindowOptions::default().with_pacing_mode(opts.pacing);
    run_app_window_with_options(
        "KRui cssparser Ultimate Stress Bench",
        session,
        None,
        hooks,
        win_opts,
    );
    ExitCode::SUCCESS
}
