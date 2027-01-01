//! CSS `transform`, Transforms Level 2 standalone properties (`translate`, `rotate`, `scale`,
//! `transform-origin`, `perspective*`, `transform-style`, `backface-visibility`), `filter`,
//! `backdrop-filter`, and `clip-path`.

use crate::calc_expr::{CalcEvalCtx, parse_angle_deg, parse_length_px, parse_number_expr};
use crate::computed_style::ComputedNodeStyle;
use crate::css_split::split_top_level_ws;
use krui_style::{TransformLength, TransformListRef, TransformOp, TranslateAxis};

mod clip_geom;
mod effects;
use clip_geom::split_fn;
use effects::{
    parse_backdrop_blur, parse_clip_path, parse_filter, parse_origin_pair, parse_scale_val,
    to_tlen, to_translate_axis,
};

pub(crate) fn apply_transform_or_effect_prop(
    name: &str,
    value: &str,
    calc_ctx: CalcEvalCtx,
    style: &mut ComputedNodeStyle,
) -> bool {
    let v = value.trim();
    match name {
        "transform" => apply_transform_list(v, calc_ctx, style),
        "translate" => apply_standalone_translate(v, calc_ctx, style),
        "rotate" => apply_standalone_rotate(v, style),
        "scale" => apply_standalone_scale(v, calc_ctx, style),
        "transform-origin" => apply_transform_origin(v, calc_ctx, style),
        "perspective" => apply_perspective(v, calc_ctx, style),
        "perspective-origin" => apply_perspective_origin(v, calc_ctx, style),
        "transform-style" => match v.to_ascii_lowercase().as_str() {
            "flat" => {
                style.paint.standalone_transform.preserve_3d = false;
                true
            }
            "preserve-3d" => {
                style.paint.standalone_transform.preserve_3d = true;
                true
            }
            _ => false,
        },
        "backface-visibility" => match v.to_ascii_lowercase().as_str() {
            "visible" => {
                style.paint.standalone_transform.backface_visible = true;
                true
            }
            "hidden" => {
                style.paint.standalone_transform.backface_visible = false;
                true
            }
            _ => false,
        },
        "filter" => parse_filter(v, calc_ctx).is_some_and(|f| {
            style.paint.filter = f;
            true
        }),
        "backdrop-filter" | "-webkit-backdrop-filter" => parse_backdrop_blur(v, calc_ctx)
            .is_some_and(|px| {
                style.paint.backdrop_blur_px = px;
                true
            }),
        "clip-path" => parse_clip_path(v, calc_ctx).is_some_and(|cp| {
            style.paint.clip_path = cp;
            true
        }),
        _ => false,
    }
}

fn apply_transform_list(v: &str, calc_ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.paint.transform_list = TransformListRef::Empty;
        return true;
    }
    let fns = split_top_level_ws(v);
    let mut ops = Vec::with_capacity(fns.len());
    for item in fns {
        let Some((fname, inner)) = split_fn(item) else {
            return false;
        };
        let Some(op) = parse_transform_op(&fname.to_ascii_lowercase(), inner, calc_ctx) else {
            return false;
        };
        ops.push(op);
    }
    if ops.is_empty() {
        return false;
    }
    style.paint.transform_list = TransformListRef::from_ops(&ops);
    true
}

fn parse_transform_op(name: &str, inner: &str, ctx: CalcEvalCtx) -> Option<TransformOp> {
    let args = crate::css_split::split_top_level_commas(inner);
    parse_translate_op(name, &args, ctx)
        .or_else(|| parse_scale_op(name, &args, ctx))
        .or_else(|| parse_rotate_skew_op(name, &args, ctx))
        .or_else(|| parse_matrix_perspective_op(name, &args, ctx))
}

