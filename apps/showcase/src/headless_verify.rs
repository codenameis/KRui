//! 헤드리스 120Hz `krui-showcase` 회귀 검증 스위트 (`--headless`).

use super::dom_probe::{click_a11y_name, focus_and_type_in_searchbar, req, FRAME_DT_120HZ};
use super::features::ShowcaseRuntimeBridge;
use super::services::{
    ActiveOverlay, ChartDemoTab, ColorSchemeMode, ComponentCategory, ShowcasePage,
    ShowcaseServices, ThemePack,
};
use super::{
    build_gallery_session, desktop_3d, geometry_gates, interaction_gates, step_showcase_frame,
    ShowcaseFrameDriver, WINDOW_HEIGHT, WINDOW_WIDTH,
};
use krui::{EngineSession, NodeId, RenderBackendPreference, ViewTree};

const SPINNER_PROBE_SIZE_PX: f32 = 40.0;

fn verify_pages_categories_and_charts(session: &mut EngineSession, services: &ShowcaseServices) {
    for page in [
        ShowcasePage::Viewport3d,
        ShowcasePage::Charts,
        ShowcasePage::Components,
    ] {
        services.shell.select_page(page);
        let scene = step_showcase_frame(session, FRAME_DT_120HZ);
        assert!(
            scene.render_stats.draw_primitives_submitted > 0,
            "페이지 `{}` 렌더 장면이 비어 있습니다",
            page.title()
        );
    }
    services.shell.select_page(ShowcasePage::Charts);
    for tab in [
        ChartDemoTab::StylePacks,
        ChartDemoTab::BiPivot,
        ChartDemoTab::Charts3d,
        ChartDemoTab::Stock50k,
    ] {
        services.shell.select_chart_tab(tab);
        let scene = step_showcase_frame(session, FRAME_DT_120HZ);
        assert!(
            scene.render_stats.draw_primitives_submitted > 0,
            "차트 탭 `{}` 렌더 장면이 비어 있습니다",
            tab.slug()
        );
    }
    for cat_idx in [1, 2, 3, 4, 5, 0] {
        let cat = ComponentCategory::from_index(cat_idx);
        services.shell.select_category(cat);
        let scene = step_showcase_frame(session, FRAME_DT_120HZ);
        assert!(
            scene.render_stats.draw_primitives_submitted > 0,
            "카테고리 `{}` 렌더 장면이 비어 있습니다",
            cat.title()
        );
    }
}

fn btn_bg_rgb(tree: &ViewTree, id: &str) -> Result<(u8, u8, u8), String> {
    let nid = req(tree.find_by_id(id), &format!("missing element `#{id}`"))?;
    let c = req(tree.node_effective_paint(nid), "btn paint")?.background_color;
    Ok((c.r, c.g, c.b))
}

fn verify_pure_css_theme_switching(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    services.shell.select_category(ComponentCategory::Actions);
    services.shell.set_color_scheme_mode(ColorSchemeMode::Light);
    session
        .tree
        .set_color_scheme_preference(ColorSchemeMode::Light.preference());
    services.shell.select_theme_pack(ThemePack::Material);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let _ = step_showcase_frame(session, 0.5);

    let btn_id = req(
        session.tree.find_by_id("btn-demo-filled"),
        "btn-demo-filled must mount on Actions",
    )?;
    assert_eq!(
        btn_bg_rgb(&session.tree, "btn-demo-filled")?,
        (0x67, 0x50, 0xa4)
    );
    assert!(req(session.tree.node_effective_paint(btn_id), "btn paint")?.border_radius >= 900.0);

    let relayout_before = session.tree.relayout_passes();
    services.shell.select_theme_pack(ThemePack::Tailwind);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let _ = step_showcase_frame(session, 0.5);
    assert_eq!(
        session.tree.relayout_passes() - relayout_before,
        0,
        "Material -> Tailwind 순수 CSS 전환 시 Taffy relayout은 0회여야 합니다"
    );
    assert_eq!(
        btn_bg_rgb(&session.tree, "btn-demo-filled")?,
        (0x4f, 0x46, 0xe5)
    );
    let tw_radius = req(
        session.tree.node_effective_paint(btn_id),
        "tailwind btn paint",
    )?
    .border_radius;
    assert!(
        (tw_radius - 6.0).abs() < 0.01,
        "expected 6px radius, got {tw_radius}"
    );
    Ok(())
}

