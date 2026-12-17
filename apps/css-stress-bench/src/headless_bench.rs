//! Deterministic headless CSS engine and end-to-end UI stress benchmark suite (`--headless`).

use crate::app_view::mount_stress_app;
use crate::css_suite::{
    build_stress_stylesheet, percentile_us, run_pure_css_engine_benchmarks, StressConfig,
    StressTheme,
};
use krui::{
    reset_reactive_runtime, Color, DamageRect, EngineSession, LayoutRect, Mods, NodeId, PaintScene,
    ReactiveSession, RenderBackendPreference, Signal, ViewTree,
};
use krui_css_engine::{CssDomMutation, CssEngine, DeviceConfig, StyleSheetOrigin};
use std::time::Instant;

const HEADLESS_W: u32 = 1280;
const HEADLESS_H: u32 = 840;
const HEADLESS_DT: f32 = 1.0 / 120.0;
const WARMUP_FRAMES: usize = 20;
const SCROLL_SWEEP_ITERS: usize = 120;
const HOVER_SWEEP_ITERS: usize = 80;
const TYPING_SWEEP_CHARS: usize = 40;
const RESIZE_SWEEP_ITERS: usize = 32;
const THEME_SWAP_ITERS: usize = 12;

/// CLI-selectable backend preference for `krui-css-stress-bench`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StressBenchBackend {
    #[default]
    Auto,
    Hybrid,
    Gpu,
    Cpu,
}

struct SweepStats {
    p50_us: u64,
    p95_us: u64,
    p99_us: u64,
    max_us: u64,
    relayouts: u64,
    restyles: u64,
}

fn summarize_sweep(mut samples: Vec<u64>, relayouts: u64, restyles: u64) -> SweepStats {
    samples.sort_unstable();
    let max_us = samples.last().copied().unwrap_or(0);
    SweepStats {
        p50_us: percentile_us(&samples, 50),
        p95_us: percentile_us(&samples, 95),
        p99_us: percentile_us(&samples, 99),
        max_us,
        relayouts,
        restyles,
    }
}

fn print_pure_css_report(cfg: &StressConfig, rep: &crate::css_suite::CssEngineBenchReport) {
    println!("==================================================================");
    println!(
        " [KRui cssparser Stress Bench] cards={} vars={} rules={}",
        cfg.card_count, cfg.var_count, cfg.rule_count
    );
    println!("==================================================================");
    println!(
        "[CssEngine] bytes={} | dom_nodes={} | diagnostics={} | cold_parse={}us | warm_parse={}us | init_cascade={}us",
        rep.stylesheet_bytes,
        rep.dom_nodes,
        rep.diagnostics_count,
        rep.cold_parse_us,
        rep.warm_parse_us,
        rep.initial_cascade_us
    );
    println!(
        "[CssEngine] theme_swap p50={}us p99={}us | :hover p50={}us p99={}us | :has p50={}us p99={}us | var() p50={}us p99={}us | filter_skips={}",
        rep.theme_swap_p50_us,
        rep.theme_swap_p99_us,
        rep.hover_restyle_p50_us,
        rep.hover_restyle_p99_us,
        rep.has_checked_restyle_p50_us,
        rep.has_checked_restyle_p99_us,
        rep.var_override_restyle_p50_us,
        rep.var_override_restyle_p99_us,
        rep.skipped_by_filter
    );
}

fn print_sweep_stats(label: &str, stats: &SweepStats) {
    println!(
        "[{label:<14}] p50={:>5}us | p95={:>5}us | p99={:>5}us | max={:>6}us | relayouts={} | restyles={}",
        stats.p50_us,
        stats.p95_us,
        stats.p99_us,
        stats.max_us,
        stats.relayouts,
        stats.restyles
    );
}

