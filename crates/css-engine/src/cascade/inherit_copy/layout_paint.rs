//! Non-inherited layout, box-model, transform, effect, and chrome property copying for `inherit`.

use super::border_logical::{copy_border_or_logical_prop, side_idx, src_inset_dim};
use crate::calc_expr::CssDimValue;
use crate::computed_style::ComputedNodeStyle;

pub(super) fn copy_layout_paint_prop(
    prop: &str,
    src: &ComputedNodeStyle,
    dst: &mut ComputedNodeStyle,
) -> bool {
    copy_box_layout_prop(prop, src, dst)
        || copy_flex_grid_prop(prop, src, dst)
        || copy_bg_outline_effect_prop(prop, src, dst)
        || copy_transform_prop(prop, src, dst)
        || copy_border_or_logical_prop(prop, src, dst)
        || copy_anim_and_misc_prop(prop, src, dst)
}

fn copy_box_layout_prop(prop: &str, src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) -> bool {
    match prop {
        "position" => dst.layout.position = src.layout.position,
        "box-sizing" => dst.layout.box_sizing = src.layout.box_sizing,
        "overflow" => {
            dst.layout.overflow = src.layout.overflow;
            dst.layout.overflow_x = src.layout.overflow_x;
            dst.layout.overflow_y = src.layout.overflow_y;
        }
        "overflow-x" => dst.layout.overflow_x = src.layout.overflow_x,
        "overflow-y" => dst.layout.overflow_y = src.layout.overflow_y,
        "z-index" => {
            dst.layout.z_index = src.layout.z_index;
            dst.layout.has_z_index = src.layout.has_z_index;
        }
        "aspect-ratio" => dst.layout.aspect_ratio = src.layout.aspect_ratio,
        "gap" => {
            dst.layout.gap = src.layout.gap;
            dst.layout.row_gap = src.layout.row_gap;
            dst.layout.column_gap = src.layout.column_gap;
        }
        "row-gap" => dst.layout.row_gap = src.layout.row_gap,
        "column-gap" => dst.layout.column_gap = src.layout.column_gap,
        "min-width" | "min-inline-size" => {
            dst.deferred_mut().min_width = src.deferred.as_deref().map_or_else(
                || CssDimValue::from_krui_dimension(src.layout.min_width),
                |d| d.min_width.clone(),
            );
        }
        "min-height" | "min-block-size" => {
            dst.deferred_mut().min_height = src.deferred.as_deref().map_or_else(
                || CssDimValue::from_krui_dimension(src.layout.min_height),
                |d| d.min_height.clone(),
            );
        }
        "max-width" | "max-inline-size" => {
            dst.deferred_mut().max_width = src.deferred.as_deref().map_or_else(
                || CssDimValue::from_krui_dimension(src.layout.max_width),
                |d| d.max_width.clone(),
            );
        }
        "max-height" | "max-block-size" => {
            dst.deferred_mut().max_height = src.deferred.as_deref().map_or_else(
                || CssDimValue::from_krui_dimension(src.layout.max_height),
                |d| d.max_height.clone(),
            );
        }
        "inset" => {
            dst.deferred_mut().inset = [
                src_inset_dim(src, 0),
                src_inset_dim(src, 1),
                src_inset_dim(src, 2),
                src_inset_dim(src, 3),
            ];
        }
        "top" | "right" | "bottom" | "left" => {
            let i = side_idx(prop);
            dst.deferred_mut().inset[i] = src_inset_dim(src, i);
        }
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            let i = side_idx(prop);
            dst.deferred_mut().padding[i] = src.inherited_padding_dims()[i].clone();
        }
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
            let i = side_idx(prop);
            dst.deferred_mut().margin[i] = src.inherited_margin_dims()[i].clone();
        }
        _ => return false,
    }
    true
}

