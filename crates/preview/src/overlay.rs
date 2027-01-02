//! Studio gizmo, box-model, dimension badge, and debug overlay painter appended to `PaintScene`.

use crate::device_frame::PreviewOverlayFlags;
use crate::mounter::PreviewNodeMeta;
use crate::panel_wire::PreviewDiagnostic;
use crate::studio_inspector::{BoxModelGeometry, StudioInspectorState};
use krui_core::ViewTree;
use krui_scene::{
    ClipEntry, DecodedGlyphBitmap, DrawPrimitive, InlineGlyphSource, PaintScene, PositionedGlyph,
};
use krui_style::{Affine2, Color, FontFamilyStack, LayoutRect, TextStyle};
use krui_text::{ShapedTextLayout, TextEngine};
use krui_ui_types::NodeId;
use std::collections::HashMap;
use std::sync::Arc;

const HOVER_BORDER: Color = Color::rgba(56, 189, 248, 210);
const HOVER_FILL: Color = Color::rgba(56, 189, 248, 10);
const MARGIN_FILL: Color = Color::rgba(249, 115, 22, 16);
const MARGIN_BORDER: Color = Color::rgba(249, 115, 22, 120);
const PADDING_FILL: Color = Color::rgba(34, 197, 94, 16);
const SELECTED_BORDER: Color = Color::rgb(59, 130, 246);
const SECONDARY_FILL: Color = Color::rgba(168, 85, 247, 12);
const SECONDARY_BORDER: Color = Color::rgba(168, 85, 247, 150);
const BADGE_BG: Color = Color::rgba(15, 23, 42, 232);
const BADGE_FG: Color = Color::rgb(241, 245, 249);
const ERR_BG: Color = Color::rgba(127, 29, 29, 240);
const ERR_BORDER: Color = Color::rgb(248, 113, 113);
const ERR_FG: Color = Color::rgb(254, 226, 226);

/// Color palette for a rendered studio overlay badge pill.
#[derive(Clone, Copy)]
struct BadgePalette {
    bg: Color,
    border: Color,
    fg: Color,
}

/// Appends hover/selection box-model rings, repeated-match outlines, badge text, and debug overlays.
pub struct OverlayContext<'a> {
    pub tree: &'a ViewTree,
    pub node_meta: &'a HashMap<NodeId, PreviewNodeMeta>,
    pub inspector: &'a StudioInspectorState,
    pub overlays: PreviewOverlayFlags,
    pub diagnostic: Option<&'a PreviewDiagnostic>,
    pub last_frame_us: u128,
    pub external_hud: bool,
    pub root_component_tag: Option<&'a str>,
}

pub fn draw_studio_overlays(
    scene: &mut PaintScene,
    text_engine: &mut TextEngine,
    ctx: &OverlayContext<'_>,
) {
    if ctx.overlays.hit() {
        for snap in ctx
            .tree
            .inspect_tree()
            .into_iter()
            .filter(|s| s.is_interactive)
        {
            push_box(
                scene,
                snap.world_rect,
                Color::rgba(56, 189, 248, 24),
                HOVER_BORDER,
                1.0,
            );
        }
    }

    if ctx.overlays.guides() && ctx.inspector.pick_mode {
        for &sec_id in &ctx.inspector.secondary_matches {
            if let Some(snap) = ctx.tree.inspect_node(sec_id) {
                push_box(
                    scene,
                    snap.world_rect,
                    SECONDARY_FILL,
                    SECONDARY_BORDER,
                    1.0,
                );
            }
        }

        if let Some(hov_id) = ctx.inspector.hovered
            && ctx.inspector.selected != Some(hov_id)
            && let Some(snap) = ctx.tree.inspect_node(hov_id)
        {
            push_box(scene, snap.world_rect, HOVER_FILL, HOVER_BORDER, 1.0);
        }

        if let Some(sel_id) = ctx.inspector.selected {
            draw_selected_overlay(scene, text_engine, ctx, sel_id);
        }
    }

    if ctx.overlays.fps() || ctx.overlays.relayout() {
        let mut parts = Vec::new();
        if ctx.overlays.fps() {
            let fps = if ctx.last_frame_us > 0 {
                (1_000_000.0 / (ctx.last_frame_us as f64)).min(999.0) as u32
            } else {
                120
            };
            parts.push(format!("{fps} FPS ({} us)", ctx.last_frame_us));
        }
        if ctx.overlays.relayout() {
            parts.push(format!("relayouts: {}", ctx.tree.relayout_passes()));
        }
        let rect = LayoutRect {
            x: 12.0,
            y: 12.0,
            width: 260.0,
            height: 24.0,
        };
        let palette = BadgePalette {
            bg: BADGE_BG,
            border: HOVER_BORDER,
            fg: HOVER_BORDER,
        };
        push_badge(scene, text_engine, rect, palette, &parts.join(" | "));
    }

    if let Some(diag) = ctx.diagnostic {
        let msg = format!(
            "{}:{}:{} — {}",
            short_name(&diag.file),
            diag.line,
            diag.column,
            diag.message
        );
        let max_w = (scene.width as f32).max(1.0);
        let rect = LayoutRect {
            x: 12.0,
            y: 12.0,
            width: (max_w - 24.0).max(max_w.min(48.0)),
            height: 36.0,
        };
        let palette = BadgePalette {
            bg: ERR_BG,
            border: ERR_BORDER,
            fg: ERR_FG,
        };
        push_badge(scene, text_engine, rect, palette, &msg);
    }
}