fn run_scroll_sweep(session: &mut EngineSession, scroll_id: NodeId) -> (SweepStats, f32) {
    let rect = session.tree.node_layout(scroll_id).unwrap_or(LayoutRect {
        x: 0.0,
        y: 120.0,
        width: HEADLESS_W as f32,
        height: 600.0,
    });
    let cx = rect.x + rect.width * 0.5;
    let cy = rect.y + rect.height * 0.5;

    let pre = session.step_frame_with_gpu_wait(HEADLESS_DT);
    let base_relayout = pre.total_relayout_passes;
    let base_restyle = session.tree.perf_scene_stats().restyle_passes;

    let mut samples = Vec::with_capacity(SCROLL_SWEEP_ITERS);
    let mut last_relayout = base_relayout;
    let mut max_scroll_y = 0.0_f32;
    for i in 0..SCROLL_SWEEP_ITERS {
        let dy = if i < SCROLL_SWEEP_ITERS / 2 {
            -120.0
        } else {
            120.0
        };
        let _ = session
            .tree
            .dispatch_wheel(cx, cy, 0.0, dy, Mods::default());
        let tel = session.step_frame_with_gpu_wait(HEADLESS_DT);
        last_relayout = tel.total_relayout_passes;
        samples.push(tel.total_frame_us);
        if let Some(sy) = session.tree.scroll_offset_y(scroll_id) {
            max_scroll_y = max_scroll_y.max(sy);
        }
    }
    let after_restyle = session.tree.perf_scene_stats().restyle_passes;
    (
        summarize_sweep(
            samples,
            last_relayout.saturating_sub(base_relayout),
            after_restyle.saturating_sub(base_restyle),
        ),
        max_scroll_y,
    )
}

fn run_hover_sweep(session: &mut EngineSession, scroll_id: NodeId) -> SweepStats {
    let rect = session.tree.node_layout(scroll_id).unwrap_or(LayoutRect {
        x: 0.0,
        y: 120.0,
        width: HEADLESS_W as f32,
        height: 600.0,
    });
    let base_restyle = session.tree.perf_scene_stats().restyle_passes;
    let base_relayout = session.tree.relayout_passes();
    let mut samples = Vec::with_capacity(HOVER_SWEEP_ITERS);
    for i in 0..HOVER_SWEEP_ITERS {
        let px = rect.x + 80.0 + ((i % 4) as f32) * 250.0;
        let py = rect.y + 80.0 + (((i / 4) % 3) as f32) * 140.0;
        let _ = session
            .tree
            .dispatch_pointer_move_with_mods(px, py, Mods::default());
        let tel = session.step_frame_with_gpu_wait(HEADLESS_DT);
        samples.push(tel.total_frame_us);
    }
    let relayouts = session.tree.relayout_passes().saturating_sub(base_relayout);
    let restyles = session
        .tree
        .perf_scene_stats()
        .restyle_passes
        .saturating_sub(base_restyle);
    summarize_sweep(samples, relayouts, restyles)
}

fn run_typing_sweep(session: &mut EngineSession, input_id: NodeId) -> (SweepStats, usize) {
    let _ = session.tree.set_focus_to_node(input_id);
    let base_restyle = session.tree.perf_scene_stats().restyle_passes;
    let base_relayout = session.tree.relayout_passes();
    let mut samples = Vec::with_capacity(TYPING_SWEEP_CHARS);
    for i in 0..TYPING_SWEEP_CHARS {
        let ch = match i % 4 {
            0 => "k",
            1 => "r",
            2 => "u",
            _ => "i",
        };
        let _ = session.tree.dispatch_text_input(ch);
        let tel = session.step_frame_with_gpu_wait(HEADLESS_DT);
        samples.push(tel.total_frame_us);
    }
    let typed_len = session
        .tree
        .node_text(input_id)
        .map_or(0, |t| t.chars().count());
    let relayouts = session.tree.relayout_passes().saturating_sub(base_relayout);
    let restyles = session
        .tree
        .perf_scene_stats()
        .restyle_passes
        .saturating_sub(base_restyle);
    (summarize_sweep(samples, relayouts, restyles), typed_len)
}

