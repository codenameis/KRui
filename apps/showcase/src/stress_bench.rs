//! Pure `ui`-layer stress workload generator, async service adapter, and formatting helpers.
//!
//! Pure `krui-css-engine` micro-benchmarks live in `krui-bench --suite css` so `apps/showcase`
//! depends solely on the public `ui` boundary.

use std::fmt::Write as _;

/// Number of virtual card items grouped per section in the showcase workload.
pub const CARDS_PER_SECTION: usize = 16;

/// Theme profiles selected from `StressPanel` and passed into the benchmark runner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StressTheme {
    #[default]
    Obsidian,
    Solar,
    LiquidGlass,
}

impl StressTheme {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Obsidian => "Obsidian",
            Self::Solar => "Solar",
            Self::LiquidGlass => "LiquidGlass",
        }
    }

    #[must_use]
    pub const fn from_index(idx: u8) -> Self {
        match idx % 3 {
            1 => Self::Solar,
            2 => Self::LiquidGlass,
            _ => Self::Obsidian,
        }
    }

    #[must_use]
    pub const fn palette(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::Obsidian => ("#0b1120", "#131c31", "#38bdf8", "#818cf8"),
            Self::Solar => ("#18110b", "#261b12", "#f59e0b", "#fb7185"),
            Self::LiquidGlass => ("#0a1524", "rgba(24, 42, 70, 0.90)", "#60a5fa", "#2dd4bf"),
        }
    }
}

/// Configurable workload sizes for the showcase UI stress demo.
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
        Self::for_card_count(1_200)
    }
}

impl StressConfig {
    #[must_use]
    pub const fn for_card_count(card_count: usize) -> Self {
        Self {
            card_count,
            var_count: 512,
            rule_count: 1_000,
            warmup_iters: 10,
            measured_iters: 60,
        }
    }

    #[must_use]
    pub const fn headless_default() -> Self {
        Self::for_card_count(2_000)
    }
}

/// Latency summary from the `ui`-layer theme/workload stress runner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CssEngineBenchReport {
    pub theme: StressTheme,
    pub accent_token: &'static str,
    pub stylesheet_bytes: usize,
    pub dom_nodes: usize,
    pub diagnostics_count: usize,
    pub stylesheet_build_us: u64,
    pub card_batch_p50_us: u64,
    pub card_batch_p99_us: u64,
}

/// Formatted key-value row rendered by `StressMetricCard`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StressMetricRow {
    pub id: u64,
    pub label: String,
    pub value: String,
}

/// Service interface injected into `StressPanel` via `Use<dyn StressBenchService>`.
pub trait StressBenchService: Send + Sync {
    fn run_css_bench(
        &self,
        card_count: usize,
        theme: StressTheme,
    ) -> ui::Async<Result<CssEngineBenchReport, String>>;
}

/// Runs UI-layer stress workloads (offloaded to Tokio blocking pool on desktop, direct on WASM).
pub struct LocalStressBenchService;

impl StressBenchService for LocalStressBenchService {
    fn run_css_bench(
        &self,
        card_count: usize,
        theme: StressTheme,
    ) -> ui::Async<Result<CssEngineBenchReport, String>> {
        let cfg = StressConfig::for_card_count(card_count);
        ui::Async::new_cancellable(move |cancel| async move {
            #[cfg(feature = "desktop")]
            {
                if tokio::runtime::Handle::try_current().is_ok() {
                    return tokio::task::spawn_blocking(move || {
                        run_ui_stress_benchmark_cancellable(&cfg, theme, &cancel)
                    })
                    .await
                    .map_err(|err| format!("stress benchmark worker failed: {err}"))?;
                }
            }
            run_ui_stress_benchmark_cancellable(&cfg, theme, &cancel)
        })
    }
}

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

#[must_use]
pub fn percentile_us(sorted: &[u64], pct: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() * pct) / 100).min(sorted.len() - 1);
    sorted[idx]
}

fn append_fmt(res: std::fmt::Result) {
    debug_assert!(res.is_ok(), "fmt::Write to String is infallible");
}

fn build_theme_stylesheet_sample(
    theme: StressTheme,
    var_count: usize,
    rule_count: usize,
) -> String {
    let (bg, surf, accent, accent_alt) = theme.palette();
    let mut css = String::with_capacity(var_count.saturating_mul(64).saturating_add(1024));
    append_fmt(writeln!(
        css,
        ":root {{ --bg: {bg}; --surface: {surf}; --accent: {accent}; --accent-alt: {accent_alt}; }}"
    ));
    for i in 0..var_count {
        append_fmt(writeln!(css, ":root {{ --tok-{i}: var(--accent); }}"));
    }
    for i in 0..rule_count {
        append_fmt(writeln!(
            css,
            ".card-tier-{} {{ border-color: var(--tok-{}); }}",
            i % 8,
            i % var_count.max(1)
        ));
    }
    css
}

