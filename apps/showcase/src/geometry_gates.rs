//! 헤드리스 기하·실측 레퍼런스 정합 게이트 (`G1(5)`).

use super::dom_probe::{find_id, rect_of, req, FRAME_DT_120HZ};
use super::services::{
    ActiveOverlay, ColorSchemeMode, ComponentCategory, ShowcaseServices, ThemePack,
};
use super::{step_showcase_frame, WINDOW_HEIGHT, WINDOW_WIDTH};
use krui::{DrawPrimitive, EngineSession, LayoutRect, PaintScene, RasterizedGlyph};

const CENTER_TOL_PX: f32 = 1.0;
const REF_TOL_PX: f32 = 2.0;
const TAB_HORIZONTAL_PAD_PX: f32 = 8.0;

struct ReferenceCoreSpec {
    measured_sections: usize,
    total_sections: usize,
    measured_doc_pages: usize,
    total_doc_pages: usize,
    rail_width: f32,
    pill_width: f32,
    pill_height: f32,
    rail_label_font_px: f32,
    rail_label_line_height: f32,
    tabbar_height: f32,
    hero_padding_px: f32,
    title_line_height: f32,
}

fn extract_json_number(haystack: &str, key: &str) -> Result<f32, String> {
    let pat = format!("\"{key}\":");
    let kpos = haystack
        .find(&pat)
        .ok_or_else(|| format!("missing `{key}` in m3_core_spec.json"))?
        + pat.len();
    let token: String = haystack[kpos..]
        .trim_start()
        .chars()
        .skip_while(|c| *c == '"')
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    token
        .parse::<f32>()
        .map_err(|e| format!("invalid `{key}` in m3_core_spec.json: {e}"))
}

fn load_reference_core_spec() -> Result<ReferenceCoreSpec, String> {
    let raw = include_str!("../reference/m3_core_spec.json");
    Ok(ReferenceCoreSpec {
        measured_sections: extract_json_number(raw, "measured_sections")? as usize,
        total_sections: extract_json_number(raw, "total_sections")? as usize,
        measured_doc_pages: extract_json_number(raw, "measured_doc_pages")? as usize,
        total_doc_pages: extract_json_number(raw, "total_doc_pages")? as usize,
        rail_width: extract_json_number(raw, "rail_width")?,
        pill_width: extract_json_number(raw, "pill_width")?,
        pill_height: extract_json_number(raw, "pill_height")?,
        rail_label_font_px: extract_json_number(raw, "rail_label_font_px")?,
        rail_label_line_height: extract_json_number(raw, "rail_label_line_height")?,
        tabbar_height: extract_json_number(raw, "tabbar_height")?,
        hero_padding_px: extract_json_number(raw, "hero_padding_px")?,
        title_line_height: extract_json_number(raw, "title_line_height")?,
    })
}

fn center_of(r: LayoutRect) -> (f32, f32) {
    (r.x + 0.5 * r.width, r.y + 0.5 * r.height)
}

fn find_inner_svg_rect(scene: &PaintScene, container: LayoutRect) -> Option<LayoutRect> {
    scene.primitives.iter().find_map(|p| {
        if let DrawPrimitive::CanvasBatch { viewport, .. } = p {
            let (cx, cy) = center_of(*viewport);
            let inside = cx >= container.x - 1.0
                && cx <= container.x + container.width + 1.0
                && cy >= container.y - 1.0
                && cy <= container.y + container.height + 1.0
                && viewport.width <= container.width + 1.0
                && viewport.height <= container.height + 1.0;
            if inside {
                return Some(*viewport);
            }
        }
        None
    })
}

fn verify_rail_alignment(session: &EngineSession) -> Result<(), String> {
    let rail = rect_of(session, "main-site-rail")?;
    let (rail_cx, _) = center_of(rail);
    let mut max_dx = 0.0_f32;
    for idx in 0..=2 {
        let pill = rect_of(session, &format!("rail-pill-{idx}"))?;
        let label = rect_of(session, &format!("rail-label-{idx}"))?;
        let (pill_cx, _) = center_of(pill);
        let (label_cx, _) = center_of(label);
        let dx = (label_cx - pill_cx).abs();
        max_dx = max_dx.max(dx);
        assert!(
            dx <= CENTER_TOL_PX,
            "Rail item {idx} label/pill center delta > {CENTER_TOL_PX}px"
        );
        assert!(
            (pill_cx - rail_cx).abs() <= CENTER_TOL_PX,
            "Rail item {idx} pill_cx != rail_cx"
        );
    }
    println!("[component_gallery] Gate 1 (Rail center): max |label_cx - pill_cx| = {max_dx:.2}px");
    Ok(())
}

