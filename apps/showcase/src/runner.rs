//! `component_gallery` 및 `krui-showcase` 공용 실행기 (헤드리스 120Hz 검증·스크린샷·창 실행).

use super::state::app_state::{
    ChartDemoTab, ColorSchemeMode, ComponentCategory, EngineMode3d, ShowcasePage, ThemePack,
};
use super::state::enums::*;
use super::state::ShowcaseState;
use super::{geometry_gates, interaction_gates, screenshots, ShowcaseFrameDriver};
use krui::*;

pub(crate) const WINDOW_WIDTH: u32 = 1280;
pub(crate) const WINDOW_HEIGHT: u32 = 840;
/// 스피너 회전각 측정 시 변환 행렬을 계산하는 기준 박스 한 변(px).
const SPINNER_PROBE_SIZE_PX: f32 = 40.0;
const FRAME_DT_120HZ: f32 = 1.0 / 120.0;

struct GalleryWindowHooks {
    state: ShowcaseState,
    frame_driver: ShowcaseFrameDriver,
    applied_theme: ThemePack,
    applied_color_pack_idx: i32,
    applied_seed_hue: i32,
    applied_dark_mode: bool,
    applied_scheme_mode: ColorSchemeMode,
    applied_anim_paused: bool,
    hide_on_close: bool,
    host_3d: Option<crate::viewport3d::Gallery3dHost>,
    charts_3d: Option<super::charts3d_wgpu::Charts3dWgpuHost>,
    last_3d_mode: Option<i32>,
}

impl GalleryWindowHooks {
    fn new(state: ShowcaseState, hide_on_close: bool) -> Self {
        let frame_driver = ShowcaseFrameDriver::new(state.clone());
        Self {
            applied_theme: state.theme.theme.get_untracked(),
            applied_color_pack_idx: state.theme.color_pack_index.get_untracked(),
            applied_seed_hue: state.theme.custom_seed_hue.get_untracked(),
            applied_dark_mode: state.theme.dark_mode.get_untracked(),
            applied_scheme_mode: state.theme.color_scheme_mode.get_untracked(),
            applied_anim_paused: state.theme.animations_paused.get_untracked(),
            hide_on_close,
            state,
            frame_driver,
            host_3d: None,
            charts_3d: None,
            last_3d_mode: None,
        }
    }

    fn sync_theme_and_scheme(&mut self, session: &mut EngineSession) -> bool {
        let target_theme = self.state.theme.theme.get_untracked();
        let target_color_idx = self.state.theme.color_pack_index.get_untracked();
        let target_hue = self.state.theme.custom_seed_hue.get_untracked();
        let target_dark = self.state.theme.dark_mode.get_untracked();
        let target_scheme = self.state.theme.color_scheme_mode.get_untracked();
        if target_theme == self.applied_theme
            && target_color_idx == self.applied_color_pack_idx
            && target_hue == self.applied_seed_hue
            && target_dark == self.applied_dark_mode
            && target_scheme == self.applied_scheme_mode
        {
            return false;
        }
        let scheme_changed =
            target_dark != self.applied_dark_mode || target_scheme != self.applied_scheme_mode;
        self.applied_theme = target_theme;
        self.applied_color_pack_idx = target_color_idx;
        self.applied_seed_hue = target_hue;
        self.applied_dark_mode = target_dark;
        self.applied_scheme_mode = target_scheme;
        if scheme_changed {
            session
                .tree
                .set_color_scheme_preference(self.state.theme.current_color_scheme_pref());
        }
        true
    }
}

impl WindowEventHooks for GalleryWindowHooks {
    fn on_tick(&mut self, session: &mut EngineSession) -> Option<Option<String>> {
        let paused = self.state.theme.animations_paused.get_untracked();
        if paused != self.applied_anim_paused {
            self.applied_anim_paused = paused;
            session.tree.set_animations_paused(paused);
        }
        let mut redraw = self.sync_theme_and_scheme(session)
            | super::desktop_3d::tick_studio_3d_viewport(
                &mut self.host_3d,
                &mut self.last_3d_mode,
                session,
                &self.state,
            );
        redraw |= super::desktop_3d::sync_charts3d_slot(&mut self.charts_3d, session, &self.state);
        redraw.then_some(None)
    }

