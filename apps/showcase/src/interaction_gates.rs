//! `krui-showcase` 모든 M3 카테고리·대화형 위젯 실입력 회귀 검증 게이트 (`Gate 5`).

use super::dom_probe::{
    click_a11y_containing, click_a11y_name, click_id, click_xy, find_a11y_node_containing, find_id,
    focus_and_type_in_searchbar, rect_of, req, screen_point_for, settle_overlay, switch_category,
    switch_page, try_find_a11y_node_by_name, FRAME_DT_120HZ,
};
use super::features::ShowcaseRuntimeBridge;
use super::services::{
    ActiveOverlay, ChartDemoTab, ComponentCategory, DrawerSection, EngineMode3d, ShowcasePage,
    ShowcaseServices,
};
use super::{step_showcase_frame, WINDOW_HEIGHT, WINDOW_WIDTH};
use krui::charts::Chart3dKind;
use krui::{
    get_clipboard_text, set_clipboard_text, Color, DrawPrimitive, EngineSession, Mods,
    WindowCommand,
};

fn verify_actions_panel(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    switch_category(session, services, ComponentCategory::Actions)?;
    click_id(session, "micl-seg-week")?;
    assert!(services.shell.status_banner().contains("컴팩트"));
    let banner = session
        .tree
        .node_text(find_id(session, "gallery-status-text")?)
        .unwrap_or_default();
    assert!(
        banner.contains("컴팩트"),
        "expected Compact status, got `{banner}`"
    );

    click_id(session, "fab-menu-trigger")?;
    assert!(try_find_a11y_node_by_name(session, "새 문서 작성").is_some());
    click_id(session, "fab-menu-trigger")?;
    assert!(try_find_a11y_node_by_name(session, "새 문서 작성").is_none());
    Ok(())
}

fn verify_containment_and_overlays(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    switch_category(session, services, ComponentCategory::Containment)?;
    let (cx, cy) = screen_point_for(session, "demo-card-filled", 0.5, 0.8)?;
    click_xy(session, cx, cy, "demo-card-filled");
    let card_paint = req(
        session
            .tree
            .node_effective_paint(find_id(session, "demo-card-filled")?),
        "demo-card-filled paint",
    )?;
    assert!(
        card_paint.outline_width >= 1.5,
        "Filled card must render active selection outline"
    );
    click_id(session, "micl-card-checkbox")?;
    assert!(session
        .tree
        .is_checked(find_id(session, "micl-card-checkbox")?));

    let sum_before = rect_of(session, "micl-details-demo")?;
    click_id(session, "micl-summary-demo")?;
    let closed_r = rect_of(session, "micl-details-demo")?;
    assert!(
        closed_r.height < sum_before.height - 8.0,
        "<details> must shrink when closed"
    );
    click_id(session, "micl-summary-demo")?;
    let reopened_r = rect_of(session, "micl-details-demo")?;
    assert!(
        (reopened_r.height - sum_before.height).abs() < 1.0,
        "<details> must restore"
    );

    verify_modal_dialog_overlay(session, services)
}

fn verify_modal_dialog_overlay(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    let rel_open = session.tree.relayout_passes();
    click_id(session, "open-dialog-btn")?;
    assert_eq!(services.shell.active_overlay(), ActiveOverlay::SyncDialog);
    assert_eq!(session.tree.relayout_passes() - rel_open, 0);
    assert!(session.tree.active_transition_count() > 0);
    settle_overlay(session);
    let (dx, dy) = screen_point_for(session, "sync-dialog", 0.15, 0.2)?;
    let _ = session.tree.dispatch_pointer_down(dx, dy);
    let _ = session.tree.dispatch_pointer_up_at(dx, dy);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    assert_eq!(
        services.shell.active_overlay(),
        ActiveOverlay::SyncDialog,
        "dialog body must shield"
    );

    let rel_close = session.tree.relayout_passes();
    let (bx, by) = screen_point_for(session, "scrim-dialog-backdrop", 0.05, 0.05)?;
    click_xy(session, bx, by, "scrim-dialog-backdrop");
    assert_eq!(
        services.shell.active_overlay(),
        ActiveOverlay::None,
        "scrim backdrop dismiss"
    );
    assert_eq!(session.tree.relayout_passes() - rel_close, 0);
    settle_overlay(session);
    Ok(())
}