fn verify_single_category_tab(
    scene: &PaintScene,
    session: &EngineSession,
    idx: usize,
    slug: &str,
) -> Result<f32, String> {
    let tab_id = format!("cat-tab-{slug}");
    let lbl_id = format!("cat-tab-label-{idx}");
    let tab = rect_of(session, &tab_id)?;
    let lbl = rect_of(session, &lbl_id)?;
    let svg = find_inner_svg_rect(scene, tab)
        .ok_or_else(|| format!("{tab_id} missing Material Symbol <svg> CanvasBatch"))?;
    let (tab_cx, tab_cy) = center_of(tab);
    let (_, svg_cy) = center_of(svg);
    let (_, lbl_cy) = center_of(lbl);
    let group_cx = 0.5 * (svg.x + (lbl.x + lbl.width));
    assert!(
        (svg_cy - tab_cy).abs() <= CENTER_TOL_PX && (lbl_cy - tab_cy).abs() <= CENTER_TOL_PX,
        "{tab_id}: vertical center mismatch"
    );
    assert!(
        (group_cx - tab_cx).abs() <= CENTER_TOL_PX,
        "{tab_id}: horizontal center mismatch"
    );
    assert!(
        svg.x >= tab.x + TAB_HORIZONTAL_PAD_PX - 0.5
            && lbl.x + lbl.width <= tab.x + tab.width - TAB_HORIZONTAL_PAD_PX + 0.5,
        "{tab_id} content overflows tab content box"
    );
    Ok((svg_cy - tab_cy)
        .abs()
        .max((lbl_cy - tab_cy).abs())
        .max((group_cx - tab_cx).abs()))
}

fn verify_category_tabs_alignment_and_padding(session: &mut EngineSession) -> Result<(), String> {
    let (scene, _) = session.tree.build_paint_scene(WINDOW_WIDTH, WINDOW_HEIGHT);
    let mut max_err = 0.0_f32;
    for (idx, slug) in [
        "actions",
        "communication",
        "containment",
        "navigation",
        "selection",
        "text-inputs",
    ]
    .iter()
    .enumerate()
    {
        max_err = max_err.max(verify_single_category_tab(&scene, session, idx, slug)?);
    }
    println!(
        "[component_gallery] Gate 2 (Category tabs center): max center delta = {max_err:.2}px"
    );
    Ok(())
}

fn assert_svg_centered_in(
    scene: &PaintScene,
    session: &EngineSession,
    id: &str,
) -> Result<f32, String> {
    let btn = rect_of(session, id)?;
    let svg = find_inner_svg_rect(scene, btn)
        .ok_or_else(|| format!("{id} missing inner <svg> CanvasBatch"))?;
    let (bx, by) = center_of(btn);
    let (sx, sy) = center_of(svg);
    let err = (sx - bx).abs().max((sy - by).abs());
    assert!(
        err <= CENTER_TOL_PX,
        "{id}: icon center != container center"
    );
    Ok(err)
}

fn verify_fab_and_icon_button_centering(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    services.shell.select_category(ComponentCategory::Actions);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let (scene, _) = session.tree.build_paint_scene(WINDOW_WIDTH, WINDOW_HEIGHT);
    let mut max_err = 0.0_f32;
    for id in [
        "global-search-trigger",
        "rail-motion-toggle",
        "rail-dark-toggle",
        "fab-sm-primary",
        "fab-md-secondary",
        "fab-lg-tertiary",
        "icon-fav-standard",
        "icon-fav-filled",
        "icon-bm-tonal",
        "icon-bm-outlined",
    ] {
        max_err = max_err.max(assert_svg_centered_in(&scene, session, id)?);
    }
    let lg_fab = rect_of(session, "fab-lg-tertiary")?;
    assert!(
        (lg_fab.width - 96.0).abs() <= REF_TOL_PX && (lg_fab.height - 96.0).abs() <= REF_TOL_PX,
        "Large FAB must match M3 96dp spec: got {}x{}",
        lg_fab.width,
        lg_fab.height
    );
    println!(
        "[component_gallery] Gate 3 (FAB & IconButton center): max center delta = {max_err:.2}px"
    );
    Ok(())
}

fn glyph_run_bounds(
    origin_x: f32,
    origin_y: f32,
    glyphs: &[RasterizedGlyph],
) -> (f32, f32, f32, f32) {
    let min_x = glyphs
        .iter()
        .map(|g| origin_x + g.x)
        .fold(f32::INFINITY, f32::min);
    let max_x = glyphs
        .iter()
        .map(|g| origin_x + g.x + g.width as f32)
        .fold(f32::NEG_INFINITY, f32::max);
    let min_y = glyphs
        .iter()
        .map(|g| origin_y + g.y)
        .fold(f32::INFINITY, f32::min);
    let max_y = glyphs
        .iter()
        .map(|g| origin_y + g.y + g.height as f32)
        .fold(f32::NEG_INFINITY, f32::max);
    (min_x, max_x, min_y, max_y)
}