fn has_nonzero_edges(edges: [f32; 4]) -> bool {
    edges.iter().any(|e| e.is_finite() && *e > 0.5)
}

fn push_edge_frame(scene: &mut PaintScene, outer: LayoutRect, inner: LayoutRect, fill: Color) {
    let right_x = inner.x + inner.width;
    let bottom_y = inner.y + inner.height;
    let outer_right = outer.x + outer.width;
    let outer_bottom = outer.y + outer.height;
    let strips = [
        LayoutRect {
            x: outer.x,
            y: outer.y,
            width: outer.width,
            height: (inner.y - outer.y).max(0.0),
        },
        LayoutRect {
            x: outer.x,
            y: bottom_y,
            width: outer.width,
            height: (outer_bottom - bottom_y).max(0.0),
        },
        LayoutRect {
            x: outer.x,
            y: inner.y,
            width: (inner.x - outer.x).max(0.0),
            height: inner.height.max(0.0),
        },
        LayoutRect {
            x: right_x,
            y: inner.y,
            width: (outer_right - right_x).max(0.0),
            height: inner.height.max(0.0),
        },
    ];
    for strip in strips {
        push_box(scene, strip, fill, Color::TRANSPARENT, 0.0);
    }
}

fn place_dimension_badge(
    target: LayoutRect,
    badge_w: f32,
    scene_w: f32,
    scene_h: f32,
    top_inset: f32,
) -> LayoutRect {
    const BADGE_H: f32 = 20.0;
    const GAP: f32 = 4.0;
    let clamped_w = badge_w.min((scene_w - 8.0).max(40.0));
    if !target.x.is_finite() || !target.y.is_finite() || !target.height.is_finite() {
        return LayoutRect {
            x: 4.0,
            y: top_inset,
            width: clamped_w,
            height: BADGE_H,
        };
    }
    let x = target.x.clamp(4.0, (scene_w - clamped_w - 4.0).max(4.0));
    let y = if target.y >= top_inset + BADGE_H + 2.0 {
        target.y - BADGE_H - 2.0
    } else if target.y + target.height + BADGE_H + GAP <= scene_h {
        target.y + target.height + GAP
    } else {
        top_inset
    };
    LayoutRect {
        x,
        y,
        width: clamped_w,
        height: BADGE_H,
    }
}

