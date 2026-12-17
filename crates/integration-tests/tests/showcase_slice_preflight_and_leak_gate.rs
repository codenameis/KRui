//! Vertical/horizontal slice preflight validation and 100-cycle transition leak gate for `apps/showcase`.

#![cfg(feature = "preview")]
#![forbid(unsafe_code)]

#[path = "support/showcase_sync.rs"]
mod showcase_sync;

use krui::{debug_stats, ReactiveSession, RuntimeStats, ScopeRegistry, ViewTree};
use krui_compiler::{
    compile_krui_source_from_path_with_options, CompileOptions, UnknownComponentPolicy,
};
use krui_preview::validate_compiled_document_against_registry;
use krui_showcase::features::{showcase_root_element, ShowcaseRuntimeBridge};
use krui_showcase::services::{ChartDemoTab, ComponentCategory, ShowcasePage, ShowcaseServices};
use std::path::Path;
use std::time::{Duration, Instant};

#[cfg(all(feature = "preview", debug_assertions))]
fn validate_single_slice(root: &Path, spec: &krui_showcase::features::SlicePreflightSpec) {
    let path = root.join("apps/showcase").join(spec.view_rel_path);
    let src = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read slice `{}` ({}): {e}", spec.name, path.display()));
    let options = CompileOptions {
        unknown_components: UnknownComponentPolicy::LowerToRustComponentCall,
        ..CompileOptions::default()
    };
    let doc = compile_krui_source_from_path_with_options(&path, &src, options)
        .unwrap_or_else(|e| panic!("compile slice `{}` ({}): {e}", spec.name, path.display()));
    let session = ReactiveSession::new();
    session.enter(|| {
        let reg_ref = (spec.build_registry)()
            .unwrap_or_else(|e| panic!("preview registry `{}`: {e}", spec.name));
        let mut scope = ScopeRegistry::new();
        scope.insert_registry_ref("state", reg_ref);
        if let Err(err) = validate_compiled_document_against_registry(&doc, &scope) {
            panic!(
                "preflight mismatch for slice `{}` ({}): {err}",
                spec.name,
                path.display()
            );
        }
    });
}

#[cfg(all(feature = "preview", debug_assertions))]
#[test]
fn all_vertical_and_horizontal_showcase_slices_pass_service_free_preflight() {
    let root = krui_integration_tests::workspace_root();
    let specs = krui_showcase::features::all_slice_preflight_specs();
    assert!(
        specs.len() >= 30,
        "expected >= 30 vertical/horizontal showcase slices, got {}",
        specs.len()
    );
    for spec in specs {
        validate_single_slice(&root, &spec);
    }
}

fn step_transition(
    session: &ReactiveSession,
    tree: &mut ViewTree,
    sync: &mut showcase_sync::ShowcaseWakeDriver,
) {
    sync.flush();
    session.enter(|| {
        let _ = tree.build_paint_scene(1280, 840);
    });
}

fn run_transition_cycle(
    cycle: usize,
    services: &ShowcaseServices,
    session: &ReactiveSession,
    tree: &mut ViewTree,
    sync: &mut showcase_sync::ShowcaseWakeDriver,
) {
    const CHART_TABS: [ChartDemoTab; 4] = [
        ChartDemoTab::Stock50k,
        ChartDemoTab::StylePacks,
        ChartDemoTab::BiPivot,
        ChartDemoTab::Charts3d,
    ];
    let category = ComponentCategory::from_index((cycle % 6) as i32);
    services.shell.select_page(ShowcasePage::Components);
    services.shell.select_category(category);
    step_transition(session, tree, sync);

    services.shell.select_page(ShowcasePage::Viewport3d);
    step_transition(session, tree, sync);

    services.shell.select_page(ShowcasePage::Charts);
    services
        .shell
        .select_chart_tab(CHART_TABS[cycle % CHART_TABS.len()]);
    step_transition(session, tree, sync);

    services.shell.select_page(ShowcasePage::Components);
    services.shell.select_category(ComponentCategory::Actions);
    step_transition(session, tree, sync);
}

fn assert_non_growing_stats(baseline: RuntimeStats, after_100: RuntimeStats) {
    assert!(
        after_100.live_scopes <= baseline.live_scopes,
        "live_scopes grew across 100 cycles: cycle10={} -> cycle100={}",
        baseline.live_scopes,
        after_100.live_scopes
    );
    assert!(
        after_100.live_signals <= baseline.live_signals,
        "live_signals grew across 100 cycles: cycle10={} -> cycle100={}",
        baseline.live_signals,
        after_100.live_signals
    );
    assert!(
        after_100.live_effects <= baseline.live_effects,
        "live_effects grew across 100 cycles: cycle10={} -> cycle100={}",
        baseline.live_effects,
        after_100.live_effects
    );
    assert!(
        after_100.live_computed <= baseline.live_computed,
        "live_computed grew across 100 cycles: cycle10={} -> cycle100={}",
        baseline.live_computed,
        after_100.live_computed
    );
}

fn wait_for_zero_subscribers(services: &ShowcaseServices) {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let shell_subs = services.shell.active_subscriber_count();
        let chart_subs = services.charts.active_subscriber_count();
        if shell_subs == 0 && chart_subs == 0 {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "service subscribers leaked after drop: shell={shell_subs}, charts={chart_subs}"
        );
        krui::tokio_runtime().block_on(async {
            let _ = tokio::spawn(tokio::task::yield_now()).await;
        });
    }
}

#[test]
fn showcase_100_cycle_transitions_leak_zero_reactive_handles_and_subscriptions() {
    let session = ReactiveSession::new();
    let services = ShowcaseServices::new_in_memory();
    let bridge = ShowcaseRuntimeBridge::new();
    let mut sync = showcase_sync::ShowcaseWakeDriver::new(session.clone(), services.clone());
    let mut tree = ViewTree::new();
    session.enter(|| {
        let root_services = services.clone();
        let root_bridge = bridge.clone();
        tree.mount_with(move || showcase_root_element(root_services, root_bridge));
        let _ = tree.build_paint_scene(1280, 840);
    });
    step_transition(&session, &mut tree, &mut sync);

    let mut baseline: Option<RuntimeStats> = None;
    let mut after_100: Option<RuntimeStats> = None;
    for cycle in 0..100 {
        run_transition_cycle(cycle, &services, &session, &mut tree, &mut sync);
        if cycle == 9 {
            baseline = Some(session.enter(debug_stats));
        } else if cycle == 99 {
            after_100 = Some(session.enter(debug_stats));
        }
    }

    assert_non_growing_stats(
        baseline.expect("cycle 10 baseline stats"),
        after_100.expect("cycle 100 final stats"),
    );
    drop(sync);
    drop(tree);
    drop(session);
    wait_for_zero_subscribers(&services);
}
