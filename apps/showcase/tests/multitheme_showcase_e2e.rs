#![cfg(test)]
//! End-to-end verification of the 4-page multi-theme showcase on WebDomTreeBridge and native headless.

#[cfg(feature = "web-dom")]
mod web_dom_e2e {
    use krui::controls::themes::{
        BuiltInTheme, SLOT_COMMON_THEME, SLOT_LIQUID_GLASS_DEDICATED, SLOT_M3_DEDICATED,
        SLOT_TAILWIND_DEDICATED,
    };
    use krui::web::{DomNodeId, MockDomBackend, WebDomTree, WebDomTreeBridge};
    use krui_showcase::ShowcaseApp;
    use krui_showcase::ui::pages::main_page::MainPage;
    use std::sync::Arc;
    use ui::{ManualAsyncBridge, RuntimeHandle, UiTurnDriver};

    fn collect_by_class(
        mock: &MockDomBackend,
        root: DomNodeId,
        cls: &str,
        out: &mut Vec<DomNodeId>,
    ) {
        let Some(node) = mock.node(root) else {
            return;
        };
        if node.classes.iter().any(|c| c == cls) {
            out.push(root);
        }
        for &child in &node.children {
            collect_by_class(mock, child, cls, out);
        }
    }

    fn find_all(tree: &WebDomTree, cls: &str) -> Vec<DomNodeId> {
        tree.with_backend_ref(|b| {
            let mock = b
                .as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .expect("MockDomBackend");
            let mut out = Vec::new();
            for &root in mock.roots() {
                collect_by_class(mock, root, cls, &mut out);
            }
            out
        })
    }