fn verify_communication_panel(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    switch_category(session, services, ComponentCategory::Communication)?;
    let p_rect = rect_of(session, "micl-native-progress")?;
    let (scene_before, _) = session.tree.build_paint_scene(WINDOW_WIDTH, WINDOW_HEIGHT);
    let no_prog_text = !scene_before.primitives.iter().any(|p| {
        matches!(
            p,
            DrawPrimitive::TextGlyphs { origin_x, origin_y, glyphs, .. }
                if !glyphs.is_empty()
                    && *origin_x >= p_rect.x - 1.0
                    && *origin_x <= p_rect.x + p_rect.width + 1.0
                    && *origin_y >= p_rect.y - 1.0
                    && *origin_y <= p_rect.y + p_rect.height + 1.0
        )
    });
    assert!(no_prog_text, "<progress> must not render literal text");
    click_id(session, "progress-inc-btn")?;
    assert!(find_a11y_node_containing(session, "160 / 220px").is_some());

    click_id(session, "reopen-snackbar-btn")?;
    assert!(services.shell.snackbar_notice().message.is_some());
    click_a11y_name(session, "확인")?;
    let count_txt = session
        .tree
        .node_text(find_id(session, "snackbar-action-count")?)
        .unwrap_or_default();
    assert!(
        count_txt.contains("1회"),
        "expected snackbar count 1, got `{count_txt}`"
    );
    assert!(services.shell.snackbar_notice().message.is_none());
    Ok(())
}

fn verify_selection_and_text_inputs(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    switch_category(session, services, ComponentCategory::Selection)?;
    click_id(session, "radio-plan-free-input")?;
    assert!(session
        .tree
        .is_checked(find_id(session, "radio-plan-free-input")?));

    click_id(session, "select-region-control")?;
    let _ = session.tree.build_paint_scene(WINDOW_WIDTH, WINDOW_HEIGHT);
    assert!(session.tree.active_select_popup().is_some());
    let pop_r = req(
        session.tree.active_select_popup_rect(),
        "select-region popup rect",
    )?;
    assert!(
        session
            .tree
            .dispatch_click(pop_r.x + pop_r.width * 0.5, pop_r.y + pop_r.height * 0.5),
        "select-opt-jp click failed"
    );
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    assert!(find_a11y_node_containing(session, "현재 리전 코드: jp").is_some());

    let (sx0, sy0) = screen_point_for(session, "slider-master-vol-input", 0.1, 0.5)?;
    let (sx1, sy1) = screen_point_for(session, "slider-master-vol-input", 0.9, 0.5)?;
    assert!(session.tree.dispatch_pointer_down(sx0, sy0));
    let _ = session.tree.dispatch_pointer_drag(sx1, sy1);
    let _ = session.tree.dispatch_pointer_up();
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let slider_val = session
        .tree
        .node_range_value(find_id(session, "slider-master-vol-input")?)
        .unwrap_or(0.0);
    assert!(
        slider_val >= 85.0,
        "expected slider >= 85, got {slider_val}"
    );

    verify_switch_thumb_transform(session)?;

    switch_category(session, services, ComponentCategory::TextInputs)?;
    focus_and_type_in_searchbar(session, "m3-catalog-searchbar", "Carousel")?;
    assert_eq!(services.catalog.search_sync("Carousel").len(), 1);
    click_a11y_containing(session, "0-relayout translateX 수평 카드 캐러셀")?;
    assert_eq!(services.shell.category(), ComponentCategory::Containment);
    Ok(())
}

fn verify_switch_thumb_transform(session: &mut EngineSession) -> Result<(), String> {
    let thumb_id = find_id(session, "switch-dark-thumb")?;
    let thumb_r = req(session.tree.node_layout(thumb_id), "thumb before")?;
    let thumb_tx_0 = req(
        session.tree.node_effective_paint(thumb_id),
        "thumb paint before",
    )?
    .effective_affine_for_rect(thumb_r.x, thumb_r.y, thumb_r.width, thumb_r.height)
    .tx;
    click_id(session, "switch-dark-thumb")?;
    settle_overlay(session);
    let thumb_tx_1 = req(
        session.tree.node_effective_paint(thumb_id),
        "thumb paint after",
    )?
    .effective_affine_for_rect(thumb_r.x, thumb_r.y, thumb_r.width, thumb_r.height)
    .tx;
    assert!(
        (thumb_tx_1 - thumb_tx_0).abs() > 10.0,
        "switch thumb transform must move on toggle"
    );
    Ok(())
}

