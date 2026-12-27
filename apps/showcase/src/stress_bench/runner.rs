//! Pure `krui-css-engine` stress benchmark execution, fixture construction, and timing helpers.

use super::stylesheet::{build_stress_stylesheet, StressTheme, CARDS_PER_SECTION};
use super::{CssEngineBenchReport, StressConfig};
use krui_css_engine::{
    CssDomMutation, CssEngine, CssNodeId, DeviceConfig, DomElementState, ElementAttr,
    StyleSheetHandle, StyleSheetOrigin,
};

struct BenchClock {
    #[cfg(not(target_arch = "wasm32"))]
    start: std::time::Instant,
    #[cfg(target_arch = "wasm32")]
    start_ms: f64,
}

impl BenchClock {
    fn now() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self {
                start: std::time::Instant::now(),
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let start_ms = web_sys::window()
                .and_then(|w| w.performance())
                .map_or(0.0, |p| p.now());
            Self { start_ms }
        }
    }

    fn elapsed_us(&self) -> u64 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            u64::try_from(self.start.elapsed().as_micros()).unwrap_or(u64::MAX)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let now_ms = web_sys::window()
                .and_then(|w| w.performance())
                .map_or(self.start_ms, |p| p.now());
            let us = ((now_ms - self.start_ms).max(0.0) * 1000.0).round();
            if us.is_finite() && us >= 0.0 {
                us as u64
            } else {
                0
            }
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