    fn active_slots(tree: &WebDomTree) -> Vec<&'static str> {
        tree.with_backend_ref(|b| {
            let mock = b
                .as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .expect("MockDomBackend");
            mock.managed_stylesheets().keys().copied().collect()
        })
    }

    fn click_and_flush(
        tree: &mut WebDomTree,
        driver: &mut UiTurnDriver<MainPage, ShowcaseApp>,
        app: &ShowcaseApp,
        node: DomNodeId,
    ) {
        tree.with_backend_ref(|b| {
            let mock = b
                .as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .expect("MockDomBackend");
            mock.dispatch_click(node);
        });
        let mut bridge = WebDomTreeBridge::new(tree, driver.event_queue());
        let _ = driver.flush_turn_with_bridge(&mut bridge, app);
    }

    #[test]
    fn four_page_showcase_isolates_themes_and_switches_common_css_without_markup_change() {
        let app = ShowcaseApp::new();
        let runtime = RuntimeHandle::new(Arc::new(ManualAsyncBridge::new()));
        let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
        let mut driver = UiTurnDriver::<MainPage, ShowcaseApp>::new(runtime);
        {
            let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
            driver.mount_with_bridge(&mut bridge, &app);
        }

        // Page 1: Common Showcase starts on Material 3 Expressive and swaps CSS live.
        assert_eq!(active_slots(&tree), vec![SLOT_COMMON_THEME]);
        let switchers = find_all(&tree, "theme-switcher-btn");
        assert_eq!(
            switchers.len(),
            3,
            "Page 1 must expose 3 theme switcher buttons"
        );
        let before_cards = find_all(&tree, "ui-card").len();
        assert!(
            before_cards >= 10,
            "expected all common control cards on Page 1"
        );

        click_and_flush(&mut tree, &mut driver, &app, switchers[1]);
        assert_eq!(active_slots(&tree), vec![SLOT_COMMON_THEME]);
        assert_eq!(find_all(&tree, "ui-card").len(), before_cards);
        tree.with_backend_ref(|b| {
            let mock = b
                .as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .expect("MockDomBackend");
            assert_eq!(
                mock.managed_stylesheets()
                    .get(SLOT_COMMON_THEME)
                    .map(String::as_str),
                Some(BuiltInTheme::TailwindCss.css())
            );
        });

        click_and_flush(&mut tree, &mut driver, &app, switchers[2]);
        assert_eq!(active_slots(&tree), vec![SLOT_COMMON_THEME]);
        assert_eq!(find_all(&tree, "ui-card").len(), before_cards);
        tree.with_backend_ref(|b| {
            let mock = b
                .as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .expect("MockDomBackend");
            assert_eq!(
                mock.managed_stylesheets()
                    .get(SLOT_COMMON_THEME)
                    .map(String::as_str),
                Some(BuiltInTheme::LiquidGlass.css())
            );
        });

        let nav_tabs = find_all(&tree, "krui-nav-tab");
        assert_eq!(nav_tabs.len(), 4);

        // Page 2: Material 3 Expressive ONLY (no switcher).
        click_and_flush(&mut tree, &mut driver, &app, nav_tabs[1]);
        assert_eq!(active_slots(&tree), vec![SLOT_M3_DEDICATED]);
        assert!(find_all(&tree, "theme-switcher-btn").is_empty());
        assert!(!find_all(&tree, "m3e-morph-shape").is_empty());

        // Page 3: Tailwind CSS ONLY (no switcher, interactive command palette + table sort).
        click_and_flush(&mut tree, &mut driver, &app, nav_tabs[2]);
        assert_eq!(active_slots(&tree), vec![SLOT_TAILWIND_DEDICATED]);
        assert!(find_all(&tree, "theme-switcher-btn").is_empty());
        assert_eq!(find_all(&tree, "tw-tr").len(), 4);
        let sort_btn = find_all(&tree, "tw-th-sort")[0];
        click_and_flush(&mut tree, &mut driver, &app, sort_btn);
        let cmd_trigger = find_all(&tree, "tw-cmd-trigger")[0];
        click_and_flush(&mut tree, &mut driver, &app, cmd_trigger);
        assert_eq!(find_all(&tree, "tw-cmd-item").len(), 4);

        // Page 4: Liquid Glass ONLY (no switcher, multi-orb backdrop + glass controls).
        click_and_flush(&mut tree, &mut driver, &app, nav_tabs[3]);
        assert_eq!(active_slots(&tree), vec![SLOT_LIQUID_GLASS_DEDICATED]);
        assert!(find_all(&tree, "theme-switcher-btn").is_empty());
        assert_eq!(find_all(&tree, "lg-orb").len(), 4);
        assert_eq!(find_all(&tree, "lg-otp-cell").len(), 6);
        assert_eq!(find_all(&tree, "lg-swatch").len(), 6);

        // Dark/Light toggle adds/removes `.krui-theme-dark` on the shell root.
        assert!(find_all(&tree, "krui-theme-dark").is_empty());
        let scheme_btn = find_all(&tree, "krui-scheme-btn")[0];
        click_and_flush(&mut tree, &mut driver, &app, scheme_btn);
        assert_eq!(find_all(&tree, "krui-theme-dark").len(), 1);
        click_and_flush(&mut tree, &mut driver, &app, scheme_btn);
        assert!(find_all(&tree, "krui-theme-dark").is_empty());

        // Unmount cleans up all listeners and managed stylesheets.
        let mut bridge = WebDomTreeBridge::new(&mut tree, driver.event_queue());
        driver.unmount_with_bridge(&mut bridge);
        tree.with_backend_ref(|b| {
            let mock = b
                .as_any()
                .and_then(|a| a.downcast_ref::<MockDomBackend>())
                .expect("MockDomBackend");
            assert_eq!(mock.active_listener_count(), 0);
            assert!(mock.managed_stylesheets().is_empty());
        });
    }
}

