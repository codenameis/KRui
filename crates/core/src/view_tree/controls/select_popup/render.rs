use super::geometry::{
    compute_select_popup_geometry, resolve_current_select_index, SelectPopupGeometry,
    SelectPopupScrollbar, SelectPopupState, SELECT_POPUP_PADDING_PX, SELECT_POPUP_ROW_HEIGHT_PX,
};
use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::ViewTreeInner;
use krui_layout::LayoutRect;
use krui_scene::{DrawPrimitive, PaintScene};
use krui_style::{
    Affine2, Color, ScrollbarWidth, UA_AUTO_ACCENT_COLOR, UA_POPUP_BG_COLOR, UA_POPUP_BORDER_COLOR,
    UA_PRIMARY_TEXT_COLOR, UA_SECONDARY_TEXT_COLOR,
};

const SELECT_POPUP_TEXT_INSET_X_PX: f32 = 10.0;
const SELECT_POPUP_ACTIVE_ROW_OPACITY: f32 = 0.22;
const SELECT_POPUP_SELECTED_ROW_OPACITY: f32 = 0.11;
const SELECT_POPUP_ROW_RADIUS_PX: f32 = 4.0;
const SELECT_POPUP_BORDER_WIDTH_PX: f32 = 1.0;
const SELECT_POPUP_CORNER_RADIUS_PX: f32 = 6.0;

/// Emits the active Top-Layer `<select>` dropdown popup above all DOM containers (`clip: None`),
/// returning scrollbar geometry so `paint_scene` can emit the scrollbar thumb.
pub(crate) fn emit_select_popup_overlay(
    inner: &mut ViewTreeInner,
    scene: &mut PaintScene,
) -> Option<SelectPopupScrollbar> {
    let popup = inner.interaction.select_popup()?;
    let Some(geom) = compute_select_popup_geometry(inner, popup.select_id) else {
        inner.interaction.set_select_popup(None);
        return None;
    };
    let scroll_y = popup.scroll_y.clamp(0.0, geom.max_scroll_y);
    if let Some(p) = inner.interaction.select_popup_mut() {
        p.scroll_y = scroll_y;
    }
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect: geom.popup_rect,
        clip: None,
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        background_color: UA_POPUP_BG_COLOR,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: UA_POPUP_BORDER_COLOR,
        border_width: SELECT_POPUP_BORDER_WIDTH_PX,
        border_radius: SELECT_POPUP_CORNER_RADIUS_PX,
        corner_radii: [SELECT_POPUP_CORNER_RADIUS_PX; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });
    emit_select_popup_rows(inner, &popup, geom, scroll_y, scene);
    let (scrollbar_width, scrollbar_color) =
        inner
            .node(popup.select_id)
            .map_or((ScrollbarWidth::Auto, None), |n| {
                (
                    n.style.layout.scrollbar_width,
                    n.style.paint.scrollbar_color,
                )
            });
    Some(SelectPopupScrollbar {
        popup_rect: geom.popup_rect,
        scroll_y,
        max_scroll_y: geom.max_scroll_y,
        scrollbar_width,
        scrollbar_color,
    })
}

fn push_popup_row_box(
    scene: &mut PaintScene,
    rect: LayoutRect,
    clip: ClipState,
    color: Color,
    opacity: f32,
    border_radius: f32,
) {
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect,
        clip: clip.rect,
        clip_radius: clip.max_radius(),
        clip_radii: clip.radii,
        transform: Affine2::IDENTITY,
        opacity,
        background_color: color,
        background_gradient: None,
        radial_gradient: None,
        conic_gradient: None,
        border_color: Color::TRANSPARENT,
        border_width: 0.0,
        border_radius,
        corner_radii: [border_radius; 4],
        box_shadow: None,
        backdrop_blur_px: 0.0,
    });
}

