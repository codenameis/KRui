//! Heavy `cssparser` / `krui-css-engine` stress stylesheet generator and direct cascade benchmark.

use krui_css_engine::{
    CssDomMutation, CssEngine, CssNodeId, DeviceConfig, DomElementState, ElementAttr,
    StyleSheetOrigin,
};
use std::fmt::Write as _;
use std::time::Instant;

/// Number of `.stress-card` items grouped under each `.stress-section` container.
pub const CARDS_PER_SECTION: usize = 16;

/// Pure-CSS stress themes swapped live on `:root`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StressTheme {
    #[default]
    Obsidian,
    Solar,
    LiquidGlass,
}

impl StressTheme {
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Obsidian => "obsidian",
            Self::Solar => "solar",
            Self::LiquidGlass => "liquid-glass",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Obsidian => "Obsidian",
            Self::Solar => "Solar",
            Self::LiquidGlass => "LiquidGlass",
        }
    }

    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Obsidian => Self::Solar,
            Self::Solar => Self::LiquidGlass,
            Self::LiquidGlass => Self::Obsidian,
        }
    }
}

/// Configurable workload sizes for pure CSS engine and interactive UI benchmarks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StressConfig {
    pub card_count: usize,
    pub var_count: usize,
    pub rule_count: usize,
    pub warmup_iters: usize,
    pub measured_iters: usize,
}

impl Default for StressConfig {
    fn default() -> Self {
        Self {
            card_count: 1_200,
            var_count: 512,
            rule_count: 1_000,
            warmup_iters: 10,
            measured_iters: 60,
        }
    }
}

impl StressConfig {
    #[must_use]
    pub const fn headless_default() -> Self {
        Self {
            card_count: 2_000,
            var_count: 512,
            rule_count: 1_000,
            warmup_iters: 10,
            measured_iters: 60,
        }
    }
}

/// Latency summary from direct `krui_css_engine::CssEngine` stress execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CssEngineBenchReport {
    pub stylesheet_bytes: usize,
    pub dom_nodes: usize,
    pub diagnostics_count: usize,
    pub cold_parse_us: u64,
    pub warm_parse_us: u64,
    pub initial_cascade_us: u64,
    pub theme_swap_p50_us: u64,
    pub theme_swap_p99_us: u64,
    pub hover_restyle_p50_us: u64,
    pub hover_restyle_p99_us: u64,
    pub has_checked_restyle_p50_us: u64,
    pub has_checked_restyle_p99_us: u64,
    pub var_override_restyle_p50_us: u64,
    pub var_override_restyle_p99_us: u64,
    pub skipped_by_filter: u64,
}

/// Generates a valid heavy W3C stylesheet targeting `cssparser` (`@layer`, `@media`,
/// `@container`, `@scope`, `@keyframes`, `var()` chains, `color-mix()`, `light-dark()`,
/// `calc()`, `clamp()`, `:has()`, `:is()`, `:where()`, `:not()`, and `:nth-child()`).
#[must_use]
pub fn build_stress_stylesheet(theme: StressTheme, var_count: usize, rule_count: usize) -> String {
    let mut css = String::with_capacity(64 * 1024);
    css.push_str("@layer reset, tokens, base, components, stress_rules, utilities;\n");
    append_tokens_layer(&mut css, theme, var_count);
    append_base_and_components_layer(&mut css);
    append_container_scope_and_keyframes(&mut css);
    append_stress_rules_layer(&mut css, rule_count);
    css
}

fn theme_palette(theme: StressTheme) -> (&'static str, &'static str, &'static str, &'static str) {
    match theme {
        StressTheme::Obsidian => ("#0b1120", "#131c31", "#38bdf8", "#818cf8"),
        StressTheme::Solar => ("#18110b", "#261b12", "#f59e0b", "#fb7185"),
        StressTheme::LiquidGlass => ("#0a1524", "rgba(24, 42, 70, 0.90)", "#60a5fa", "#2dd4bf"),
    }
}

