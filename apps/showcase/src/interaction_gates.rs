//! `component_gallery` 모든 M3 카테고리·대화형 위젯 실입력 회귀 검증 게이트.

use super::state::app_state::{ChartDemoTab, ComponentCategory, ShowcasePage};
use super::state::enums::{
    ActiveOverlay, Chart3dModeKind, DensityMode, DrawerSection, NavTabKind, ShowcaseCardKind,
};
use super::state::ShowcaseState;
use krui::*;

fn find_id(session: &EngineSession, id: &str) -> NodeId {
    session
        .tree
        .find_by_id(id)
        .unwrap_or_else(|| panic!("missing element `#{id}`"))
}

fn rect_of(session: &EngineSession, id: &str) -> LayoutRect {
    let nid = find_id(session, id);
    session
        .tree
        .node_layout(nid)
        .unwrap_or_else(|| panic!("missing layout for `#{id}`"))
}

fn switch_category(session: &mut EngineSession, state: &ShowcaseState, cat: ComponentCategory) {
    let vp_id = find_id(session, "m3-doc-viewport");
    let _ = session.tree.set_scroll_offsets(vp_id, 0.0, 0.0);
    state.nav.select_category(cat);
    let _ = session.step_frame(1.0 / 120.0);
}

fn switch_page(session: &mut EngineSession, state: &ShowcaseState, page: ShowcasePage) {
    let vp_id = find_id(session, "m3-doc-viewport");
    let _ = session.tree.set_scroll_offsets(vp_id, 0.0, 0.0);
    state.nav.select_page(page);
    let _ = session.step_frame(1.0 / 120.0);
}

fn screen_point_for(session: &mut EngineSession, id: &str, fx: f32, fy: f32) -> (f32, f32) {
    let vp_id = find_id(session, "m3-doc-viewport");
    let vp = session.tree.node_layout(vp_id).expect("viewport layout");
    let mut r = rect_of(session, id);
    let screen_y = r.y + r.height * fy;
    if screen_y < vp.y + 8.0 || screen_y > vp.y + vp.height - 8.0 {
        let cur_scroll = session.tree.scroll_offset_y(vp_id).unwrap_or(0.0);
        let desired = (screen_y + cur_scroll - (vp.y + vp.height * 0.5)).max(0.0);
        let _ = session.tree.set_scroll_offsets(vp_id, 0.0, desired);
        let _ = session.step_frame(1.0 / 120.0);
        r = rect_of(session, id);
    }
    (r.x + r.width * fx, r.y + r.height * fy)
}

fn click_id(session: &mut EngineSession, id: &str) {
    let (x, y) = screen_point_for(session, id, 0.5, 0.5);
    click_xy(session, x, y, id);
}

fn settle_overlay(session: &mut EngineSession) {
    let _ = session.step_frame(0.45);
}

fn click_xy(session: &mut EngineSession, x: f32, y: f32, label: &str) {
    assert!(
        session.tree.dispatch_pointer_down(x, y),
        "pointer down failed on `{label}` at ({x:.1}, {y:.1})"
    );
    assert!(
        session.tree.dispatch_pointer_up_at(x, y),
        "pointer up failed on `{label}` at ({x:.1}, {y:.1})"
    );
    let _ = session.step_frame(1.0 / 120.0);
}

fn verify_actions_panel(session: &mut EngineSession, state: &ShowcaseState) {
    switch_category(session, state, ComponentCategory::Actions);
    click_id(session, "micl-seg-week");
    assert_eq!(
        state.components.actions.density.get_untracked(),
        DensityMode::Compact
    );
    click_id(session, "fab-menu-trigger");
    assert!(state.components.actions.fab_menu_open.get_untracked());
    assert!(state.dismiss_top_overlay() && !state.components.actions.fab_menu_open.get_untracked());
}

fn verify_containment_and_overlays(session: &mut EngineSession, state: &ShowcaseState) {
    switch_category(session, state, ComponentCategory::Containment);
    let (cx, cy) = screen_point_for(session, "demo-card-filled", 0.5, 0.8);
    click_xy(session, cx, cy, "demo-card-filled");
    assert_eq!(
        state.components.contain.selected_card.get_untracked(),
        ShowcaseCardKind::Filled
    );
    click_id(session, "micl-card-checkbox");
    assert!(state.components.contain.micl_card_checked.get_untracked());

    let sum_before = rect_of(session, "micl-details-demo");
    click_id(session, "micl-summary-demo");
    let closed_r = rect_of(session, "micl-details-demo");
    assert!(
        closed_r.height < sum_before.height - 8.0,
        "<details> height must shrink when closed ({} vs {})",
        closed_r.height,
        sum_before.height
    );
    click_id(session, "micl-summary-demo");
    let reopened_r = rect_of(session, "micl-details-demo");
    assert!(
        (reopened_r.height - sum_before.height).abs() < 1.0,
        "<details> height must restore when reopened ({} vs {})",
        reopened_r.height,
        sum_before.height
    );

    verify_modal_dialog_overlay(session, state);
}