#[cfg(feature = "desktop")]
#[test]
fn desktop_headless_renders_multitheme_showcase_without_error() {
    use krui::{FrameCommit, HostedApp, NativeApp, Size, Timestamp};
    use krui_showcase::ShowcaseApp;
    use krui_showcase::ui::pages::main_page::MainPage;

    let app = ShowcaseApp::new();
    let mut native = NativeApp::<MainPage, ShowcaseApp, &ShowcaseApp>::builder(&app).build();
    native.resize(Size::new(1280.0, 800.0), 1.0);
    let mut commit = FrameCommit::default();
    native.commit(Timestamp::from_millis(0), &mut commit);
    assert!(
        !commit.scene.primitives.is_empty(),
        "desktop native commit must produce painted primitives for Page 1"
    );
    assert!(
        commit.did_relayout,
        "initial desktop frame must perform layout"
    );
    let result = krui::run_headless::<MainPage, _>(&app, 12);
    assert_eq!(result, Ok(()));
}

#[cfg(feature = "desktop")]
#[test]
fn desktop_frame1_input_focuses_and_accepts_typing_immediately() {
    use krui::{
        FrameCommit, HostInputEvent, HostedApp, KeyInfo, Mods, NativeApp, NodeId, Size, Timestamp,
    };
    use krui_showcase::ShowcaseApp;
    use krui_showcase::ui::pages::main_page::MainPage;

    let app = ShowcaseApp::new();
    let mut native = NativeApp::<MainPage, ShowcaseApp, &ShowcaseApp>::builder(&app).build();
    native.resize(Size::new(1280.0, 800.0), 1.0);
    let mut commit = FrameCommit::default();
    native.commit(Timestamp::from_millis(0), &mut commit);

    let sem = native.semantics();
    let input_node = sem
        .nodes
        .iter()
        .find(|n| format!("{:?}", n.role) == "TextInput" && !n.is_disabled)
        .expect("Page 1 must expose an enabled TextInput on Frame 1");
    let target_ak_id = input_node.id;
    let target_node_id = NodeId::try_from(target_ak_id).expect("valid NodeId from a11y id");

    let focus_out = native.input(HostInputEvent::FocusNode(target_node_id));
    assert!(
        focus_out.handled || native.ime_output().show_keyboard,
        "Frame 1 FocusNode must focus TextInput without waiting for idle cold font scans"
    );
    assert!(
        native.ime_output().show_keyboard,
        "IME must activate immediately on Frame 1 TextInput focus"
    );
    // Real Windows WM_CHAR path before pressing [한/영] (no Ime::Enabled emitted yet).
    let key_a = native.input(HostInputEvent::Key {
        info: KeyInfo::Character {
            logical: "a".to_string(),
            text: Some("a".to_string()),
        },
        mods: Mods::NONE,
        repeat: false,
    });
    assert!(
        key_a.handled,
        "ASCII Key event must insert immediately without pressing [한/영]"
    );
    let key_space = native.input(HostInputEvent::Key {
        info: KeyInfo::Space,
        mods: Mods::NONE,
        repeat: false,
    });
    assert!(
        key_space.handled,
        "Space Key event must insert immediately without pressing [한/영]"
    );
    let typed = native.input(HostInputEvent::TextInput("KRui한글".to_string()));
    assert!(
        typed.handled,
        "TextInput must accept ASCII + Hangul immediately"
    );
    native.commit(Timestamp::from_millis(16), &mut commit);
    let sem_after = native.semantics();
    let updated = sem_after
        .nodes
        .iter()
        .find(|n| n.id == target_ak_id)
        .expect("TextInput must remain mounted");
    assert_eq!(updated.value.as_deref(), Some("a KRui한글"));
}