fn copy_flex_grid_prop(prop: &str, src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) -> bool {
    match prop {
        "flex" => {
            dst.layout.flex_grow = src.layout.flex_grow;
            dst.layout.flex_shrink = src.layout.flex_shrink;
            dst.deferred_mut().flex_basis = src.deferred.as_deref().map_or_else(
                || CssDimValue::from_krui_dimension(src.layout.flex_basis),
                |d| d.flex_basis.clone(),
            );
        }
        "flex-grow" => dst.layout.flex_grow = src.layout.flex_grow,
        "flex-shrink" => dst.layout.flex_shrink = src.layout.flex_shrink,
        "flex-basis" => {
            dst.deferred_mut().flex_basis = src.deferred.as_deref().map_or_else(
                || CssDimValue::from_krui_dimension(src.layout.flex_basis),
                |d| d.flex_basis.clone(),
            );
        }
        "flex-direction" => {
            dst.layout.flex_direction = src.layout.flex_direction;
            dst.layout
                .explicit_flags
                .set_flex_direction_explicit(src.layout.explicit_flags.flex_direction_explicit());
        }
        "flex-wrap" => dst.layout.flex_wrap = src.layout.flex_wrap,
        "flex-flow" => {
            dst.layout.flex_direction = src.layout.flex_direction;
            dst.layout
                .explicit_flags
                .set_flex_direction_explicit(src.layout.explicit_flags.flex_direction_explicit());
            dst.layout.flex_wrap = src.layout.flex_wrap;
        }
        "justify-content" => dst.layout.justify_content = src.layout.justify_content,
        "align-items" => dst.layout.align_items = src.layout.align_items,
        "align-self" => dst.layout.align_self = src.layout.align_self,
        "justify-items" => dst.layout.justify_items = src.layout.justify_items,
        "justify-self" => dst.layout.justify_self = src.layout.justify_self,
        "place-items" => {
            dst.layout.align_items = src.layout.align_items;
            dst.layout.justify_items = src.layout.justify_items;
        }
        "place-self" => {
            dst.layout.align_self = src.layout.align_self;
            dst.layout.justify_self = src.layout.justify_self;
        }
        "grid-template-columns" => {
            dst.layout.grid_template_columns = src.layout.grid_template_columns;
        }
        "grid-template-rows" => dst.layout.grid_template_rows = src.layout.grid_template_rows,
        "grid-auto-flow" => dst.layout.grid_auto_flow = src.layout.grid_auto_flow,
        "grid-column" => dst.layout.grid_column = src.layout.grid_column,
        "grid-column-start" => dst.layout.grid_column.start = src.layout.grid_column.start,
        "grid-column-end" => dst.layout.grid_column.end = src.layout.grid_column.end,
        "grid-row" => dst.layout.grid_row = src.layout.grid_row,
        "grid-row-start" => dst.layout.grid_row.start = src.layout.grid_row.start,
        "grid-row-end" => dst.layout.grid_row.end = src.layout.grid_row.end,
        _ => return false,
    }
    true
}

fn copy_bg_outline_effect_prop(
    prop: &str,
    src: &ComputedNodeStyle,
    dst: &mut ComputedNodeStyle,
) -> bool {
    match prop {
        "opacity" => dst.paint.opacity = src.paint.opacity,
        "background" => {
            dst.paint.background_color = src.paint.background_color;
            dst.paint.background_gradient = src.paint.background_gradient;
            dst.paint.radial_gradient = src.paint.radial_gradient;
            dst.paint.conic_gradient = src.paint.conic_gradient;
            dst.paint.bg_size_scale = src.paint.bg_size_scale;
            dst.paint.bg_size_px_mask = src.paint.bg_size_px_mask;
            dst.paint.bg_position = src.paint.bg_position;
        }
        "background-image" => {
            dst.paint.background_gradient = src.paint.background_gradient;
            dst.paint.radial_gradient = src.paint.radial_gradient;
            dst.paint.conic_gradient = src.paint.conic_gradient;
        }
        "background-size" => {
            dst.paint.bg_size_scale = src.paint.bg_size_scale;
            dst.paint.bg_size_px_mask = src.paint.bg_size_px_mask;
        }
        "background-position" => dst.paint.bg_position = src.paint.bg_position,
        "outline" => {
            dst.outline_meta = src.outline_meta;
            dst.paint.outline_width = src.paint.outline_width;
            dst.paint.outline_offset = src.paint.outline_offset;
            dst.paint.outline_color = src.paint.outline_color;
        }
        "outline-width" => {
            dst.outline_meta.raw_width = Some(src.paint.outline_width);
            dst.paint.outline_width = dst.outline_meta.effective_width();
        }
        "outline-style" => {
            dst.outline_meta.style = src.outline_meta.style;
            dst.paint.outline_width = dst.outline_meta.effective_width();
        }
        "outline-offset" => dst.paint.outline_offset = src.paint.outline_offset,
        "outline-color" => dst.paint.outline_color = src.paint.outline_color,
        "box-shadow" => {
            dst.paint.box_shadow = src.paint.box_shadow;
            dst.paint.secondary_shadow = src.paint.secondary_shadow;
            dst.paint.shadow_stack = src.paint.shadow_stack;
        }
        "filter" => dst.paint.filter = src.paint.filter,
        "backdrop-filter" | "-webkit-backdrop-filter" => {
            dst.paint.backdrop_blur_px = src.paint.backdrop_blur_px;
        }
        "clip-path" => dst.paint.clip_path = src.paint.clip_path,
        _ => return false,
    }
    true
}

