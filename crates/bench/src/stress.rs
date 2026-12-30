//! Runner and budget verification for `krui-bench --suite <stress|all>`.

mod workloads;

use krui_core::CoreApp;
use krui_scene::{ActiveBackendKind, RenderBackendPreference, SceneBuildPerfStats};
use krui_signals::reset_reactive_runtime;
use krui_winit::EngineSession;

const STRESS_WARMUP_FRAMES: usize = 30;
const STRESS_MEASURED_FRAMES: usize = 200;
const RESIZE_SWEEP_WIDTHS: usize = 32;
const STRESS_WIDTH: u32 = 1280;
const STRESS_HEIGHT: u32 = 800;
const DEFAULT_STRESS_STEP_HZ: u64 = 60;
const DEFAULT_STRESS_BUDGET_US: u64 = 2_000;
const RESIZE_STRESS_BUDGET_US: u64 = 4_000;

fn stress_dt() -> f32 {
    let hz = env_u64("KRUI_BENCH_STEP_HZ", DEFAULT_STRESS_STEP_HZ).max(1);
    1.0 / (hz as f32)
}

struct StressResult {
    name: &'static str,
    p50_us: u64,
    p95_us: u64,
    p99_us: u64,
    max_us: u64,
    budget_us: u64,
    relayouts: u64,
    hover_relayouts: u64,
    max_hover_damage_ratio: f32,
    warm_culled: u64,
    stats: SceneBuildPerfStats,
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(default)
}

fn new_wgpu_session(w: u32, h: u32) -> Option<EngineSession<CoreApp>> {
    reset_reactive_runtime();
    let session = EngineSession::new(CoreApp::new(), w, h, RenderBackendPreference::ForceWgpu);
    if session.renderer.backend_kind() != ActiveBackendKind::Wgpu {
        return None;
    }
    Some(session)
}

struct SampleMetrics {
    budget_us: u64,
    relayouts: u64,
    hover_relayouts: u64,
    max_hover_damage_ratio: f32,
    stats: SceneBuildPerfStats,
}

#[derive(Clone, Copy)]
enum StressValidationMode {
    BaselineOnly,
    Enforce { enforce_budget_in_debug: bool },
}

#[derive(Clone, Copy)]
pub(crate) struct WgpuBenchFlags {
    pub allow_missing: bool,
    pub force_missing: bool,
}

fn summarize_samples(
    name: &'static str,
    mut samples: Vec<u64>,
    metrics: SampleMetrics,
) -> StressResult {
    samples.sort_unstable();
    let n = samples.len().max(1);
    let p50_us = samples.get(n / 2).copied().unwrap_or(0);
    let p95_idx = ((n * 95) / 100).min(n - 1);
    let p99_idx = ((n * 99) / 100).min(n - 1);
    let p95_us = samples.get(p95_idx).copied().unwrap_or(0);
    let p99_us = samples.get(p99_idx).copied().unwrap_or(0);
    let max_us = samples.last().copied().unwrap_or(0);
    StressResult {
        name,
        p50_us,
        p95_us,
        p99_us,
        max_us,
        budget_us: metrics.budget_us,
        relayouts: metrics.relayouts,
        hover_relayouts: metrics.hover_relayouts,
        max_hover_damage_ratio: metrics.max_hover_damage_ratio,
        warm_culled: 0,
        stats: metrics.stats,
    }
}