fn parse_translate_op(name: &str, args: &[&str], ctx: CalcEvalCtx) -> Option<TransformOp> {
    match (name, args) {
        ("translatex", [x]) => Some(TransformOp::Translate3d(
            to_tlen(x, ctx)?,
            TransformLength::ZERO,
            0.0,
        )),
        ("translatey", [y]) => Some(TransformOp::Translate3d(
            TransformLength::ZERO,
            to_tlen(y, ctx)?,
            0.0,
        )),
        ("translatez", [z]) => Some(TransformOp::Translate3d(
            TransformLength::ZERO,
            TransformLength::ZERO,
            parse_length_px(z, ctx)?,
        )),
        ("translate", [x]) => Some(TransformOp::Translate3d(
            to_tlen(x, ctx)?,
            TransformLength::ZERO,
            0.0,
        )),
        ("translate", [x, y]) => Some(TransformOp::Translate3d(
            to_tlen(x, ctx)?,
            to_tlen(y, ctx)?,
            0.0,
        )),
        ("translate3d", [x, y, z]) => Some(TransformOp::Translate3d(
            to_tlen(x, ctx)?,
            to_tlen(y, ctx)?,
            parse_length_px(z, ctx)?,
        )),
        _ => None,
    }
}

fn parse_scale_op(name: &str, args: &[&str], ctx: CalcEvalCtx) -> Option<TransformOp> {
    match (name, args) {
        ("scalex", [x]) => Some(TransformOp::Scale3d(parse_scale_val(x, ctx)?, 1.0, 1.0)),
        ("scaley", [y]) => Some(TransformOp::Scale3d(1.0, parse_scale_val(y, ctx)?, 1.0)),
        ("scalez", [z]) => Some(TransformOp::Scale3d(1.0, 1.0, parse_scale_val(z, ctx)?)),
        ("scale", [s]) => {
            let n = parse_scale_val(s, ctx)?;
            Some(TransformOp::Scale3d(n, n, 1.0))
        }
        ("scale", [sx, sy]) => Some(TransformOp::Scale3d(
            parse_scale_val(sx, ctx)?,
            parse_scale_val(sy, ctx)?,
            1.0,
        )),
        ("scale3d", [sx, sy, sz]) => Some(TransformOp::Scale3d(
            parse_scale_val(sx, ctx)?,
            parse_scale_val(sy, ctx)?,
            parse_scale_val(sz, ctx)?,
        )),
        _ => None,
    }
}

fn parse_rotate_skew_op(name: &str, args: &[&str], ctx: CalcEvalCtx) -> Option<TransformOp> {
    match (name, args) {
        ("rotate" | "rotatez", [a]) => Some(TransformOp::RotateZ(parse_angle_deg(a)?)),
        ("rotatex", [a]) => Some(TransformOp::RotateX(parse_angle_deg(a)?)),
        ("rotatey", [a]) => Some(TransformOp::RotateY(parse_angle_deg(a)?)),
        ("rotate3d", [x, y, z, a]) => Some(TransformOp::Rotate3d(
            parse_number_expr(x, ctx)?,
            parse_number_expr(y, ctx)?,
            parse_number_expr(z, ctx)?,
            parse_angle_deg(a)?,
        )),
        ("skewx", [ax]) | ("skew", [ax]) => Some(TransformOp::Skew(parse_angle_deg(ax)?, 0.0)),
        ("skewy", [ay]) => Some(TransformOp::Skew(0.0, parse_angle_deg(ay)?)),
        ("skew", [ax, ay]) => Some(TransformOp::Skew(
            parse_angle_deg(ax)?,
            parse_angle_deg(ay)?,
        )),
        _ => None,
    }
}

fn parse_matrix_array<const N: usize>(args: &[&str], ctx: CalcEvalCtx) -> Option<[f32; N]> {
    if args.len() != N {
        return None;
    }
    let mut out = [0.0_f32; N];
    for (dst, a) in out.iter_mut().zip(args) {
        *dst = parse_number_expr(a, ctx)?;
    }
    Some(out)
}