#[cfg(feature = "desktop")]
fn click_showcase_button(
    native: &mut krui::NativeApp<
        krui_showcase::ui::pages::main_page::MainPage,
        krui_showcase::ShowcaseApp,
        &krui_showcase::ShowcaseApp,
    >,
    label: &str,
) {
    use krui::{HostInputEvent, HostedApp, Mods, PointerButton, Timestamp};
    let sem = native.semantics();
    let btn = sem
        .nodes
        .iter()
        .find(|n| n.label.as_deref().is_some_and(|l| l.trim() == label))
        .unwrap_or_else(|| panic!("button `{label}` not found in semantics"));
    let (cx, cy) = (
        btn.bounds.x + btn.bounds.width * 0.5,
        btn.bounds.y + btn.bounds.height * 0.5,
    );
    drop(native.input(HostInputEvent::PointerButton {
        x: cx,
        y: cy,
        button: PointerButton::Primary,
        pressed: true,
        mods: Mods::NONE,
        now: Timestamp::from_millis(16),
    }));
    drop(native.input(HostInputEvent::PointerButton {
        x: cx,
        y: cy,
        button: PointerButton::Primary,
        pressed: false,
        mods: Mods::NONE,
        now: Timestamp::from_millis(32),
    }));
}

#[cfg(feature = "desktop")]
fn assert_wheel_scrolls_label(
    native: &mut krui::NativeApp<
        krui_showcase::ui::pages::main_page::MainPage,
        krui_showcase::ShowcaseApp,
        &krui_showcase::ShowcaseApp,
    >,
    commit: &mut krui::FrameCommit,
    needle: &str,
    ts_ms: u64,
    context: &str,
) {
    use krui::{HostInputEvent, HostedApp, Mods, Timestamp};
    let before = native
        .semantics()
        .nodes
        .iter()
        .find(|n| n.label.as_deref().is_some_and(|l| l.contains(needle)))
        .unwrap_or_else(|| panic!("node containing `{needle}` not found ({context})"))
        .bounds;
    let wheel = native.input(HostInputEvent::Wheel {
        x: 512.0,
        y: 400.0,
        dx: 0.0,
        dy: -240.0,
        mods: Mods::NONE,
    });
    assert!(
        wheel.handled,
        "{context} wheel scroll must be handled ({needle} bounds={before:?})"
    );
    native.commit(Timestamp::from_millis(ts_ms), commit);
    let after_y = native
        .semantics()
        .nodes
        .iter()
        .find(|n| n.label.as_deref().is_some_and(|l| l.contains(needle)))
        .unwrap_or_else(|| panic!("node containing `{needle}` not found after scroll ({context})"))
        .bounds
        .y;
    assert!(
        before.y - after_y > 50.0,
        "{context} must scroll content upward: before_y={}, after_y={after_y}",
        before.y
    );
}

#[cfg(feature = "desktop")]
#[test]
fn liquid_glass_page_and_common_liquid_glass_scroll_inside_main_page() {
    use krui::{ColdBudget, DrawPrimitive, FrameCommit, HostedApp, NativeApp, Size, Timestamp};
    use krui_showcase::ShowcaseApp;
    use krui_showcase::ui::pages::main_page::MainPage;

    let app = ShowcaseApp::new();
    let mut native = NativeApp::<MainPage, ShowcaseApp, &ShowcaseApp>::builder(&app).build();
    native.resize(Size::new(1024.0, 720.0), 1.0);
    let mut commit = FrameCommit::default();
    native.commit(Timestamp::from_millis(0), &mut commit);
    let _ = native.run_cold(ColdBudget::idle());
    native.commit(Timestamp::from_millis(16), &mut commit);
    assert!(
        commit
            .scene
            .primitives
            .iter()
            .any(|p| matches!(p, DrawPrimitive::CanvasBatch { .. })),
        "Page 1 must render pluggable SVG icons as CanvasBatch primitives"
    );

    click_showcase_button(&mut native, "4. Glassmorphism");
    native.commit(Timestamp::from_millis(48), &mut commit);
    assert!(
        native.semantics().nodes.iter().any(|n| {
            n.label
                .as_deref()
                .is_some_and(|l| l.contains("DEDICATED THEME PAGE"))
        }),
        "expected Page 4 Glassmorphism hero to mount"
    );
    assert_wheel_scrolls_label(&mut native, &mut commit, "Outline View", 64, "Page 4");

    click_showcase_button(&mut native, "1. Common");
    native.commit(Timestamp::from_millis(80), &mut commit);
    click_showcase_button(&mut native, "Glassmorphism");
    native.commit(Timestamp::from_millis(96), &mut commit);
    assert_wheel_scrolls_label(
        &mut native,
        &mut commit,
        "Common Showcase",
        112,
        "Common (Glassmorphism)",
    );
}

