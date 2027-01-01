//! Studio gizmo, box-model, dimension badge, and debug overlay painter appended to `PaintScene`.

use crate::device_frame::PreviewOverlayFlags;
use crate::mounter::PreviewNodeMeta;
use crate::panel_wire::PreviewDiagnostic;
use crate::studio_inspector::{BoxModelGeometry, StudioInspectorState};
use krui_core::ViewTree;
use krui_scene::{
    DecodedGlyphBitmap, DrawPrimitive, InlineGlyphSource, PaintScene, PositionedGlyph,
};
use krui_style::{Affine2, Color, FontFamilyStack, LayoutRect, TextStyle};
use krui_text::TextEngine;
use krui_ui_types::NodeId;
use std::collections::HashMap;
use std::sync::Arc;

const HOVER_BORDER: Color = Color::rgb(56, 189, 248);
const MARGIN_FILL: Color = Color::rgba(249, 115, 22, 26);
const MARGIN_BORDER: Color = Color::rgba(249, 115, 22, 140);
const BORDER_FILL: Color = Color::rgba(234, 179, 8, 30);
const PADDING_FILL: Color = Color::rgba(34, 197, 94, 26);
const CONTENT_FILL: Color = Color::rgba(59, 130, 246, 22);
const SELECTED_BORDER: Color = Color::rgb(59, 130, 246);
const SECONDARY_FILL: Color = Color::rgba(168, 85, 247, 16);
const SECONDARY_BORDER: Color = Color::rgba(168, 85, 247, 165);
const BADGE_BG: Color = Color::rgba(15, 23, 42, 235);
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
        push_box(
            scene,
            snap.world_rect,
            Color::rgba(56, 189, 248, 12),
            HOVER_BORDER,
            1.5,
        );
    }

    if let Some(sel_id) = ctx.inspector.selected {
        draw_selected_overlay(scene, text_engine, ctx, sel_id);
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
        let rect = LayoutRect {
            x: 12.0,
            y: 12.0,
            width: (scene.width as f32 - 24.0).max(200.0),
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
    push_box(scene, bm.margin_rect, MARGIN_FILL, MARGIN_BORDER, 1.0);
    push_box(scene, bm.border_rect, BORDER_FILL, SELECTED_BORDER, 1.5);
    push_box(
        scene,
        bm.padding_rect,
        PADDING_FILL,
        Color::TRANSPARENT,
        0.0,
    );
    push_box(
        scene,
        bm.content_rect,
        CONTENT_FILL,
        Color::TRANSPARENT,
        0.0,
    );

    let comp_suffix = ctx
        .node_meta
        .get(&sel_id)
        .and_then(|m| m.component_tag.as_deref())
        .map_or_else(String::new, |c| format!(" [{c}]"));
    let label = format!(
        "<{}>{comp_suffix} {}×{}",
        snap.tag,
        snap.world_rect.width.round() as i32,
        snap.world_rect.height.round() as i32
    );
    let badge_rect = LayoutRect {
        x: snap.world_rect.x.max(4.0),
        y: (snap.world_rect.y - 22.0).max(4.0),
        width: ((label.chars().count() as f32) * 7.2 + 16.0).max(80.0),
        height: 20.0,
    };
    let palette = BadgePalette {
        bg: BADGE_BG,
        border: SELECTED_BORDER,
        fg: BADGE_FG,
    };
    push_badge(scene, text_engine, badge_rect, palette, &label);
}

fn push_box(scene: &mut PaintScene, rect: LayoutRect, bg: Color, border: Color, border_width: f32) {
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
        corner_radii: [0.0; 4],
        effects: None,
    });
}

fn push_badge(
    scene: &mut PaintScene,
    text_engine: &mut TextEngine,
    rect: LayoutRect,
    palette: BadgePalette,
    text: &str,
) {
    push_box(scene, rect, palette.bg, palette.border, 1.0);
    let style = TextStyle {
        font_size: 11.5,
        font_family: FontFamilyStack::default(),
        ..TextStyle::default()
    };
    let shaped = text_engine.shape_styled_text(text, &style, Some(rect.width - 8.0), 1.0);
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
        scene.primitives.push(DrawPrimitive::TextGlyphs {
            origin_x: rect.x + 6.0,
            origin_y: rect.y + 4.0,
            clip: None,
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