fn verify_modal_dialog_overlay(session: &mut EngineSession, state: &ShowcaseState) {
    let rel_open = session.tree.relayout_passes();
    click_id(session, "open-dialog-btn");
    assert_eq!(
        state.overlays.active.get_untracked(),
        ActiveOverlay::SyncDialog
    );
    assert_eq!(session.tree.relayout_passes() - rel_open, 0);
    assert!(session.tree.active_transition_count() > 0);
    settle_overlay(session);
    let (dx, dy) = screen_point_for(session, "sync-dialog", 0.15, 0.2);
    let _ = session.tree.dispatch_pointer_down(dx, dy);
    let _ = session.tree.dispatch_pointer_up_at(dx, dy);
    let _ = session.step_frame(1.0 / 120.0);
    assert_eq!(
        state.overlays.active.get_untracked(),
        ActiveOverlay::SyncDialog,
        "dialog body must shield"
    );
    let rel_close = session.tree.relayout_passes();
    let (bx, by) = screen_point_for(session, "scrim-dialog-backdrop", 0.05, 0.05);
    click_xy(session, bx, by, "scrim-dialog-backdrop");
    assert_eq!(
        state.overlays.active.get_untracked(),
        ActiveOverlay::None,
        "scrim backdrop dismiss"
    );
    assert_eq!(session.tree.relayout_passes() - rel_close, 0);
    settle_overlay(session);
}

fn verify_communication_panel(session: &mut EngineSession, state: &ShowcaseState) {
    switch_category(session, state, ComponentCategory::Communication);
    let p_rect = rect_of(session, "micl-native-progress");
    let (scene_before, _) = session.tree.build_paint_scene(1280, 840);
    let no_prog_text = !scene_before.primitives.iter().any(|p| {
        matches!(
            p,
            DrawPrimitive::TextGlyphs {
                origin_x,
                origin_y,
                glyphs,
                ..
            } if !glyphs.is_empty()
                && *origin_x >= p_rect.x - 1.0
                && *origin_x <= p_rect.x + p_rect.width + 1.0
                && *origin_y >= p_rect.y - 1.0
                && *origin_y <= p_rect.y + p_rect.height + 1.0
        )
    });
    assert!(no_prog_text, "<progress> must not render literal text");
    click_id(session, "progress-inc-btn");
    assert!((state.components.comm.progress_px.get_untracked() - 160.0).abs() < 0.01);

    click_id(session, "reopen-snackbar-btn");
    assert!(state.components.comm.snackbar.open.get_untracked());
    click_id(session, "snackbar-action-btn");
    assert_eq!(
        state.components.comm.snackbar.action_count.get_untracked(),
        1
    );
    assert!(!state.components.comm.snackbar.open.get_untracked());
}

fn verify_selection_and_text_inputs(session: &mut EngineSession, state: &ShowcaseState) {
    switch_category(session, state, ComponentCategory::Selection);
    click_id(session, "radio-plan-free-input");
    assert!(
        state.components.selection.plan_free.get_untracked()
            && !state.components.selection.plan_pro.get_untracked()
    );

    click_id(session, "select-region-control");
    let _ = session.tree.build_paint_scene(1280, 840);
    assert!(session.tree.active_select_popup().is_some());
    let pop_r = session
        .tree
        .active_select_popup_rect()
        .expect("select-region popup rect");
    assert!(
        session
            .tree
            .dispatch_click(pop_r.x + pop_r.width * 0.5, pop_r.y + pop_r.height * 0.5),
        "select-opt-jp click failed"
    );
    let _ = session.step_frame(1.0 / 120.0);
    assert_eq!(
        state.components.selection.select_region.get_untracked(),
        "jp"
    );

    let (sx0, sy0) = screen_point_for(session, "slider-master-vol-input", 0.1, 0.5);
    let (sx1, sy1) = screen_point_for(session, "slider-master-vol-input", 0.9, 0.5);
    assert!(session.tree.dispatch_pointer_down(sx0, sy0));
    let _ = session.tree.dispatch_pointer_drag(sx1, sy1);
    let _ = session.tree.dispatch_pointer_up();
    let _ = session.step_frame(1.0 / 120.0);
    assert!(state.components.selection.slider_pct.get_untracked() >= 85);

    click_id(session, "switch-dark-thumb");
    assert!(!state.components.selection.switch_dark.get_untracked());

    switch_category(session, state, ComponentCategory::TextInputs);
    state.nav.apply_search("Carousel");
    let _ = session.step_frame(1.0 / 120.0);
    let rows = state.nav.search_results.get_untracked();
    assert_eq!(rows.len(), 1);
    state.pick_search_category(rows[0].category_kind);
    let _ = session.step_frame(1.0 / 120.0);
    assert_eq!(
        state.nav.category.get_untracked(),
        ComponentCategory::Containment
    );
}