    fn has_active_animations(&self, _session: &EngineSession) -> bool {
        self.frame_driver.has_active_animations()
    }

    fn on_frame(&mut self, session: &mut EngineSession, dt_secs: f32) {
        let _ = super::desktop_3d::sync_charts3d_slot(&mut self.charts_3d, session, &self.state);
        let driver = &self.frame_driver;
        let _ = session
            .reactive_session
            .clone()
            .enter(|| driver.tick(dt_secs));
    }

    fn on_before_present(&mut self, session: &mut EngineSession, _dt_secs: f32) {
        super::desktop_3d::render_charts3d_before_present(
            &mut self.charts_3d,
            session,
            &self.state,
        );
        super::desktop_3d::render_studio_3d_before_present(&mut self.host_3d, session, &self.state);
    }

    fn on_key_down(
        &mut self,
        session: &mut EngineSession,
        key_info: &KeyInfo,
        _mods: Mods,
    ) -> Option<Option<String>> {
        let key_name = key_name_for_keydown(key_info);
        if key_name == "Escape" {
            if session.tree.active_select_popup().is_some() {
                return None;
            }
            let st = self.state.clone();
            let dismissed = session
                .reactive_session
                .clone()
                .enter(|| st.dismiss_top_overlay());
            return dismissed.then_some(None);
        }
        let target_theme = match key_name.as_str() {
            "F5" => ThemePack::Material,
            "F6" => ThemePack::Tailwind,
            _ => return None,
        };
        let st = self.state.clone();
        session
            .reactive_session
            .clone()
            .enter(|| match target_theme {
                ThemePack::Material => st.theme.select_material(),
                ThemePack::Tailwind => st.theme.select_tailwind(),
            });
        self.applied_theme = target_theme;
        Some(None)
    }

    fn on_tray_event(&mut self, session: &mut EngineSession, ev: &TrayEvent) -> WindowCommand {
        super::desktop_tray::handle_gallery_tray_event(
            &self.state,
            &mut self.hide_on_close,
            session,
            ev,
        )
    }

    fn take_window_command(&mut self, session: &mut EngineSession) -> WindowCommand {
        super::desktop_tray::take_gallery_window_command(&self.state, session)
    }
}

pub(crate) fn build_gallery_session(
    preference: RenderBackendPreference,
) -> (EngineSession, ShowcaseState) {
    let mut session = EngineSession::new(WINDOW_WIDTH, WINDOW_HEIGHT, preference);
    #[cfg(all(feature = "http-assets", not(target_arch = "wasm32")))]
    session.tree.set_asset_loader(std::sync::Arc::new(
        HttpAssetLoader::with_default_disk_cache(),
    ));
    let state = session.reactive_session.clone().enter(ShowcaseState::new);
    let state_for_view = state.clone();
    session.tree.mount_with(move || {
        let state = state_for_view;
        include_krui!("views/component_gallery.krui")
    });
    session
        .tree
        .set_color_scheme_preference(state.theme.current_color_scheme_pref());
    (session, state)
}

fn verify_pages_categories_and_charts(session: &mut EngineSession, state: &ShowcaseState) {
    for page in [
        ShowcasePage::Viewport3d,
        ShowcasePage::Charts,
        ShowcasePage::Components,
    ] {
        state.nav.select_page(page);
        let scene = session.step_frame(FRAME_DT_120HZ);
        assert!(
            scene.render_stats.draw_primitives_submitted > 0,
            "페이지 `{}` 렌더 장면이 비어 있습니다",
            page.title()
        );
    }
    state.nav.select_page(ShowcasePage::Charts);
    for tab in [
        ChartDemoTab::StylePacks,
        ChartDemoTab::BiPivot,
        ChartDemoTab::Charts3d,
        ChartDemoTab::Stock50k,
    ] {
        state.charts.set_tab(tab);
        let scene = session.step_frame(FRAME_DT_120HZ);
        assert!(
            scene.render_stats.draw_primitives_submitted > 0,
            "차트 탭 `{}` 렌더 장면이 비어 있습니다",
            tab.slug()
        );
    }
    for cat_idx in [1, 2, 3, 4, 5, 0] {
        let cat = ComponentCategory::from_index(cat_idx);
        state.nav.select_category(cat);
        let scene = session.step_frame(FRAME_DT_120HZ);
        assert!(
            scene.render_stats.draw_primitives_submitted > 0,
            "카테고리 `{}` 렌더 장면이 비어 있습니다",
            cat.title()
        );
    }
}