fn append_tokens_layer(css: &mut String, theme: StressTheme, var_count: usize) {
    let (dark_bg, dark_surf, accent, accent_alt) = theme_palette(theme);
    let _ = writeln!(
        css,
        "@layer tokens {{\n  :root {{\n    color-scheme: dark;\n    --theme-bg-dark: {dark_bg};\n    --theme-surf-dark: {dark_surf};\n    --accent: {accent};\n    --accent-alt: {accent_alt};\n    --bg: light-dark(#f1f5f9, {dark_bg});\n    --surface: light-dark(#ffffff, {dark_surf});\n    --surface-alt: light-dark(#e2e8f0, #1a243d);\n    --fg: light-dark(#0f172a, #f8fafc);\n    --muted: light-dark(#475569, #94a3b8);\n    --border: light-dark(#cbd5e1, #334155);\n    --v1: var(--accent);\n    --v2: var(--v1);\n    --v3: color-mix(in srgb, var(--v2) 24%, var(--surface));\n    --v4: var(--v3);\n    --card-pad: clamp(10px, 1vw, 14px);\n    --card-gap: calc(6px + 2px);"
    );
    for i in 0..var_count {
        let hue_mix = 10 + (i % 80);
        let _ = writeln!(
            css,
            "    --tok-{i}: color-mix(in srgb, var(--v4) {hue_mix}%, var(--surface));\n    --dim-{i}: calc(4px + {}px);",
            i % 16
        );
    }
    css.push_str(
        "  }\n  @media (prefers-color-scheme: light) {\n    :root { color-scheme: light; }\n  }\n}\n",
    );
}

fn append_base_and_components_layer(css: &mut String) {
    css.push_str(
        "@layer base {\n\
  .stress-shell { display: flex; flex-direction: column; width: 100%; height: 100%; background-color: var(--bg); color: var(--fg); font-family: \"Segoe UI\", \"Malgun Gothic\", sans-serif; }\n\
  .stress-topbar { display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 10px; padding: 12px 16px; background-color: var(--surface); border-bottom: 1px solid var(--border); }\n\
  .stress-title { font-size: 16px; font-weight: 700; color: var(--fg); margin-right: 8px; }\n\
  .stress-hud { display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 14px; padding: 8px 16px; background-color: var(--surface-alt); border-bottom: 1px solid var(--border); font-size: 12px; color: var(--muted); }\n\
  .stress-hud-val { font-size: 12px; font-weight: 600; color: var(--fg); }\n\
  .stress-btn { padding: 7px 12px; border-radius: 8px; border: 1px solid var(--border); background-color: var(--surface-alt); color: var(--fg); font-size: 12px; font-weight: 600; cursor: pointer; transition: background-color 140ms linear, border-color 140ms linear; }\n\
  .stress-btn:hover { background-color: var(--tok-12); border-color: var(--accent); }\n\
  .stress-btn:active { background-color: var(--accent); color: #082f49; }\n\
  .stress-btn[data-active=\"true\"] { background-color: var(--accent); border-color: var(--accent-alt); color: #082f49; }\n\
  .stress-input { width: 250px; padding: 7px 10px; border-radius: 8px; border: 1px solid var(--border); background-color: var(--bg); color: var(--fg); font-size: 13px; transition: border-color 140ms linear; }\n\
  .stress-input:focus { border-color: var(--accent); }\n\
  .stress-scroll { display: flex; flex-direction: column; gap: 12px; padding: 14px; flex: 1; overflow-y: auto; scrollbar-width: thin; }\n\
  .stress-section { display: flex; flex-direction: row; flex-wrap: wrap; align-items: flex-start; gap: 12px; width: 100%; }\n\
}\n",
    );
    css.push_str(
        "@layer components {\n\
  .stress-card { container-type: inline-size; display: flex; flex-direction: column; gap: var(--card-gap); width: 224px; padding: var(--card-pad); border-radius: 12px; background-color: var(--surface); border: 1px solid var(--border); box-shadow: 0px 4px 10px 0px rgba(0, 0, 0, 0.22), 0px 1px 2px 0px rgba(255, 255, 255, 0.05); transition: transform 120ms linear, border-color 120ms linear; }\n\
  .stress-card:hover { border-color: var(--accent); transform: translateY(-2px); }\n\
  .stress-card:has(input:checked) { background-color: var(--tok-24); border-color: var(--accent-alt); }\n\
  .stress-card-head { display: flex; flex-direction: row; align-items: center; justify-content: space-between; gap: 8px; }\n\
  .stress-card-title { font-size: 13px; font-weight: 700; color: var(--fg); }\n\
  .stress-card-sub { font-size: 11px; color: var(--muted); }\n\
  .stress-card-foot { display: flex; flex-direction: row; align-items: center; justify-content: space-between; gap: 8px; }\n\
  .stress-check { width: 16px; height: 16px; accent-color: var(--accent); }\n\
  .stress-bar { height: 5px; width: 100%; border-radius: 999px; background-image: linear-gradient(90deg, var(--accent), var(--accent-alt)); }\n\
  .stress-dot { width: 8px; height: 8px; border-radius: 999px; background-color: var(--accent); }\n\
  .stress-card[data-hot=\"true\"] .stress-dot { animation: stress-pulse 900ms linear infinite; }\n\
}\n",
    );
}

