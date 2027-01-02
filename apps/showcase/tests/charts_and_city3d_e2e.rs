#![cfg(feature = "desktop")]
//! End-to-end desktop tests for unified Page 5 (2D/Pivot/3D Charts), theme sync, and Page 6 City Viewer.

use krui::controls::themes::BuiltInTheme;
use krui::{
    ColorScheme, DrawPrimitive, FrameCommit, HostInputEvent, HostedApp, LayoutRect, Mods,
    NativeApp, PointerButton, Size, Timestamp,
};
use krui_showcase::ui::pages::main_page::MainPage;
use krui_showcase::{ShowcaseApp, chart_bridge};

type ShowcaseNativeApp<'a> = NativeApp<MainPage, ShowcaseApp, &'a ShowcaseApp>;

fn click_showcase_button(native: &mut ShowcaseNativeApp<'_>, label: &str) {
    let bounds = {
        let sem = native.semantics();
        sem.nodes
            .iter()
            .find(|n| n.label.as_deref().is_some_and(|l| l.trim() == label))
            .map(|n| n.bounds)
    };
    assert!(bounds.is_some(), "button `{label}` not found in semantics");
    let Some(bounds) = bounds else {
        return;
    };
    let (cx, cy) = (
        bounds.x + bounds.width * 0.5,
        bounds.y + bounds.height * 0.5,
    );
    click_at(native, cx, cy, 16);
}

fn find_button_bounds(native: &mut ShowcaseNativeApp<'_>, label: &str) -> Option<LayoutRect> {
    native
        .semantics()
        .nodes
        .iter()
        .find(|n| {
            format!("{:?}", n.role) == "Button"
                && n.label.as_deref().is_some_and(|l| l.trim() == label)
        })
        .map(|n| n.bounds)
}

fn find_canvas_stages(commit: &FrameCommit, min_height: f32) -> Vec<LayoutRect> {
    let mut stages: Vec<LayoutRect> = Vec::new();
    for prim in &commit.scene.primitives {
        let maybe_rect = match prim {
            DrawPrimitive::CanvasBatch {
                viewport,
                transform,
                ..
            } => Some(LayoutRect {
                x: viewport.x + transform.tx,
                y: viewport.y + transform.ty,
                width: viewport.width,
                height: viewport.height,
            }),
            DrawPrimitive::Image {
                rect, transform, ..
            } => Some(LayoutRect {
                x: rect.x + transform.tx,
                y: rect.y + transform.ty,
                width: rect.width,
                height: rect.height,
            }),
            _ => None,
        };
        if let Some(rect) = maybe_rect
            && rect.width >= 400.0
            && rect.height >= min_height
        {
            let dup = stages.iter().any(|s| {
                (s.x - rect.x).abs() < 2.0
                    && (s.y - rect.y).abs() < 2.0
                    && (s.width - rect.width).abs() < 2.0
                    && (s.height - rect.height).abs() < 2.0
            });
            if !dup {
                stages.push(rect);
            }
        }
    }
    stages.sort_by(|a, b| a.y.total_cmp(&b.y));
    stages
}

fn move_pointer(native: &mut ShowcaseNativeApp<'_>, x: f32, y: f32) {
    drop(native.input(HostInputEvent::PointerMove {
        x,
        y,
        mods: Mods::NONE,
    }));
}

fn click_at(native: &mut ShowcaseNativeApp<'_>, x: f32, y: f32, ts_ms: u64) {
    drop(native.input(HostInputEvent::PointerButton {
        x,
        y,
        button: PointerButton::Primary,
        pressed: true,
        mods: Mods::NONE,
        now: Timestamp::from_millis(ts_ms),
    }));
    drop(native.input(HostInputEvent::PointerButton {
        x,
        y,
        button: PointerButton::Primary,
        pressed: false,
        mods: Mods::NONE,
        now: Timestamp::from_millis(ts_ms + 8),
    }));
}

fn drag_pointer(native: &mut ShowcaseNativeApp<'_>, from: (f32, f32), to: (f32, f32), ts_ms: u64) {
    drop(native.input(HostInputEvent::PointerButton {
        x: from.0,
        y: from.1,
        button: PointerButton::Primary,
        pressed: true,
        mods: Mods::NONE,
        now: Timestamp::from_millis(ts_ms),
    }));
    drop(native.input(HostInputEvent::PointerMove {
        x: to.0,
        y: to.1,
        mods: Mods::NONE,
    }));
    drop(native.input(HostInputEvent::PointerButton {
        x: to.0,
        y: to.1,
        button: PointerButton::Primary,
        pressed: false,
        mods: Mods::NONE,
        now: Timestamp::from_millis(ts_ms + 16),
    }));
}

