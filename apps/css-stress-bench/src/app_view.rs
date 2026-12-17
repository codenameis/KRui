//! Pure-CSS interactive view and frame/input telemetry hooks for `krui-css-stress-bench`.

use crate::css_suite::{
    build_stress_stylesheet, percentile_us, run_pure_css_engine_benchmarks, CssEngineBenchReport,
    StressConfig, StressTheme, CARDS_PER_SECTION,
};
use krui::{
    ColorSchemePreference, EngineSession, InputKind, Mods, NodeId, Signal, ViewTree,
    WindowEventHooks,
};
use std::collections::VecDeque;
use std::time::Instant;

const FRAME_HISTORY_CAP: usize = 120;
const HUD_REFRESH_MS: u128 = 250;

#[derive(Clone, Copy)]
struct HudSignals {
    theme: Signal<StressTheme>,
    scheme: Signal<ColorSchemePreference>,
    card_count: Signal<usize>,
    report: Signal<CssEngineBenchReport>,
    input_text: Signal<String>,
    wheel_count: Signal<u64>,
    metrics: Signal<String>,
}

/// Live signal handles and root container IDs for the mounted CSS stress benchmark app.
pub struct MountedStressApp {
    pub scroll_id: NodeId,
    pub input_id: NodeId,
    pub theme_sig: Signal<StressTheme>,
    pub scheme_sig: Signal<ColorSchemePreference>,
    pub card_count_sig: Signal<usize>,
    pub wheel_count_sig: Signal<u64>,
    pub hud_metrics_sig: Signal<String>,
    pub section_nodes: Vec<NodeId>,
}

/// Mounts the complete pure-CSS stress UI into `tree`.
pub fn mount_stress_app(
    tree: &mut ViewTree,
    cfg: StressConfig,
    initial_report: CssEngineBenchReport,
) -> MountedStressApp {
    tree.set_unstyled(true);
    let initial_css = build_stress_stylesheet(StressTheme::Obsidian, cfg.var_count, cfg.rule_count);
    tree.set_document_stylesheets(&[&initial_css]);
    tree.set_color_scheme_preference(ColorSchemePreference::Dark);

    let sigs = HudSignals {
        theme: Signal::new(StressTheme::Obsidian),
        scheme: Signal::new(ColorSchemePreference::Dark),
        card_count: Signal::new(cfg.card_count),
        report: Signal::new(initial_report),
        input_text: Signal::new(String::new()),
        wheel_count: Signal::new(0_u64),
        metrics: Signal::new("FPS: -- | work p50: --us | p99: --us".to_string()),
    };

    let shell = create_div(tree, None, &["stress-shell"], Some("stress-shell"));
    let input_id = mount_topbar(tree, shell, cfg, sigs);
    mount_hud_bar(tree, shell, sigs);
    let scroll_id = create_div(tree, Some(shell), &["stress-scroll"], Some("stress-scroll"));
    let section_nodes = populate_cards(tree, scroll_id, cfg.card_count);

    MountedStressApp {
        scroll_id,
        input_id,
        theme_sig: sigs.theme,
        scheme_sig: sigs.scheme,
        card_count_sig: sigs.card_count,
        wheel_count_sig: sigs.wheel_count,
        hud_metrics_sig: sigs.metrics,
        section_nodes,
    }
}