struct ResizeDetail {
    resize_p50_us: u64,
    resize_max_us: u64,
    frame_p50_us: u64,
    frame_max_us: u64,
    probe_resize_us: u64,
    probe_scene_us: u64,
    probe_restyle_us: u64,
    probe_layout_us: u64,
    probe_world_rect_us: u64,
    probe_paint_us: u64,
    probe_gpu_us: u64,
    probe_prims: usize,
    shape_calls: u64,
    culled_subtrees: u64,
}

fn median_sorted(samples: &mut [u64]) -> (u64, u64) {
    samples.sort_unstable();
    let max_us = samples.last().copied().unwrap_or(0);
    (percentile_us(samples, 50), max_us)
}

struct ResizeProbeStats {
    resize_us: u64,
    scene_us: u64,
    restyle_us: u64,
    layout_us: u64,
    world_rect_us: u64,
    paint_us: u64,
    gpu_us: u64,
    prims: usize,
}

fn run_resize_probe(session: &mut EngineSession) -> ResizeProbeStats {
    const PROBE_W: [u32; 4] = [1270, 1263, 1256, 1249];
    const PROBE_H: [u32; 4] = [810, 807, 804, 801];
    let mut probe_scene = PaintScene::new(HEADLESS_W, HEADLESS_H, Color::TRANSPARENT);
    let mut r_samples = Vec::with_capacity(PROBE_W.len());
    let mut s_samples = Vec::with_capacity(PROBE_W.len());
    let mut restyle_samples = Vec::with_capacity(PROBE_W.len());
    let mut layout_samples = Vec::with_capacity(PROBE_W.len());
    let mut world_samples = Vec::with_capacity(PROBE_W.len());
    let mut paint_samples = Vec::with_capacity(PROBE_W.len());
    let mut g_samples = Vec::with_capacity(PROBE_W.len());
    let mut last_prims = 0_usize;
    for (&w, &h) in PROBE_W.iter().zip(PROBE_H.iter()) {
        let t_r = Instant::now();
        session.resize(w, h);
        r_samples.push(t_r.elapsed().as_micros() as u64);

        let t_scene = Instant::now();
        let _ = session
            .tree
            .build_paint_scene_with_damage_into(w, h, &mut probe_scene);
        s_samples.push(t_scene.elapsed().as_micros() as u64);
        let phases = session.tree.last_phase_timings();
        restyle_samples.push(phases.restyle_us);
        layout_samples.push(phases.layout_us);
        world_samples.push(phases.world_rect_us);
        paint_samples.push(phases.paint_us);
        last_prims = probe_scene.primitives.len();

        let t_gpu = Instant::now();
        let _ = session.renderer.render_scene_damaged(
            &probe_scene,
            &[DamageRect::new(0, 0, w, h)],
            &[],
        );
        session.renderer.finish_gpu_work();
        g_samples.push(t_gpu.elapsed().as_micros() as u64);
    }
    ResizeProbeStats {
        resize_us: median_sorted(&mut r_samples).0,
        scene_us: median_sorted(&mut s_samples).0,
        restyle_us: median_sorted(&mut restyle_samples).0,
        layout_us: median_sorted(&mut layout_samples).0,
        world_rect_us: median_sorted(&mut world_samples).0,
        paint_us: median_sorted(&mut paint_samples).0,
        gpu_us: median_sorted(&mut g_samples).0,
        prims: last_prims,
    }
}