fn scroll_page_down(
    native: &mut ShowcaseNativeApp<'_>,
    commit: &mut FrameCommit,
    dy: f32,
    ts_ms: u64,
) {
    // Dispatch in the outer scroll gutter so `.ch-stage`'s `@wheel.prevent` does not capture it.
    drop(native.input(HostInputEvent::Wheel {
        x: 12.0,
        y: 420.0,
        dx: 0.0,
        dy,
        mods: Mods::NONE,
    }));
    native.commit(Timestamp::from_millis(ts_ms), commit);
}

fn count_label_occurrences(native: &mut ShowcaseNativeApp<'_>, label: &str) -> usize {
    native
        .semantics()
        .nodes
        .iter()
        .filter(|n| n.label.as_deref().is_some_and(|l| l.trim() == label))
        .count()
}

fn has_ohlc_tooltip_day(native: &mut ShowcaseNativeApp<'_>) -> bool {
    native.semantics().nodes.iter().any(|n| {
        n.label.as_deref().is_some_and(|l| {
            let t = l.trim();
            t.len() == 4 && t.starts_with('D') && t[1..].bytes().all(|b| b.is_ascii_digit())
        })
    })
}

fn find_readout_containing(native: &mut ShowcaseNativeApp<'_>, needle: &str) -> Option<String> {
    native
        .semantics()
        .nodes
        .iter()
        .filter_map(|n| n.label.as_deref())
        .find(|l| l.contains(needle))
        .map(str::to_string)
}

fn run_page5_hover_and_bar_clicks(scale: f32) -> usize {
    let app = ShowcaseApp::new();
    let mut native = NativeApp::<MainPage, ShowcaseApp, &ShowcaseApp>::builder(&app).build();
    native.resize(Size::new(1280.0 * scale, 800.0 * scale), scale);
    let mut commit = FrameCommit::default();
    let mut ts = 0_u64;
    native.commit(Timestamp::from_millis(ts), &mut commit);

    click_showcase_button(&mut native, "5. Charts");
    ts += 24;
    native.commit(Timestamp::from_millis(ts), &mut commit);

    let stages = find_canvas_stages(&commit, 300.0);
    assert!(
        !stages.is_empty(),
        "Page 5 must emit 2D chart stage at scale={scale}"
    );
    let ohlc_stage = stages[0];
    move_pointer(
        &mut native,
        ohlc_stage.x + ohlc_stage.width * 0.5,
        ohlc_stage.y + ohlc_stage.height * 0.4,
    );
    ts += 24;
    native.commit(Timestamp::from_millis(ts), &mut commit);
    assert!(
        has_ohlc_tooltip_day(&mut native),
        "OHLC hover must show floating DOM tooltip day label (scale={scale})"
    );
    assert!(
        count_label_occurrences(&mut native, "OHLC") >= 2,
        "OHLC tooltip must render row alongside legend chip (scale={scale})"
    );

    // Moving pointer off the stage to the top toolbar must dismiss the tooltip.
    move_pointer(&mut native, 200.0, 20.0);
    ts += 24;
    native.commit(Timestamp::from_millis(ts), &mut commit);
    assert!(
        !has_ohlc_tooltip_day(&mut native),
        "OHLC tooltip must hide when pointer leaves stage (scale={scale})"
    );

    // Grouped Bar: stage Y must not shift across clicks, and distinct bar clicks select distinct series.
    click_showcase_button(&mut native, "Grouped Bar");
    ts += 24;
    native.commit(Timestamp::from_millis(ts), &mut commit);
    let bar_stage_before = find_canvas_stages(&commit, 300.0)[0];
    let mut seen_series: Vec<&'static str> = Vec::new();
    for step in 0..48_u32 {
        let frac = 0.14 + (step as f32) * 0.014;
        let px = bar_stage_before.x + bar_stage_before.width * frac;
        let py = bar_stage_before.y + bar_stage_before.height * 0.80;
        move_pointer(&mut native, px, py);
        click_at(&mut native, px, py, ts + 8);
        ts += 24;
        native.commit(Timestamp::from_millis(ts), &mut commit);
        let bar_stage_now = find_canvas_stages(&commit, 300.0)[0];
        assert!(
            (bar_stage_now.y - bar_stage_before.y).abs() < 0.5,
            "Grouped Bar stage Y shifted: before={}, now={} (scale={scale})",
            bar_stage_before.y,
            bar_stage_now.y
        );
        for name in ["Desktop", "Cloud", "Mobile"] {
            if !seen_series.contains(&name)
                && native
                    .semantics()
                    .nodes
                    .iter()
                    .any(|n| n.label.as_deref().is_some_and(|l| l.contains(name)))
            {
                seen_series.push(name);
            }
        }
        if seen_series.len() >= 2 {
            break;
        }
    }
    assert!(
        seen_series.len() >= 2,
        "clicking distinct grouped bars must hit >=2 distinct series, got {seen_series:?} (scale={scale})"
    );

    // Scroll down to Pivot section, switch to Stacked, hover and click.
    scroll_page_down(&mut native, &mut commit, -420.0, ts + 24);
    ts += 48;
    click_showcase_button(&mut native, "Stacked");
    ts += 24;
    native.commit(Timestamp::from_millis(ts), &mut commit);
    if let Some(stacked_btn) = find_button_bounds(&mut native, "Stacked") {
        let pivot_y = (stacked_btn.y + 180.0).min(740.0);
        move_pointer(&mut native, 520.0, pivot_y);
        click_at(&mut native, 520.0, pivot_y, ts + 16);
        ts += 32;
        native.commit(Timestamp::from_millis(ts), &mut commit);
    }

    let count = exercise_page5_3d_card(&mut native, &mut commit, ts, scale);
    assert!(
        native.core().tree().take_style_diagnostics().is_empty(),
        "Page 5 must not emit style diagnostics (scale={scale})"
    );
    count
}

