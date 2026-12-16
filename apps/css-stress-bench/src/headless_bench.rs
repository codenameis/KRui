//! Deterministic headless CSS engine and end-to-end UI stress benchmark suite (`--headless`).

use crate::app_view::mount_stress_app;
use crate::css_suite::{
    build_stress_stylesheet, percentile_us, run_pure_css_engine_benchmarks, StressConfig,
    StressTheme,
};
use krui::{
    reset_reactive_runtime, EngineSession, LayoutRect, Mods, NodeId, RenderBackendPreference,
};

const HEADLESS_W: u32 = 1280;
const HEADLESS_H: u32 = 840;
const HEADLESS_DT: f32 = 1.0 / 120.0;
const WARMUP_FRAMES: usize = 20;
const SCROLL_SWEEP_ITERS: usize = 120;
const HOVER_SWEEP_ITERS: usize = 80;
const TYPING_SWEEP_CHARS: usize = 40;
const THEME_SWAP_ITERS: usize = 12;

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
    let mut session = EngineSession::new(HEADLESS_W, HEADLESS_H, RenderBackendPreference::Auto);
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
    let (theme_stats, last_prims) = run_theme_swap_sweep(&mut session, cfg);

    println!(
        "[Session:{backend_label}] first_frame={}us | first_prims={} | max_scroll_y={:.1}px | typed_len={}",
        first.total_frame_us, first.render_stats.draw_primitives_submitted, max_scroll_y, typed_len
    );
    print_sweep_stats("scroll_sweep", &scroll_stats);
    print_sweep_stats("hover_sweep", &hover_stats);
    print_sweep_stats("typing_sweep", &typing_stats);
    print_sweep_stats("theme_swap", &theme_stats);

    verify_invariants(
        first.render_stats.draw_primitives_submitted,
        max_scroll_y,
        scroll_stats.relayouts,
        typed_len,
        last_prims,
    )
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