fn run_resize_sweep(session: &mut EngineSession) -> (SweepStats, ResizeDetail) {
    let base_stats = session.tree.perf_scene_stats();
    let base_restyle = base_stats.restyle_passes;
    let base_shape = base_stats.text_shape_calls;
    let base_culled = base_stats.culled_subtrees;
    let base_relayout = session.tree.relayout_passes();
    let mut samples = Vec::with_capacity(RESIZE_SWEEP_ITERS);
    let mut resize_samples = Vec::with_capacity(RESIZE_SWEEP_ITERS);
    let mut frame_samples = Vec::with_capacity(RESIZE_SWEEP_ITERS);
    for i in 0..RESIZE_SWEEP_ITERS {
        let w = HEADLESS_W.saturating_sub((i as u32) * 7);
        let h = HEADLESS_H.saturating_sub(20 + (i as u32) * 3);
        let t0 = Instant::now();
        session.resize(w, h);
        let resize_us = t0.elapsed().as_micros() as u64;
        let tel = session.step_frame_with_gpu_wait(HEADLESS_DT);
        let frame_us = tel.total_frame_us;
        resize_samples.push(resize_us);
        frame_samples.push(frame_us);
        samples.push(resize_us.saturating_add(frame_us));
    }
    let relayouts = session.tree.relayout_passes().saturating_sub(base_relayout);
    let end_stats = session.tree.perf_scene_stats();
    let restyles = end_stats.restyle_passes.saturating_sub(base_restyle);
    let shape_calls = end_stats.text_shape_calls.saturating_sub(base_shape);
    let culled_subtrees = end_stats.culled_subtrees.saturating_sub(base_culled);

    let (resize_p50_us, resize_max_us) = median_sorted(&mut resize_samples);
    let (frame_p50_us, frame_max_us) = median_sorted(&mut frame_samples);
    let probe = run_resize_probe(session);

    session.resize(HEADLESS_W, HEADLESS_H);
    let _ = session.step_frame_with_gpu_wait(HEADLESS_DT);
    let detail = ResizeDetail {
        resize_p50_us,
        resize_max_us,
        frame_p50_us,
        frame_max_us,
        probe_resize_us: probe.resize_us,
        probe_scene_us: probe.scene_us,
        probe_restyle_us: probe.restyle_us,
        probe_layout_us: probe.layout_us,
        probe_world_rect_us: probe.world_rect_us,
        probe_paint_us: probe.paint_us,
        probe_gpu_us: probe.gpu_us,
        probe_prims: probe.prims,
        shape_calls,
        culled_subtrees,
    };
    (summarize_sweep(samples, relayouts, restyles), detail)
}

fn run_theme_swap_sweep(session: &mut EngineSession, cfg: &StressConfig) -> (SweepStats, usize) {
    let themes = [
        StressTheme::Obsidian,
        StressTheme::Solar,
        StressTheme::LiquidGlass,
    ];
    let sheets: Vec<String> = themes
        .iter()
        .map(|&t| build_stress_stylesheet(t, cfg.var_count, cfg.rule_count))
        .collect();
    let base_restyle = session.tree.perf_scene_stats().restyle_passes;
    let base_relayout = session.tree.relayout_passes();
    let mut samples = Vec::with_capacity(THEME_SWAP_ITERS);
    let mut last_prims = 0_usize;
    for i in 0..THEME_SWAP_ITERS {
        let css = &sheets[(i + 1) % sheets.len()];
        session.tree.set_document_stylesheets(&[css.as_str()]);
        let tel = session.step_frame_with_gpu_wait(HEADLESS_DT);
        last_prims = tel.render_stats.draw_primitives_submitted;
        samples.push(tel.total_frame_us);
    }
    let relayouts = session.tree.relayout_passes().saturating_sub(base_relayout);
    let restyles = session
        .tree
        .perf_scene_stats()
        .restyle_passes
        .saturating_sub(base_restyle);
    (summarize_sweep(samples, relayouts, restyles), last_prims)
}

/// Runs pure-CSS + end-to-end headless stress sweeps and validates correctness invariants.
#[must_use]
pub fn run_headless_bench(cfg: &StressConfig) -> bool {
    run_headless_bench_with_backend(cfg, StressBenchBackend::Auto)
}