fn emit_select_popup_rows(
    inner: &mut ViewTreeInner,
    popup: &SelectPopupState,
    geom: SelectPopupGeometry,
    scroll_y: f32,
    scene: &mut PaintScene,
) {
    let Some(text_style) = inner.node(popup.select_id).map(|n| n.style.text) else {
        return;
    };
    let selected_idx = resolve_current_select_index(inner, popup.select_id);
    let opt_len = inner
        .control(popup.select_id)
        .map_or(0, |c| c.select_options.len());
    if opt_len == 0 {
        return;
    }
    let rel_top = scroll_y.max(0.0);
    let rel_bottom = rel_top + geom.inner_clip.height.max(0.0);
    let first_vis = (rel_top / SELECT_POPUP_ROW_HEIGHT_PX).floor() as usize;
    let end_vis = ((rel_bottom / SELECT_POPUP_ROW_HEIGHT_PX).ceil() as usize).min(opt_len);
    for idx in first_vis..end_vis {
        let row_y = geom.inner_clip.y + idx as f32 * SELECT_POPUP_ROW_HEIGHT_PX - scroll_y;
        if row_y + SELECT_POPUP_ROW_HEIGHT_PX <= geom.inner_clip.y
            || row_y >= geom.inner_clip.y + geom.inner_clip.height
        {
            continue;
        }
        let Some(disp) = inner
            .control(popup.select_id)
            .and_then(|c| c.select_options.get(idx))
            .map(|(val, label, _)| {
                if label.is_empty() {
                    val.clone()
                } else {
                    label.clone()
                }
            })
        else {
            continue;
        };
        emit_single_select_popup_row(
            inner,
            geom,
            PopupRowItem {
                y: row_y,
                label: &disp,
                highlighted: idx == popup.highlighted_index,
                selected: idx == selected_idx,
            },
            &text_style,
            scene,
        );
    }
}

struct PopupRowItem<'a> {
    y: f32,
    label: &'a str,
    highlighted: bool,
    selected: bool,
}

fn emit_single_select_popup_row(
    inner: &mut ViewTreeInner,
    geom: SelectPopupGeometry,
    row: PopupRowItem<'_>,
    text_style: &krui_style::TextStyle,
    scene: &mut PaintScene,
) {
    let PopupRowItem {
        y: row_y,
        label: disp,
        highlighted: is_hi,
        selected: is_sel,
    } = row;
    if is_hi || is_sel {
        let row_alpha = if is_hi {
            SELECT_POPUP_ACTIVE_ROW_OPACITY
        } else {
            SELECT_POPUP_SELECTED_ROW_OPACITY
        };
        push_popup_row_box(
            scene,
            LayoutRect {
                x: geom.popup_rect.x + SELECT_POPUP_PADDING_PX,
                y: row_y,
                width: (geom.popup_rect.width - SELECT_POPUP_PADDING_PX * 2.0).max(1.0),
                height: SELECT_POPUP_ROW_HEIGHT_PX,
            },
            ClipState::from_opt(Some(geom.inner_clip), 0.0, [0.0; 4]),
            UA_AUTO_ACCENT_COLOR,
            row_alpha,
            SELECT_POPUP_ROW_RADIUS_PX,
        );
    }
    if disp.is_empty() {
        return;
    }
    let text_color = if is_hi || is_sel {
        UA_PRIMARY_TEXT_COLOR
    } else {
        UA_SECONDARY_TEXT_COLOR
    };
    let mut row_text_style = *text_style;
    row_text_style.text_align = krui_style::TextAlign::Left;
    let shaped = inner.text_engine.shape_styled_text(
        disp,
        &row_text_style,
        None,
        inner.style.scale_factor(),
    );
    let text_y = row_y + ((SELECT_POPUP_ROW_HEIGHT_PX - shaped.measured_height) * 0.5).max(2.0);
    let (glyphs, glyph_source) = crate::view_tree::node::build_scene_glyph_run(&shaped.glyphs);
    scene.primitives.push(DrawPrimitive::TextGlyphs {
        origin_x: geom.popup_rect.x + SELECT_POPUP_TEXT_INSET_X_PX,
        origin_y: text_y,
        clip: Some(geom.inner_clip),
        clip_radius: 0.0,
        clip_radii: [0.0; 4],
        transform: Affine2::IDENTITY,
        opacity: 1.0,
        color: text_color,
        glyphs,
        glyph_source,
    });
}