fn append_container_scope_and_keyframes(css: &mut String) {
    css.push_str(
        "@keyframes stress-pulse {\n\
  0% { opacity: 0.55; transform: scale(0.90); }\n\
  50% { opacity: 1.0; transform: scale(1.08); }\n\
  100% { opacity: 0.55; transform: scale(0.90); }\n\
}\n\
@container (min-width: 200px) {\n\
  .stress-card-title { font-size: 14px; }\n\
}\n\
@scope (.stress-card) {\n\
  .stress-badge { border-radius: 999px; padding: 2px 8px; font-size: 11px; font-weight: 600; color: #ffffff; background-image: linear-gradient(90deg, var(--accent), var(--accent-alt)); }\n\
}\n",
    );
}

fn append_stress_rules_layer(css: &mut String, rule_count: usize) {
    css.push_str("@layer stress_rules {\n");
    for i in 0..rule_count {
        let tier = i % 8;
        let bucket = i % 32;
        let tok_idx = i % 64;
        match i % 4 {
            0 => {
                let _ = writeln!(
                    css,
                    "  :is(.stress-card, .stress-shell):where([data-tier^=\"t\"])[data-tier=\"t{tier}\"]:not([data-off=\"1\"]) .stress-sub-{bucket} {{ color: var(--tok-{tok_idx}); border-color: var(--v4); }}"
                );
            }
            1 => {
                let _ = writeln!(
                    css,
                    "  .stress-card:nth-child(3n+1) > .stress-card-head:nth-of-type(odd) .stress-tag-{bucket} {{ background-color: var(--tok-{tok_idx}); opacity: 0.96; }}"
                );
            }
            2 => {
                let _ = writeln!(
                    css,
                    "  .stress-card:has(input:checked) ~ .stress-card[data-tier=\"t{tier}\"] .stress-tag-{bucket} {{ border-color: var(--accent-alt); padding-left: var(--dim-{tok_idx}); }}"
                );
            }
            _ => {
                let _ = writeln!(
                    css,
                    "  :where(.stress-card) .stress-card-title[data-band=\"b{bucket}\"]:hover {{ color: var(--accent); }}"
                );
            }
        }
    }
    css.push_str("}\n");
}

struct PureEngineFixture {
    eng: CssEngine,
    sheet: krui_css_engine::StyleSheetHandle,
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
    let t_cold = Instant::now();
    let _ = cold.add_stylesheet(StyleSheetOrigin::Author, css);
    let cold_parse_us = t_cold.elapsed().as_micros() as u64;
    let diagnostics_count = cold.take_diagnostics().len();

    let mut eng = CssEngine::new(DeviceConfig::default());
    let t_warm = Instant::now();
    let sheet = eng.add_stylesheet(StyleSheetOrigin::Author, css);
    let warm_parse_us = t_warm.elapsed().as_micros() as u64;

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
    let _ = eng.restyle();
    let initial_cascade_us = t_cas.elapsed().as_micros() as u64;
    eng.reset_perf_counters();