fn draw_selected_overlay(
    scene: &mut PaintScene,
    text_engine: &mut TextEngine,
    ctx: &OverlayContext<'_>,
    sel_id: NodeId,
) {
    let Some(snap) = ctx.tree.inspect_node(sel_id) else {
        return;
    };
    let bm = BoxModelGeometry::from_snapshot(&snap);
    // [Domain Why]: Draw margin and padding as hollow edge strips so glass interiors stay unfiltered.
    if has_nonzero_edges(bm.margin_edges) {
        push_edge_frame(scene, bm.margin_rect, bm.border_rect, MARGIN_FILL);
        push_box(
            scene,
            bm.margin_rect,
            Color::TRANSPARENT,
            MARGIN_BORDER,
            1.0,
        );
    }
    if has_nonzero_edges(bm.padding_edges) {
        push_edge_frame(scene, bm.padding_rect, bm.content_rect, PADDING_FILL);
    }
    push_box(
        scene,
        bm.border_rect,
        Color::TRANSPARENT,
        SELECTED_BORDER,
        1.5,
    );

    if ctx.external_hud {
        return;
    }

    let comp_suffix = ctx
        .node_meta
        .get(&sel_id)
        .and_then(|m| m.component_tag.as_deref())
        .filter(|&c| Some(c) != ctx.root_component_tag)
        .map_or_else(String::new, |c| format!(" [{c}]"));
    let label = format!(
        "<{}>{comp_suffix} {}×{}",
        snap.tag,
        snap.world_rect.width.round() as i32,
        snap.world_rect.height.round() as i32
    );
    let scale = sanitize_overlay_scale(scene.scale_factor);
    let style = badge_text_style();
    let max_text_w = (scene.width as f32 - 20.0).max(36.0);
    let shaped = fit_badge_text(text_engine, &label, &style, max_text_w, scale);
    let badge_w = (shaped.measured_width + 12.0).clamp(48.0, (scene.width as f32 - 8.0).max(48.0));
    let top_inset = if ctx.diagnostic.is_some() {
        52.0
    } else if ctx.overlays.fps() || ctx.overlays.relayout() {
        40.0
    } else {
        4.0
    };
    let badge_rect = place_dimension_badge(
        snap.world_rect,
        badge_w,
        scene.width as f32,
        scene.height as f32,
        top_inset,
    );
    let palette = BadgePalette {
        bg: BADGE_BG,
        border: SELECTED_BORDER,
        fg: BADGE_FG,
    };
    emit_shaped_badge(scene, badge_rect, palette, &shaped);
}

fn push_box(scene: &mut PaintScene, rect: LayoutRect, bg: Color, border: Color, border_width: f32) {
    push_rounded_box(scene, rect, bg, border, border_width, 0.0);
}

fn push_rounded_box(
    scene: &mut PaintScene,
    rect: LayoutRect,
    bg: Color,
    border: Color,
    border_width: f32,
    radius: f32,
) {
    if !rect.width.is_finite()
        || !rect.height.is_finite()
        || rect.width <= 0.0
        || rect.height <= 0.0
    {
        return;
    }
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect,
        clip: None,
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: bg,
        border_color: border,
        border_width,
        corner_radii: [radius; 4],
        effects: None,
    });
}

fn sanitize_overlay_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale.max(1.0)
    } else {
        1.0
    }
}

fn badge_text_style() -> TextStyle {
    TextStyle {
        font_size: 11.5,
        font_family: FontFamilyStack::default(),
        ..TextStyle::default()
    }
}

fn fit_badge_text(
    text_engine: &mut TextEngine,
    text: &str,
    style: &TextStyle,
    max_text_w: f32,
    scale: f32,
) -> ShapedTextLayout {
    let shaped = text_engine.shape_styled_text(text, style, None, scale);
    if shaped.measured_width <= max_text_w {
        return shaped;
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= 1 {
        return shaped;
    }
    let mut lo = 1usize;
    let mut hi = chars.len().saturating_sub(1);
    let mut best: Option<ShapedTextLayout> = None;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let mut candidate: String = chars[..mid].iter().collect();
        candidate.push('…');
        let attempt = text_engine.shape_styled_text(&candidate, style, None, scale);
        if attempt.measured_width <= max_text_w {
            best = Some(attempt);
            lo = mid.saturating_add(1);
        } else {
            if mid == 1 {
                break;
            }
            hi = mid.saturating_sub(1);
        }
    }
    if let Some(found) = best {
        return found;
    }
    let mut fallback = String::new();
    fallback.push(chars[0]);
    fallback.push('…');
    text_engine.shape_styled_text(&fallback, style, None, scale)
}