fn bench_sparse_2500(warmup: usize, measured: usize, inject_slow_us: u64) -> Option<StressResult> {
    let mut session = new_wgpu_session(STRESS_WIDTH, STRESS_HEIGHT)?;
    let h = workloads::mount_sparse_2500(&mut session, stress_dt());
    for i in 0..warmup {
        workloads::step_sparse_2500(&mut session, &h, i);
        let _ = session.step_frame_with_gpu_wait(stress_dt());
    }
    let baseline = session.step_frame_with_gpu_wait(stress_dt());
    let relayout_before = baseline.total_relayout_passes;
    let warm_culled = session.app().tree().perf_scene_stats().culled_subtrees;
    session.app_mut().tree_mut().reset_perf_scene_stats();
    let mut samples = Vec::with_capacity(measured);
    let mut relayout_after = relayout_before;
    let mut hover_relayouts = 0_u64;
    let mut max_hover_dmg = 0.0_f32;
    for i in 0..measured {
        workloads::step_sparse_2500(&mut session, &h, warmup + i);
        let t = session.step_frame_with_gpu_wait(stress_dt());
        relayout_after = t.total_relayout_passes;
        if (warmup + i).is_multiple_of(3) {
            hover_relayouts += u64::from(t.layout_ran);
            let dmg_ratio = session
                .last_frame_damage
                .damage_area_ratio(STRESS_WIDTH, STRESS_HEIGHT);
            max_hover_dmg = max_hover_dmg.max(dmg_ratio);
        }
        samples.push(t.total_frame_us.saturating_add(inject_slow_us));
    }
    let stats = session.app().tree().perf_scene_stats();
    let mut res = summarize_samples(
        "sparse_2500_interaction",
        samples,
        SampleMetrics {
            budget_us: env_u64("KRUI_BENCH_STRESS_BUDGET_US", DEFAULT_STRESS_BUDGET_US),
            relayouts: relayout_after.saturating_sub(relayout_before),
            hover_relayouts,
            max_hover_damage_ratio: max_hover_dmg,
            stats,
        },
    );
    res.warm_culled = warm_culled;
    Some(res)
}

fn bench_virtual_list(warmup: usize, measured: usize, inject_slow_us: u64) -> Option<StressResult> {
    let mut session = new_wgpu_session(STRESS_WIDTH, STRESS_HEIGHT)?;
    let mut h = workloads::mount_virtual_list(&mut session, stress_dt());
    for _ in 0..warmup {
        workloads::step_virtual_list(&mut session, &mut h, false);
        let _ = session.step_frame_with_gpu_wait(stress_dt());
    }
    let relayout_before = session
        .step_frame_with_gpu_wait(stress_dt())
        .total_relayout_passes;
    session.app_mut().tree_mut().reset_perf_scene_stats();
    let mut samples = Vec::with_capacity(measured);
    let mut relayout_after = relayout_before;
    for _ in 0..measured {
        workloads::step_virtual_list(&mut session, &mut h, false);
        let t = session.step_frame_with_gpu_wait(stress_dt());
        relayout_after = t.total_relayout_passes;
        samples.push(t.total_frame_us.saturating_add(inject_slow_us));
    }
    let stats = session.app().tree().perf_scene_stats();
    Some(summarize_samples(
        "virtual_list_10k_scroll",
        samples,
        SampleMetrics {
            budget_us: env_u64("KRUI_BENCH_STRESS_BUDGET_US", DEFAULT_STRESS_BUDGET_US),
            relayouts: relayout_after.saturating_sub(relayout_before),
            hover_relayouts: 0,
            max_hover_damage_ratio: 0.0,
            stats,
        },
    ))
}