/// Runs pure-CSS + end-to-end headless stress sweeps using the specified `backend` mode.
#[must_use]
pub fn run_headless_bench_with_backend(cfg: &StressConfig, backend: StressBenchBackend) -> bool {
    let pure_rep = run_pure_css_engine_benchmarks(cfg);
    print_pure_css_report(cfg, &pure_rep);
    if pure_rep.diagnostics_count != 0 {
        eprintln!(
            "[BENCH FAILED] expected 0 CSS parse diagnostics, got {}",
            pure_rep.diagnostics_count
        );
        return false;
    }

    reset_reactive_runtime();
    let pref = match backend {
        StressBenchBackend::Auto => RenderBackendPreference::Auto,
        StressBenchBackend::Hybrid => RenderBackendPreference::Hybrid,
        StressBenchBackend::Gpu => RenderBackendPreference::ForceWgpu,
        StressBenchBackend::Cpu => RenderBackendPreference::ForceTinySkia,
    };
    let mut session = EngineSession::new(HEADLESS_W, HEADLESS_H, pref);
    let backend_label = format!("{:?}", session.renderer.backend_kind());
    let app = session
        .reactive_session
        .clone()
        .enter(|| mount_stress_app(&mut session.tree, *cfg, pure_rep));

    let first = session.step_frame_with_gpu_wait(HEADLESS_DT);
    for _ in 0..WARMUP_FRAMES {
        let _ = session.step_frame_with_gpu_wait(HEADLESS_DT);
    }

    let (scroll_stats, max_scroll_y) = run_scroll_sweep(&mut session, app.scroll_id);
    let hover_stats = run_hover_sweep(&mut session, app.scroll_id);
    let (typing_stats, typed_len) = run_typing_sweep(&mut session, app.input_id);
    let (resize_stats, resize_detail) = run_resize_sweep(&mut session);
    let (theme_stats, last_prims) = run_theme_swap_sweep(&mut session, cfg);

    println!(
        "[Session:{backend_label}] first_frame={}us | first_prims={} | max_scroll_y={:.1}px | typed_len={}",
        first.total_frame_us, first.render_stats.draw_primitives_submitted, max_scroll_y, typed_len
    );
    print_sweep_stats("scroll_sweep", &scroll_stats);
    print_sweep_stats("hover_sweep", &hover_stats);
    print_sweep_stats("typing_sweep", &typing_stats);
    print_sweep_stats("resize_sweep", &resize_stats);
    println!(
        "[resize_detail ] resize_p50={}us resize_max={}us | frame_p50={}us frame_max={}us | probe(resize/scene/gpu/prims)={}us/{}us/{}us/{} | phases(restyle/layout/world/paint)={}us/{}us/{}us/{}us | shape_calls={} | culled_subtrees={}",
        resize_detail.resize_p50_us,
        resize_detail.resize_max_us,
        resize_detail.frame_p50_us,
        resize_detail.frame_max_us,
        resize_detail.probe_resize_us,
        resize_detail.probe_scene_us,
        resize_detail.probe_gpu_us,
        resize_detail.probe_prims,
        resize_detail.probe_restyle_us,
        resize_detail.probe_layout_us,
        resize_detail.probe_world_rect_us,
        resize_detail.probe_paint_us,
        resize_detail.shape_calls,
        resize_detail.culled_subtrees
    );
    print_sweep_stats("theme_swap", &theme_stats);

    drop(app);
    drop(session);

    let (for_n, nth_n) = if cfg.card_count >= 1_000 {
        (5_000, 2_000)
    } else {
        (250, 200)
    };
    let (for_ok, for_mount_us, for_unmount_us) = run_for_batch_unmount_bench(for_n);
    let (nth_ok, nth_init_us, nth_restyle_us) = run_flat_nth_child_bench(nth_n);
    println!(
        "[Scaling       ] <for n={for_n}> mount={for_mount_us}us batch_unmount={for_unmount_us}us | flat :nth-child(n={nth_n}) init={nth_init_us}us restyle={nth_restyle_us}us"
    );

    let core_ok = verify_invariants(
        first.render_stats.draw_primitives_submitted,
        max_scroll_y,
        scroll_stats.relayouts,
        typed_len,
        last_prims,
    );
    core_ok && for_ok && nth_ok
}