fn verify_dark_scheme_preserves_active_theme(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    assert!(session.tree.find_by_id("btn-demo-filled").is_some());
    services.shell.set_color_scheme_mode(ColorSchemeMode::Dark);
    session
        .tree
        .set_color_scheme_preference(ColorSchemeMode::Dark.preference());
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let _ = step_showcase_frame(session, 0.5);
    assert_eq!(
        btn_bg_rgb(&session.tree, "btn-demo-filled")?,
        (0x81, 0x8c, 0xf8)
    );

    let relayout_back = session.tree.relayout_passes();
    services.shell.select_theme_pack(ThemePack::Material);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let _ = step_showcase_frame(session, 0.5);
    assert_eq!(
        session.tree.relayout_passes() - relayout_back,
        0,
        "Tailwind -> Material 복귀 전환 시 Taffy relayout은 0회여야 합니다"
    );
    assert_eq!(
        btn_bg_rgb(&session.tree, "btn-demo-filled")?,
        (0xd0, 0xbc, 0xff)
    );
    services
        .shell
        .set_color_scheme_mode(ColorSchemeMode::System);
    session
        .tree
        .set_color_scheme_preference(ColorSchemeMode::System.preference());
    Ok(())
}

fn verify_chart_style_color_sync(session: &mut EngineSession, services: &ShowcaseServices) {
    services.shell.select_page(ShowcasePage::Charts);
    services.shell.select_chart_tab(ChartDemoTab::StylePacks);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);

    services.shell.select_color_pack(2);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let emerald = krui_ui::ChartColorPack::Emerald.accent_color(false);
    assert_eq!(
        services.charts.last_style_accent_rgb(),
        [emerald.r, emerald.g, emerald.b],
        "Charts Style theme must sync live to Emerald ColorPack"
    );

    services.shell.select_color_pack(1);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    assert_eq!(
        services.charts.last_style_accent_rgb(),
        [0x25, 0x63, 0xeb],
        "Charts Style theme must sync live to Ocean ColorPack (#2563eb)"
    );

    services.shell.select_page(ShowcasePage::Components);
    services.shell.select_category(ComponentCategory::Actions);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
}

fn verify_color_pack_switching(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    services.shell.select_category(ComponentCategory::Actions);
    services.shell.set_color_scheme_mode(ColorSchemeMode::Light);
    session
        .tree
        .set_color_scheme_preference(ColorSchemeMode::Light.preference());
    services.shell.select_theme_pack(ThemePack::Material);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let _ = step_showcase_frame(session, 0.5);

    let relayout_before = session.tree.relayout_passes();
    services.shell.select_color_pack(1);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let _ = step_showcase_frame(session, 0.5);
    assert_eq!(session.tree.relayout_passes() - relayout_before, 0);
    assert_eq!(
        btn_bg_rgb(&session.tree, "btn-demo-filled")?,
        (0x25, 0x63, 0xeb)
    );

    verify_chart_style_color_sync(session, services);

    let relayout_emerald = session.tree.relayout_passes();
    services.shell.select_color_pack(2);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let _ = step_showcase_frame(session, 0.5);
    assert_eq!(session.tree.relayout_passes() - relayout_emerald, 0);

    services.shell.set_custom_seed_hue(145);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let _ = step_showcase_frame(session, 0.5);
    assert!(session.tree.find_by_id("toc-hue-panel").is_some());
    let custom_rgb = btn_bg_rgb(&session.tree, "btn-demo-filled")?;
    assert!(custom_rgb.1 > custom_rgb.0 && custom_rgb.1 > custom_rgb.2);

    services.shell.select_color_pack(0);
    services
        .shell
        .set_color_scheme_mode(ColorSchemeMode::System);
    session
        .tree
        .set_color_scheme_preference(ColorSchemeMode::System.preference());
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let _ = step_showcase_frame(session, 0.5);
    Ok(())
}