fn exercise_page5_3d_card(
    native: &mut ShowcaseNativeApp<'_>,
    commit: &mut FrameCommit,
    mut ts: u64,
    scale: f32,
) -> usize {
    // Scroll down until Card 3's 3D toolbar and stage are well inside the 800px viewport.
    for _ in 0..4 {
        let needs_scroll = find_button_bounds(native, "Top-Down").is_some_and(|b| b.y > 260.0);
        if !needs_scroll {
            break;
        }
        scroll_page_down(native, commit, -360.0, ts + 24);
        ts += 48;
    }
    click_showcase_button(native, "3D Bars 6x6");
    ts += 24;
    native.commit(Timestamp::from_millis(ts), commit);
    click_showcase_button(native, "3D Scatter 120");
    ts += 24;
    native.commit(Timestamp::from_millis(ts), commit);
    click_showcase_button(native, "Top-Down");
    ts += 24;
    native.commit(Timestamp::from_millis(ts), commit);
    let cam_before =
        find_readout_containing(native, "Yaw").or_else(|| find_readout_containing(native, "°"));
    let stage3d = find_canvas_stages(commit, 410.0);
    assert!(
        !stage3d.is_empty(),
        "Page 5 3D chart stage must be mounted and visible (scale={scale})"
    );
    let st3 = stage3d[0];
    let sx = st3.x + st3.width * 0.5;
    let sy = (st3.y + st3.height * 0.45).clamp(120.0, 720.0);
    drag_pointer(native, (sx, sy), (sx + 120.0, sy - 60.0), ts + 8);
    ts += 32;
    native.commit(Timestamp::from_millis(ts), commit);
    let cam_after =
        find_readout_containing(native, "Yaw").or_else(|| find_readout_containing(native, "°"));
    assert_ne!(
        cam_before, cam_after,
        "dragging Page 5 3D chart must update camera status (scale={scale})"
    );
    1
}

#[test]
fn desktop_page5_unified_hover_tooltip_and_accurate_bar_clicks() {
    let checked = run_page5_hover_and_bar_clicks(1.0) + run_page5_hover_and_bar_clicks(1.5);
    assert_eq!(checked, 2);
}

