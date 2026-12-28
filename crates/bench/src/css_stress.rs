//! Pure `krui-css-engine` stress benchmark suite hosted inside `krui-bench` (`--suite css`).

mod stylesheet;

use krui_css_engine::{
    CssDomMutation, CssEngine, CssNodeId, DeviceConfig, DomElementState, ElementAttr,
    StyleSheetHandle, StyleSheetOrigin,
};
use std::time::Instant;
use stylesheet::{CARDS_PER_SECTION, StressTheme, build_stress_stylesheet};

/// Configurable workload sizes for pure CSS engine benchmarks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CssStressConfig {
    pub card_count: usize,
    pub var_count: usize,
    pub rule_count: usize,
    pub warmup_iters: usize,
    pub measured_iters: usize,
}

impl Default for CssStressConfig {
    fn default() -> Self {
        Self {
            card_count: 2_000,
            var_count: 512,
            rule_count: 1_000,
            warmup_iters: 10,
            measured_iters: 60,
        }
    }
}

struct PureEngineFixture {
    eng: CssEngine,
    sheet: StyleSheetHandle,
    cards: Vec<CssNodeId>,
    inputs: Vec<CssNodeId>,
}

struct FixtureInit {
    fixture: PureEngineFixture,
    cold_parse_us: u64,
    warm_parse_us: u64,
    initial_cascade_us: u64,
    diagnostics_count: usize,
}

fn elapsed_us(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX)
}

fn percentile_us(sorted: &[u64], pct: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() * pct) / 100).min(sorted.len() - 1);
    sorted[idx]
}

fn summarize_us(mut samples: Vec<u64>) -> (u64, u64) {
    samples.sort_unstable();
    (percentile_us(&samples, 50), percentile_us(&samples, 99))
}

fn spawn_styled_node(
    eng: &mut CssEngine,
    parent: CssNodeId,
    tag: &str,
    classes: &[&str],
    attrs: &[(&str, &str)],
) -> CssNodeId {
    let id = eng.alloc_element(tag);
    if !classes.is_empty() {
        eng.apply_mutation(CssDomMutation::SetClasses {
            node: id,
            classes: classes.iter().map(|s| (*s).to_string()).collect(),
        });
    }
    if !attrs.is_empty() {
        eng.apply_mutation(CssDomMutation::SetAttributes {
            node: id,
            attrs: attrs
                .iter()
                .map(|(k, v)| ElementAttr {
                    name: (*k).to_string(),
                    value: (*v).to_string(),
                })
                .collect(),
        });
    }
    eng.apply_mutation(CssDomMutation::AppendChild { parent, child: id });
    id
}

fn mount_pure_cards(
    eng: &mut CssEngine,
    grid: CssNodeId,
    count: usize,
) -> (Vec<CssNodeId>, Vec<CssNodeId>) {
    let mut cards = Vec::with_capacity(count);
    let mut inputs = Vec::with_capacity(count);
    let mut section = grid;
    for i in 0..count {
        if i.is_multiple_of(CARDS_PER_SECTION) {
            section = spawn_styled_node(eng, grid, "div", &["stress-section"], &[]);
        }
        let tier = format!("t{}", i % 8);
        let hot = if i % 5 == 0 { "true" } else { "false" };
        let card = spawn_styled_node(
            eng,
            section,
            "div",
            &["stress-card"],
            &[("data-tier", &tier), ("data-hot", hot)],
        );
        let head = spawn_styled_node(eng, card, "div", &["stress-card-head"], &[]);
        let title_band = format!("b{}", i % 32);
        let _title = spawn_styled_node(
            eng,
            head,
            "span",
            &["stress-card-title"],
            &[("data-band", &title_band)],
        );
        let tag_cls = format!("stress-tag-{}", i % 32);
        let _badge = spawn_styled_node(eng, head, "span", &["stress-badge", &tag_cls], &[]);
        let chk = spawn_styled_node(
            eng,
            card,
            "input",
            &["stress-check"],
            &[("type", "checkbox")],
        );
        cards.push(card);
        inputs.push(chk);
    }
    (cards, inputs)
}

fn build_fixture(cfg: &CssStressConfig, css: &str) -> FixtureInit {
    let mut cold = CssEngine::new(DeviceConfig::default());
    let t_cold = Instant::now();
    let _ = cold.add_stylesheet(StyleSheetOrigin::Author, css);
    let cold_parse_us = elapsed_us(t_cold);
    let diagnostics_count = cold.take_diagnostics().len();

    let mut eng = CssEngine::new(DeviceConfig::default());
    let t_warm = Instant::now();
    let sheet = eng.add_stylesheet(StyleSheetOrigin::Author, css);
    let warm_parse_us = elapsed_us(t_warm).max(1);

    let html = eng.alloc_element("html");
    let body = eng.alloc_element("body");
    eng.set_root_element(html);
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: html,
        child: body,
    });
    let grid = spawn_styled_node(&mut eng, body, "div", &["stress-scroll"], &[]);
    let (cards, inputs) = mount_pure_cards(&mut eng, grid, cfg.card_count);

    let t_cas = Instant::now();
    drop(eng.restyle());
    let initial_cascade_us = elapsed_us(t_cas);
    eng.reset_perf_counters();

    FixtureInit {
        fixture: PureEngineFixture {
            eng,
            sheet,
            cards,
            inputs,
        },
        cold_parse_us,
        warm_parse_us,
        initial_cascade_us,
        diagnostics_count,
    }
}

