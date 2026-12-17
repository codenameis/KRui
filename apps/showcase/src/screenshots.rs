//! 오프스크린 PNG 스크린샷 덤프 도구 (`krui-showcase --screenshots <dir>`).

use super::services::{
    ActiveOverlay, ChartDemoTab, ColorSchemeMode, ComponentCategory, ShowcasePage,
    ShowcaseServices, ThemePack,
};
use krui::{EngineSession, RenderBackendPreference};
use std::path::Path;

const SCREENSHOT_SETTLE_FRAMES: usize = 16;
const SCREENSHOT_FRAME_DT_SECS: f32 = 1.0 / 60.0;

/// 단일 프레임 상태를 16프레임(~266ms) 진행시켜 전환 애니메이션·레이아웃 안정화 후 PNG 파일로 저장합니다.
fn save_frame_png(session: &mut EngineSession, dir: &Path, file_name: &str) -> Result<(), String> {
    for _ in 0..SCREENSHOT_SETTLE_FRAMES {
        super::step_showcase_frame(session, SCREENSHOT_FRAME_DT_SECS);
    }
    let (w, h) = session
        .renderer
        .framebuffer_dimensions()
        .ok_or_else(|| "ForceTinySkia framebuffer dimensions must exist".to_string())?;
    let rgba = session
        .renderer
        .framebuffer_rgba()
        .ok_or_else(|| "ForceTinySkia framebuffer rgba must exist".to_string())?;
    let out_path = dir.join(file_name);
    image::save_buffer(&out_path, rgba, w, h, image::ColorType::Rgba8)
        .map_err(|e| format!("screenshot PNG save failed (`{}`): {e}", out_path.display()))
}

fn switch_theme(session: &mut EngineSession, services: &ShowcaseServices, theme: ThemePack) {
    services.shell.select_theme_pack(theme);
    let _ = super::step_showcase_frame(session, SCREENSHOT_FRAME_DT_SECS);
}

fn dump_material_pages_and_categories(
    session: &mut EngineSession,
    services: &ShowcaseServices,
    dir: &Path,
) -> Result<(), String> {
    switch_theme(session, services, ThemePack::Material);
    for cat_idx in 0..=5 {
        let cat = ComponentCategory::from_index(cat_idx);
        services.shell.select_category(cat);
        save_frame_png(
            session,
            dir,
            &format!("cat{}_{}_material.png", cat_idx, cat.as_slug()),
        )?;
    }
    services.shell.select_page(ShowcasePage::Viewport3d);
    save_frame_png(session, dir, "page_3d_material.png")?;

    services.shell.select_page(ShowcasePage::Charts);
    for (tab, name) in [
        (ChartDemoTab::Stock50k, "page_charts_stock_material.png"),
        (ChartDemoTab::StylePacks, "page_charts_style_material.png"),
        (ChartDemoTab::BiPivot, "page_charts_pivot_material.png"),
        (ChartDemoTab::Charts3d, "page_charts_3d_material.png"),
    ] {
        services.shell.select_chart_tab(tab);
        save_frame_png(session, dir, name)?;
    }
    services.shell.select_page(ShowcasePage::Components);
    Ok(())
}

fn dump_material_overlays(
    session: &mut EngineSession,
    services: &ShowcaseServices,
    dir: &Path,
) -> Result<(), String> {
    switch_theme(session, services, ThemePack::Material);
    services
        .shell
        .select_category(ComponentCategory::Containment);

    services.shell.open_overlay(ActiveOverlay::SyncDialog);
    save_frame_png(session, dir, "overlay_dialog_material.png")?;
    services.shell.close_overlay();

    services.shell.open_overlay(ActiveOverlay::BottomSheet);
    save_frame_png(session, dir, "overlay_bottom_sheet_material.png")?;
    services.shell.close_overlay();

    services.shell.open_overlay(ActiveOverlay::SideSheet);
    save_frame_png(session, dir, "overlay_side_sheet_material.png")?;
    services.shell.close_overlay();

    services.shell.open_overlay(ActiveOverlay::SearchOverlay);
    save_frame_png(session, dir, "overlay_search_material.png")?;
    services.shell.close_overlay();
    Ok(())
}

fn dump_tailwind_shots(
    session: &mut EngineSession,
    services: &ShowcaseServices,
    dir: &Path,
) -> Result<(), String> {
    switch_theme(session, services, ThemePack::Tailwind);
    for cat in [
        ComponentCategory::Actions,
        ComponentCategory::Containment,
        ComponentCategory::Selection,
    ] {
        services.shell.select_category(cat);
        save_frame_png(session, dir, &format!("cat_{}_tailwind.png", cat.as_slug()))?;
    }
    services.shell.select_color_pack(8);
    services.shell.set_custom_seed_hue(145);
    save_frame_png(session, dir, "custom_oklch_hue_145.png")?;
    services.shell.select_color_pack(0);
    Ok(())
}

/// 초기 Component 페이지 화면 1프레임을 PNG 파일(`--snapshot <path>`)로 저장합니다.
pub(crate) fn dump_single_snapshot(out_path: &Path) -> Result<(), String> {
    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(parent);
    }
    let (mut session, _, _) = super::build_gallery_session(RenderBackendPreference::ForceTinySkia);
    let dir = out_path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = out_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("snapshot.png");
    save_frame_png(&mut session, dir, file_name)
}

/// 모든 주요 페이지·카테고리·순수 CSS 테마·오버레이 상태를 PNG로 저장해 시각적 검증을 수행합니다.
pub(crate) fn dump_gallery_screenshots(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|err| {
        format!(
            "failed to create screenshot directory {}: {err}",
            dir.display()
        )
    })?;
    let (mut session, services, _) =
        super::build_gallery_session(RenderBackendPreference::ForceTinySkia);
    save_frame_png(&mut session, dir, "default_components_light.png")?;

    services.shell.set_color_scheme_mode(ColorSchemeMode::Dark);
    session
        .tree
        .set_color_scheme_preference(ColorSchemeMode::Dark.preference());
    save_frame_png(&mut session, dir, "components_dark.png")?;

    services.shell.set_color_scheme_mode(ColorSchemeMode::Light);
    session
        .tree
        .set_color_scheme_preference(ColorSchemeMode::Light.preference());
    dump_material_pages_and_categories(&mut session, &services, dir)?;
    dump_material_overlays(&mut session, &services, dir)?;
    dump_tailwind_shots(&mut session, &services, dir)?;
    println!(
        "[component_gallery] dumped gallery screenshots to {}",
        dir.display()
    );
    Ok(())
}