fn mount_topbar(tree: &mut ViewTree, shell: NodeId, cfg: StressConfig, sigs: HudSignals) -> NodeId {
    let topbar = create_div(tree, Some(shell), &["stress-topbar"], None);
    let title =
        tree.create_element_node(Some(topbar), "span", None, None, false, false, false, false);
    tree.set_element_classes(title, &["stress-title"]);
    tree.set_static_text(title, "KRui cssparser Stress Bench");

    let theme_btn = mount_dyn_button(tree, topbar, Some("btn-theme"), move || {
        format!("Theme: {}", sigs.theme.get().label())
    });
    tree.set_on_click(theme_btn, move || sigs.theme.update(|t| *t = t.next()));

    let scheme_btn = mount_dyn_button(tree, topbar, Some("btn-scheme"), move || {
        match sigs.scheme.get() {
            ColorSchemePreference::Light => "Scheme: Light",
            _ => "Scheme: Dark",
        }
        .to_string()
    });
    tree.set_on_click(scheme_btn, move || {
        sigs.scheme.update(|s| {
            *s = match *s {
                ColorSchemePreference::Light => ColorSchemePreference::Dark,
                _ => ColorSchemePreference::Light,
            };
        });
    });

    for density in [400_usize, 1_200, 2_400] {
        let id_str = format!("btn-cards-{density}");
        let d_btn = mount_dyn_button(tree, topbar, Some(&id_str), move || {
            format!("{density} Cards")
        });
        tree.bind_dynamic_attr(d_btn, "data-active", move || {
            (sigs.card_count.get() == density).then(|| "true".to_string())
        });
        tree.set_on_click(d_btn, move || sigs.card_count.set(density));
    }

    let run_btn = mount_dyn_button(tree, topbar, Some("btn-run-css"), || "Run CSS Bench".into());
    tree.set_on_click(run_btn, move || {
        let run_cfg = StressConfig {
            card_count: sigs.card_count.get(),
            ..cfg
        };
        sigs.report.set(run_pure_css_engine_benchmarks(&run_cfg));
    });

    let inp = tree.create_element_node(
        Some(topbar),
        "input",
        Some("stress-input".to_string()),
        None,
        false,
        true,
        false,
        false,
    );
    tree.set_element_classes(inp, &["stress-input"]);
    tree.set_input_kind(inp, InputKind::Text);
    tree.set_placeholder(inp, "Type here to test input/IME latency...");
    tree.set_on_input(inp, move |s: String| sigs.input_text.set(s));
    inp
}

fn mount_hud_bar(tree: &mut ViewTree, shell: NodeId, sigs: HudSignals) {
    let hud = create_div(tree, Some(shell), &["stress-hud"], None);
    let perf_lbl = tree.create_element_node(
        Some(hud),
        "span",
        Some("hud-metrics".into()),
        None,
        false,
        false,
        false,
        false,
    );
    tree.set_element_classes(perf_lbl, &["stress-hud-val"]);
    tree.bind_dynamic_text(perf_lbl, move || sigs.metrics.get());

    let css_lbl = tree.create_element_node(
        Some(hud),
        "span",
        Some("hud-summary".into()),
        None,
        false,
        false,
        false,
        false,
    );
    tree.bind_dynamic_text(css_lbl, move || {
        let rep = sigs.report.get();
        let cards = sigs.card_count.get();
        let wheels = sigs.wheel_count.get();
        let typed = sigs.input_text.get().chars().count();
        format!(
            "CSS Parse: {:.2}ms | Init Cascade: {:.2}ms | Theme Swap: {}us | :hover p50: {}us | :has p50: {}us | Cards: {cards} | Wheel: {wheels} | Chars: {typed} | Diag: {}",
            rep.warm_parse_us as f64 / 1000.0,
            rep.initial_cascade_us as f64 / 1000.0,
            rep.theme_swap_p50_us,
            rep.hover_restyle_p50_us,
            rep.has_checked_restyle_p50_us,
            rep.diagnostics_count
        )
    });
}

fn create_div(
    tree: &mut ViewTree,
    parent: Option<NodeId>,
    classes: &[&str],
    id_attr: Option<&str>,
) -> NodeId {
    let nid = tree.create_element_node(
        parent,
        "div",
        id_attr.map(str::to_string),
        None,
        false,
        false,
        false,
        false,
    );
    if !classes.is_empty() {
        tree.set_element_classes(nid, classes);
    }
    nid
}