fn push_badge(
    scene: &mut PaintScene,
    text_engine: &mut TextEngine,
    rect: LayoutRect,
    palette: BadgePalette,
    text: &str,
) {
    let scale = sanitize_overlay_scale(scene.scale_factor);
    let style = badge_text_style();
    let max_text_w = (rect.width - 12.0).max(16.0);
    let shaped = fit_badge_text(text_engine, text, &style, max_text_w, scale);
    emit_shaped_badge(scene, rect, palette, &shaped);
}

fn emit_shaped_badge(
    scene: &mut PaintScene,
    rect: LayoutRect,
    palette: BadgePalette,
    shaped: &ShapedTextLayout,
) {
    const BADGE_RADIUS: f32 = 4.0;
    push_rounded_box(scene, rect, palette.bg, palette.border, 1.0, BADGE_RADIUS);
    let mut positioned = Vec::with_capacity(shaped.glyphs.len());
    let mut bitmaps = Vec::with_capacity(shaped.glyphs.len());
    for g in shaped.glyphs.iter() {
        positioned.push(PositionedGlyph {
            x: g.x,
            y: g.y,
            width: g.width,
            height: g.height,
            cache_key: g.cache_key,
            is_notdef: g.is_notdef,
            is_color: g.is_color,
            span_index: g.span_index,
            char_start: g.char_start,
            char_end: g.char_end,
            glyph_color: g.glyph_color,
        });
        if let Some(decoded) = krui_text::rasterize_deferred_glyph(g) {
            bitmaps.push((
                g.cache_key,
                DecodedGlyphBitmap {
                    alpha_mask: decoded.alpha_mask,
                    color_rgba: decoded.color_rgba,
                    is_color: decoded.is_color,
                },
            ));
        }
    }
    if !positioned.is_empty() {
        let origin_y = rect.y + ((rect.height - shaped.measured_height) * 0.5).max(1.0);
        scene.primitives.push(DrawPrimitive::TextGlyphs {
            origin_x: rect.x + 6.0,
            origin_y,
            clip: Some(ClipEntry::new(rect, [BADGE_RADIUS; 4]).into_arc()),
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            color: palette.fg,
            glyphs: Arc::from(positioned),
            glyph_source: Some(Arc::new(InlineGlyphSource::from_entries(bitmaps))),
        });
    }
}