fn btn_bg_rgb(tree: &ViewTree, id: NodeId) -> (u8, u8, u8) {
    let c = tree.node_effective_paint(id).unwrap().background_color;
    (c.r, c.g, c.b)
}

fn verify_pure_css_theme_switching(session: &mut EngineSession, state: &ShowcaseState) {
    state.nav.select_category(ComponentCategory::Actions);
    state.theme.set_color_scheme_mode(ColorSchemeMode::Light);
    session
        .tree
        .set_color_scheme_preference(state.theme.current_color_scheme_pref());
    state.theme.select_material();
    let _ = session.step_frame(FRAME_DT_120HZ);
    let _ = session.step_frame(0.5);

    let btn_id = session
        .tree
        .find_by_id("btn-demo-filled")
        .expect("btn-demo-filled must mount on Actions");
    assert_eq!(
        btn_bg_rgb(&session.tree, btn_id),
        (0x67, 0x50, 0xa4),
        "Material Light ACCENT must come purely from themes/material.css"
    );
    assert!(
        session
            .tree
            .node_effective_paint(btn_id)
            .unwrap()
            .border_radius
            >= 900.0,
        "Material Button must have pill border-radius (999px)"
    );

    let relayout_before = session.tree.relayout_passes();
    state.theme.select_tailwind();
    let _ = session.step_frame(FRAME_DT_120HZ);
    let _ = session.step_frame(0.5);
    assert_eq!(
        session.tree.relayout_passes() - relayout_before,
        0,
        "Material -> Tailwind 순수 CSS 전환 시 Taffy relayout은 0회여야 합니다"
    );
    assert_eq!(
        btn_bg_rgb(&session.tree, btn_id),
        (0x4f, 0x46, 0xe5),
        "Tailwind Light ACCENT (#4f46e5) must activate purely via [data-theme]"
    );
    let tw_radius = session
        .tree
        .node_effective_paint(btn_id)
        .unwrap()
        .border_radius;
    assert!(
        (tw_radius - 6.0).abs() < 0.01,
        "Tailwind Button must switch to rounded-md (6px), got {tw_radius}"
    );
}

fn verify_dark_scheme_preserves_active_theme(session: &mut EngineSession, state: &ShowcaseState) {
    let btn_id = session
        .tree
        .find_by_id("btn-demo-filled")
        .expect("btn-demo-filled must mount on Actions");
    state.theme.set_color_scheme_mode(ColorSchemeMode::Dark);
    session
        .tree
        .set_color_scheme_preference(state.theme.current_color_scheme_pref());
    let _ = session.step_frame(FRAME_DT_120HZ);
    let _ = session.step_frame(0.5);
    assert_eq!(
        btn_bg_rgb(&session.tree, btn_id),
        (0x81, 0x8c, 0xf8),
        "Dark mode toggle must preserve active Tailwind Dark token (#818cf8)"
    );

    let relayout_back = session.tree.relayout_passes();
    state.theme.select_material();
    let _ = session.step_frame(FRAME_DT_120HZ);
    let _ = session.step_frame(0.5);
    assert_eq!(
        session.tree.relayout_passes() - relayout_back,
        0,
        "Tailwind -> Material 복귀 전환 시 Taffy relayout은 0회여야 합니다"
    );
    assert_eq!(
        btn_bg_rgb(&session.tree, btn_id),
        (0xd0, 0xbc, 0xff),
        "Material Dark ACCENT (#d0bcff) must resolve in Dark mode"
    );
    state.theme.set_color_scheme_mode(ColorSchemeMode::System);
    session
        .tree
        .set_color_scheme_preference(state.theme.current_color_scheme_pref());
}

