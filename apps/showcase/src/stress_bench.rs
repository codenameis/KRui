//! Honest `ui`-layer turn reconciliation benchmark driving `UiTurnDriver` over real retained trees.
//!
//! Pure `krui-css-engine` micro-benchmarks live in `krui-bench --suite css` so `apps/showcase`
//! depends solely on the public `ui` boundary.

mod grid_view;
use grid_view::{BenchClock, StressGridCtx, StressGridView, YieldOnce};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use ui::ManualAsyncBridge;
#[cfg(all(not(feature = "desktop"), feature = "web-dom"))]
use ui::{RuntimeHandle, UiTurnDriver};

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
    pub const fn accent_class(self) -> &'static str {
        match self {
            Self::Obsidian => "theme-obsidian",
            Self::Solar => "theme-solar",
            Self::LiquidGlass => "theme-glass",
        }
    }

    #[must_use]
    pub const fn accent_token(self) -> &'static str {
        match self {
            Self::Obsidian => "--stress-accent-obsidian",
            Self::Solar => "--stress-accent-solar",
            Self::LiquidGlass => "--stress-accent-glass",
        }
    }
}

/// Configurable workload sizes for the showcase UI turn reconciliation demo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StressConfig {
    pub card_count: usize,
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
            warmup_iters: 4,
            measured_iters: 24,
        }
    }

    #[must_use]
    pub const fn headless_default() -> Self {
        Self::for_card_count(2_000)
    }
}

/// Measured latency summary from real `UiTurnDriver` mount and reconcile turns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UiStressBenchReport {
    pub theme: StressTheme,
    pub accent_token: &'static str,
    pub card_count: usize,
    pub reconciled_nodes: usize,
    pub mount_us: u64,
    pub turn_p50_us: u64,
    pub turn_p99_us: u64,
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
    fn run_ui_bench(
        &self,
        card_count: usize,
        theme: StressTheme,
    ) -> ui::Async<Result<UiStressBenchReport, String>>;
}

/// Runs UI-layer `UiTurnDriver` stress workloads (blocking pool on desktop, cooperative async on WASM).
pub struct LocalStressBenchService;

impl StressBenchService for LocalStressBenchService {
    fn run_ui_bench(
        &self,
        card_count: usize,
        theme: StressTheme,
    ) -> ui::Async<Result<UiStressBenchReport, String>> {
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
            run_ui_stress_benchmark_async(&cfg, theme, &cancel).await
        })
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

fn finish_report(
    cfg: &StressConfig,
    theme: StressTheme,
    reconciled_nodes: usize,
    mount_us: u64,
    mut samples: Vec<u64>,
) -> UiStressBenchReport {
    samples.sort_unstable();
    UiStressBenchReport {
        theme,
        accent_token: theme.accent_token(),
        card_count: cfg.card_count,
        reconciled_nodes,
        mount_us,
        turn_p50_us: percentile_us(&samples, 50),
        turn_p99_us: percentile_us(&samples, 99),
    }
}

