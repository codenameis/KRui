//! 오프스크린 PNG 스크린샷 덤프 도구 (`krui-showcase --screenshots <dir>`).

use super::state::app_state::{
    ChartDemoTab, ColorSchemeMode, ComponentCategory, ShowcasePage, ThemePack,
};
use super::state::enums::ActiveOverlay;
use super::state::ShowcaseState;
use krui::*;
use std::path::Path;

const SCREENSHOT_SETTLE_FRAMES: usize = 16;
const SCREENSHOT_FRAME_DT_SECS: f32 = 1.0 / 60.0;

/// 단일 프레임 상태를 16프레임(~266ms) 진행시켜 전환 애니메이션·레이아웃 안정화 후 PNG 파일로 저장합니다.
fn save_frame_png(session: &mut EngineSession, dir: &Path, file_name: &str) {
    for _ in 0..SCREENSHOT_SETTLE_FRAMES {
        session.step_frame(SCREENSHOT_FRAME_DT_SECS);
    }
    let (w, h) = session
        .renderer
        .framebuffer_dimensions()
        .expect("ForceTinySkia framebuffer dimensions must exist");
    let rgba = session
        .renderer
        .framebuffer_rgba()
        .expect("ForceTinySkia framebuffer rgba must exist");
    let out_path = dir.join(file_name);
    image::save_buffer(&out_path, rgba, w, h, image::ColorType::Rgba8)
        .expect("screenshot PNG save failed");
}

fn switch_theme(session: &mut EngineSession, state: &ShowcaseState, theme: ThemePack) {
    state.theme.select_theme(theme);
    let _ = session.step_frame(SCREENSHOT_FRAME_DT_SECS);
}

fn dump_material_pages_and_categories(
    session: &mut EngineSession,
    state: &ShowcaseState,
    dir: &Path,
) {
    switch_theme(session, state, ThemePack::Material);
    for cat_idx in 0..=5 {
        let cat = ComponentCategory::from_index(cat_idx);
        state.nav.select_category(cat);
        save_frame_png(
            session,
            dir,
            &format!("cat{}_{}_material.png", cat_idx, cat.as_slug()),
        );
    }
    state.nav.select_page(ShowcasePage::Viewport3d);
    save_frame_png(session, dir, "page_3d_material.png");

    state.nav.select_page(ShowcasePage::Charts);
    for (tab, name) in [
        (ChartDemoTab::Stock50k, "page_charts_stock_material.png"),
        (ChartDemoTab::StylePacks, "page_charts_style_material.png"),
        (ChartDemoTab::BiPivot, "page_charts_pivot_material.png"),
        (ChartDemoTab::Charts3d, "page_charts_3d_material.png"),
    ] {
        state.charts.set_tab(tab);
        save_frame_png(session, dir, name);
    }
    state.nav.select_page(ShowcasePage::Components);
}

fn dump_material_overlays(session: &mut EngineSession, state: &ShowcaseState, dir: &Path) {
    switch_theme(session, state, ThemePack::Material);
    state.nav.select_category(ComponentCategory::Containment);

    state.overlays.open(ActiveOverlay::SyncDialog);
    save_frame_png(session, dir, "overlay_dialog_material.png");
    state.overlays.close();

    state.overlays.open(ActiveOverlay::BottomSheet);
    save_frame_png(session, dir, "overlay_bottom_sheet_material.png");
    state.overlays.close();

    state.overlays.open(ActiveOverlay::SideSheet);
    save_frame_png(session, dir, "overlay_side_sheet_material.png");
    state.overlays.close();

    state.overlays.open(ActiveOverlay::SearchOverlay);
    save_frame_png(session, dir, "overlay_search_material.png");
    state.overlays.close();
}

fn dump_tailwind_shots(session: &mut EngineSession, state: &ShowcaseState, dir: &Path) {
    switch_theme(session, state, ThemePack::Tailwind);
    for cat in [
        ComponentCategory::Actions,
        ComponentCategory::Containment,
        ComponentCategory::Selection,
    ] {
        state.nav.select_category(cat);
        save_frame_png(session, dir, &format!("cat_{}_tailwind.png", cat.as_slug()));
    }
    state.theme.select_color_pack(8);
    state.theme.set_custom_seed_hue(145);
    save_frame_png(session, dir, "custom_oklch_hue_145.png");
    state.theme.select_color_pack(0);
}

/// 초기 Component 페이지 화면 1프레임을 PNG 파일(`--snapshot <path>`)로 저장합니다.
pub(crate) fn dump_single_snapshot(out_path: &Path) {
    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(parent);
    }
    let (mut session, _) = super::build_gallery_session(RenderBackendPreference::ForceTinySkia);
    let dir = out_path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = out_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("snapshot.png");
    save_frame_png(&mut session, dir, file_name);
}

/// 모든 주요 페이지·카테고리·순수 CSS 테마·오버레이 상태를 PNG로 저장해 시각적 검증을 수행합니다.
pub(crate) fn dump_gallery_screenshots(dir: &Path) {
    if let Err(err) = std::fs::create_dir_all(dir) {
        panic!(
            "failed to create screenshot directory {}: {err}",
            dir.display()
        );
    }
    let (mut session, state) = super::build_gallery_session(RenderBackendPreference::ForceTinySkia);
    save_frame_png(&mut session, dir, "default_components_light.png");

    state.theme.set_color_scheme_mode(ColorSchemeMode::Dark);
    session
        .tree
        .set_color_scheme_preference(state.theme.current_color_scheme_pref());
    save_frame_png(&mut session, dir, "components_dark.png");

    state.theme.set_color_scheme_mode(ColorSchemeMode::Light);
    session
        .tree
        .set_color_scheme_preference(state.theme.current_color_scheme_pref());
    dump_material_pages_and_categories(&mut session, &state, dir);
    dump_material_overlays(&mut session, &state, dir);
    dump_tailwind_shots(&mut session, &state, dir);
    println!(
        "[component_gallery] dumped gallery screenshots to {}",
        dir.display()
    );
}