fn verify_categories_and_themes(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    verify_pages_categories_and_charts(session, services);
    services.shell.open_overlay(ActiveOverlay::SearchOverlay);
    let search_scene = step_showcase_frame(session, FRAME_DT_120HZ);
    assert!(search_scene.render_stats.draw_primitives_submitted > 0);
    services.shell.close_overlay();
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    verify_pure_css_theme_switching(session, services)?;
    verify_dark_scheme_preserves_active_theme(session, services)?;
    verify_color_pack_switching(session, services)
}

fn spinner_rotation_deg(session: &EngineSession, id: NodeId) -> Result<f32, String> {
    let paint = req(session.tree.node_effective_paint(id), "spinner paint")?;
    let m = paint.effective_affine_for_rect(0.0, 0.0, SPINNER_PROBE_SIZE_PX, SPINNER_PROBE_SIZE_PX);
    Ok(m.b.atan2(m.a).to_degrees())
}

fn verify_spinner_pause_behavior(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    services
        .shell
        .select_category(ComponentCategory::Communication);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let spinner_id = req(
        session.tree.find_by_id("circular-progress-spinner"),
        "Communication pure-CSS @keyframes spinner must mount",
    )?;
    assert!(session.tree.active_keyframe_count() >= 1);
    let deg_before = spinner_rotation_deg(session, spinner_id)?;
    for _ in 0..10 {
        let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    }
    assert!((spinner_rotation_deg(session, spinner_id)? - deg_before).abs() > 0.01);

    assert!(services.shell.toggle_animations_paused());
    session.tree.set_animations_paused(true);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    assert_eq!(session.tree.active_keyframe_count(), 0);
    let paused_deg = spinner_rotation_deg(session, spinner_id)?;
    for _ in 0..10 {
        let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    }
    assert!((spinner_rotation_deg(session, spinner_id)? - paused_deg).abs() <= f32::EPSILON);

    let _ = services.shell.toggle_animations_paused();
    session.tree.set_animations_paused(false);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    Ok(())
}

fn verify_responsive_pwa_breakpoints(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    services
        .shell
        .select_category(ComponentCategory::Containment);
    session.resize(412, 915);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let rail = req(session.tree.find_by_id("main-site-rail"), "rail")?;
    let bottom = req(
        session.tree.find_by_id("compact-bottom-nav"),
        "compact bottom nav",
    )?;
    assert!(req(session.tree.node_layout(rail), "rail layout")?.width < 0.5);
    assert!(req(session.tree.node_layout(bottom), "bottom nav layout")?.height > 20.0);

    session.resize(720, 900);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    assert!(req(session.tree.node_layout(rail), "rail layout")?.width > 20.0);
    assert!(req(session.tree.node_layout(bottom), "bottom nav layout")?.height < 0.5);

    session.resize(1024, 840);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    assert!(req(session.tree.node_layout(rail), "rail layout")?.width > 20.0);

    session.resize(WINDOW_WIDTH, WINDOW_HEIGHT);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let toc = req(session.tree.find_by_id("m3-doc-toc"), "toc")?;
    assert!(req(session.tree.node_layout(toc), "toc layout")?.width > 120.0);
    verify_selectable_card_light_dark(session, services)
}