fn run_turns_sync(
    cfg: &StressConfig,
    theme: StressTheme,
    is_cancelled: &impl Fn() -> bool,
) -> Result<UiStressBenchReport, String> {
    if is_cancelled() {
        return Err("stress benchmark cancelled".to_string());
    }
    let ctx = StressGridCtx {
        card_count: cfg.card_count,
        theme,
        step: Rc::new(Cell::new(0)),
        reconcile_calls: Rc::new(Cell::new(0)),
        created_nodes: Cell::new(0),
    };
    let total_iters = cfg.warmup_iters.saturating_add(cfg.measured_iters);
    let mut samples = Vec::with_capacity(cfg.measured_iters);

    #[cfg(feature = "desktop")]
    let (mount_us, reconciled_nodes) = {
        let t_mount = BenchClock::now();
        let mut harness = ui::TestHarness::<StressGridView, _>::mount_with_bridge(
            &ctx,
            Arc::new(ManualAsyncBridge::new()),
        );
        harness.layout(1280, 720);
        let mount_us = t_mount.elapsed_us();
        for step in 0..total_iters {
            if is_cancelled() {
                harness.unmount();
                return Err("stress benchmark cancelled".to_string());
            }
            ctx.step.set(step + 1);
            let t0 = BenchClock::now();
            let flushed = harness.flush_turn();
            let dt = t0.elapsed_us();
            debug_assert!(flushed, "stress bench turn must reconcile");
            if step >= cfg.warmup_iters {
                samples.push(dt);
            }
        }
        harness.layout(1280, 720);
        harness.unmount();
        (mount_us, ctx.created_nodes.get())
    };

    #[cfg(all(not(feature = "desktop"), feature = "web-dom"))]
    let (mount_us, reconciled_nodes) = {
        let t_mount = BenchClock::now();
        let mut dom = krui_web::WebDomTree::with_backend(Box::new(krui_web::MockDomBackend::new()));
        let mut driver: UiTurnDriver<StressGridView, _> =
            UiTurnDriver::new(RuntimeHandle::new(Arc::new(ManualAsyncBridge::new())));
        driver.mount_web(&mut dom, &ctx);
        let mount_us = t_mount.elapsed_us();
        for step in 0..total_iters {
            if is_cancelled() {
                driver.unmount_web(&mut dom);
                return Err("stress benchmark cancelled".to_string());
            }
            ctx.step.set(step + 1);
            let t0 = BenchClock::now();
            let flushed = driver.flush_turn_web(&mut dom, &ctx);
            let dt = t0.elapsed_us();
            debug_assert!(flushed, "stress bench web turn must reconcile");
            if step >= cfg.warmup_iters {
                samples.push(dt);
            }
        }
        driver.unmount_web(&mut dom);
        (mount_us, ctx.created_nodes.get())
    };

    #[cfg(all(not(feature = "desktop"), not(feature = "web-dom")))]
    let (mount_us, reconciled_nodes): (u64, usize) = {
        let _ = (total_iters, &ctx, &mut samples);
        return Err("enable `desktop` or `web-dom` feature to run UI stress benchmark".to_string());
    };

    Ok(finish_report(
        cfg,
        theme,
        reconciled_nodes,
        mount_us,
        samples,
    ))
}

#[cfg(all(not(feature = "desktop"), feature = "web-dom", target_arch = "wasm32"))]
mod wasm_chunked;

async fn run_ui_stress_benchmark_async(
    cfg: &StressConfig,
    theme: StressTheme,
    cancel: &ui::CancelFlag,
) -> Result<UiStressBenchReport, String> {
    if cancel.is_cancelled() {
        return Err("stress benchmark cancelled".to_string());
    }
    #[cfg(all(not(feature = "desktop"), feature = "web-dom", target_arch = "wasm32"))]
    {
        let total_iters = cfg.warmup_iters.saturating_add(cfg.measured_iters);
        let mut samples = Vec::with_capacity(cfg.measured_iters);
        let (guard, mount_us) = wasm_chunked::WasmBenchGuard::start(cfg, theme);
        for chunk_start in (0..total_iters).step_by(2) {
            if cancel.is_cancelled() {
                return Err("stress benchmark cancelled".to_string());
            }
            let chunk_end = (chunk_start + 2).min(total_iters);
            guard.step_chunk(chunk_start, chunk_end, cfg.warmup_iters, &mut samples);
            YieldOnce(false).await;
        }
        let reconciled_nodes = guard.reconciled_nodes();
        Ok(finish_report(
            cfg,
            theme,
            reconciled_nodes,
            mount_us,
            samples,
        ))
    }
    #[cfg(not(all(not(feature = "desktop"), feature = "web-dom", target_arch = "wasm32")))]
    {
        YieldOnce(false).await;
        run_turns_sync(cfg, theme, &|| cancel.is_cancelled())
    }
}

/// Runs the real `UiTurnDriver` stress workload with cooperative cancellation support.
pub fn run_ui_stress_benchmark_cancellable(
    cfg: &StressConfig,
    theme: StressTheme,
    cancel: &ui::CancelFlag,
) -> Result<UiStressBenchReport, String> {
    run_turns_sync(cfg, theme, &|| cancel.is_cancelled())
}