fn bench_resize_2500(warmup: usize, inject_slow_us: u64) -> Option<StressResult> {
    let mut session = new_wgpu_session(STRESS_WIDTH, STRESS_HEIGHT)?;
    let _h = workloads::mount_sparse_2500(&mut session, stress_dt());
    for i in 0..warmup {
        let w = 900 + ((i % 12) as u32) * 32;
        session.resize(w, STRESS_HEIGHT);
        let _ = session.step_frame_with_gpu_wait(stress_dt());
    }
    let relayout_before = session
        .step_frame_with_gpu_wait(stress_dt())
        .total_relayout_passes;
    session.app_mut().tree_mut().reset_perf_scene_stats();
    let steps = env_u64("KRUI_BENCH_RESIZE_STEPS", RESIZE_SWEEP_WIDTHS as u64) as usize;
    let mut samples = Vec::with_capacity(steps.max(1));
    let mut relayout_after = relayout_before;
    for i in 0..steps.max(1) {
        let w = 880 + (i as u32 % 32) * 12;
        session.resize(w, STRESS_HEIGHT);
        let t = session.step_frame_with_gpu_wait(stress_dt());
        relayout_after = t.total_relayout_passes;
        samples.push(t.total_frame_us.saturating_add(inject_slow_us));
    }
    let stats = session.app().tree().perf_scene_stats();
    Some(summarize_samples(
        "resize_2500_drag",
        samples,
        SampleMetrics {
            budget_us: env_u64("KRUI_BENCH_RESIZE_BUDGET_US", RESIZE_STRESS_BUDGET_US),
            relayouts: relayout_after.saturating_sub(relayout_before),
            hover_relayouts: 0,
            max_hover_damage_ratio: 0.0,
            stats,
        },
    ))
}

fn bench_excel_grid(warmup: usize, measured: usize, inject_slow_us: u64) -> Option<StressResult> {
    let mut session = new_wgpu_session(STRESS_WIDTH, STRESS_HEIGHT)?;
    let h = workloads::mount_excel_grid(&mut session, stress_dt());
    for i in 0..warmup {
        workloads::step_excel_grid(&h, i);
        let _ = session.step_frame_with_gpu_wait(stress_dt());
    }
    let relayout_before = session
        .step_frame_with_gpu_wait(stress_dt())
        .total_relayout_passes;
    session.app_mut().tree_mut().reset_perf_scene_stats();
    let mut samples = Vec::with_capacity(measured);
    let mut relayout_after = relayout_before;
    for i in 0..measured {
        workloads::step_excel_grid(&h, warmup + i);
        let t = session.step_frame_with_gpu_wait(stress_dt());
        relayout_after = t.total_relayout_passes;
        samples.push(t.total_frame_us.saturating_add(inject_slow_us));
    }
    let stats = session.app().tree().perf_scene_stats();
    Some(summarize_samples(
        "excel_grid_1000x20",
        samples,
        SampleMetrics {
            budget_us: env_u64("KRUI_BENCH_STRESS_BUDGET_US", DEFAULT_STRESS_BUDGET_US),
            relayouts: relayout_after.saturating_sub(relayout_before),
            hover_relayouts: 0,
            max_hover_damage_ratio: 0.0,
            stats,
        },
    ))
}

fn print_stress_result(res: &StressResult) {
    println!(
        "[Wgpu:{:<23}] p50={:>5}us | p95={:>5}us | p99={:>5}us | max={:>5}us | budget={:>4}us | relayouts={} | restyles={} | shapes={} | culled={} | slots={} | replays={} | hover_dmg={:.1}%",
        res.name,
        res.p50_us,
        res.p95_us,
        res.p99_us,
        res.max_us,
        res.budget_us,
        res.relayouts,
        res.stats.restyle_passes,
        res.stats.text_shape_calls,
        res.stats.culled_subtrees,
        res.stats.slot_fast_patches,
        res.stats.cached_subtree_replays,
        res.max_hover_damage_ratio * 100.0
    );
}