fn bench_theme_swaps(
    fix: &mut PureEngineFixture,
    sheet_a: &str,
    sheet_b: &str,
    cfg: &CssStressConfig,
) -> (u64, u64) {
    let swaps = cfg.measured_iters.clamp(6, 20);
    for i in 0..2 {
        let css = if i % 2 == 0 { sheet_b } else { sheet_a };
        let _ = fix.eng.replace_stylesheet(fix.sheet, css);
        drop(fix.eng.restyle());
    }
    let mut samples = Vec::with_capacity(swaps);
    for i in 0..swaps {
        let css = if i % 2 == 0 { sheet_b } else { sheet_a };
        let t0 = Instant::now();
        let _ = fix.eng.replace_stylesheet(fix.sheet, css);
        drop(fix.eng.restyle());
        samples.push(elapsed_us(t0));
    }
    summarize_us(samples)
}

fn bench_state_toggle(
    fix: &mut PureEngineFixture,
    use_cards: bool,
    active_state: DomElementState,
    stride: usize,
    cfg: &CssStressConfig,
) -> (u64, u64) {
    let nodes = if use_cards { &fix.cards } else { &fix.inputs };
    if nodes.is_empty() {
        return (0, 0);
    }
    let n = nodes.len();
    let total = cfg.warmup_iters + cfg.measured_iters;
    let mut samples = Vec::with_capacity(cfg.measured_iters);
    for step in 0..total {
        let node = nodes[(step * stride) % n];
        let t0 = Instant::now();
        fix.eng.apply_mutation(CssDomMutation::SetState {
            node,
            state: active_state,
        });
        drop(fix.eng.restyle());
        let dt = elapsed_us(t0);
        fix.eng.apply_mutation(CssDomMutation::SetState {
            node,
            state: DomElementState::EMPTY,
        });
        drop(fix.eng.restyle());
        if step >= cfg.warmup_iters {
            samples.push(dt);
        }
    }
    summarize_us(samples)
}

fn bench_var_overrides(fix: &mut PureEngineFixture, cfg: &CssStressConfig) -> (u64, u64) {
    if fix.cards.is_empty() {
        return (0, 0);
    }
    let n = fix.cards.len();
    let total = cfg.warmup_iters + cfg.measured_iters;
    let mut samples = Vec::with_capacity(cfg.measured_iters);
    for step in 0..total {
        let card = fix.cards[(step * 13) % n];
        let inline = if step % 2 == 0 {
            "--accent: #22d3ee; --accent-alt: #a855f7;"
        } else {
            "--accent: #f43f5e; --accent-alt: #f59e0b;"
        };
        let t0 = Instant::now();
        fix.eng.apply_mutation(CssDomMutation::SetInlineStyle {
            node: card,
            css: inline.to_string(),
        });
        drop(fix.eng.restyle());
        let dt = elapsed_us(t0);
        if step >= cfg.warmup_iters {
            samples.push(dt);
        }
    }
    summarize_us(samples)
}

/// Runs the pure `krui-css-engine` stress benchmark suite and prints metrics.
pub fn run_css_suite(cfg: &CssStressConfig) -> bool {
    let obsidian_css =
        build_stress_stylesheet(StressTheme::Obsidian, cfg.var_count, cfg.rule_count);
    let solar_css = build_stress_stylesheet(StressTheme::Solar, cfg.var_count, cfg.rule_count);
    let glass_css =
        build_stress_stylesheet(StressTheme::LiquidGlass, cfg.var_count, cfg.rule_count);
    let FixtureInit {
        fixture: mut fix,
        cold_parse_us,
        warm_parse_us,
        initial_cascade_us,
        diagnostics_count,
    } = build_fixture(cfg, &obsidian_css);

    let (swap_os_p50, swap_os_p99) = bench_theme_swaps(&mut fix, &obsidian_css, &solar_css, cfg);
    let (swap_og_p50, swap_og_p99) = bench_theme_swaps(&mut fix, &obsidian_css, &glass_css, cfg);
    let (hover_p50, hover_p99) = bench_state_toggle(&mut fix, true, DomElementState::HOVER, 7, cfg);
    let (has_p50, has_p99) = bench_state_toggle(&mut fix, false, DomElementState::CHECKED, 11, cfg);
    let (var_p50, var_p99) = bench_var_overrides(&mut fix, cfg);
    let skipped = fix.eng.perf_counters().restyle_skipped_by_filter;

    println!("=== KRui Pure CSS Engine Stress Suite ===");
    println!(
        "config: cards={} vars={} rules={} warmup={} iters={}",
        cfg.card_count, cfg.var_count, cfg.rule_count, cfg.warmup_iters, cfg.measured_iters
    );
    println!(
        "DOM / Stylesheet: {} nodes / {} KB (diag: {diagnostics_count})",
        fix.eng.active_slot_count(),
        obsidian_css.len() / 1024
    );
    println!("CSS Parse (Cold / Warm): {cold_parse_us}us / {warm_parse_us}us");
    println!("Initial Cascade: {initial_cascade_us}us");
    println!(
        "Theme Swap ({} <-> {}) p50 / p99: {swap_os_p50}us / {swap_os_p99}us",
        StressTheme::Obsidian.label(),
        StressTheme::Solar.label()
    );
    println!(
        "Theme Swap ({} <-> {}) p50 / p99: {swap_og_p50}us / {swap_og_p99}us",
        StressTheme::Obsidian.label(),
        StressTheme::LiquidGlass.label()
    );
    println!("Hover Restyle p50 / p99: {hover_p50}us / {hover_p99}us");
    println!(":has(:checked) p50 / p99: {has_p50}us / {has_p99}us");
    println!("var() Override p50 / p99: {var_p50}us / {var_p99}us");
    println!("Filter Skipped: {skipped}");
    diagnostics_count == 0
}