    FixtureInit {
        fixture: PureEngineFixture {
            eng,
            sheet,
            cards,
            inputs,
        },
        cold_parse_us,
        warm_parse_us: warm_parse_us.max(1),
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

/// Runs pure `krui_css_engine::CssEngine` warmup and micro-benchmarks across all stress phases.
#[must_use]
pub fn run_pure_css_engine_benchmarks(cfg: &StressConfig) -> CssEngineBenchReport {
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

    let (theme_swap_p50_us, theme_swap_p99_us) =
        bench_theme_swaps(&mut fix, &obsidian_css, &solar_css, cfg);
    let (hover_restyle_p50_us, hover_restyle_p99_us) = bench_hover_restyles(&mut fix, cfg);
    let (has_checked_restyle_p50_us, has_checked_restyle_p99_us) =
        bench_has_checked_restyles(&mut fix, cfg);
    let (var_override_restyle_p50_us, var_override_restyle_p99_us) =
        bench_var_overrides(&mut fix, cfg);

    CssEngineBenchReport {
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
    }
}

fn bench_theme_swaps(
    fix: &mut PureEngineFixture,
    sheet_a: &str,
    sheet_b: &str,
    cfg: &StressConfig,
) -> (u64, u64) {
    let swaps = cfg.measured_iters.clamp(6, 20);
    for i in 0..2 {
        let css = if i % 2 == 0 { sheet_b } else { sheet_a };
        let _ = fix.eng.replace_stylesheet(fix.sheet, css);
        let _ = fix.eng.restyle();
    }
    let mut samples = Vec::with_capacity(swaps);
    for i in 0..swaps {
        let css = if i % 2 == 0 { sheet_b } else { sheet_a };
        let t0 = Instant::now();
        let _ = fix.eng.replace_stylesheet(fix.sheet, css);
        let _ = fix.eng.restyle();
        samples.push(t0.elapsed().as_micros() as u64);
    }
    summarize_us(samples)
}

fn bench_hover_restyles(fix: &mut PureEngineFixture, cfg: &StressConfig) -> (u64, u64) {
    let n = fix.cards.len().max(1);
    let total = cfg.warmup_iters + cfg.measured_iters;
    let mut samples = Vec::with_capacity(cfg.measured_iters);
    for step in 0..total {
        let idx = (step * 7) % n;
        let card = fix.cards[idx];
        let t0 = Instant::now();
        fix.eng.apply_mutation(CssDomMutation::SetState {
            node: card,
            state: DomElementState::HOVER,
        });
        let _ = fix.eng.restyle();
        let dt = t0.elapsed().as_micros() as u64;
        fix.eng.apply_mutation(CssDomMutation::SetState {
            node: card,
            state: DomElementState::EMPTY,
        });
        let _ = fix.eng.restyle();
        if step >= cfg.warmup_iters {
            samples.push(dt);
        }
    }
    summarize_us(samples)
}

fn bench_has_checked_restyles(fix: &mut PureEngineFixture, cfg: &StressConfig) -> (u64, u64) {
    let n = fix.inputs.len().max(1);
    let total = cfg.warmup_iters + cfg.measured_iters;
    let mut samples = Vec::with_capacity(cfg.measured_iters);
    for step in 0..total {
        let inp = fix.inputs[(step * 11) % n];
        let t0 = Instant::now();
        fix.eng.apply_mutation(CssDomMutation::SetState {
            node: inp,
            state: DomElementState::CHECKED,
        });
        let _ = fix.eng.restyle();
        let dt = t0.elapsed().as_micros() as u64;
        fix.eng.apply_mutation(CssDomMutation::SetState {
            node: inp,
            state: DomElementState::EMPTY,
        });
        let _ = fix.eng.restyle();
        if step >= cfg.warmup_iters {
            samples.push(dt);
        }
    }
    summarize_us(samples)
}

fn bench_var_overrides(fix: &mut PureEngineFixture, cfg: &StressConfig) -> (u64, u64) {
    let n = fix.cards.len().max(1);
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
        let _ = fix.eng.restyle();
        let dt = t0.elapsed().as_micros() as u64;
        if step >= cfg.warmup_iters {
            samples.push(dt);
        }
    }
    summarize_us(samples)
}