fn copy_transform_prop(prop: &str, src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) -> bool {
    match prop {
        "transform" => dst.paint.transform_list = src.paint.transform_list,
        "translate" => {
            dst.paint.standalone_transform.translate_x = src.paint.standalone_transform.translate_x;
            dst.paint.standalone_transform.translate_y = src.paint.standalone_transform.translate_y;
        }
        "rotate" => {
            dst.paint.standalone_transform.rotate_deg = src.paint.standalone_transform.rotate_deg
        }
        "scale" => {
            dst.paint.standalone_transform.scale_x = src.paint.standalone_transform.scale_x;
            dst.paint.standalone_transform.scale_y = src.paint.standalone_transform.scale_y;
        }
        "transform-origin" => {
            dst.paint.standalone_transform.origin_x = src.paint.standalone_transform.origin_x;
            dst.paint.standalone_transform.origin_y = src.paint.standalone_transform.origin_y;
        }
        "perspective" => {
            dst.paint.standalone_transform.perspective_px =
                src.paint.standalone_transform.perspective_px;
        }
        "perspective-origin" => {
            dst.paint.standalone_transform.perspective_origin_x =
                src.paint.standalone_transform.perspective_origin_x;
            dst.paint.standalone_transform.perspective_origin_y =
                src.paint.standalone_transform.perspective_origin_y;
        }
        "transform-style" => {
            dst.paint.standalone_transform.preserve_3d = src.paint.standalone_transform.preserve_3d;
        }
        "backface-visibility" => {
            dst.paint.standalone_transform.backface_visible =
                src.paint.standalone_transform.backface_visible;
        }
        _ => return false,
    }
    true
}

fn transition_clauses_of(spec: krui_style::TransitionSpec) -> Vec<krui_style::TransitionClause> {
    let mut clauses = Vec::new();
    if spec.clause_count > 0 {
        let inline_n = (spec.clause_count as usize).min(spec.clauses.len());
        clauses.extend_from_slice(&spec.clauses[..inline_n]);
        spec.extra.with_extra(|ex| clauses.extend_from_slice(ex));
    } else if spec.mask.0 != 0 || spec.layout_mask.0 != 0 {
        clauses.push(krui_style::TransitionClause {
            mask: spec.mask,
            layout_mask: spec.layout_mask,
            duration_ms: spec.duration_ms,
            delay_ms: spec.delay_ms,
            curve: spec.curve,
        });
    }
    clauses
}

fn copy_transition_inherit(prop: &str, src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) {
    let clauses = transition_clauses_of(src.paint.transition);
    let props = if clauses.is_empty() {
        if src.paint.transition.explicit_props {
            vec![(
                krui_style::TransitionMask::NONE,
                krui_style::LayoutTransitionMask::NONE,
            )]
        } else {
            vec![(
                krui_style::TransitionMask::ALL,
                krui_style::LayoutTransitionMask::ALL,
            )]
        }
    } else {
        clauses.iter().map(|c| (c.mask, c.layout_mask)).collect()
    };
    let durs = if clauses.is_empty() {
        vec![0]
    } else {
        clauses.iter().map(|c| c.duration_ms).collect()
    };
    let delays = if clauses.is_empty() {
        vec![0]
    } else {
        clauses.iter().map(|c| c.delay_ms).collect()
    };
    let curves = if clauses.is_empty() {
        vec![krui_style::TransitionCurve::Ease]
    } else {
        clauses.iter().map(|c| c.curve).collect()
    };
    match prop {
        "transition" => {
            dst.paint.transition = src.paint.transition;
            let lh = dst.transition_lh_mut();
            lh.properties = Some(props);
            lh.durations_ms = Some(durs);
            lh.delays_ms = Some(delays);
            lh.curves = Some(curves);
        }
        "transition-property" => dst.transition_lh_mut().properties = Some(props),
        "transition-duration" => dst.transition_lh_mut().durations_ms = Some(durs),
        "transition-delay" => dst.transition_lh_mut().delays_ms = Some(delays),
        _ => dst.transition_lh_mut().curves = Some(curves),
    }
}