#[test]
fn desktop_main_theme_syncs_across_pages_1_5_6_and_isolates_2_3_4() {
    let app = ShowcaseApp::new();
    let mut native = NativeApp::<MainPage, ShowcaseApp, &ShowcaseApp>::builder(&app).build();
    native.resize(Size::new(1280.0, 800.0), 1.0);
    let mut commit = FrameCommit::default();
    let mut ts = 0_u64;
    native.commit(Timestamp::from_millis(ts), &mut commit);

    click_showcase_button(&mut native, "Tailwind CSS");
    ts += 24;
    native.commit(Timestamp::from_millis(ts), &mut commit);
    assert_eq!(chart_bridge::current_theme(), BuiltInTheme::TailwindCss);

    click_showcase_button(&mut native, "5. Charts");
    ts += 24;
    native.commit(Timestamp::from_millis(ts), &mut commit);
    assert_eq!(chart_bridge::current_theme(), BuiltInTheme::TailwindCss);

    click_showcase_button(&mut native, "Glassmorphism");
    click_showcase_button(&mut native, "Dark");
    ts += 24;
    native.commit(Timestamp::from_millis(ts), &mut commit);
    assert_eq!(chart_bridge::current_theme(), BuiltInTheme::LiquidGlass);
    assert_eq!(chart_bridge::current_scheme(), ColorScheme::Dark);

    click_showcase_button(&mut native, "6. 3D Viewer");
    ts += 24;
    native.commit(Timestamp::from_millis(ts), &mut commit);
    assert_eq!(chart_bridge::current_theme(), BuiltInTheme::LiquidGlass);
    assert_eq!(chart_bridge::current_scheme(), ColorScheme::Dark);

    // Pages 2, 3, and 4 must stay strictly isolated with zero exact-label theme switcher pills.
    for tab in [
        "2. Material 3 Expressive",
        "3. Tailwind CSS",
        "4. Glassmorphism",
    ] {
        click_showcase_button(&mut native, tab);
        ts += 24;
        native.commit(Timestamp::from_millis(ts), &mut commit);
        for switcher in ["Material 3 Expressive", "Tailwind CSS", "Glassmorphism"] {
            assert_eq!(
                find_button_bounds(&mut native, switcher),
                None,
                "dedicated page `{tab}` must not expose theme switcher `{switcher}`"
            );
        }
    }

    // Returning to Page 1 must preserve Liquid Glass set on Page 5.
    click_showcase_button(&mut native, "1. Common");
    ts += 24;
    native.commit(Timestamp::from_millis(ts), &mut commit);
    assert_eq!(chart_bridge::current_theme(), BuiltInTheme::LiquidGlass);
    assert!(native.core().tree().take_style_diagnostics().is_empty());
}

#[test]
fn desktop_page6_external_city_viewer_loads_and_orbits() {
    let app = ShowcaseApp::new();
    let mut native = NativeApp::<MainPage, ShowcaseApp, &ShowcaseApp>::builder(&app).build();
    native.resize(Size::new(1280.0, 800.0), 1.0);
    let mut commit = FrameCommit::default();
    native.commit(Timestamp::from_millis(0), &mut commit);

    click_showcase_button(&mut native, "6. 3D Viewer");
    native.commit(Timestamp::from_millis(24), &mut commit);
    assert!(
        commit.scene.primitives.iter().any(|p| matches!(
            p,
            DrawPrimitive::Image { .. } | DrawPrimitive::CanvasBatch { .. }
        )),
        "Page 6 City Viewer must emit CPU fallback Image/CanvasBatch primitives in headless mode"
    );
    let initial_meta =
        find_readout_containing(&mut native, "lowpoly_city.glb").expect("lowpoly_city.glb meta");
    assert!(
        initial_meta.contains("tris"),
        "expected triangle count in city meta: {initial_meta}"
    );

    click_showcase_button(&mut native, "Park Block");
    native.commit(Timestamp::from_millis(48), &mut commit);
    assert!(
        find_readout_containing(&mut native, "parque.glb").is_some(),
        "Park Block preset must load parque.glb from disk"
    );

    click_showcase_button(&mut native, "City District");
    native.commit(Timestamp::from_millis(72), &mut commit);
    assert!(
        find_readout_containing(&mut native, "lowpoly_city.glb").is_some(),
        "City District preset must reload lowpoly_city.glb from disk"
    );

    click_showcase_button(&mut native, "Street");
    native.commit(Timestamp::from_millis(96), &mut commit);
    let cam_street = find_readout_containing(&mut native, "Yaw").expect("Street camera readout");
    click_showcase_button(&mut native, "Top-Down");
    native.commit(Timestamp::from_millis(120), &mut commit);
    let cam_top = find_readout_containing(&mut native, "Yaw").expect("Top-Down camera readout");
    assert_ne!(cam_street, cam_top, "Top-Down preset must change camera");

    let stages = find_canvas_stages(&commit, 400.0);
    assert!(!stages.is_empty(), "Page 6 city stage must be mounted");
    let st = stages[0];
    drag_pointer(
        &mut native,
        (st.x + st.width * 0.5, st.y + st.height * 0.5),
        (st.x + st.width * 0.5 + 90.0, st.y + st.height * 0.5 - 40.0),
        144,
    );
    native.commit(Timestamp::from_millis(168), &mut commit);
    let cam_drag = find_readout_containing(&mut native, "Yaw").expect("Dragged camera readout");
    assert_ne!(cam_top, cam_drag, "dragging city stage must orbit camera");
    assert!(
        native.core().tree().take_style_diagnostics().is_empty(),
        "Page 6 must not emit style diagnostics"
    );
}