fn mount_dyn_button(
    tree: &mut ViewTree,
    parent: NodeId,
    id_attr: Option<&str>,
    label_fn: impl Fn() -> String + 'static,
) -> NodeId {
    let nid = tree.create_element_node(
        Some(parent),
        "button",
        id_attr.map(str::to_string),
        None,
        true,
        false,
        false,
        false,
    );
    tree.set_element_classes(nid, &["stress-btn"]);
    tree.bind_dynamic_text(nid, label_fn);
    nid
}

/// Populates `count` `.stress-card` nodes grouped into `.stress-section` containers inside `scroll_id` and returns the section IDs.
pub fn populate_cards(tree: &mut ViewTree, scroll_id: NodeId, count: usize) -> Vec<NodeId> {
    let mut out = Vec::with_capacity(count.div_ceil(CARDS_PER_SECTION));
    let mut section = scroll_id;
    for i in 0..count {
        if i.is_multiple_of(CARDS_PER_SECTION) {
            section = create_div(tree, Some(scroll_id), &["stress-section"], None);
            out.push(section);
        }
        let card = create_div(tree, Some(section), &["stress-card"], None);
        let tier = format!("t{}", i % 8);
        tree.set_node_attr(card, "data-tier", tier);
        tree.set_node_attr(card, "data-hot", if i % 5 == 0 { "true" } else { "false" });

        let head = create_div(tree, Some(card), &["stress-card-head"], None);
        let title =
            tree.create_element_node(Some(head), "span", None, None, false, false, false, false);
        tree.set_element_classes(title, &["stress-card-title"]);
        tree.set_static_text(title, &format!("Card #{i:04}"));
        tree.set_node_attr(title, "data-band", format!("b{}", i % 32));

        let badge =
            tree.create_element_node(Some(head), "span", None, None, false, false, false, false);
        let tag_cls = format!("stress-tag-{}", i % 32);
        tree.set_element_classes(badge, &["stress-badge", &tag_cls]);
        tree.set_static_text(badge, &format!("T{}", i % 8));

        let sub =
            tree.create_element_node(Some(card), "span", None, None, false, false, false, false);
        let sub_cls = format!("stress-sub-{}", i % 32);
        tree.set_element_classes(sub, &["stress-card-sub", &sub_cls]);
        tree.set_static_text(sub, &format!("Selector bucket {} | var chain v4", i % 32));

        let _bar = create_div(tree, Some(card), &["stress-bar"], None);
        mount_card_footer(tree, card, i);
    }
    out
}

fn mount_card_footer(tree: &mut ViewTree, card: NodeId, index: usize) {
    let foot = create_div(tree, Some(card), &["stress-card-foot"], None);
    let chk = tree.create_element_node(Some(foot), "input", None, None, false, true, false, false);
    tree.set_checkbox_role(chk);
    tree.set_element_classes(chk, &["stress-check"]);
    if index.is_multiple_of(17) {
        tree.set_checked(chk, true);
    }
    let _dot = create_div(tree, Some(foot), &["stress-dot"], None);
    let btn = tree.create_element_node(Some(foot), "button", None, None, true, false, false, false);
    tree.set_element_classes(btn, &["stress-btn"]);
    tree.set_static_text(btn, "Check");
}

/// Interactive window hooks handling live theme/density switches and rolling frame telemetry.
pub struct StressBenchHooks {
    cfg: StressConfig,
    app: MountedStressApp,
    applied_theme: StressTheme,
    applied_scheme: ColorSchemePreference,
    applied_cards: usize,
    total_wheel_count: u64,
    synced_wheel_count: u64,
    frame_samples: VecDeque<u64>,
    last_hud_update: Instant,
    last_present_ts: Option<Instant>,
    frames_in_window: u32,
    last_hud_line: String,
}

impl StressBenchHooks {
    /// Wraps `app` state and initializes rolling telemetry tracking.
    #[must_use]
    pub fn new(cfg: StressConfig, app: MountedStressApp) -> Self {
        Self {
            cfg,
            applied_theme: StressTheme::Obsidian,
            applied_scheme: ColorSchemePreference::Dark,
            applied_cards: cfg.card_count,
            total_wheel_count: 0,
            synced_wheel_count: 0,
            app,
            frame_samples: VecDeque::with_capacity(FRAME_HISTORY_CAP),
            last_hud_update: Instant::now(),
            last_present_ts: None,
            frames_in_window: 0,
            last_hud_line: String::new(),
        }
    }
}