fn bg_of(session: &EngineSession, id: &str) -> Result<Color, String> {
    Ok(req(
        session.tree.node_effective_paint(find_id(session, id)?),
        &format!("{id} paint"),
    )?
    .background_color)
}

fn verify_navigation_drawer_and_clipboard(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    switch_category(session, services, ComponentCategory::Navigation)?;
    click_id(session, "appbar-hamburger-btn")?;
    assert!(session.tree.find_by_id("appbar-popup-menu").is_some());
    click_id(session, "appbar-menu-item-1")?;
    assert!(session.tree.find_by_id("appbar-popup-menu").is_none());
    assert!(find_a11y_node_containing(session, "확장 레이아웃").is_some());

    click_id(session, "nav-tab-1")?;
    assert!(session.tree.find_by_id("nav-tab-panel-1").is_some());

    let (d0_bg, d1_bg) = (
        bg_of(session, "nav-drawer-item-0")?,
        bg_of(session, "nav-drawer-item-1")?,
    );
    assert!(
        d0_bg.a > 0 && d1_bg.a == 0,
        "drawer active pill must differ from unselected"
    );

    click_id(session, "nav-drawer-item-1")?;
    let _ = step_showcase_frame(session, 0.25);
    assert_eq!(
        services.shell.drawer_section(),
        DrawerSection::ComponentPack
    );
    assert!(session.tree.find_by_id("nav-drawer-detail-1").is_some());
    let (d0_after, d1_after) = (
        bg_of(session, "nav-drawer-item-0")?,
        bg_of(session, "nav-drawer-item-1")?,
    );
    assert!(
        d0_after.a == 0 && d1_after.a > 0,
        "drawer highlight must move to clicked item"
    );

    verify_modal_drawer_and_clipboard(session, services)
}

fn verify_modal_drawer_and_clipboard(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    let rel_drawer = session.tree.relayout_passes();
    click_id(session, "open-modal-drawer-btn")?;
    assert_eq!(services.shell.active_overlay(), ActiveOverlay::ModalDrawer);
    assert_eq!(session.tree.relayout_passes() - rel_drawer, 0);
    assert!(session.tree.active_transition_count() > 0);
    settle_overlay(session);
    click_id(session, "modal-nav-drawer-item-2")?;
    assert_eq!(services.shell.drawer_section(), DrawerSection::ThemeConfig);
    assert_eq!(services.shell.active_overlay(), ActiveOverlay::None);
    settle_overlay(session);

    click_id(session, "open-modal-drawer-btn")?;
    assert_eq!(services.shell.active_overlay(), ActiveOverlay::ModalDrawer);
    settle_overlay(session);
    let (mx, my) = screen_point_for(session, "scrim-modal-drawer-backdrop", 0.85, 0.5)?;
    click_xy(session, mx, my, "scrim-modal-drawer-backdrop");
    assert_eq!(services.shell.active_overlay(), ActiveOverlay::None);
    settle_overlay(session);

    verify_bottom_sheet_clipboard(session, services)
}

fn verify_bottom_sheet_clipboard(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    switch_category(session, services, ComponentCategory::Containment)?;
    let prev_clip = get_clipboard_text();
    let rel_sheet = session.tree.relayout_passes();
    click_id(session, "open-bottom-sheet-btn")?;
    assert_eq!(services.shell.active_overlay(), ActiveOverlay::BottomSheet);
    assert_eq!(session.tree.relayout_passes() - rel_sheet, 0);
    assert!(session.tree.active_transition_count() > 0);
    settle_overlay(session);
    click_id(session, "copy-theme-tokens-btn")?;
    super::runner::headless_sync::wait_for_async_condition(session, || {
        get_clipboard_text().contains("\"data_theme\"")
    });
    settle_overlay(session);
    assert_eq!(services.shell.active_overlay(), ActiveOverlay::None);
    let clip = get_clipboard_text();
    assert!(
        clip.contains("\"data_theme\""),
        "clipboard missing data_theme: {clip}"
    );
    assert!(
        clip.contains("\"data_color\""),
        "clipboard missing data_color: {clip}"
    );
    if !prev_clip.is_empty() {
        set_clipboard_text(&prev_clip);
    }
    Ok(())
}