fn short_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device_frame::PreviewOverlayKind;

    #[test]
    fn badge_placement_avoids_top_clip_fps_banner_and_clamps_right_edge() {
        let near_top = LayoutRect {
            x: 10.0,
            y: 4.0,
            width: 120.0,
            height: 30.0,
        };
        let below = place_dimension_badge(near_top, 140.0, 320.0, 200.0, 4.0);
        assert!(
            (below.y - 38.0).abs() < 0.1,
            "expected below badge: {below:?}"
        );

        let under_fps = LayoutRect {
            x: 10.0,
            y: 44.0,
            width: 120.0,
            height: 24.0,
        };
        let avoid_fps = place_dimension_badge(under_fps, 120.0, 320.0, 200.0, 40.0);
        assert!(
            avoid_fps.y >= 68.0,
            "expected badge below target: {avoid_fps:?}"
        );

        let mid = LayoutRect {
            x: 260.0,
            y: 80.0,
            width: 80.0,
            height: 24.0,
        };
        let above = place_dimension_badge(mid, 140.0, 320.0, 200.0, 4.0);
        assert!((above.y - 58.0).abs() < 0.1 && above.x + above.width <= 316.5);

        let nan_rect = LayoutRect {
            x: f32::NAN,
            y: f32::INFINITY,
            width: 10.0,
            height: 10.0,
        };
        let safe = place_dimension_badge(nan_rect, 100.0, 320.0, 200.0, 40.0);
        assert!(safe.x.is_finite() && safe.y.is_finite() && (safe.y - 40.0).abs() < 0.1);
    }

    fn base_ctx<'a>(
        tree: &'a ViewTree,
        node_meta: &'a HashMap<NodeId, PreviewNodeMeta>,
        inspector: &'a StudioInspectorState,
        overlays: PreviewOverlayFlags,
    ) -> OverlayContext<'a> {
        OverlayContext {
            tree,
            node_meta,
            inspector,
            overlays,
            diagnostic: None,
            last_frame_us: 1000,
            external_hud: false,
            root_component_tag: None,
        }
    }

    fn make_sel(node: NodeId, hovered: Option<NodeId>, pick_mode: bool) -> StudioInspectorState {
        StudioInspectorState {
            pick_mode,
            hovered,
            selected: Some(node),
            secondary_matches: Vec::new(),
        }
    }

    #[test]
    fn padded_box_model_leaves_content_interior_unfilled() {
        let mut tree = ViewTree::new();
        let node = tree.create_html_element(None, "div");
        tree.set_element_classes(node, &["padded"]);
        tree.replace_author_stylesheets(&[
            ".padded { width: 120px; height: 60px; padding: 16px; margin: 12px; }",
        ]);
        tree.set_static_text(node, "glass");
        drop(tree.build_paint_scene(320, 240));
        let bm = BoxModelGeometry::from_snapshot(&tree.inspect_node(node).expect("inspect padded"));
        let (mut te, meta, ins) = (
            TextEngine::new(),
            HashMap::new(),
            make_sel(node, None, true),
        );
        let mut scene = PaintScene::new(320, 240, Color::TRANSPARENT);
        draw_studio_overlays(
            &mut scene,
            &mut te,
            &base_ctx(&tree, &meta, &ins, PreviewOverlayFlags::default()),
        );
        let (cx, cy) = (
            bm.content_rect.x + bm.content_rect.width * 0.5,
            bm.content_rect.y + bm.content_rect.height * 0.5,
        );
        assert!(!scene.primitives.iter().any(|p| matches!(p, DrawPrimitive::StyledBox { rect, background_color, .. } if background_color.a > 0 && cx > rect.x && cx < rect.x + rect.width && cy > rect.y && cy < rect.y + rect.height)));
    }

    #[test]
    fn overlays_respect_guides_and_pick_mode_independently_of_debug_flags() {
        let mut tree = ViewTree::new();
        let node = tree.create_html_element(None, "div");
        tree.set_static_text(node, "hello");
        drop(tree.build_paint_scene(320, 240));
        let (mut te, meta, ins) = (
            TextEngine::new(),
            HashMap::new(),
            make_sel(node, Some(node), true),
        );

        let mut on_scene = PaintScene::new(320, 240, Color::TRANSPARENT);
        draw_studio_overlays(
            &mut on_scene,
            &mut te,
            &base_ctx(&tree, &meta, &ins, PreviewOverlayFlags::default()),
        );
        assert_eq!(on_scene.primitives.len(), 3);

        let mut off_flags = PreviewOverlayFlags::default();
        off_flags.set(PreviewOverlayKind::Guides, false);
        let mut off_scene = PaintScene::new(320, 240, Color::TRANSPARENT);
        draw_studio_overlays(
            &mut off_scene,
            &mut te,
            &base_ctx(&tree, &meta, &ins, off_flags),
        );
        assert!(off_scene.primitives.is_empty());

        off_flags.set(PreviewOverlayKind::Fps, true);
        let mut fps_scene = PaintScene::new(320, 240, Color::TRANSPARENT);
        draw_studio_overlays(
            &mut fps_scene,
            &mut te,
            &base_ctx(&tree, &meta, &ins, off_flags),
        );
        assert!(!fps_scene.primitives.is_empty());

        let mut run_scene = PaintScene::new(320, 240, Color::TRANSPARENT);
        let run_ins = make_sel(node, Some(node), false);
        draw_studio_overlays(
            &mut run_scene,
            &mut te,
            &base_ctx(&tree, &meta, &run_ins, PreviewOverlayFlags::default()),
        );
        assert!(run_scene.primitives.is_empty());
    }

    #[test]
    fn badge_shapes_glyphs_at_scene_scale_factor_not_one() {
        let mut tree = ViewTree::new();
        let node = tree.create_html_element(None, "button");
        tree.set_static_text(node, "OK");
        drop(tree.build_paint_scene(320, 200));
        let (mut te, meta, ins) = (
            TextEngine::new(),
            HashMap::new(),
            make_sel(node, None, true),
        );
        let (mut s1, mut s2) = (
            PaintScene::new(320, 200, Color::TRANSPARENT),
            PaintScene::new(320, 200, Color::TRANSPARENT),
        );
        s1.scale_factor = 1.0;
        s2.scale_factor = 2.0;
        for s in [&mut s1, &mut s2] {
            draw_studio_overlays(
                s,
                &mut te,
                &base_ctx(&tree, &meta, &ins, PreviewOverlayFlags::default()),
            );
        }
        let max_h = |sc: &PaintScene| {
            sc.primitives
                .iter()
                .find_map(|p| match p {
                    DrawPrimitive::TextGlyphs { glyphs, clip, .. } => Some((
                        glyphs.iter().map(|g| g.height).max().unwrap_or(0),
                        clip.is_some(),
                    )),
                    _ => None,
                })
                .unwrap_or((0, false))
        };
        let ((h1, c1), (h2, c2)) = (max_h(&s1), max_h(&s2));
        assert!(
            h1 > 0 && c1 && c2 && (h2 as f32) >= (h1 as f32) * 1.5,
            "h1={h1}, h2={h2}"
        );
    }

    #[test]
    fn long_badge_label_truncates_and_stays_inside_narrow_scene() {
        let mut tree = ViewTree::new();
        let node = tree.create_html_element(None, "button");
        tree.set_static_text(node, "Label");
        drop(tree.build_paint_scene(220, 120));
        let (mut te, mut meta, ins) = (
            TextEngine::new(),
            HashMap::new(),
            make_sel(node, None, true),
        );
        meta.insert(
            node,
            PreviewNodeMeta {
                path_key: "root".to_string(),
                source_file: std::path::PathBuf::from("test.htmlx"),
                span: krui_htmlx_parser::SourceSpan::default(),
                call_site_file: None,
                call_site_span: None,
                component_tag: Some("very_long_nested_component_name_identifier".to_string()),
                bindings: Vec::new(),
            },
        );
        let mut scene = PaintScene::new(220, 120, Color::TRANSPARENT);
        scene.scale_factor = 2.0;
        let mut ctx = base_ctx(&tree, &meta, &ins, PreviewOverlayFlags::default());
        ctx.root_component_tag = Some("ui-checkbox-field");
        draw_studio_overlays(&mut scene, &mut te, &ctx);
        let badge = scene
            .primitives
            .iter()
            .find_map(|p| match p {
                DrawPrimitive::StyledBox {
                    rect,
                    background_color,
                    ..
                } if *background_color == BADGE_BG => Some(*rect),
                _ => None,
            })
            .expect("badge box emitted");
        assert!(
            badge.x >= 4.0 && badge.x + badge.width <= 216.5,
            "badge={badge:?}"
        );
        assert!(
            scene
                .primitives
                .iter()
                .any(|p| matches!(p, DrawPrimitive::TextGlyphs { clip: Some(_), .. }))
        );
    }

    #[test]
    fn external_hud_keeps_selection_box_and_omits_canvas_badge_text() {
        let mut tree = ViewTree::new();
        let node = tree.create_html_element(None, "div");
        tree.set_static_text(node, "hello");
        drop(tree.build_paint_scene(320, 200));
        let (mut te, meta, ins) = (
            TextEngine::new(),
            HashMap::new(),
            make_sel(node, None, true),
        );
        let mut scene = PaintScene::new(320, 200, Color::TRANSPARENT);
        let mut ctx = base_ctx(&tree, &meta, &ins, PreviewOverlayFlags::default());
        ctx.external_hud = true;
        draw_studio_overlays(&mut scene, &mut te, &ctx);
        assert_eq!(scene.primitives.len(), 1);
        assert!(matches!(
            scene.primitives[0],
            DrawPrimitive::StyledBox { .. }
        ));
    }
}