impl WindowEventHooks for StressBenchHooks {
    fn on_tick(&mut self, session: &mut EngineSession) -> Option<Option<String>> {
        let (target_theme, target_scheme, target_cards) = session.reactive_session.enter(|| {
            (
                self.app.theme_sig.get(),
                self.app.scheme_sig.get(),
                self.app.card_count_sig.get(),
            )
        });
        let mut changed = false;
        if target_theme != self.applied_theme {
            self.applied_theme = target_theme;
            let css =
                build_stress_stylesheet(target_theme, self.cfg.var_count, self.cfg.rule_count);
            session.tree.set_document_stylesheets(&[&css]);
            changed = true;
        }
        if target_scheme != self.applied_scheme {
            self.applied_scheme = target_scheme;
            session.tree.set_color_scheme_preference(target_scheme);
            changed = true;
        }
        if target_cards != self.applied_cards {
            self.applied_cards = target_cards;
            for old in self.app.section_nodes.drain(..) {
                let _ = session.tree.unmount(old);
            }
            self.app.section_nodes =
                populate_cards(&mut session.tree, self.app.scroll_id, target_cards);
            changed = true;
        }
        changed.then_some(None)
    }

    fn on_mouse_wheel(
        &mut self,
        _session: &mut EngineSession,
        _x: f32,
        _y: f32,
        _dy: f32,
        _mods: Mods,
    ) -> Option<Option<String>> {
        self.total_wheel_count = self.total_wheel_count.saturating_add(1);
        None
    }

    fn on_after_frame(
        &mut self,
        session: &EngineSession,
        frame_us: u128,
        _reload_count: u64,
    ) -> Option<String> {
        if self.frame_samples.len() >= FRAME_HISTORY_CAP {
            let _ = self.frame_samples.pop_front();
        }
        self.frame_samples.push_back((frame_us as u64).max(1));

        let now = Instant::now();
        let resumed_after_idle = self
            .last_present_ts
            .is_none_or(|prev| now.duration_since(prev).as_millis() > 1_000);
        self.last_present_ts = Some(now);
        if resumed_after_idle {
            self.last_hud_update = now;
            self.frames_in_window = 1;
            return None;
        }
        self.frames_in_window = self.frames_in_window.saturating_add(1);
        let window_elapsed = now.duration_since(self.last_hud_update);
        if window_elapsed.as_millis() < HUD_REFRESH_MS || self.frames_in_window < 2 {
            return None;
        }
        let fps = (self.frames_in_window as f64) / window_elapsed.as_secs_f64().max(1e-6);
        self.last_hud_update = now;
        self.frames_in_window = 0;

        let mut sorted: Vec<u64> = self.frame_samples.iter().copied().collect();
        sorted.sort_unstable();
        let p50 = percentile_us(&sorted, 50);
        let p99 = percentile_us(&sorted, 99);
        let next_line = format!("FPS: {fps:>5.1} | work p50: {p50}us | p99: {p99}us");
        if next_line == self.last_hud_line && self.total_wheel_count == self.synced_wheel_count {
            return None;
        }
        self.last_hud_line = next_line.clone();
        session.reactive_session.enter(|| {
            if self.total_wheel_count != self.synced_wheel_count {
                self.synced_wheel_count = self.total_wheel_count;
                self.app.wheel_count_sig.set(self.synced_wheel_count);
            }
            if self.app.hud_metrics_sig.get() != next_line {
                self.app.hud_metrics_sig.set(next_line.clone());
            }
        });
        Some(format!(
            "KRui cssparser Stress Bench — {} [{}] | {next_line}",
            self.applied_theme.label(),
            self.applied_theme.slug()
        ))
    }
}
