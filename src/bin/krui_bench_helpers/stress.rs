//! Runner and budget verification for `krui-bench --suite <stress|all>`.

#[path = "workloads.rs"]
mod workloads;

use krui::*;

const STRESS_WARMUP_FRAMES: usize = 30;
const STRESS_MEASURED_FRAMES: usize = 200;
const RESIZE_SWEEP_WIDTHS: usize = 32;
const STRESS_WIDTH: u32 = 1280;
const STRESS_HEIGHT: u32 = 800;
const STRESS_DT: f32 = 1.0 / 120.0;
const DEFAULT_STRESS_BUDGET_US: u64 = 2_000;
const RESIZE_STRESS_BUDGET_US: u64 = 4_000;

struct StressResult {
    name: &'static str,
    p50_us: u64,
    p95_us: u64,
    p99_us: u64,
    max_us: u64,
    budget_us: u64,
    relayouts: u64,
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(default)
}

fn new_wgpu_session(w: u32, h: u32) -> Option<EngineSession> {
    reset_reactive_runtime();
    let session = EngineSession::new(w, h, RenderBackendPreference::ForceWgpu);
    if session.renderer.backend_kind() != ActiveBackendKind::Wgpu {
        return None;
    }
    Some(session)
}

fn summarize_samples(
    name: &'static str,
    mut samples: Vec<u64>,
    budget_us: u64,
    relayouts: u64,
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
        budget_us,
        relayouts,
    }
}

fn bench_sparse_2500(warmup: usize, measured: usize, inject_slow_us: u64) -> Option<StressResult> {
    let mut session = new_wgpu_session(STRESS_WIDTH, STRESS_HEIGHT)?;
    let h = workloads::mount_sparse_2500(&mut session, STRESS_DT);
    for i in 0..warmup {
        workloads::step_sparse_2500(&mut session, &h, i);
        let _ = session.step_frame_with_gpu_wait(STRESS_DT);
    }
    let relayout_before = session
        .step_frame_with_gpu_wait(STRESS_DT)
        .total_relayout_passes;
    let mut samples = Vec::with_capacity(measured);
    for i in 0..measured {
        workloads::step_sparse_2500(&mut session, &h, warmup + i);
        let t = session.step_frame_with_gpu_wait(STRESS_DT);
        samples.push(t.total_frame_us.saturating_add(inject_slow_us));
    }
    let relayout_after = session
        .step_frame_with_gpu_wait(STRESS_DT)
        .total_relayout_passes;
    Some(summarize_samples(
        "sparse_2500_interaction",
        samples,
        env_u64("KRUI_BENCH_STRESS_BUDGET_US", DEFAULT_STRESS_BUDGET_US),
        relayout_after.saturating_sub(relayout_before),
    ))
}

fn bench_virtual_list(warmup: usize, measured: usize, inject_slow_us: u64) -> Option<StressResult> {
    let mut session = new_wgpu_session(STRESS_WIDTH, STRESS_HEIGHT)?;
    let mut h = workloads::mount_virtual_list(&mut session, STRESS_DT);
    for _ in 0..warmup {
        workloads::step_virtual_list(&mut session, &mut h, false);
        let _ = session.step_frame_with_gpu_wait(STRESS_DT);
    }
    let relayout_before = session
        .step_frame_with_gpu_wait(STRESS_DT)
        .total_relayout_passes;
    let mut samples = Vec::with_capacity(measured);
    for _ in 0..measured {
        workloads::step_virtual_list(&mut session, &mut h, true);
        let t = session.step_frame_with_gpu_wait(STRESS_DT);
        samples.push(t.total_frame_us.saturating_add(inject_slow_us));
    }
    let relayout_after = session
        .step_frame_with_gpu_wait(STRESS_DT)
        .total_relayout_passes;
    Some(summarize_samples(
        "virtual_list_10k_scroll",
        samples,
        env_u64("KRUI_BENCH_STRESS_BUDGET_US", DEFAULT_STRESS_BUDGET_US),
        relayout_after.saturating_sub(relayout_before),
    ))
}