fn verify_color_pack_switching(session: &mut EngineSession, state: &ShowcaseState) {
    state.nav.select_category(ComponentCategory::Actions);
    state.theme.set_color_scheme_mode(ColorSchemeMode::Light);
    session
        .tree
        .set_color_scheme_preference(state.theme.current_color_scheme_pref());
    state.theme.select_material();
    let _ = session.step_frame(FRAME_DT_120HZ);
    let _ = session.step_frame(0.5);

    let btn_id = session
        .tree
        .find_by_id("btn-demo-filled")
        .expect("btn-demo-filled must mount on Actions");
    let relayout_before = session.tree.relayout_passes();

    state.theme.select_color_pack(1);
    let _ = session.step_frame(FRAME_DT_120HZ);
    let _ = session.step_frame(0.5);
    assert_eq!(
        session.tree.relayout_passes() - relayout_before,
        0,
        "Color pack switch must trigger 0 Taffy relayouts"
    );
    assert_eq!(
        btn_bg_rgb(&session.tree, btn_id),
        (0x25, 0x63, 0xeb),
        "Ocean color pack must override filled button accent to #2563eb"
    );
    assert_eq!(
        state.charts.style.main_chart.theme.get_untracked().palette[0],
        krui_ui::ChartColorPack::Ocean.accent_color(false),
        "Charts Style theme must stay synced with active ColorPack"
    );

    state.theme.select_color_pack(2);
    let _ = session.step_frame(FRAME_DT_120HZ);
    let _ = session.step_frame(0.5);
    assert_eq!(
        session.tree.relayout_passes() - relayout_before,
        0,
        "Preset ColorPack switch to Emerald must trigger 0 Taffy relayouts"
    );

    state.theme.set_custom_seed_hue(145);
    let _ = session.step_frame(FRAME_DT_120HZ);
    let _ = session.step_frame(0.5);
    assert!(session.tree.find_by_id("toc-hue-panel").is_some());
    let custom_rgb = btn_bg_rgb(&session.tree, btn_id);
    assert!(
        custom_rgb.1 > custom_rgb.0 && custom_rgb.1 > custom_rgb.2,
        "Custom OKLCH seed hue=145 must produce green-dominant accent, got {custom_rgb:?}"
    );

    state.theme.select_color_pack(0);
    state.theme.set_color_scheme_mode(ColorSchemeMode::System);
    session
        .tree
        .set_color_scheme_preference(state.theme.current_color_scheme_pref());
    let _ = session.step_frame(FRAME_DT_120HZ);
    let _ = session.step_frame(0.5);
}

fn verify_categories_and_themes(session: &mut EngineSession, state: &ShowcaseState) {
    verify_pages_categories_and_charts(session, state);
    state.overlays.open(ActiveOverlay::SearchOverlay);
    let search_scene = session.step_frame(FRAME_DT_120HZ);
    assert!(search_scene.render_stats.draw_primitives_submitted > 0);
    state.overlays.close();
    verify_pure_css_theme_switching(session, state);
    verify_dark_scheme_preserves_active_theme(session, state);
    verify_color_pack_switching(session, state);
}

fn verify_spinner_pause_behavior(session: &mut EngineSession, state: &ShowcaseState) {
    state.nav.select_category(ComponentCategory::Communication);
    let _ = session.step_frame(FRAME_DT_120HZ);
    let spinner_id = session
        .tree
        .find_by_id("circular-progress-spinner")
        .expect("Communication pure-CSS @keyframes spinner must mount");
    assert!(session.tree.active_keyframe_count() >= 1);
    let deg_before = spinner_rotation_deg(session, spinner_id);
    for _ in 0..10 {
        let _ = session.step_frame(FRAME_DT_120HZ);
    }
    let deg_after = spinner_rotation_deg(session, spinner_id);
    assert!(
        (deg_after - deg_before).abs() > 0.01,
        "Communication 페이지 활성 중 pure-CSS 스피너가 회전해야 합니다"
    );
    state.theme.toggle_animations_paused();
    session.tree.set_animations_paused(true);
    assert_eq!(session.tree.active_keyframe_count(), 0);
    let paused_deg = spinner_rotation_deg(session, spinner_id);
    for _ in 0..10 {
        let _ = session.step_frame(FRAME_DT_120HZ);
    }
    let still_deg = spinner_rotation_deg(session, spinner_id);
    assert!(
        (still_deg - paused_deg).abs() <= f32::EPSILON,
        "모션 일시정지 상태에서 pure-CSS 스피너 회전이 멈춰야 합니다"
    );
    state.theme.toggle_animations_paused();
    session.tree.set_animations_paused(false);
}

