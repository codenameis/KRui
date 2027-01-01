//! Controlled release benchmark for KRui (`krui-bench`).
//!
//! Measures cold first frame, warm first frame, and animation telemetry
//! (configurable via `KRUI_BENCH_STEP_HZ` and `KRUI_BENCH_BUDGET_US`) across
//! both `TinySkia` (CPU fallback) and `Wgpu` (GPU) backends, waiting for GPU
//! completion (`device.poll(Wait)`) on `Wgpu`.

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

mod css_stress;
mod stress;

use krui_core::{CoreApp, ElementRoleFlags, ViewTree};
use krui_scene::{ActiveBackendKind, RenderBackendPreference};
use krui_signals::{Callback, Computed, FrameClock, Signal, reset_reactive_runtime};
use krui_ui_reactive::shake_transform;
use krui_winit::{EngineSession, FrameTelemetry};

const WARMUP_FRAMES: usize = 30;
const MEASURED_FRAMES: usize = 300;
const BENCH_WIDTH: u32 = 1024;
const BENCH_HEIGHT: u32 = 720;
const DEFAULT_STEP_HZ: u64 = 60;
const DEFAULT_BENCH_REFRESH_MHZ: u32 = 60_000;

fn bench_step_dt() -> f32 {
    let hz = env_u64("KRUI_BENCH_STEP_HZ", DEFAULT_STEP_HZ).max(1);
    1.0 / (hz as f32)
}

struct BenchResult {
    backend_name: &'static str,
    cold_first_frame_us: u64,
    warm_first_frame_us: u64,
    p50_us: u64,
    p99_us: u64,
    max_us: u64,
    relayouts_during_anim: u64,
}

struct BenchViewState {
    shake_trigger: Signal<bool>,
    spring_target_x: Signal<f32>,
    pulse_count: Signal<i32>,
}