#[cfg(feature = "desktop")]
#[test]
fn desktop_six_page_50_cycle_navigation_has_zero_leak_growth() {
    use krui::{FrameCommit, HostedApp, NativeApp, Size, Timestamp};
    use krui_showcase::ShowcaseApp;
    use krui_showcase::ui::pages::main_page::MainPage;

    #[derive(Debug, PartialEq, Eq)]
    struct LeakSnapshot {
        nodes: usize,
        stylo_nodes: usize,
        sparse_entries: usize,
        live_signals: usize,
        live_effects: usize,
        live_scopes: usize,
        cached_text_layouts: usize,
    }

    fn take_snapshot(native: &NativeApp<MainPage, ShowcaseApp, &ShowcaseApp>) -> LeakSnapshot {
        let stats = native.core().enter_reactive(krui::debug_stats);
        let tree = native.core().tree();
        LeakSnapshot {
            nodes: tree.node_count(),
            stylo_nodes: tree.stylo_node_count(),
            sparse_entries: tree.sparse_component_entry_count(),
            live_signals: stats.live_signals,
            live_effects: stats.live_effects,
            live_scopes: stats.live_scopes,
            cached_text_layouts: tree.node_cached_text_layout_count(),
        }
    }

    let app = ShowcaseApp::new();
    let mut native = NativeApp::<MainPage, ShowcaseApp, &ShowcaseApp>::builder(&app).build();
    native.resize(Size::new(1280.0, 800.0), 1.0);
    let mut commit = FrameCommit::default();
    let mut ts_ms = 0_u64;
    native.commit(Timestamp::from_millis(ts_ms), &mut commit);

    let mut snap_10: Option<LeakSnapshot> = None;
    for cycle in 1..=50_usize {
        for (tab, action) in [
            ("1. Common", Some("Tailwind CSS")),
            ("2. Material 3 Expressive", Some("Trigger Snackbar")),
            ("3. Tailwind CSS", Some("Refresh Rows")),
            ("4. Glassmorphism", None),
            (
                "5. Charts",
                Some(if cycle % 2 == 0 {
                    "Grouped Bar"
                } else {
                    "OHLC + BB + Vol"
                }),
            ),
            (
                "6. 3D Viewer",
                Some(if cycle % 2 == 0 { "Street" } else { "Aerial" }),
            ),
            ("1. Common", None),
        ] {
            ts_ms += 16;
            click_showcase_button(&mut native, tab);
            native.commit(Timestamp::from_millis(ts_ms), &mut commit);
            if let Some(btn) = action {
                ts_ms += 16;
                click_showcase_button(&mut native, btn);
                native.commit(Timestamp::from_millis(ts_ms), &mut commit);
            }
        }
        if cycle == 10 {
            native.trim_idle_memory();
            snap_10 = Some(take_snapshot(&native));
        }
    }
    native.trim_idle_memory();
    let snap_10 = snap_10.expect("cycle 10 snapshot must be recorded");
    let snap_50 = take_snapshot(&native);
    assert_eq!(
        snap_50.nodes, snap_10.nodes,
        "node_count leaked: {snap_10:?} -> {snap_50:?}"
    );
    assert_eq!(
        snap_50.stylo_nodes, snap_10.stylo_nodes,
        "stylo_node_count leaked: {snap_10:?} -> {snap_50:?}"
    );
    assert_eq!(
        snap_50.sparse_entries, snap_10.sparse_entries,
        "sparse_component_entry_count leaked: {snap_10:?} -> {snap_50:?}"
    );
    assert_eq!(
        snap_50.live_signals, snap_10.live_signals,
        "live_signals leaked: {snap_10:?} -> {snap_50:?}"
    );
    assert_eq!(
        snap_50.live_effects, snap_10.live_effects,
        "live_effects leaked: {snap_10:?} -> {snap_50:?}"
    );
    assert_eq!(
        snap_50.live_scopes, snap_10.live_scopes,
        "live_scopes leaked: {snap_10:?} -> {snap_50:?}"
    );
    assert!(
        snap_50.cached_text_layouts <= 1_024,
        "cached_text_layouts exceeded desktop budget: {}",
        snap_50.cached_text_layouts
    );
    assert!(
        native.core().tree().take_style_diagnostics().is_empty(),
        "style diagnostics accumulated across 50 cycles"
    );
}