/// 스피너의 합성 변환(`transform` 목록 포함)에서 회전각(도)을 읽습니다.
fn spinner_rotation_deg(session: &EngineSession, id: NodeId) -> f32 {
    let paint = session
        .tree
        .node_effective_paint(id)
        .expect("spinner paint");
    let m = paint.effective_affine_for_rect(0.0, 0.0, SPINNER_PROBE_SIZE_PX, SPINNER_PROBE_SIZE_PX);
    m.b.atan2(m.a).to_degrees()
}

fn verify_responsive_pwa_breakpoints(session: &mut EngineSession, state: &ShowcaseState) {
    state.nav.select_category(ComponentCategory::Containment);
    session.resize(412, 915);
    let _ = session.step_frame(FRAME_DT_120HZ);
    let rail = session.tree.find_by_id("main-site-rail").expect("rail");
    let bottom = session
        .tree
        .find_by_id("compact-bottom-nav")
        .expect("compact bottom nav");
    assert!(session.tree.node_layout(rail).unwrap().width < 0.5);
    assert!(session.tree.node_layout(bottom).unwrap().height > 20.0);

    session.resize(720, 900);
    let _ = session.step_frame(FRAME_DT_120HZ);
    assert!(session.tree.node_layout(rail).unwrap().width > 20.0);
    assert!(session.tree.node_layout(bottom).unwrap().height < 0.5);

    session.resize(1024, 840);
    let _ = session.step_frame(FRAME_DT_120HZ);
    assert!(session.tree.node_layout(rail).unwrap().width > 20.0);

    session.resize(WINDOW_WIDTH, WINDOW_HEIGHT);
    let _ = session.step_frame(FRAME_DT_120HZ);
    let toc = session.tree.find_by_id("m3-doc-toc").expect("toc");
    assert!(session.tree.node_layout(toc).unwrap().width > 120.0);

    let card_id = session
        .tree
        .find_by_id("micl-selectable-card")
        .expect("micl selectable card");
    state.theme.set_color_scheme_mode(ColorSchemeMode::Light);
    session
        .tree
        .set_color_scheme_preference(state.theme.current_color_scheme_pref());
    let _ = session.step_frame(FRAME_DT_120HZ);
    let _ = session.step_frame(0.25);
    let light_bg = session
        .tree
        .node_effective_paint(card_id)
        .unwrap()
        .background_color;
    state.theme.set_color_scheme_mode(ColorSchemeMode::Dark);
    session
        .tree
        .set_color_scheme_preference(state.theme.current_color_scheme_pref());
    let _ = session.step_frame(FRAME_DT_120HZ);
    let _ = session.step_frame(0.25);
    let dark_bg = session
        .tree
        .node_effective_paint(card_id)
        .unwrap()
        .background_color;
    assert_ne!(
        light_bg, dark_bg,
        "light-dark() card background must update on ColorSchemePreference"
    );
    state.theme.set_color_scheme_mode(ColorSchemeMode::System);
    session
        .tree
        .set_color_scheme_preference(state.theme.current_color_scheme_pref());
}

fn verify_carousel_and_inputs(session: &mut EngineSession, state: &ShowcaseState) {
    state.nav.select_category(ComponentCategory::Containment);
    let _ = session.step_frame(FRAME_DT_120HZ);
    let slide_relayout_before = session.tree.relayout_passes();
    for i in 1..=30 {
        state
            .components
            .contain
            .carousel
            .offset_px
            .set(-(i as f32) * 7.0);
        let _ = session.step_frame(FRAME_DT_120HZ);
    }
    assert_eq!(
        session.tree.relayout_passes() - slide_relayout_before,
        0,
        "Carousel translateX 슬라이드 중 Taffy relayout은 0회여야 합니다"
    );
    let snap_relayout_before = session.tree.relayout_passes();
    state.components.contain.carousel.next();
    let _ = session.step_frame(FRAME_DT_120HZ);
    let _ = session.step_frame(0.5);
    assert_eq!(
        session.tree.relayout_passes() - snap_relayout_before,
        1,
        "Carousel 인디케이터 텍스트 갱신 시 정확히 1회 relayout 되어야 합니다"
    );
    state.components.selection.date_picker.next_month();
    state.components.selection.time_picker.inc_hour();
    state.nav.apply_search("DatePicker");
    for _ in 0..30 {
        let _ = session.step_frame(FRAME_DT_120HZ);
    }
    state.nav.clear_search();
}