fn copy_animation_inherit(prop: &str, src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) {
    let specs = src.paint.animations.to_vec();
    let names = specs.iter().map(|s| s.name.clone()).collect();
    let durs = if specs.is_empty() {
        vec![0]
    } else {
        specs.iter().map(|s| s.duration_ms).collect()
    };
    let delays = if specs.is_empty() {
        vec![0]
    } else {
        specs.iter().map(|s| s.delay_ms).collect()
    };
    let curves = if specs.is_empty() {
        vec![krui_style::TransitionCurve::Ease]
    } else {
        specs.iter().map(|s| s.timing).collect()
    };
    let iters = if specs.is_empty() {
        vec![Some(1.0)]
    } else {
        specs.iter().map(|s| s.iterations).collect()
    };
    let dirs = if specs.is_empty() {
        vec![krui_style::AnimationDirection::Normal]
    } else {
        specs.iter().map(|s| s.direction).collect()
    };
    let fills = if specs.is_empty() {
        vec![krui_style::AnimationFillMode::None]
    } else {
        specs.iter().map(|s| s.fill_mode).collect()
    };
    let plays = if specs.is_empty() {
        vec![false]
    } else {
        specs.iter().map(|s| s.paused).collect()
    };
    match prop {
        "animation" => {
            dst.paint.animations = src.paint.animations;
            let lh = dst.animation_lh_mut();
            lh.names = Some(names);
            lh.durations_ms = Some(durs);
            lh.delays_ms = Some(delays);
            lh.curves = Some(curves);
            lh.iterations = Some(iters);
            lh.directions = Some(dirs);
            lh.fill_modes = Some(fills);
            lh.play_states = Some(plays);
        }
        "animation-name" => dst.animation_lh_mut().names = Some(names),
        "animation-duration" => dst.animation_lh_mut().durations_ms = Some(durs),
        "animation-delay" => dst.animation_lh_mut().delays_ms = Some(delays),
        "animation-timing-function" => dst.animation_lh_mut().curves = Some(curves),
        "animation-iteration-count" => dst.animation_lh_mut().iterations = Some(iters),
        "animation-direction" => dst.animation_lh_mut().directions = Some(dirs),
        "animation-fill-mode" => dst.animation_lh_mut().fill_modes = Some(fills),
        _ => dst.animation_lh_mut().play_states = Some(plays),
    }
}

fn copy_anim_and_misc_prop(
    prop: &str,
    src: &ComputedNodeStyle,
    dst: &mut ComputedNodeStyle,
) -> bool {
    match prop {
        "transition"
        | "transition-property"
        | "transition-duration"
        | "transition-delay"
        | "transition-timing-function" => copy_transition_inherit(prop, src, dst),
        "animation"
        | "animation-name"
        | "animation-duration"
        | "animation-delay"
        | "animation-timing-function"
        | "animation-iteration-count"
        | "animation-direction"
        | "animation-fill-mode"
        | "animation-play-state" => copy_animation_inherit(prop, src, dst),
        "user-select" | "-webkit-user-select" => dst.paint.user_select = src.paint.user_select,
        "appearance" | "-webkit-appearance" => dst
            .paint
            .flags
            .set_appearance_none(src.paint.flags.appearance_none()),
        "object-fit" => dst.paint.object_fit = src.paint.object_fit,
        "scrollbar-width" => dst.layout.scrollbar_width = src.layout.scrollbar_width,
        "text-overflow" => dst.text.text_overflow_ellipsis = src.text.text_overflow_ellipsis,
        "line-clamp" | "-webkit-line-clamp" | "--krui-line-clamp" => {
            dst.text.line_clamp = src.text.line_clamp;
        }
        "text-box" | "--krui-text-box" => {
            dst.text.text_box_trim = src.text.text_box_trim;
            dst.text.text_box_edge = src.text.text_box_edge;
            dst.inherited.text.text_box_edge = src.inherited.text.text_box_edge;
        }
        "text-box-trim" | "--krui-text-box-trim" => dst.text.text_box_trim = src.text.text_box_trim,
        "content" => dst.content = src.content.clone(),
        "content-visibility" | "--krui-content-visibility" => {
            dst.content_visibility = src.content_visibility;
        }
        "contain-intrinsic-size" | "--krui-contain-intrinsic-size" => {
            dst.contain_intrinsic_size = src.contain_intrinsic_size;
        }
        "contain-intrinsic-width" | "--krui-contain-intrinsic-width" => {
            dst.contain_intrinsic_size.width = src.contain_intrinsic_size.width;
        }
        "contain-intrinsic-height" | "--krui-contain-intrinsic-height" => {
            dst.contain_intrinsic_size.height = src.contain_intrinsic_size.height;
        }
        "container" => dst.container = src.container.clone(),
        "container-type" => {
            dst.container.inline_size = src.container.inline_size;
            dst.container.block_size = src.container.block_size;
        }
        "container-name" => dst.container.names = src.container.names.clone(),
        _ => return false,
    }
    true
}