#[cfg(feature = "desktop")]
#[test]
fn headless_session_renders_nonzero_rgba_pixels() {
    use krui::{HeadlessSession, RenderBackendPreference, RendererRuntimeConfig};
    use krui_showcase::ShowcaseApp;
    use krui_showcase::ui::pages::main_page::MainPage;

    let app = ShowcaseApp::new();
    let cfg = RendererRuntimeConfig {
        backend_preference: RenderBackendPreference::ForceTinySkia,
        ..RendererRuntimeConfig::default()
    };
    let mut session =
        HeadlessSession::<MainPage, ShowcaseApp>::new(&app, 640, 400, cfg).expect("headless init");
    session.step_frame(0.0);
    session.step_frame(0.016);
    let rgba = session.framebuffer_rgba().expect("rendered framebuffer");
    assert_eq!(rgba.len(), 640 * 400 * 4);
    assert!(
        rgba.iter().any(|&b| b != 0),
        "headless framebuffer must contain painted non-zero pixels"
    );
}

#[cfg(feature = "desktop")]
#[test]
fn tri_state_checkbox_cycles_all_three_states() {
    use krui::{FrameCommit, HostedApp, NativeApp, Size, Timestamp};
    use krui_showcase::ShowcaseApp;
    use krui_showcase::ui::pages::main_page::MainPage;

    let app = ShowcaseApp::new();
    let mut native = NativeApp::<MainPage, ShowcaseApp, &ShowcaseApp>::builder(&app).build();
    native.resize(Size::new(1280.0, 900.0), 1.0);
    let mut commit = FrameCommit::default();
    native.commit(Timestamp::from_millis(0), &mut commit);

    let tri_state = |n: &mut NativeApp<MainPage, ShowcaseApp, &ShowcaseApp>| {
        let sem = n.semantics();
        let node = sem.nodes.iter().find(|node| {
            node.label
                .as_deref()
                .is_some_and(|l| l.trim() == "Tri-state")
        })?;
        let nid = krui::NodeId::try_from(node.id).ok()?;
        let classes = n.core().tree().inspect_node(nid)?.classes;
        Some((
            classes.iter().any(|c| c == "is-checked"),
            classes.iter().any(|c| c == "is-indeterminate"),
        ))
    };

    // Initial: indeterminate (false, true) -> click 1: unchecked (false, false)
    // -> click 2: checked (true, false) -> click 3: indeterminate (false, true).
    let before = tri_state(&mut native);
    click_showcase_button(&mut native, "Tri-state");
    native.commit(Timestamp::from_millis(32), &mut commit);
    let after1 = tri_state(&mut native);
    click_showcase_button(&mut native, "Tri-state");
    native.commit(Timestamp::from_millis(64), &mut commit);
    let after2 = tri_state(&mut native);
    click_showcase_button(&mut native, "Tri-state");
    native.commit(Timestamp::from_millis(96), &mut commit);
    let after3 = tri_state(&mut native);
    assert_eq!(before, Some((false, true)));
    assert_eq!(after1, Some((false, false)));
    assert_eq!(after2, Some((true, false)));
    assert_eq!(after3, Some((false, true)));
}