fn assert_glyphs_inside_box_from(
    scene: &PaintScene,
    id: &str,
    r: LayoutRect,
    pad_x: f32,
    start_idx: usize,
) {
    let scale = scene.scale_factor.max(1.0);
    let mut found_text = false;
    for prim in &scene.primitives[start_idx..] {
        let DrawPrimitive::TextGlyphs {
            origin_x,
            origin_y,
            glyphs,
            ..
        } = prim
        else {
            continue;
        };
        if glyphs.is_empty()
            || *origin_x < r.x - 1.0
            || *origin_x > r.x + r.width + 1.0
            || *origin_y < r.y - 1.0
            || *origin_y > r.y + r.height + 1.0
        {
            continue;
        }
        found_text = true;
        let (min_gx, max_raw_x, min_gy, max_raw_y) = glyph_run_bounds(*origin_x, *origin_y, glyphs);
        let max_gx = min_gx + (max_raw_x - min_gx) / scale;
        let max_gy = min_gy + (max_raw_y - min_gy) / scale;
        assert!(
            min_gx >= r.x + pad_x - 1.5
                && max_gx <= r.x + r.width - pad_x + 1.5
                && min_gy >= r.y
                && max_gy <= r.y + r.height,
            "{id}: text [{min_gx:.1}..{max_gx:.1}, {min_gy:.1}..{max_gy:.1}] overflows box"
        );
    }
    assert!(
        found_text,
        "{id}: expected rendered TextGlyphs inside control"
    );
}

fn ensure_control_in_viewport(session: &mut EngineSession, id: &str) -> Result<(), String> {
    let nid = find_id(session, id)?;
    super::dom_probe::ensure_node_visible_in_viewport(session, nid)
}

fn verify_sync_dialog_text_unclipped(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    services.shell.open_overlay(ActiveOverlay::SyncDialog);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let _ = step_showcase_frame(session, 0.45);
    let (dlg_scene, _) = session.tree.build_paint_scene(WINDOW_WIDTH, WINDOW_HEIGHT);
    let dlg_rect = rect_of(session, "sync-dialog")?;
    let dlg_bg_idx = req(
        dlg_scene.primitives.iter().position(|p| {
            matches!(p, DrawPrimitive::StyledBox { rect, .. }
                if (rect.x - dlg_rect.x).abs() <= 1.0 && (rect.y - dlg_rect.y).abs() <= 1.0
                    && (rect.width - dlg_rect.width).abs() <= 1.0
                    && (rect.height - dlg_rect.height).abs() <= 1.0)
        }),
        "missing StyledBox for sync-dialog",
    )?;
    assert_glyphs_inside_box_from(&dlg_scene, "sync-dialog", dlg_rect, 16.0, dlg_bg_idx + 1);
    services.shell.close_overlay();
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    let _ = step_showcase_frame(session, 0.30);
    Ok(())
}

fn verify_text_unclipped_across_controls(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    services.shell.select_category(ComponentCategory::Actions);
    let vp_id = find_id(session, "m3-doc-viewport")?;
    let _ = session.tree.set_scroll_offsets(vp_id, 0.0, 0.0);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    for (id, pad_x) in [
        ("btn-demo-filled", 12.0),
        ("btn-demo-tonal", 12.0),
        ("btn-demo-outlined", 12.0),
        ("fab-ext-primary", 12.0),
        ("rail-scheme-mode-btn", 6.0),
        ("toc-theme-material", 8.0),
        ("toc-theme-tailwind", 8.0),
        ("seg-density-0", 8.0),
        ("seg-density-1", 8.0),
        ("seg-density-2", 8.0),
        ("micl-seg-day", 10.0),
        ("micl-seg-week", 10.0),
        ("micl-seg-month", 10.0),
    ] {
        ensure_control_in_viewport(session, id)?;
        let (scene, _) = session.tree.build_paint_scene(WINDOW_WIDTH, WINDOW_HEIGHT);
        assert_glyphs_inside_box_from(&scene, id, rect_of(session, id)?, pad_x, 0);
    }
    verify_sync_dialog_text_unclipped(session, services)?;
    verify_before_state_layer_and_selection(session, services)?;
    println!("[component_gallery] Gate 4 (Text unclipped + ::before state layer): 14 controls + modal verified");
    Ok(())
}