fn run_for_batch_unmount_bench(item_count: usize) -> (bool, u64, u64) {
    reset_reactive_runtime();
    let reactive = ReactiveSession::new();
    let mut tree = ViewTree::new();
    reactive.enter(|| {
        let root = tree.create_element_node(None, "div", None, None, false, false, false, false);
        let baseline_nodes = tree.stylo_node_count();
        let items = Signal::new(Vec::<usize>::new());
        let _anchor = tree.mount_for(
            Some(root),
            move || items.get(),
            |&v| v,
            |t, p, item_sig| {
                let row = t.create_element_node(p, "div", None, None, false, false, false, false);
                t.set_element_classes(row, &["stress-card-sub"]);
                t.bind_dynamic_text(row, move || format!("Item #{}", item_sig.get()));
                vec![row]
            },
            None,
        );
        let t_mount = Instant::now();
        items.set((0..item_count).collect());
        let mount_us = t_mount.elapsed().as_micros() as u64;
        let mounted_nodes = tree.stylo_node_count();

        let t_unmount = Instant::now();
        items.set(Vec::new());
        let unmount_us = t_unmount.elapsed().as_micros() as u64;
        let final_nodes = tree.stylo_node_count();

        let ok = mounted_nodes >= baseline_nodes + item_count && final_nodes == baseline_nodes;
        if !ok {
            eprintln!(
                "[BENCH FAILED] <for> node count mismatch (base={baseline_nodes}, mounted={mounted_nodes}, final={final_nodes})"
            );
        }
        (ok, mount_us, unmount_us)
    })
}

fn run_flat_nth_child_bench(sibling_count: usize) -> (bool, u64, u64) {
    let sheet_a = "\
        .flat-row { color: #0f172a; background-color: #ffffff; border-width: 1px; border-color: #cbd5e1; }\
        .flat-row:nth-child(3n+1) { border-color: #38bdf8; }\
        .flat-row:nth-last-child(2n) { opacity: 0.92; }\
        .flat-row:nth-of-type(odd) { background-color: #f8fafc; }\
    ";
    let sheet_b = "\
        .flat-row { color: #f8fafc; background-color: #0b1120; border-width: 1px; border-color: #334155; }\
        .flat-row:nth-child(3n+1) { border-color: #f59e0b; }\
        .flat-row:nth-last-child(2n) { opacity: 0.88; }\
        .flat-row:nth-of-type(odd) { background-color: #131c31; }\
    ";
    let mut eng = CssEngine::new(DeviceConfig::default());
    let _ = eng.add_stylesheet(StyleSheetOrigin::Author, sheet_a);
    let html = eng.alloc_element("html");
    let body = eng.alloc_element("body");
    let list = eng.alloc_element("div");
    eng.set_root_element(html);
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: html,
        child: body,
    });
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: body,
        child: list,
    });
    let mut rows = Vec::with_capacity(sibling_count);
    for _ in 0..sibling_count {
        let r = eng.alloc_element("div");
        eng.apply_mutation(CssDomMutation::SetClasses {
            node: r,
            classes: vec!["flat-row".into()],
        });
        eng.apply_mutation(CssDomMutation::AppendChild {
            parent: list,
            child: r,
        });
        rows.push(r);
    }
    let t_init = Instant::now();
    let _ = eng.restyle();
    let init_us = t_init.elapsed().as_micros() as u64;

    let t_restyle = Instant::now();
    let _ = eng.replace_author_stylesheets_batch(&[sheet_b]);
    let _ = eng.restyle();
    let restyle_us = t_restyle.elapsed().as_micros() as u64;

    let c0 = eng.paint_style(rows[0]).map(|p| p.border_color);
    let c1 = eng.paint_style(rows[1]).map(|p| p.border_color);
    let ok = c0.is_some() && c1.is_some() && c0 != c1;
    if !ok {
        eprintln!("[BENCH FAILED] flat :nth-child did not differentiate sibling border colors");
    }
    (ok, init_us, restyle_us)
}