fn build_pure_engine_fixture(cfg: &StressConfig, css: &str) -> FixtureInit {
    let mut cold = CssEngine::new(DeviceConfig::default());
    let t_cold = BenchClock::now();
    let _ = cold.add_stylesheet(StyleSheetOrigin::Author, css);
    let cold_parse_us = t_cold.elapsed_us();
    let diagnostics_count = cold.take_diagnostics().len();

    let mut eng = CssEngine::new(DeviceConfig::default());
    let t_warm = BenchClock::now();
    let sheet = eng.add_stylesheet(StyleSheetOrigin::Author, css);
    let warm_parse_us = t_warm.elapsed_us().max(1);

    let html = eng.alloc_element("html");
    let body = eng.alloc_element("body");
    eng.set_root_element(html);
    eng.apply_mutation(CssDomMutation::AppendChild {
        parent: html,
        child: body,
    });
    let grid = spawn_styled_node(&mut eng, body, "div", &["stress-scroll"], &[]);
    let (cards, inputs) = mount_pure_cards(&mut eng, grid, cfg.card_count);

    let t_cas = BenchClock::now();
    drop(eng.restyle());
    let initial_cascade_us = t_cas.elapsed_us();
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

/// Returns the `pct`-th percentile from a sorted microsecond slice.
#[must_use]
pub fn percentile_us(sorted: &[u64], pct: usize) -> u64 {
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

fn run_benchmarks_with_check<E>(
    cfg: &StressConfig,
    check: &mut impl FnMut() -> Result<(), E>,
) -> Result<CssEngineBenchReport, E> {
    check()?;
    let obsidian_css =
        build_stress_stylesheet(StressTheme::Obsidian, cfg.var_count, cfg.rule_count);
    let solar_css = build_stress_stylesheet(StressTheme::Solar, cfg.var_count, cfg.rule_count);
    let FixtureInit {
        fixture: mut fix,
        cold_parse_us,
        warm_parse_us,
        initial_cascade_us,
        diagnostics_count,
    } = build_pure_engine_fixture(cfg, &obsidian_css);

    check()?;
    let (theme_swap_p50_us, theme_swap_p99_us) =
        bench_theme_swaps(&mut fix, &obsidian_css, &solar_css, cfg, check)?;
    check()?;
    let (hover_restyle_p50_us, hover_restyle_p99_us) =
        bench_state_toggle(&mut fix, true, DomElementState::HOVER, 7, cfg, check)?;
    check()?;
    let (has_checked_restyle_p50_us, has_checked_restyle_p99_us) =
        bench_state_toggle(&mut fix, false, DomElementState::CHECKED, 11, cfg, check)?;
    check()?;
    let (var_override_restyle_p50_us, var_override_restyle_p99_us) =
        bench_var_overrides(&mut fix, cfg, check)?;

    Ok(CssEngineBenchReport {
        stylesheet_bytes: obsidian_css.len(),
        dom_nodes: fix.eng.active_slot_count(),
        diagnostics_count,
        cold_parse_us,
        warm_parse_us,
        initial_cascade_us,
        theme_swap_p50_us,
        theme_swap_p99_us,
        hover_restyle_p50_us,
        hover_restyle_p99_us,
        has_checked_restyle_p50_us,
        has_checked_restyle_p99_us,
        var_override_restyle_p50_us,
        var_override_restyle_p99_us,
        skipped_by_filter: fix.eng.perf_counters().restyle_skipped_by_filter,
    })
}

/// Runs pure `krui_css_engine::CssEngine` stress benchmarks checking `cancel` between phases.
pub fn run_pure_css_engine_benchmarks_cancellable(
    cfg: &StressConfig,
    cancel: &ui::CancelFlag,
) -> Result<CssEngineBenchReport, String> {
    let mut check = || {
        if cancel.is_cancelled() {
            Err("stress benchmark cancelled".to_string())
        } else {
            Ok(())
        }
    };
    run_benchmarks_with_check(cfg, &mut check)
}

/// Runs pure `krui_css_engine::CssEngine` warmup and micro-benchmarks across all stress phases.
#[must_use]
pub fn run_pure_css_engine_benchmarks(cfg: &StressConfig) -> CssEngineBenchReport {
    let mut never_cancel = || -> Result<(), std::convert::Infallible> { Ok(()) };
    let Ok(report) = run_benchmarks_with_check(cfg, &mut never_cancel);
    report
}

fn bench_theme_swaps<E>(
    fix: &mut PureEngineFixture,
    sheet_a: &str,
    sheet_b: &str,
    cfg: &StressConfig,
    check: &mut impl FnMut() -> Result<(), E>,
) -> Result<(u64, u64), E> {
    let swaps = cfg.measured_iters.clamp(6, 20);
    for i in 0..2 {
        check()?;
        let css = if i % 2 == 0 { sheet_b } else { sheet_a };
        let _ = fix.eng.replace_stylesheet(fix.sheet, css);
        drop(fix.eng.restyle());
    }
    let mut samples = Vec::with_capacity(swaps);
    for i in 0..swaps {
        check()?;
        let css = if i % 2 == 0 { sheet_b } else { sheet_a };
        let t0 = BenchClock::now();
        let _ = fix.eng.replace_stylesheet(fix.sheet, css);
        drop(fix.eng.restyle());
        samples.push(t0.elapsed_us());
    }
    Ok(summarize_us(samples))
}

fn bench_state_toggle<E>(
    fix: &mut PureEngineFixture,
    use_cards: bool,
    active_state: DomElementState,
    stride: usize,
    cfg: &StressConfig,
    check: &mut impl FnMut() -> Result<(), E>,
) -> Result<(u64, u64), E> {
    let nodes = if use_cards { &fix.cards } else { &fix.inputs };
    if nodes.is_empty() {
        return Ok((0, 0));
    }
    let n = nodes.len();
    let total = cfg.warmup_iters + cfg.measured_iters;
    let mut samples = Vec::with_capacity(cfg.measured_iters);
    for step in 0..total {
        check()?;
        let node = nodes[(step * stride) % n];
        let t0 = BenchClock::now();
        fix.eng.apply_mutation(CssDomMutation::SetState {
            node,
            state: active_state,
        });
        drop(fix.eng.restyle());
        let dt = t0.elapsed_us();
        fix.eng.apply_mutation(CssDomMutation::SetState {
            node,
            state: DomElementState::EMPTY,
        });
        drop(fix.eng.restyle());
        if step >= cfg.warmup_iters {
            samples.push(dt);
        }
    }
    Ok(summarize_us(samples))
}

fn bench_var_overrides<E>(
    fix: &mut PureEngineFixture,
    cfg: &StressConfig,
    check: &mut impl FnMut() -> Result<(), E>,
) -> Result<(u64, u64), E> {
    if fix.cards.is_empty() {
        return Ok((0, 0));
    }
    let n = fix.cards.len();
    let total = cfg.warmup_iters + cfg.measured_iters;
    let mut samples = Vec::with_capacity(cfg.measured_iters);
    for step in 0..total {
        check()?;
        let card = fix.cards[(step * 13) % n];
        let inline = if step % 2 == 0 {
            "--accent: #22d3ee; --accent-alt: #a855f7;"
        } else {
            "--accent: #f43f5e; --accent-alt: #f59e0b;"
        };
        let t0 = BenchClock::now();
        fix.eng.apply_mutation(CssDomMutation::SetInlineStyle {
            node: card,
            css: inline.to_string(),
        });
        drop(fix.eng.restyle());
        let dt = t0.elapsed_us();
        if step >= cfg.warmup_iters {
            samples.push(dt);
        }
    }
    Ok(summarize_us(samples))
}