fn verify_navigation_drawer_and_clipboard(session: &mut EngineSession, state: &ShowcaseState) {
    switch_category(session, state, ComponentCategory::Navigation);
    click_id(session, "appbar-hamburger-btn");
    assert!(state.components.nav.nav_menu_open.get_untracked());
    assert!(session.tree.find_by_id("appbar-popup-menu").is_some());
    click_id(session, "appbar-menu-item-1");
    assert_eq!(
        state.components.nav.nav_menu_label.get_untracked(),
        "확장 레이아웃"
    );
    assert!(!state.components.nav.nav_menu_open.get_untracked());

    click_id(session, "nav-tab-1");
    assert_eq!(
        state.components.nav.active_tab.get_untracked(),
        NavTabKind::TokenMap
    );
    assert!(session.tree.find_by_id("nav-tab-panel-1").is_some());

    let d0_bg = session
        .tree
        .node_effective_paint(find_id(session, "nav-drawer-item-0"))
        .expect("drawer item 0 paint")
        .background_color;
    let d1_bg = session
        .tree
        .node_effective_paint(find_id(session, "nav-drawer-item-1"))
        .expect("drawer item 1 paint")
        .background_color;
    assert!(
        d0_bg.a > 0 && d1_bg.a == 0,
        "drawer active pill must differ from unselected"
    );

    click_id(session, "nav-drawer-item-1");
    let _ = session.step_frame(0.25);
    assert_eq!(
        state.components.nav.drawer_section.get_untracked(),
        DrawerSection::ComponentPack
    );
    assert!(session.tree.find_by_id("nav-drawer-detail-1").is_some());
    let d0_after = session
        .tree
        .node_effective_paint(find_id(session, "nav-drawer-item-0"))
        .expect("drawer item 0 paint after")
        .background_color;
    let d1_after = session
        .tree
        .node_effective_paint(find_id(session, "nav-drawer-item-1"))
        .expect("drawer item 1 paint after")
        .background_color;
    assert!(
        d0_after.a == 0 && d1_after.a > 0,
        "drawer selection highlight must move to clicked item"
    );

    verify_modal_drawer_and_clipboard(session, state);
}

fn verify_modal_drawer_and_clipboard(session: &mut EngineSession, state: &ShowcaseState) {
    let rel_drawer = session.tree.relayout_passes();
    click_id(session, "open-modal-drawer-btn");
    assert_eq!(
        state.overlays.active.get_untracked(),
        ActiveOverlay::ModalDrawer
    );
    assert_eq!(session.tree.relayout_passes() - rel_drawer, 0);
    assert!(session.tree.active_transition_count() > 0);
    settle_overlay(session);
    click_id(session, "modal-nav-drawer-item-2");
    assert_eq!(
        state.components.nav.drawer_section.get_untracked(),
        DrawerSection::ThemeConfig
    );
    assert_eq!(state.overlays.active.get_untracked(), ActiveOverlay::None);
    settle_overlay(session);

    click_id(session, "open-modal-drawer-btn");
    assert_eq!(
        state.overlays.active.get_untracked(),
        ActiveOverlay::ModalDrawer
    );
    settle_overlay(session);
    let (mx, my) = screen_point_for(session, "scrim-modal-drawer-backdrop", 0.85, 0.5);
    click_xy(session, mx, my, "scrim-modal-drawer-backdrop");
    assert_eq!(state.overlays.active.get_untracked(), ActiveOverlay::None);
    settle_overlay(session);

    switch_category(session, state, ComponentCategory::Containment);
    let prev_clip = get_clipboard_text();
    let rel_sheet = session.tree.relayout_passes();
    click_id(session, "open-bottom-sheet-btn");
    assert_eq!(
        state.overlays.active.get_untracked(),
        ActiveOverlay::BottomSheet
    );
    assert_eq!(session.tree.relayout_passes() - rel_sheet, 0);
    assert!(session.tree.active_transition_count() > 0);
    settle_overlay(session);
    click_id(session, "copy-theme-tokens-btn");
    assert_eq!(state.overlays.active.get_untracked(), ActiveOverlay::None);
    settle_overlay(session);
    assert!(get_clipboard_text().contains("\"data_theme\""));
    assert!(get_clipboard_text().contains("\"data_color\""));
    if !prev_clip.is_empty() {
        set_clipboard_text(&prev_clip);
    }
}