fn run_headless_verification() {
    let (mut session, state) = build_gallery_session(RenderBackendPreference::Auto);
    let driver = ShowcaseFrameDriver::new(state.clone());
    assert_eq!(
        state.nav.page.get_untracked(),
        ShowcasePage::Components,
        "초기 시작 페이지는 Component(ShowcasePage::Components)여야 합니다"
    );
    assert!(
        !state.components.comm.snackbar.open.get_untracked(),
        "초기 로드 시 Snackbar는 닫혀 있어야 합니다"
    );
    let _ = session.step_frame(FRAME_DT_120HZ);
    verify_categories_and_themes(&mut session, &state);
    verify_spinner_pause_behavior(&mut session, &state);

    state.nav.select_category(ComponentCategory::Communication);
    let _ = session.step_frame(FRAME_DT_120HZ);
    let spin_relayout_before = session.tree.relayout_passes();
    for _ in 0..60 {
        let _ = session.step_frame(FRAME_DT_120HZ);
    }
    assert_eq!(
        session.tree.relayout_passes() - spin_relayout_before,
        0,
        "pure-CSS CircularProgress 60프레임 회전 중 Taffy relayout은 0회여야 합니다"
    );

    verify_responsive_pwa_breakpoints(&mut session, &state);
    verify_carousel_and_inputs(&mut session, &state);
    geometry_gates::verify_gallery_geometry_gates(&mut session, &state);
    interaction_gates::verify_gallery_interactions(&mut session, &state);
    super::desktop_3d::verify_3d_live_orbit_zero_relayout(&mut session, &state, &driver);
    println!(
        "[component_gallery] Headless 120-Frame Verified | Theme: {} | Nodes: {} | Catalog: {}",
        state.theme.theme_name.get_untracked(),
        session.tree.node_count(),
        state.nav.search_results.get_untracked().len()
    );
}

fn apply_startup_cli_flags(args: &[String], session: &mut EngineSession, state: &ShowcaseState) {
    if let Some(idx) = args.iter().position(|a| a == "--theme") {
        if let Some(slug) = args.get(idx + 1).and_then(|s| ThemePack::from_slug(s)) {
            session.reactive_session.clone().enter(|| match slug {
                ThemePack::Material => state.theme.select_material(),
                ThemePack::Tailwind => state.theme.select_tailwind(),
            });
        }
    }
    if let Some(idx) = args.iter().position(|a| a == "--category") {
        if let Some(cat) = args
            .get(idx + 1)
            .and_then(|s| ComponentCategory::from_slug(s))
        {
            session
                .reactive_session
                .clone()
                .enter(|| state.nav.select_category(cat));
        }
    }
    if let Some(idx) = args.iter().position(|a| a == "--page") {
        if let Some(page) = args.get(idx + 1).and_then(|s| ShowcasePage::from_slug(s)) {
            session
                .reactive_session
                .clone()
                .enter(|| state.nav.select_page(page));
        }
    }
}

pub(crate) fn run_cli() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--snapshot") {
        if let Some(p) = args.get(i + 1) {
            screenshots::dump_single_snapshot(std::path::Path::new(p));
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--screenshots") {
        let dir = args.get(i + 1).map_or("screenshots", String::as_str);
        return screenshots::dump_gallery_screenshots(std::path::Path::new(dir));
    }
    if args.iter().any(|a| a == "--headless") {
        return run_headless_verification();
    }
    let (mut session, state) = build_gallery_session(RenderBackendPreference::Auto);
    apply_startup_cli_flags(&args, &mut session, &state);
    let (opts, hide) = super::desktop_tray::build_gallery_window_options(&args, &state);
    super::desktop_tray::run_gallery_window(session, GalleryWindowHooks::new(state, hide), opts);
}