fn verify_selectable_card_light_dark(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    let card_id = req(
        session.tree.find_by_id("micl-selectable-card"),
        "micl selectable card",
    )?;
    services.shell.set_color_scheme_mode(ColorSchemeMode::Light);
    session
        .tree
        .set_color_scheme_preference(ColorSchemeMode::Light.preference());
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let _ = step_showcase_frame(session, 0.25);
    let light_bg = req(
        session.tree.node_effective_paint(card_id),
        "light card paint",
    )?
    .background_color;

    services.shell.set_color_scheme_mode(ColorSchemeMode::Dark);
    session
        .tree
        .set_color_scheme_preference(ColorSchemeMode::Dark.preference());
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let _ = step_showcase_frame(session, 0.25);
    let dark_bg = req(
        session.tree.node_effective_paint(card_id),
        "dark card paint",
    )?
    .background_color;
    assert_ne!(
        light_bg, dark_bg,
        "light-dark() card background must update"
    );

    services
        .shell
        .set_color_scheme_mode(ColorSchemeMode::System);
    session
        .tree
        .set_color_scheme_preference(ColorSchemeMode::System.preference());
    Ok(())
}

fn verify_carousel_and_inputs(
    session: &mut EngineSession,
    services: &ShowcaseServices,
    bridge: &ShowcaseRuntimeBridge,
) -> Result<(), String> {
    services
        .shell
        .select_category(ComponentCategory::Containment);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let slide_relayout_before = session.tree.relayout_passes();
    for i in 1..=30 {
        bridge.set_carousel_drag_px(Some(-(i as f32) * 7.0));
        let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    }
    bridge.set_carousel_drag_px(None);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    assert_eq!(
        session.tree.relayout_passes() - slide_relayout_before,
        0,
        "Carousel translateX 슬라이드 중 Taffy relayout은 0회여야 합니다"
    );
    let snap_relayout_before = session.tree.relayout_passes();
    click_a11y_name(session, "다음")?;
    let _ = step_showcase_frame(session, 0.5);
    assert_eq!(
        session.tree.relayout_passes() - snap_relayout_before,
        1,
        "Carousel 인디케이터 텍스트 갱신 시 정확히 1회 relayout 되어야 합니다"
    );
    services.shell.select_category(ComponentCategory::Selection);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    click_a11y_name(session, "다음 달")?;
    click_a11y_name(session, "시 증가")?;

    services
        .shell
        .select_category(ComponentCategory::TextInputs);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    focus_and_type_in_searchbar(session, "m3-catalog-searchbar", "DatePicker")?;
    assert_eq!(services.catalog.search_sync("DatePicker").len(), 1);
    click_a11y_name(session, "지우기")
}

fn verify_communication_60f_spinner_zero_relayout(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) {
    services
        .shell
        .select_category(ComponentCategory::Communication);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let spin_relayout_before = session.tree.relayout_passes();
    for _ in 0..60 {
        let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    }
    assert_eq!(
        session.tree.relayout_passes() - spin_relayout_before,
        0,
        "pure-CSS CircularProgress 60프레임 회전 중 Taffy relayout은 0회여야 합니다"
    );
}

pub(crate) fn run_headless_verification() -> Result<(), String> {
    let (mut session, services, bridge) = build_gallery_session(RenderBackendPreference::Auto);
    let driver = ShowcaseFrameDriver::new(services.clone(), bridge.clone());
    assert_eq!(services.shell.page(), ShowcasePage::Components);
    assert!(services.shell.snackbar_notice().message.is_none());
    let _ = step_showcase_frame(&mut session, FRAME_DT_120HZ);
    verify_categories_and_themes(&mut session, &services)?;
    verify_spinner_pause_behavior(&mut session, &services)?;
    verify_communication_60f_spinner_zero_relayout(&mut session, &services);
    verify_responsive_pwa_breakpoints(&mut session, &services)?;
    verify_carousel_and_inputs(&mut session, &services, &bridge)?;
    geometry_gates::verify_gallery_geometry_gates(&mut session, &services)?;
    interaction_gates::verify_gallery_interactions(&mut session, &services, &bridge)?;
    desktop_3d::verify_3d_live_orbit_zero_relayout(&mut session, &services, &bridge, &driver)?;
    println!(
        "[component_gallery] Headless 120-Frame Verified | Theme: {} | Nodes: {} | Catalog: {}",
        services.shell.theme().display_name(),
        session.tree.node_count(),
        services.catalog.search_sync("").len()
    );
    Ok(())
}