fn mount_bench_view(tree: &mut ViewTree, clock: &mut FrameClock) -> BenchViewState {
    let (shake_tx, shake_trigger) = shake_transform(clock, 10.0, 22.0, 0.35);
    let spring_target_x = Signal::new(260.0_f32);
    let spring_x = clock.spring_to(0.0, spring_target_x, 180.0, 22.0);
    let pulse_count = Signal::new(0_i32);
    let card_opacity: Signal<f32> = Computed::new(move || {
        if spring_x.get().abs() > 12.0 {
            0.88
        } else {
            1.0
        }
    })
    .into();
    let on_activate = Callback::new(move |()| pulse_count.update(|c| *c += 1));
    let summary = Computed::new(move || format!("Pulse #{} · Fast-Path", pulse_count.get()));

    tree.add_author_stylesheet(
        r#"
        .bench-shell { display: flex; flex-direction: column; width: 100%; height: 100%; padding: 24px; gap: 16px; background-color: #0f172a; color: #f8fafc; font-family: "Malgun Gothic", "Noto Sans KR", sans-serif; }
        .bench-header { display: flex; flex-direction: row; justify-content: space-between; align-items: center; padding: 16px 20px; background-color: #1e293b; border: 1px solid #334155; border-radius: 12px; }
        .bench-title { font-size: 20px; font-weight: 700; color: #f8fafc; }
        .bench-btn { padding: 10px 18px; background-color: #38bdf8; color: #082f49; border: 1px solid #7dd3fc; border-radius: 8px; font-size: 14px; font-weight: 700; }
        .bench-grid { display: flex; flex-direction: row; gap: 16px; }
        .bench-card { flex-grow: 1; display: flex; flex-direction: column; padding: 20px; gap: 10px; background-color: #1e293b; border: 1px solid #334155; border-radius: 12px; box-shadow: 0px 4px 12px 0px rgba(0, 0, 0, 0.25); }
        .card-heading { font-size: 16px; font-weight: 700; color: #e2e8f0; }
        .card-sub { font-size: 13px; color: #94a3b8; }
        "#,
    );
    let shell = tree.create_html_element(None, "div");
    tree.set_element_classes(shell, &["bench-shell"]);
    let header = tree.create_html_element(Some(shell), "div");
    tree.set_element_classes(header, &["bench-header"]);
    let title = tree.create_html_element(Some(header), "span");
    tree.set_element_classes(title, &["bench-title"]);
    tree.set_static_text(title, "KRui Stylo + Taffy 0.15 Release Benchmark");
    let btn = tree.create_element_node(
        Some(header),
        "button",
        Some("bench-btn".into()),
        None,
        ElementRoleFlags::BUTTON,
    );
    tree.set_element_classes(btn, &["bench-btn"]);
    tree.set_on_click(btn, on_activate);
    tree.bind_dynamic_text(btn, move || summary.get());
    let grid = tree.create_html_element(Some(shell), "div");
    tree.set_element_classes(grid, &["bench-grid"]);
    let card1 = tree.create_html_element(Some(grid), "div");
    tree.set_element_classes(card1, &["bench-card"]);
    tree.bind_paint_fast_transform(card1, shake_tx);
    tree.bind_paint_opacity(card1, card_opacity);
    let h1 = tree.create_html_element(Some(card1), "span");
    tree.set_element_classes(h1, &["card-heading"]);
    tree.set_static_text(h1, "Compositor Shake Track");
    let s1 = tree.create_html_element(Some(card1), "span");
    tree.set_element_classes(s1, &["card-sub"]);
    tree.set_static_text(s1, "GPU/SW SDF quad + 0-relayout PaintSlot");
    let card2 = tree.create_html_element(Some(grid), "div");
    tree.set_element_classes(card2, &["bench-card"]);
    tree.bind_paint_translate_x(card2, spring_x);
    let h2 = tree.create_html_element(Some(card2), "span");
    tree.set_element_classes(h2, &["card-heading"]);
    tree.set_static_text(h2, "Spring Motion Card");
    let s2 = tree.create_html_element(Some(card2), "span");
    tree.set_element_classes(s2, &["card-sub"]);
    tree.set_static_text(s2, "Zero Stylo restyle during transform ticks");

    BenchViewState {
        shake_trigger,
        spring_target_x,
        pulse_count,
    }
}

type WarmBenchSession = (u64, u64, EngineSession<CoreApp>, BenchViewState, u64);

fn step_and_prepare_warm_session(
    preference: RenderBackendPreference,
) -> Result<Option<WarmBenchSession>, String> {
    reset_reactive_runtime();

    let mut session = EngineSession::new(CoreApp::new(), BENCH_WIDTH, BENCH_HEIGHT, preference);
    if matches!(preference, RenderBackendPreference::ForceWgpu)
        && session.renderer.backend_kind() != ActiveBackendKind::Wgpu
    {
        return Ok(None);
    }

    let (tree, clock) = session.app_mut().tree_and_clock_mut();
    let _cold_state = mount_bench_view(tree, clock);
    let cold_first_frame_us = session
        .step_frame_with_gpu_wait(bench_step_dt())
        .total_frame_us;
    drop(session);

    let mut warm_session =
        EngineSession::new(CoreApp::new(), BENCH_WIDTH, BENCH_HEIGHT, preference);
    let (warm_tree, warm_clock) = warm_session.app_mut().tree_and_clock_mut();
    let warm_state = mount_bench_view(warm_tree, warm_clock);
    let warm_first_frame_us = warm_session
        .step_frame_with_gpu_wait(bench_step_dt())
        .total_frame_us;

    let _ = warm_session.app_mut().tree_mut().dispatch_key_tab(false);
    let _ = warm_session.app_mut().tree_mut().dispatch_key_activate();
    if warm_state.pulse_count.get() < 1 {
        return Err("keyboard Tab+Activate failed to increment pulse_count".to_string());
    }
    let post_text = warm_session.step_frame_with_gpu_wait(bench_step_dt());
    let relayout_baseline = post_text.total_relayout_passes;

    Ok(Some((
        cold_first_frame_us,
        warm_first_frame_us,
        warm_session,
        warm_state,
        relayout_baseline,
    )))
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(default)
}

fn run_backend_bench(
    backend_name: &'static str,
    preference: RenderBackendPreference,
) -> Result<Option<BenchResult>, String> {
    let Some((
        cold_first_frame_us,
        warm_first_frame_us,
        mut warm_session,
        state,
        relayout_baseline,
    )) = step_and_prepare_warm_session(preference)?
    else {
        return Ok(None);
    };
    let warmup_frames = env_u64("KRUI_BENCH_WARMUP_FRAMES", WARMUP_FRAMES as u64) as usize;
    let measured_frames =
        (env_u64("KRUI_BENCH_MEASURED_FRAMES", MEASURED_FRAMES as u64) as usize).max(1);
    let inject_slow_us = env_u64("KRUI_BENCH_INJECT_SLOW_US", 0);

    let step_dt = bench_step_dt();
    for i in 0..warmup_frames {
        if i % 45 == 15 {
            state.shake_trigger.update(|v| *v = !*v);
            state
                .spring_target_x
                .update(|x| *x = if *x > 0.0 { 0.0 } else { 24.0 });
        }
        let _ = warm_session.step_frame_with_gpu_wait(step_dt);
    }

    let mut samples = Vec::with_capacity(measured_frames);
    for i in 0..measured_frames {
        if i % 60 == 0 {
            state.shake_trigger.update(|v| *v = !*v);
            state
                .spring_target_x
                .update(|x| *x = if *x > 0.0 { 0.0 } else { 24.0 });
        }
        let telemetry = warm_session.step_frame_with_gpu_wait(step_dt);
        samples.push(telemetry.total_frame_us.saturating_add(inject_slow_us));
    }

    let final_relayouts = warm_session
        .step_frame_with_gpu_wait(step_dt)
        .total_relayout_passes;
    let relayouts_during_anim = final_relayouts.saturating_sub(relayout_baseline);
    samples.sort_unstable();
    let p99_idx = ((samples.len() * 99) / 100).min(samples.len() - 1);
    Ok(Some(BenchResult {
        backend_name,
        cold_first_frame_us,
        warm_first_frame_us,
        p50_us: samples[samples.len() / 2],
        p99_us: samples[p99_idx],
        max_us: *samples.last().unwrap_or(&0),
        relayouts_during_anim,
    }))
}

fn validate_bench_result(res: &BenchResult) -> bool {
    println!(
        "[{:<8}] cold_1st={:>6}us | warm_1st={:>6}us | p50={:>5}us | p99={:>5}us | max={:>6}us | anim_relayouts={}",
        res.backend_name,
        res.cold_first_frame_us,
        res.warm_first_frame_us,
        res.p50_us,
        res.p99_us,
        res.max_us,
        res.relayouts_during_anim
    );
    let step_hz = env_u64("KRUI_BENCH_STEP_HZ", DEFAULT_STEP_HZ).max(1);
    let default_budget = FrameTelemetry::budget_us_for_refresh_mhz(
        (step_hz as u32)
            .saturating_mul(1_000)
            .max(DEFAULT_BENCH_REFRESH_MHZ),
    );
    let budget_us = env_u64("KRUI_BENCH_BUDGET_US", default_budget);
    let mut ok = true;
    if res.relayouts_during_anim != 0 {
        eprintln!(
            "[BENCH FAILED] {} triggered {} relayouts during transform/opacity animation!",
            res.backend_name, res.relayouts_during_anim
        );
        ok = false;
    }
    if res.p50_us > budget_us {
        eprintln!(
            "[BENCH FAILED] {} p50={}us exceeds frame budget ({}us)!",
            res.backend_name, res.p50_us, budget_us
        );
        ok = false;
    }
    if res.p99_us > budget_us {
        eprintln!(
            "[BENCH FAILED] {} p99={}us exceeds frame p99 budget ({}us)!",
            res.backend_name, res.p99_us, budget_us
        );
        ok = false;
    }
    ok
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BenchSuite {
    Core,
    Stress,
    Css,
    All,
}

fn parse_cli_flags() -> (BenchSuite, bool, bool) {
    let mut suite = BenchSuite::Core;
    let mut allow_missing_wgpu = std::env::var("KRUI_BENCH_ALLOW_MISSING_WGPU")
        .ok()
        .is_some_and(|v| v == "1");
    let mut baseline_only = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let val_opt = if arg == "--suite" {
            args.next()
        } else if let Some(v) = arg.strip_prefix("--suite=") {
            Some(v.to_string())
        } else {
            if arg == "--allow-missing-wgpu" {
                allow_missing_wgpu = true;
            } else if arg == "--baseline" {
                baseline_only = true;
            }
            None
        };
        if let Some(val) = val_opt {
            suite = match val.as_str() {
                "stress" => BenchSuite::Stress,
                "css" => BenchSuite::Css,
                "all" => BenchSuite::All,
                _ => BenchSuite::Core,
            };
        }
    }
    (suite, allow_missing_wgpu, baseline_only)
}

fn run_core_suite(wgpu: stress::WgpuBenchFlags) -> bool {
    println!("==================================================================");
    println!(
        " [KRui Release Benchmark] warmup={WARMUP_FRAMES} frames, measured={MEASURED_FRAMES} frames"
    );
    println!("==================================================================");

    let mut failed = false;
    for (name, pref) in [
        ("TinySkia", RenderBackendPreference::ForceTinySkia),
        ("Wgpu", RenderBackendPreference::ForceWgpu),
    ] {
        let res_opt = if name == "Wgpu" && wgpu.force_missing {
            Ok(None)
        } else {
            run_backend_bench(name, pref)
        };
        match res_opt {
            Ok(Some(res)) => {
                if !validate_bench_result(&res) {
                    failed = true;
                }
            }
            Ok(None) if name == "Wgpu" && !wgpu.allow_missing => {
                eprintln!(
                    "[BENCH FAILED] {name} backend is unavailable! Pass --allow-missing-wgpu only on headless CI without GPU/software adapter."
                );
                failed = true;
            }
            Ok(None) => {
                println!("[{name:<8}] Backend unavailable on this machine (skipped)");
            }
            Err(err) => {
                eprintln!("[BENCH FAILED] {name}: {err}");
                failed = true;
            }
        }
    }
    !failed
}

fn main() -> std::process::ExitCode {
    let (suite, allow_missing_wgpu, baseline_only) = parse_cli_flags();
    let force_missing_wgpu = std::env::var("KRUI_BENCH_FORCE_MISSING_WGPU")
        .ok()
        .is_some_and(|v| v == "1");
    let wgpu = stress::WgpuBenchFlags {
        allow_missing: allow_missing_wgpu,
        force_missing: force_missing_wgpu,
    };

    let mut ok = true;
    if matches!(suite, BenchSuite::Core | BenchSuite::All) {
        ok &= run_core_suite(wgpu);
    }
    if matches!(suite, BenchSuite::Stress | BenchSuite::All) {
        ok &= stress::run_stress_suite(wgpu, baseline_only);
    }
    if matches!(suite, BenchSuite::Css | BenchSuite::All) {
        ok &= css_stress::run_css_suite(&css_stress::CssStressConfig::default());
    }
    if ok {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