/// Runs the real `UiTurnDriver` stress workload synchronously without cancellation.
#[must_use]
pub fn run_ui_stress_benchmark(cfg: &StressConfig, theme: StressTheme) -> UiStressBenchReport {
    match run_turns_sync(cfg, theme, &|| false) {
        Ok(report) => report,
        Err(_) => UiStressBenchReport {
            theme,
            accent_token: theme.accent_token(),
            card_count: cfg.card_count,
            reconciled_nodes: 0,
            mount_us: 0,
            turn_p50_us: 0,
            turn_p99_us: 0,
        },
    }
}

/// Converts a benchmark report into display rows for the showcase metric grid.
#[must_use]
pub fn format_report_metrics(report: &UiStressBenchReport) -> Vec<StressMetricRow> {
    let rows = [
        (
            "Active Theme",
            format!("{} ({})", report.theme.label(), report.accent_token),
        ),
        (
            "Retained Nodes",
            format!(
                "{} nodes ({} cards)",
                report.reconciled_nodes, report.card_count
            ),
        ),
        ("Initial Mount", format!("{}us", report.mount_us)),
        (
            "Turn Reconcile p50 / p99",
            format!("{}us / {}us", report.turn_p50_us, report.turn_p99_us),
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
pub fn print_cli_report(cfg: &StressConfig, report: &UiStressBenchReport) {
    println!(
        "=== KRui Showcase UI Turn Stress Demo (Pure CSS bench: `krui-bench --suite css`) ==="
    );
    println!(
        "config: theme={} cards={} warmup={} iters={}",
        report.theme.label(),
        cfg.card_count,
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
    fn stress_benchmark_reconciles_real_nodes_for_selected_theme() {
        let cfg = StressConfig {
            card_count: 32,
            warmup_iters: 1,
            measured_iters: 4,
        };
        let obs = run_ui_stress_benchmark(&cfg, StressTheme::Obsidian);
        let sol = run_ui_stress_benchmark(&cfg, StressTheme::Solar);
        assert_eq!(obs.theme, StressTheme::Obsidian);
        assert_eq!(sol.theme, StressTheme::Solar);
        assert_eq!(obs.reconciled_nodes, 33);
        assert_eq!(sol.reconciled_nodes, 33);
        assert_ne!(obs.accent_token, sol.accent_token);
        let sol_rows = format_report_metrics(&sol);
        assert!(sol_rows[0].value.contains("Solar"));
        assert!(sol_rows[1].value.contains("33 nodes"));
    }

    #[test]
    fn stress_benchmark_handles_zero_cards_without_panicking() {
        let cfg = StressConfig {
            card_count: 0,
            warmup_iters: 1,
            measured_iters: 2,
        };
        let report = run_ui_stress_benchmark(&cfg, StressTheme::LiquidGlass);
        assert_eq!(report.reconciled_nodes, 1);
        assert_eq!(report.theme, StressTheme::LiquidGlass);
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn stress_grid_flush_turn_executes_real_reconcile_on_every_step() {
        let ctx = StressGridCtx {
            card_count: 8,
            theme: StressTheme::Obsidian,
            step: Rc::new(Cell::new(0)),
            reconcile_calls: Rc::new(Cell::new(0)),
            created_nodes: Cell::new(0),
        };
        let mut harness = ui::TestHarness::<StressGridView, _>::mount_with_bridge(
            &ctx,
            Arc::new(ManualAsyncBridge::new()),
        );
        assert_eq!(ctx.reconcile_calls.get(), 1);
        for s in 1..=4 {
            ctx.step.set(s);
            assert!(harness.flush_turn(), "step {s} must report work");
        }
        assert_eq!(ctx.reconcile_calls.get(), 5);
        assert!(!harness.flush_turn(), "unchanged step must be idle");
        assert_eq!(ctx.reconcile_calls.get(), 5);
        harness.unmount();
    }
}