fn parse_matrix_perspective_op(name: &str, args: &[&str], ctx: CalcEvalCtx) -> Option<TransformOp> {
    match (name, args) {
        ("perspective", [d]) if !d.eq_ignore_ascii_case("none") => {
            let p = parse_length_px(d, ctx)?;
            (p.is_finite() && p > 0.0).then_some(TransformOp::Perspective(p))
        }
        ("matrix", _) => parse_matrix_array::<6>(args, ctx).map(TransformOp::Matrix2d),
        ("matrix3d", _) => parse_matrix_array::<16>(args, ctx).map(TransformOp::Matrix3d),
        _ => None,
    }
}

fn apply_standalone_translate(v: &str, ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.paint.standalone_transform.translate_x = TranslateAxis::ZERO;
        style.paint.standalone_transform.translate_y = TranslateAxis::ZERO;
        return true;
    }
    let toks = split_top_level_ws(v);
    match toks.as_slice() {
        [x] => to_translate_axis(x, ctx).is_some_and(|tx| {
            style.paint.standalone_transform.translate_x = tx;
            style.paint.standalone_transform.translate_y = TranslateAxis::ZERO;
            true
        }),
        [x, y] => match (to_translate_axis(x, ctx), to_translate_axis(y, ctx)) {
            (Some(tx), Some(ty)) => {
                style.paint.standalone_transform.translate_x = tx;
                style.paint.standalone_transform.translate_y = ty;
                true
            }
            _ => false,
        },
        [x, y, z] => match (
            to_translate_axis(x, ctx),
            to_translate_axis(y, ctx),
            parse_length_px(z, ctx),
        ) {
            (Some(tx), Some(ty), Some(_)) => {
                style.paint.standalone_transform.translate_x = tx;
                style.paint.standalone_transform.translate_y = ty;
                true
            }
            _ => false,
        },
        _ => false,
    }
}

fn apply_standalone_rotate(v: &str, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.paint.standalone_transform.rotate_deg = 0.0;
        return true;
    }
    parse_angle_deg(v).is_some_and(|deg| {
        style.paint.standalone_transform.rotate_deg = deg;
        true
    })
}

fn apply_standalone_scale(v: &str, ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.paint.standalone_transform.scale_x = 1.0;
        style.paint.standalone_transform.scale_y = 1.0;
        return true;
    }
    let toks = split_top_level_ws(v);
    match toks.as_slice() {
        [s] => parse_scale_val(s, ctx).is_some_and(|n| {
            style.paint.standalone_transform.scale_x = n;
            style.paint.standalone_transform.scale_y = n;
            true
        }),
        [sx, sy] => match (parse_scale_val(sx, ctx), parse_scale_val(sy, ctx)) {
            (Some(x), Some(y)) => {
                style.paint.standalone_transform.scale_x = x;
                style.paint.standalone_transform.scale_y = y;
                true
            }
            _ => false,
        },
        [sx, sy, sz] => match (
            parse_scale_val(sx, ctx),
            parse_scale_val(sy, ctx),
            parse_scale_val(sz, ctx),
        ) {
            (Some(x), Some(y), Some(_)) => {
                style.paint.standalone_transform.scale_x = x;
                style.paint.standalone_transform.scale_y = y;
                true
            }
            _ => false,
        },
        _ => false,
    }
}

fn apply_transform_origin(v: &str, ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    let Some((ox, oy)) = parse_origin_pair(v, ctx) else {
        return false;
    };
    style.paint.standalone_transform.origin_x = ox;
    style.paint.standalone_transform.origin_y = oy;
    true
}

fn apply_perspective(v: &str, ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    if v.eq_ignore_ascii_case("none") {
        style.paint.standalone_transform.perspective_px = None;
        true
    } else {
        parse_length_px(v, ctx)
            .filter(|p| *p > 0.0)
            .is_some_and(|px| {
                style.paint.standalone_transform.perspective_px = Some(px);
                true
            })
    }
}

fn apply_perspective_origin(v: &str, ctx: CalcEvalCtx, style: &mut ComputedNodeStyle) -> bool {
    let Some((ox, oy)) = parse_origin_pair(v, ctx) else {
        return false;
    };
    style.paint.standalone_transform.perspective_origin_x = ox;
    style.paint.standalone_transform.perspective_origin_y = oy;
    true
}