fn verify_invariants(
    first_prims: usize,
    max_scroll_y: f32,
    scroll_relayouts: u64,
    typed_len: usize,
    last_prims: usize,
) -> bool {
    let mut ok = true;
    if first_prims == 0 || last_prims == 0 {
        eprintln!("[BENCH FAILED] draw_primitives_submitted was 0");
        ok = false;
    }
    if max_scroll_y <= 1.0 {
        eprintln!("[BENCH FAILED] scroll offset did not advance (max_scroll_y={max_scroll_y})");
        ok = false;
    }
    if scroll_relayouts != 0 {
        eprintln!("[BENCH FAILED] wheel scrolling triggered {scroll_relayouts} relayout(s)");
        ok = false;
    }
    if typed_len != TYPING_SWEEP_CHARS {
        eprintln!("[BENCH FAILED] expected {TYPING_SWEEP_CHARS} typed chars, observed {typed_len}");
        ok = false;
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_css_engine::{
        CssDomMutation, CssEngine, DeviceConfig, DomElementState, StyleSheetOrigin,
    };

    #[test]
    fn stress_stylesheet_parses_with_zero_diagnostics_across_themes() {
        for theme in [
            StressTheme::Obsidian,
            StressTheme::Solar,
            StressTheme::LiquidGlass,
        ] {
            let css = build_stress_stylesheet(theme, 128, 200);
            let mut eng = CssEngine::new(DeviceConfig::default());
            let _ = eng.add_stylesheet(StyleSheetOrigin::Author, &css);
            let diags = eng.take_diagnostics();
            assert!(
                diags.is_empty(),
                "expected 0 diagnostics for theme {:?}, got {:?}",
                theme,
                diags
            );
        }
    }

    #[test]
    fn has_checked_selector_updates_stress_card_style() {
        let css = build_stress_stylesheet(StressTheme::Obsidian, 64, 120);
        let mut eng = CssEngine::new(DeviceConfig::default());
        let html = eng.alloc_element("html");
        let body = eng.alloc_element("body");
        let card = eng.alloc_element("div");
        let input = eng.alloc_element("input");
        eng.set_root_element(html);
        eng.apply_mutation(CssDomMutation::AppendChild {
            parent: html,
            child: body,
        });
        eng.apply_mutation(CssDomMutation::AppendChild {
            parent: body,
            child: card,
        });
        eng.apply_mutation(CssDomMutation::AppendChild {
            parent: card,
            child: input,
        });
        eng.apply_mutation(CssDomMutation::SetClasses {
            node: card,
            classes: vec!["stress-card".into()],
        });
        let _ = eng.add_stylesheet(StyleSheetOrigin::Author, &css);
        let _ = eng.restyle();
        let before = eng
            .paint_style(card)
            .expect("card style before")
            .background_color;

        eng.apply_mutation(CssDomMutation::SetState {
            node: input,
            state: DomElementState::CHECKED,
        });
        let _ = eng.restyle();
        let after = eng
            .paint_style(card)
            .expect("card style after")
            .background_color;
        assert_ne!(
            before, after,
            ".stress-card:has(input:checked) must update background color"
        );
    }

    #[test]
    fn headless_smoke_bench_passes_all_invariants() {
        let smoke_cfg = StressConfig {
            card_count: 60,
            var_count: 128,
            rule_count: 200,
            warmup_iters: 2,
            measured_iters: 6,
        };
        assert!(run_headless_bench(&smoke_cfg));
    }
}