fn verify_3d_viewport_page(session: &mut EngineSession, state: &ShowcaseState) {
    switch_page(session, state, ShowcasePage::Viewport3d);
    assert!(session.tree.find_by_id("dev-3d-viewport-slot").is_some());
    click_id(session, "vp3d-mode-bevy");
    assert_eq!(state.viewport3d.engine_mode_code(), 1);
    click_id(session, "vp3d-mode-wgpu");
    assert_eq!(state.viewport3d.engine_mode_code(), 0);
    let yaw0 = state.viewport3d.orbit_yaw.get_untracked();
    let dist0 = state.viewport3d.orbit_dist.get_untracked();
    let (hx, hy) = screen_point_for(session, "dev-3d-viewport-hit", 0.5, 0.5);
    assert!(session.tree.dispatch_pointer_down(hx, hy));
    assert!(session
        .tree
        .dispatch_pointer_move_with_mods(hx + 80.0, hy + 20.0, Mods::default()));
    assert!(session.tree.dispatch_pointer_up_at(hx + 80.0, hy + 20.0));
    let _ = session
        .tree
        .dispatch_wheel(hx, hy, 0.0, -120.0, Mods::default());
    let _ = session.step_frame(1.0 / 120.0);
    assert!((state.viewport3d.orbit_yaw.get_untracked() - yaw0).abs() > 10.0);
    assert!((state.viewport3d.orbit_dist.get_untracked() - dist0).abs() > 0.1);
    click_id(session, "vp3d-reset-cam");
    assert!((state.viewport3d.orbit_yaw.get_untracked() - 35.0).abs() < 0.1);
}

fn verify_charts_page(session: &mut EngineSession, state: &ShowcaseState) {
    switch_page(session, state, ShowcasePage::Charts);
    click_id(session, "charts-tab-pivot");
    assert_eq!(
        state.charts.active_demo.get_untracked(),
        ChartDemoTab::BiPivot
    );
    click_id(session, "pivot-axis-flip");
    assert!(state.charts.pivot.axis_flipped.get_untracked());
    click_id(session, "charts-tab-3d");
    assert_eq!(
        state.charts.active_demo.get_untracked(),
        ChartDemoTab::Charts3d
    );
    assert!(session.tree.find_by_id("charts-3d-gpu-slot").is_some());
    click_id(session, "chart3d-kind-bars");
    assert_eq!(
        state.charts.chart3d.kind.get_untracked(),
        Chart3dModeKind::Bars
    );
    click_id(session, "chart3d-kind-surface");
    assert_eq!(
        state.charts.chart3d.kind.get_untracked(),
        Chart3dModeKind::Surface
    );
}

pub(crate) fn verify_gallery_interactions(session: &mut EngineSession, state: &ShowcaseState) {
    verify_actions_panel(session, state);
    verify_containment_and_overlays(session, state);
    verify_communication_panel(session, state);
    verify_selection_and_text_inputs(session, state);
    verify_navigation_drawer_and_clipboard(session, state);
    verify_3d_viewport_page(session, state);
    verify_charts_page(session, state);
    click_id(session, "rail-tray-btn");
    assert!(state.tray_hide_requested.get_untracked());
    assert_eq!(
        super::desktop_tray::take_gallery_window_command(state, session),
        WindowCommand::HideToTray
    );
    assert!(!state.tray_hide_requested.get_untracked());
    assert_eq!(
        super::desktop_tray::take_gallery_window_command(state, session),
        WindowCommand::None
    );
    state.nav.clear_search();
    switch_category(session, state, ComponentCategory::Actions);
    println!("[component_gallery] Gate 5 (Actions, Containment, Communication, Selection, Navigation, TextInputs, 3D, Charts, Tray): all verified");
}