fn validate_stress_invariants(res: &StressResult) -> bool {
    let mut ok = true;
    match res.name {
        "sparse_2500_interaction" => {
            if res.hover_relayouts != 0 {
                eprintln!(
                    "[BENCH FAILED] {} hover relayouts={}",
                    res.name, res.hover_relayouts
                );
                ok = false;
            }
            if res.max_hover_damage_ratio > 0.10 {
                eprintln!(
                    "[BENCH FAILED] {} max_hover_damage_ratio={:.3} > 0.10",
                    res.name, res.max_hover_damage_ratio
                );
                ok = false;
            }
            if res.warm_culled == 0
                || (res.stats.culled_subtrees == 0 && res.stats.cached_subtree_replays == 0)
            {
                eprintln!(
                    "[BENCH FAILED] {} warm_culled={} culled_subtrees={} cached_subtree_replays={}",
                    res.name,
                    res.warm_culled,
                    res.stats.culled_subtrees,
                    res.stats.cached_subtree_replays
                );
                ok = false;
            }
        }
        "virtual_list_10k_scroll"
            if res.relayouts != 0
                || res.stats.restyle_passes != 0
                || res.stats.culled_subtrees == 0 =>
        {
            eprintln!(
                "[BENCH FAILED] {} invariant failed: relayouts={}, restyles={}, culled={}",
                res.name, res.relayouts, res.stats.restyle_passes, res.stats.culled_subtrees
            );
            ok = false;
        }
        "resize_2500_drag" if res.stats.text_shape_calls != 0 => {
            eprintln!(
                "[BENCH FAILED] {} text_shape_calls={} != 0",
                res.name, res.stats.text_shape_calls
            );
            ok = false;
        }
        "excel_grid_1000x20" if res.relayouts != 0 || res.stats.restyle_passes != 0 => {
            eprintln!(
                "[BENCH FAILED] {} invariant failed: relayouts={}, restyles={}",
                res.name, res.relayouts, res.stats.restyle_passes
            );
            ok = false;
        }
        _ => {}
    }
    ok
}

fn validate_stress_result(res: &StressResult, mode: StressValidationMode) -> bool {
    print_stress_result(res);
    let StressValidationMode::Enforce {
        enforce_budget_in_debug,
    } = mode
    else {
        return true;
    };
    let mut ok = validate_stress_invariants(res);
    if (!cfg!(debug_assertions) || enforce_budget_in_debug) && res.p99_us > res.budget_us {
        eprintln!(
            "[BENCH FAILED] Wgpu:{} p99={}us exceeds budget ({}us)!",
            res.name, res.p99_us, res.budget_us
        );
        ok = false;
    }
    ok
}

pub(crate) fn run_stress_suite(wgpu: WgpuBenchFlags, baseline_only: bool) -> bool {
    println!("------------------------------------------------------------------");
    println!(" [KRui Stress Suite] Wgpu 144Hz+ Workloads (baseline={baseline_only})");
    println!("------------------------------------------------------------------");
    if wgpu.force_missing || new_wgpu_session(64, 64).is_none() {
        if wgpu.allow_missing {
            println!("[Wgpu:stress] [SKIPPED] Wgpu adapter unavailable");
            return true;
        }
        eprintln!("[BENCH FAILED] Wgpu backend unavailable for stress suite!");
        return false;
    }
    let warmup = env_u64("KRUI_BENCH_WARMUP_FRAMES", STRESS_WARMUP_FRAMES as u64) as usize;
    let measured =
        (env_u64("KRUI_BENCH_MEASURED_FRAMES", STRESS_MEASURED_FRAMES as u64) as usize).max(1);
    let inject_slow_us = env_u64("KRUI_BENCH_INJECT_SLOW_US", 0);
    let enforce_budget_in_debug =
        inject_slow_us > 0 || env_u64("KRUI_BENCH_ENFORCE_BUDGET", 0) != 0;
    let validation_mode = if baseline_only {
        StressValidationMode::BaselineOnly
    } else {
        StressValidationMode::Enforce {
            enforce_budget_in_debug,
        }
    };

    let results = [
        bench_sparse_2500(warmup, measured, inject_slow_us),
        bench_virtual_list(warmup, measured, inject_slow_us),
        bench_resize_2500(warmup.min(16), inject_slow_us),
        bench_excel_grid(warmup, measured, inject_slow_us),
    ];
    let mut ok = true;
    for res_opt in results {
        let Some(res) = res_opt else {
            ok = false;
            continue;
        };
        if !validate_stress_result(&res, validation_mode) {
            ok = false;
        }
    }
    ok
}