fn bench_resize_2500(warmup: usize, inject_slow_us: u64) -> Option<StressResult> {
    let mut session = new_wgpu_session(STRESS_WIDTH, STRESS_HEIGHT)?;
    let _h = workloads::mount_sparse_2500(&mut session, STRESS_DT);
    for i in 0..warmup {
        let w = 900 + ((i % 12) as u32) * 32;
        session.resize(w, STRESS_HEIGHT);
        let _ = session.step_frame_with_gpu_wait(STRESS_DT);
    }
    let relayout_before = session
        .step_frame_with_gpu_wait(STRESS_DT)
        .total_relayout_passes;
    let steps = env_u64("KRUI_BENCH_RESIZE_STEPS", RESIZE_SWEEP_WIDTHS as u64) as usize;
    let mut samples = Vec::with_capacity(steps.max(1));
    for i in 0..steps.max(1) {
        let w = 880 + (i as u32 % 32) * 12;
        session.resize(w, STRESS_HEIGHT);
        let t = session.step_frame_with_gpu_wait(STRESS_DT);
        samples.push(t.total_frame_us.saturating_add(inject_slow_us));
    }
    let relayout_after = session
        .step_frame_with_gpu_wait(STRESS_DT)
        .total_relayout_passes;
    Some(summarize_samples(
        "resize_2500_drag",
        samples,
        env_u64("KRUI_BENCH_RESIZE_BUDGET_US", RESIZE_STRESS_BUDGET_US),
        relayout_after.saturating_sub(relayout_before),
    ))
}

fn bench_excel_grid(warmup: usize, measured: usize, inject_slow_us: u64) -> Option<StressResult> {
    let mut session = new_wgpu_session(STRESS_WIDTH, STRESS_HEIGHT)?;
    let h = workloads::mount_excel_grid(&mut session, STRESS_DT);
    for i in 0..warmup {
        workloads::step_excel_grid(&h, i);
        let _ = session.step_frame_with_gpu_wait(STRESS_DT);
    }
    let relayout_before = session
        .step_frame_with_gpu_wait(STRESS_DT)
        .total_relayout_passes;
    let mut samples = Vec::with_capacity(measured);
    for i in 0..measured {
        workloads::step_excel_grid(&h, warmup + i);
        let t = session.step_frame_with_gpu_wait(STRESS_DT);
        samples.push(t.total_frame_us.saturating_add(inject_slow_us));
    }
    let relayout_after = session
        .step_frame_with_gpu_wait(STRESS_DT)
        .total_relayout_passes;
    Some(summarize_samples(
        "excel_grid_1000x20",
        samples,
        env_u64("KRUI_BENCH_STRESS_BUDGET_US", DEFAULT_STRESS_BUDGET_US),
        relayout_after.saturating_sub(relayout_before),
    ))
}

fn validate_stress_result(res: &StressResult, baseline_only: bool) -> bool {
    println!(
        "[Wgpu:{:<23}] p50={:>6}us | p95={:>6}us | p99={:>6}us | max={:>6}us | budget={:>5}us | relayouts={}",
        res.name, res.p50_us, res.p95_us, res.p99_us, res.max_us, res.budget_us, res.relayouts
    );
    if baseline_only || cfg!(debug_assertions) {
        return true;
    }
    if res.p99_us > res.budget_us {
        eprintln!(
            "[BENCH FAILED] Wgpu:{} p99={}us exceeds budget ({}us)!",
            res.name, res.p99_us, res.budget_us
        );
        return false;
    }
    true
}

pub(crate) fn run_stress_suite(
    allow_missing_wgpu: bool,
    force_missing_wgpu: bool,
    baseline_only: bool,
) -> bool {
    println!("------------------------------------------------------------------");
    println!(" [KRui Stress Suite] Wgpu 144Hz+ Workloads (baseline={baseline_only})");
    println!("------------------------------------------------------------------");
    if force_missing_wgpu || new_wgpu_session(64, 64).is_none() {
        if allow_missing_wgpu {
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
        if !validate_stress_result(&res, baseline_only) {
            ok = false;
        }
    }
    ok
}