fn verify_before_state_layer_and_selection(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    ensure_control_in_viewport(session, "micl-seg-day")?;
    let seg = rect_of(session, "micl-seg-day")?;
    let _ = session
        .tree
        .dispatch_pointer_down(seg.x + 12.0, seg.y + 16.0);
    let (press_scene, relayout) = session.tree.build_paint_scene(WINDOW_WIDTH, WINDOW_HEIGHT);
    let _ = session.tree.dispatch_pointer_up();
    let has_before = press_scene.primitives.iter().any(|p| {
        matches!(
            p,
            DrawPrimitive::StyledBox { rect, radial_gradient: Some(_), .. }
                if (rect.x - seg.x).abs() <= 2.0 && (rect.y - seg.y).abs() <= 2.0
        )
    });
    assert!(
        !relayout && has_before,
        "D10 ::before state layer must render without relayout"
    );
    services.shell.select_category(ComponentCategory::Selection);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);
    assert!(session.tree.find_by_id("chk-auto-save").is_some());
    assert!(session.tree.find_by_id("gallery-date-picker").is_some());
    assert!(session.tree.find_by_id("slider-master-vol").is_some());
    let title_nid = find_id(session, "m3-doc-title")?;
    assert!(
        !session
            .tree
            .node_text(title_nid)
            .unwrap_or_default()
            .is_empty(),
        "category title must stay populated"
    );
    Ok(())
}

fn verify_reference_pairs(spec: &ReferenceCoreSpec, pairs: [(&str, f32, f32); 8]) -> f32 {
    let mut max_err = 0.0_f32;
    for (name, actual, expected) in pairs {
        let diff = (actual - expected).abs();
        max_err = max_err.max(diff);
        assert!(
            diff <= REF_TOL_PX,
            "Reference `{name}` mismatch: actual={actual:.2}px vs m3={expected:.2}px"
        );
    }
    let _ = spec;
    max_err
}

fn verify_reference_dimensions(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    let spec = load_reference_core_spec()?;
    let unmeasured = (spec.total_sections - spec.measured_sections)
        + (spec.total_doc_pages - spec.measured_doc_pages);
    println!(
        "[component_gallery] Reference Spec Coverage: sections={}/{}, doc_pages={}/{}, unmeasured={}",
        spec.measured_sections, spec.total_sections, spec.measured_doc_pages, spec.total_doc_pages, unmeasured
    );
    assert_eq!(unmeasured, 0, "expected 0 unmeasured m3.material.io pages");
    assert!((spec.rail_label_font_px - 12.0).abs() <= REF_TOL_PX);
    services
        .shell
        .select_category(ComponentCategory::Containment);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);

    let (rail, pill, lbl) = (
        rect_of(session, "main-site-rail")?,
        rect_of(session, "rail-pill-0")?,
        rect_of(session, "rail-label-0")?,
    );
    let (header, title, tabs) = (
        rect_of(session, "m3-doc-header")?,
        rect_of(session, "m3-doc-title")?,
        rect_of(session, "m3-doc-tabs")?,
    );
    let max_ref_err = verify_reference_pairs(
        &spec,
        [
            ("rail_width", rail.width, spec.rail_width),
            ("pill_width", pill.width, spec.pill_width),
            ("pill_height", pill.height, spec.pill_height),
            ("rail_label_height", lbl.height, spec.rail_label_line_height),
            ("tabbar_height", tabs.height, spec.tabbar_height),
            (
                "header_padding_top",
                title.y - header.y,
                spec.hero_padding_px,
            ),
            (
                "header_padding_left",
                title.x - header.x,
                spec.hero_padding_px,
            ),
            ("title_typescale_lh", title.height, spec.title_line_height),
        ],
    );
    println!("[component_gallery] Gate 5 (Reference dimensions): max |actual - m3.material.io| = {max_ref_err:.2}px");
    Ok(())
}

/// 모든 갤러리 기하·정렬·레퍼런스 치수 게이트를 실행합니다.
pub(crate) fn verify_gallery_geometry_gates(
    session: &mut EngineSession,
    services: &ShowcaseServices,
) -> Result<(), String> {
    session.resize(WINDOW_WIDTH, WINDOW_HEIGHT);
    services.shell.select_theme_pack(ThemePack::Material);
    services.shell.set_color_scheme_mode(ColorSchemeMode::Light);
    session
        .tree
        .set_color_scheme_preference(ColorSchemeMode::Light.preference());
    services
        .shell
        .select_category(ComponentCategory::Containment);
    let _ = step_showcase_frame(session, FRAME_DT_120HZ);

    verify_reference_dimensions(session, services)?;
    verify_rail_alignment(session)?;
    verify_category_tabs_alignment_and_padding(session)?;
    verify_fab_and_icon_button_centering(session, services)?;
    verify_text_unclipped_across_controls(session, services)?;

    services
        .shell
        .set_color_scheme_mode(ColorSchemeMode::System);
    session
        .tree
        .set_color_scheme_preference(ColorSchemeMode::System.preference());
    Ok(())
}