fn verify_3d_viewport_page(
    session: &mut EngineSession,
    services: &ShowcaseServices,
    bridge: &ShowcaseRuntimeBridge,
) -> Result<(), String> {
    switch_page(session, services, ShowcasePage::Viewport3d)?;
    assert!(session.tree.find_by_id("dev-3d-viewport-slot").is_some());
    click_id(session, "vp3d-mode-bevy")?;
    assert_eq!(bridge.viewport_engine_mode(), Some(EngineMode3d::BevyEcs));
    click_id(session, "vp3d-mode-wgpu")?;
    assert_eq!(bridge.viewport_engine_mode(), Some(EngineMode3d::RawWgpu));
    let yaw0 = bridge.viewport_yaw_deg();
    let dist0 = bridge.viewport_dist();
    let (hx, hy) = screen_point_for(session, "dev-3d-viewport-hit", 0.5, 0.5)?;
    assert!(session.tree.dispatch_pointer_down(hx, hy));
    assert!(session
        .tree
        .dispatch_pointer_move_with_mods(hx + 80.0, hy + 20.0, Mods::default()));
    assert!(session.tree.dispatch_pointer_up_at(hx + 80.0, hy + 20.0));
    let _ = session
        .tree
        .dispatch_wheel(hx, hy, 0.0, -120.0, Mods::default());
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    assert!((bridge.viewport_yaw_deg() - yaw0).abs() > 10.0);
    assert!((bridge.viewport_dist() - dist0).abs() > 0.1);
    click_id(session, "vp3d-reset-cam")?;
    assert!((bridge.viewport_yaw_deg() - 35.0).abs() < 0.1);
    Ok(())
}

fn verify_charts_page(
    session: &mut EngineSession,
    services: &ShowcaseServices,
    bridge: &ShowcaseRuntimeBridge,
) -> Result<(), String> {
    switch_page(session, services, ShowcasePage::Charts)?;
    click_id(session, "charts-tab-pivot")?;
    assert_eq!(services.shell.active_chart_tab(), ChartDemoTab::BiPivot);
    let flip_bg_0 = bg_of(session, "pivot-axis-flip")?;
    click_id(session, "pivot-axis-flip")?;
    settle_overlay(session);
    let flip_bg_1 = bg_of(session, "pivot-axis-flip")?;
    assert_ne!(
        flip_bg_0, flip_bg_1,
        "pivot-axis-flip active styling must toggle"
    );

    click_id(session, "charts-tab-3d")?;
    assert_eq!(services.shell.active_chart_tab(), ChartDemoTab::Charts3d);
    assert!(session.tree.find_by_id("charts-3d-gpu-slot").is_some());
    let ctrl = req(bridge.chart3d_controller(), "Chart3dController mounted")?;
    click_id(session, "chart3d-kind-bars")?;
    assert_eq!(ctrl.spec.with_untracked(|s| s.kind), Chart3dKind::Bar3d);
    click_id(session, "chart3d-kind-surface")?;
    assert_eq!(ctrl.spec.with_untracked(|s| s.kind), Chart3dKind::Surface);
    Ok(())
}

pub(crate) fn verify_gallery_interactions(
    session: &mut EngineSession,
    services: &ShowcaseServices,
    bridge: &ShowcaseRuntimeBridge,
) -> Result<(), String> {
    verify_actions_panel(session, services)?;
    verify_containment_and_overlays(session, services)?;
    verify_communication_panel(session, services)?;
    verify_selection_and_text_inputs(session, services)?;
    verify_navigation_drawer_and_clipboard(session, services)?;
    verify_3d_viewport_page(session, services, bridge)?;
    verify_charts_page(session, services, bridge)?;
    click_id(session, "rail-tray-btn")?;
    assert!(services.shell.tray_hide_requested());
    assert_eq!(
        super::desktop_tray::take_gallery_window_command(services),
        WindowCommand::HideToTray
    );
    assert!(!services.shell.tray_hide_requested());
    assert_eq!(
        super::desktop_tray::take_gallery_window_command(services),
        WindowCommand::None
    );
    switch_category(session, services, ComponentCategory::Actions)?;
    println!("[component_gallery] Gate 5 (Actions, Containment, Communication, Selection, Navigation, TextInputs, 3D, Charts, Tray): all verified");
    Ok(())
}