fn run_ui_stress_benchmark_with_check(
    cfg: &StressConfig,
    theme: StressTheme,
    is_cancelled: &impl Fn() -> bool,
) -> Result<CssEngineBenchReport, String> {
    if is_cancelled() {
        return Err("stress benchmark cancelled".to_string());
    }
    let t_css = BenchClock::now();
    let sample_css = build_theme_stylesheet_sample(theme, cfg.var_count, cfg.rule_count);
    let stylesheet_build_us = t_css.elapsed_us();
    let (_, _, accent_token, _) = theme.palette();

    let sections = cfg.card_count.div_ceil(CARDS_PER_SECTION);
    let dom_nodes = cfg.card_count.saturating_mul(5).saturating_add(sections);
    let total_iters = cfg.warmup_iters.saturating_add(cfg.measured_iters);
    let mut samples = Vec::with_capacity(cfg.measured_iters);
    for step in 0..total_iters {
        if is_cancelled() {
            return Err("stress benchmark cancelled".to_string());
        }
        let t0 = BenchClock::now();
        let mut rows = Vec::with_capacity(cfg.card_count);
        for i in 0..cfg.card_count {
            rows.push(StressMetricRow {
                id: i as u64,
                label: theme.label().to_string(),
                value: format!("{accent_token}-{}", (i + step) % 32),
            });
        }
        std::hint::black_box(&rows);
        let dt = t0.elapsed_us();
        if step >= cfg.warmup_iters {
            samples.push(dt);
        }
    }
    samples.sort_unstable();
    Ok(CssEngineBenchReport {
        theme,
        accent_token,
        stylesheet_bytes: sample_css.len(),
        dom_nodes,
        diagnostics_count: 0,
        stylesheet_build_us,
        card_batch_p50_us: percentile_us(&samples, 50),
        card_batch_p99_us: percentile_us(&samples, 99),
    })
}

/// Runs a theme-aware UI-layer workload without bypassing `ui` into `krui-css-engine`.
pub fn run_ui_stress_benchmark_cancellable(
    cfg: &StressConfig,
    theme: StressTheme,
    cancel: &ui::CancelFlag,
) -> Result<CssEngineBenchReport, String> {
    run_ui_stress_benchmark_with_check(cfg, theme, &|| cancel.is_cancelled())
}

/// Runs the UI-layer stress workload synchronously without cancellation.
#[must_use]
pub fn run_ui_stress_benchmark(cfg: &StressConfig, theme: StressTheme) -> CssEngineBenchReport {
    match run_ui_stress_benchmark_with_check(cfg, theme, &|| false) {
        Ok(report) => report,
        Err(_) => CssEngineBenchReport {
            theme,
            accent_token: theme.palette().2,
            stylesheet_bytes: 0,
            dom_nodes: 0,
            diagnostics_count: 0,
            stylesheet_build_us: 0,
            card_batch_p50_us: 0,
            card_batch_p99_us: 0,
        },
    }
}

/// Converts a benchmark report into display rows for the showcase metric grid.
#[must_use]
pub fn format_report_metrics(report: &CssEngineBenchReport) -> Vec<StressMetricRow> {
    let rows = [
        (
            "Active Theme",
            format!("{} ({})", report.theme.label(), report.accent_token),
        ),
        (
            "Virtual DOM / Sheet",
            format!(
                "{} nodes / {} KB",
                report.dom_nodes,
                report.stylesheet_bytes / 1024
            ),
        ),
        (
            "Theme Sheet Build",
            format!("{}us", report.stylesheet_build_us),
        ),
        (
            "Card Batch p50 / p99",
            format!(
                "{}us / {}us",
                report.card_batch_p50_us, report.card_batch_p99_us
            ),
        ),
    ];
    rows.into_iter()
        .enumerate()
        .map(|(idx, (label, value))| StressMetricRow {
            id: u64::try_from(idx + 1).unwrap_or(u64::MAX),
            label: label.to_string(),
            value,
        })
        .collect()
}

/// Prints a structured CLI summary of a showcase UI stress run.
pub fn print_cli_report(cfg: &StressConfig, report: &CssEngineBenchReport) {
    println!("=== KRui Showcase UI Stress Demo (Pure CSS bench: `krui-bench --suite css`) ===");
    println!(
        "config: theme={} cards={} vars={} rules={} warmup={} iters={}",
        report.theme.label(),
        cfg.card_count,
        cfg.var_count,
        cfg.rule_count,
        cfg.warmup_iters,
        cfg.measured_iters
    );
    for row in format_report_metrics(report) {
        println!("{}: {}", row.label, row.value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stress_benchmark_wires_selected_theme_into_report_and_rows() {
        let cfg = StressConfig {
            card_count: 32,
            var_count: 16,
            rule_count: 32,
            warmup_iters: 1,
            measured_iters: 4,
        };
        let obs = run_ui_stress_benchmark(&cfg, StressTheme::Obsidian);
        let sol = run_ui_stress_benchmark(&cfg, StressTheme::Solar);
        let gls = run_ui_stress_benchmark(&cfg, StressTheme::LiquidGlass);
        assert_eq!(obs.theme, StressTheme::Obsidian);
        assert_eq!(sol.theme, StressTheme::Solar);
        assert_eq!(gls.theme, StressTheme::LiquidGlass);
        assert_ne!(obs.accent_token, sol.accent_token);
        assert_ne!(sol.accent_token, gls.accent_token);
        assert_ne!(obs.stylesheet_bytes, gls.stylesheet_bytes);
        let sol_rows = format_report_metrics(&sol);
        assert!(sol_rows[0].value.contains("Solar"));
        assert!(sol_rows[0].value.contains(sol.accent_token));
    }

    #[test]
    fn stress_benchmark_handles_zero_cards_without_panicking() {
        let cfg = StressConfig {
            card_count: 0,
            var_count: 8,
            rule_count: 16,
            warmup_iters: 1,
            measured_iters: 2,
        };
        let report = run_ui_stress_benchmark(&cfg, StressTheme::LiquidGlass);
        assert_eq!(report.dom_nodes, 0);
        assert_eq!(report.theme, StressTheme::LiquidGlass);
    }
}
