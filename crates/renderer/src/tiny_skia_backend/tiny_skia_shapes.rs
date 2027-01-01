//! Circular-arc rounded paths, inset border rings, linear gradients,
//! and `<canvas>` path helpers for `TinySkiaRenderer`.

use super::tiny_skia_prim::{
    SkiaPaintCtx, append_round_rect_4_subpath, build_skia_round_rect_4, fill_skia_path,
    to_skia_color, to_skia_transform,
};
use crate::radii::effective_radii_4;
use krui_scene::{DrawPrimitive, ResolvedConicGradient, ResolvedRadialGradient};
use krui_style::LayoutRect;
use krui_style::{Affine2, BoxShadow, Color, LinearGradient};

pub(super) struct StyledBoxSkiaArgs {
    pub rect: LayoutRect,
    pub clip: Option<LayoutRect>,
    pub clip_radius: f32,
    pub clip_radii: [f32; 4],
    pub scaled_transform: Affine2,
    pub scale: f32,
    pub opacity: f32,
    pub background_color: Color,
    pub background_gradient: Option<LinearGradient>,
    pub radial_gradient: Option<ResolvedRadialGradient>,
    pub conic_gradient: Option<ResolvedConicGradient>,
    pub border_color: Color,
    pub border_width: f32,
    pub corner_radii: [f32; 4],
    pub box_shadow: Option<BoxShadow>,
    pub backdrop_blur_px: f32,
    pub tile_origin: (i32, i32),
}

impl StyledBoxSkiaArgs {
    pub fn from_primitive(
        prim: &DrawPrimitive,
        scale: f32,
        scale_tx: Affine2,
        tile_origin: (i32, i32),
    ) -> Option<Self> {
        let sb = prim.styled_box_view()?;
        let fx = sb.effects;
        Some(Self {
            rect: sb.rect,
            clip: sb.clip.map(|c| c.rect),
            clip_radius: sb.clip.map_or(0.0, krui_scene::ClipEntry::max_radius),
            clip_radii: sb.clip.map_or([0.0; 4], |c| c.radii),
            scaled_transform: scale_tx * sb.transform,
            scale,
            opacity: sb.opacity,
            background_color: sb.background_color,
            background_gradient: fx.and_then(|e| e.background_gradient),
            radial_gradient: fx.and_then(|e| e.radial_gradient),
            conic_gradient: fx.and_then(|e| e.conic_gradient),
            border_color: sb.border_color,
            border_width: sb.border_width,
            corner_radii: effective_radii_4(0.0, sb.corner_radii),
            box_shadow: fx.and_then(|e| e.box_shadow),
            backdrop_blur_px: fx.map_or(0.0, |e| e.backdrop_blur_px),
            tile_origin,
        })
    }
}

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

fn shift_linear_endpoints(
    p0: tiny_skia::Point,
    p1: tiny_skia::Point,
    shift: f32,
    period: f32,
) -> (tiny_skia::Point, tiny_skia::Point) {
    let (dx, dy) = (p1.x - p0.x, p1.y - p0.y);
    (
        tiny_skia::Point::from_xy(p0.x + dx * shift, p0.y + dy * shift),
        tiny_skia::Point::from_xy(p0.x + dx * (shift + period), p0.y + dy * (shift + period)),
    )
}

fn resolve_linear_gradient_stops(
    grad: LinearGradient,
    opacity: f32,
    p0: tiny_skia::Point,
    p1: tiny_skia::Point,
) -> (
    tiny_skia::Point,
    tiny_skia::Point,
    Vec<tiny_skia::GradientStop>,
) {
    let mut stops = Vec::new();
    if !grad.extra_stops.is_empty() {
        let mut out_pts = (p0, p1);
        grad.extra_stops.with_stops(|raw| {
            let first_p = raw.first().map_or(0.0, |s| finite_or(s.position, 0.0));
            let end_p = raw.last().map_or(1.0, |s| finite_or(s.position, 1.0));
            let (shift, period) = if grad.repeating {
                (first_p, (end_p - first_p).clamp(1e-4, 1.0))
            } else {
                (0.0, 1.0)
            };
            out_pts = shift_linear_endpoints(p0, p1, shift, period);
            for s in raw {
                let pos = finite_or(s.position, shift);
                stops.push(tiny_skia::GradientStop::new(
                    ((pos - shift) / period).clamp(0.0, 1.0),
                    to_skia_color(s.color, opacity),
                ));
            }
        });
        return (out_pts.0, out_pts.1, stops);
    }
    let [r0, r1, r2] = grad.stop_positions;
    let (s0, s1, s2) = (finite_or(r0, 0.0), finite_or(r1, 0.5), finite_or(r2, 1.0));
    let (shift, period) = if grad.repeating {
        (s0, (s2 - s0).clamp(1e-4, 1.0))
    } else {
        (0.0, 1.0)
    };
    let (np0, np1) = shift_linear_endpoints(p0, p1, shift, period);
    stops.push(tiny_skia::GradientStop::new(
        ((s0 - shift) / period).clamp(0.0, 1.0),
        to_skia_color(grad.start_color, opacity),
    ));
    if let Some(col) = grad.mid_color {
        stops.push(tiny_skia::GradientStop::new(
            ((s1 - shift) / period).clamp(0.0, 1.0),
            to_skia_color(col, opacity),
        ));
    }
    stops.push(tiny_skia::GradientStop::new(
        ((s2 - shift) / period).clamp(0.0, 1.0),
        to_skia_color(grad.end_color, opacity),
    ));
    (np0, np1, stops)
}

pub(super) fn fill_gradient_skia(
    pixmap: &mut tiny_skia::Pixmap,
    path: &tiny_skia::Path,
    rect: LayoutRect,
    grad: LinearGradient,
    ctx: SkiaPaintCtx<'_>,
) {
    let SkiaPaintCtx {
        opacity,
        tx: skia_tx,
        mask,
    } = ctx;
    let (sin_a, cos_a) = grad.angle_deg.to_radians().sin_cos();
    let (dx, dy) = (sin_a, -cos_a);
    let (hw, hh) = (0.5 * rect.width, 0.5 * rect.height);
    let half_proj = (dx.abs() * hw + dy.abs() * hh).max(1e-3);
    let (cx, cy) = (rect.x + hw, rect.y + hh);
    let raw_p0 = tiny_skia::Point::from_xy(cx - dx * half_proj, cy - dy * half_proj);
    let raw_p1 = tiny_skia::Point::from_xy(cx + dx * half_proj, cy + dy * half_proj);
    let (p0, p1, stops) = resolve_linear_gradient_stops(grad, opacity, raw_p0, raw_p1);
    let spread = if grad.repeating {
        tiny_skia::SpreadMode::Repeat
    } else {
        tiny_skia::SpreadMode::Pad
    };
    if let Some(shader) =
        tiny_skia::LinearGradient::new(p0, p1, stops, spread, tiny_skia::Transform::identity())
    {
        let paint = tiny_skia::Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };
        pixmap.fill_path(path, &paint, tiny_skia::FillRule::Winding, skia_tx, mask);
    }
}

fn fill_rect_aa_safe(
    pixmap: &mut tiny_skia::Pixmap,
    rect: tiny_skia::Rect,
    paint: &tiny_skia::Paint<'_>,
    skia_tx: tiny_skia::Transform,
    mask: Option<&tiny_skia::Mask>,
) {
    let phys_w = rect.width() * skia_tx.sx.abs();
    let phys_h = rect.height() * skia_tx.sy.abs();
    // [Domain Why]: tiny-skia 0.11.4 `hairline_aa::fill_dot8` hits `debug_assert!(false)` when
    // an anti-aliased subpixel-straddling rect is narrower than 2px in physical pixels.
    if paint.anti_alias && (phys_w < 2.0 || phys_h < 2.0) {
        let path = tiny_skia::PathBuilder::from_rect(rect);
        pixmap.fill_path(&path, paint, tiny_skia::FillRule::Winding, skia_tx, mask);
    } else {
        pixmap.fill_rect(rect, paint, skia_tx, mask);
    }
}

pub(super) fn fill_inset_border_skia(
    pixmap: &mut tiny_skia::Pixmap,
    (rect, radii, bw): (LayoutRect, [f32; 4], f32),
    color: Color,
    (opacity, skia_tx, mask): (f32, tiny_skia::Transform, Option<&tiny_skia::Mask>),
) {
    if radii.iter().all(|&r| r <= 0.05)
        && skia_tx.kx.abs() <= 1e-5
        && skia_tx.ky.abs() <= 1e-5
        && skia_tx.sx > 0.0
        && skia_tx.sy > 0.0
        && 2.0 * bw < rect.width.min(rect.height)
    {
        let edges = [
            rect.x * skia_tx.sx + skia_tx.tx,
            rect.y * skia_tx.sy + skia_tx.ty,
            (rect.x + rect.width) * skia_tx.sx + skia_tx.tx,
            (rect.y + rect.height) * skia_tx.sy + skia_tx.ty,
            (rect.x + bw) * skia_tx.sx + skia_tx.tx,
            (rect.y + bw) * skia_tx.sy + skia_tx.ty,
            (rect.x + rect.width - bw) * skia_tx.sx + skia_tx.tx,
            (rect.y + rect.height - bw) * skia_tx.sy + skia_tx.ty,
        ];
        let mut paint = tiny_skia::Paint {
            anti_alias: !edges.iter().all(|e| (e - e.round()).abs() <= 0.02),
            ..Default::default()
        };
        paint.set_color(to_skia_color(color, opacity));
        let mid_h = rect.height - 2.0 * bw;
        let sides = [
            tiny_skia::Rect::from_xywh(rect.x, rect.y, rect.width, bw),
            tiny_skia::Rect::from_xywh(rect.x, rect.y + rect.height - bw, rect.width, bw),
            tiny_skia::Rect::from_xywh(rect.x, rect.y + bw, bw, mid_h),
            tiny_skia::Rect::from_xywh(rect.x + rect.width - bw, rect.y + bw, bw, mid_h),
        ];
        for side in sides.into_iter().flatten() {
            fill_rect_aa_safe(pixmap, side, &paint, skia_tx, mask);
        }
        return;
    }
    let mut pb = tiny_skia::PathBuilder::new();
    append_round_rect_4_subpath(&mut pb, rect.x, rect.y, rect.width, rect.height, radii);
    let rule = if 2.0 * bw < rect.width.min(rect.height) {
        append_round_rect_4_subpath(
            &mut pb,
            rect.x + bw,
            rect.y + bw,
            rect.width - 2.0 * bw,
            rect.height - 2.0 * bw,
            radii.map(|r| (r - bw).max(0.0)),
        );
        tiny_skia::FillRule::EvenOdd
    } else {
        tiny_skia::FillRule::Winding
    };
    if let Some(ring_path) = pb.finish() {
        let mut paint = tiny_skia::Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(to_skia_color(color, opacity));
        pixmap.fill_path(&ring_path, &paint, rule, skia_tx, mask);
    }
}

fn try_fill_sharp_rect_skia(
    pixmap: &mut tiny_skia::Pixmap,
    mask: Option<&tiny_skia::Mask>,
    a: &StyledBoxSkiaArgs,
    skia_tx: tiny_skia::Transform,
) -> bool {
    let tx = a.scaled_transform;
    if a.corner_radii.iter().any(|&r| r > 0.05)
        || a.background_gradient.is_some()
        || a.radial_gradient.is_some()
        || a.conic_gradient.is_some()
        || tx.b.abs() > 1e-5
        || tx.c.abs() > 1e-5
        || tx.a <= 0.0
        || tx.d <= 0.0
    {
        return false;
    }
    if a.background_color.a > 0 {
        let Some(rect) =
            tiny_skia::Rect::from_xywh(a.rect.x, a.rect.y, a.rect.width, a.rect.height)
        else {
            return false;
        };
        let opaque = a.background_color.a == 255 && a.opacity >= 0.999;
        let x0 = tx.a * a.rect.x + tx.tx;
        let y0 = tx.d * a.rect.y + tx.ty;
        let pw = pixmap.width() as f32;
        let ph = pixmap.height() as f32;
        let x1 = x0 + tx.a * a.rect.width;
        let y1 = y0 + tx.d * a.rect.height;
        if mask.is_none() && opaque && x0 <= 0.0 && y0 <= 0.0 && x1 >= pw && y1 >= ph {
            pixmap.fill(to_skia_color(a.background_color, 1.0));
        } else {
            let aligned = [x0, y0, x1, y1]
                .iter()
                .all(|e| (e - e.round()).abs() <= 0.02);
            let mut paint = tiny_skia::Paint {
                anti_alias: !aligned,
                ..Default::default()
            };
            paint.set_color(to_skia_color(a.background_color, a.opacity));
            fill_rect_aa_safe(pixmap, rect, &paint, skia_tx, mask);
        }
    }
    true
}

fn has_overlapping_box_layers_skia(a: &StyledBoxSkiaArgs) -> bool {
    let count = usize::from(a.background_color.a > 0)
        + usize::from(a.background_gradient.is_some())
        + usize::from(a.radial_gradient.is_some())
        + usize::from(a.conic_gradient.is_some())
        + usize::from(a.border_width > 0.0 && a.border_color.a > 0)
        + usize::from(a.box_shadow.is_some_and(|s| s.inset && s.color.a > 0));
    count >= 2
}

fn paint_box_surface_group_skia(
    pixmap: &mut tiny_skia::Pixmap,
    outer_path: &tiny_skia::Path,
    a: &StyledBoxSkiaArgs,
    ctx: SkiaPaintCtx<'_>,
) {
    if a.background_color.a > 0 {
        fill_skia_path(
            pixmap,
            outer_path,
            a.background_color,
            ctx.opacity,
            ctx.tx,
            ctx.mask,
        );
    }
    if let Some(grad) = a.background_gradient {
        fill_gradient_skia(pixmap, outer_path, a.rect, grad, ctx);
    }
    if let Some(rg) = a.radial_gradient {
        super::tiny_skia_radial::fill_radial_gradient_skia(pixmap, outer_path, a.rect, rg, ctx);
    }
    if let Some(cg) = a.conic_gradient {
        super::tiny_skia_conic::fill_conic_gradient_skia(pixmap, outer_path, a.rect, cg, ctx);
    }
    if a.border_width > 0.0 && a.border_color.a > 0 {
        fill_inset_border_skia(
            pixmap,
            (a.rect, a.corner_radii, a.border_width),
            a.border_color,
            (ctx.opacity, ctx.tx, ctx.mask),
        );
    }
}

fn render_inset_shadow_if_any(
    pixmap: &mut tiny_skia::Pixmap,
    shadow_cache: &mut super::tiny_skia_shadow_cache::ShadowPatchCache,
    a: &StyledBoxSkiaArgs,
    (opacity, scaled_transform, mask): (f32, Affine2, Option<&tiny_skia::Mask>),
) {
    if let Some(sh) = a.box_shadow.filter(|s| s.inset) {
        let ctx = super::tiny_skia_prim::SkiaBoxEffectCtx {
            rect: a.rect,
            scaled_transform,
            opacity,
            border_width: a.border_width.max(0.0),
            corner_radii: a.corner_radii,
            mask,
        };
        super::tiny_skia_effects::render_box_shadow_skia(pixmap, shadow_cache, &ctx, sh);
    }
}

fn try_paint_stacked_gradient_group_skia(
    pixmap: &mut tiny_skia::Pixmap,
    outer_path: &tiny_skia::Path,
    mask: Option<&tiny_skia::Mask>,
    shadow_cache: &mut super::tiny_skia_shadow_cache::ShadowPatchCache,
    a: &StyledBoxSkiaArgs,
    skia_tx: tiny_skia::Transform,
) -> bool {
    if !(a.opacity < 0.999 && has_overlapping_box_layers_skia(a)) {
        return false;
    }
    let vp = (pixmap.width(), pixmap.height());
    let bounds = crate::damage_expand::transform_padded_bounds_px(
        a.rect,
        0.0,
        a.scaled_transform,
        2.0,
        vp,
        1.0,
    );
    if bounds.is_empty() {
        return false;
    }
    let Some(mut scratch) = tiny_skia::Pixmap::new(bounds.width, bounds.height) else {
        return false;
    };
    let shifted_tx = skia_tx.post_translate(-(bounds.x as f32), -(bounds.y as f32));
    paint_box_surface_group_skia(
        &mut scratch,
        outer_path,
        a,
        SkiaPaintCtx {
            opacity: 1.0,
            tx: shifted_tx,
            mask: None,
        },
    );
    let shifted_aff = Affine2 {
        tx: a.scaled_transform.tx - bounds.x as f32,
        ty: a.scaled_transform.ty - bounds.y as f32,
        ..a.scaled_transform
    };
    render_inset_shadow_if_any(&mut scratch, shadow_cache, a, (1.0, shifted_aff, None));
    let paint = tiny_skia::PixmapPaint {
        opacity: a.opacity,
        blend_mode: tiny_skia::BlendMode::SourceOver,
        quality: tiny_skia::FilterQuality::Nearest,
    };
    pixmap.draw_pixmap(
        bounds.x as i32,
        bounds.y as i32,
        scratch.as_ref(),
        &paint,
        tiny_skia::Transform::identity(),
        mask,
    );
    true
}

pub(super) fn paint_styled_box_surfaces_skia(
    pixmap: &mut tiny_skia::Pixmap,
    mask: Option<&tiny_skia::Mask>,
    shadow_cache: &mut super::tiny_skia_shadow_cache::ShadowPatchCache,
    a: &StyledBoxSkiaArgs,
) {
    let skia_tx = to_skia_transform(a.scaled_transform);
    let needs_group_opacity = a.opacity < 0.999 && has_overlapping_box_layers_skia(a);
    if !needs_group_opacity && try_fill_sharp_rect_skia(pixmap, mask, a, skia_tx) {
        if a.border_width > 0.0 && a.border_color.a > 0 {
            fill_inset_border_skia(
                pixmap,
                (a.rect, a.corner_radii, a.border_width),
                a.border_color,
                (a.opacity, skia_tx, mask),
            );
        }
        render_inset_shadow_if_any(
            pixmap,
            shadow_cache,
            a,
            (a.opacity, a.scaled_transform, mask),
        );
        return;
    }
    let Some(outer_path) = build_skia_round_rect_4(
        a.rect.x,
        a.rect.y,
        a.rect.width,
        a.rect.height,
        a.corner_radii,
    ) else {
        return;
    };
    if try_paint_stacked_gradient_group_skia(pixmap, &outer_path, mask, shadow_cache, a, skia_tx) {
        return;
    }
    paint_box_surface_group_skia(
        pixmap,
        &outer_path,
        a,
        SkiaPaintCtx {
            opacity: a.opacity,
            tx: skia_tx,
            mask,
        },
    );
    render_inset_shadow_if_any(
        pixmap,
        shadow_cache,
        a,
        (a.opacity, a.scaled_transform, mask),
    );
}

#[cfg(test)]
mod tests {
    use super::super::renderer_state::TinySkiaRenderer;
    use crate::RendererBackend;
    use krui_scene::{DrawPrimitive, GpuResourceLimits, PaintScene};
    use krui_style::{Affine2, Color, LayoutRect};

    #[test]
    fn narrow_aa_borders_and_rects_do_not_panic_across_fractional_scales() {
        let mut renderer = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
        for scale in [1.0_f32, 1.15, 1.25, 1.33, 1.5, 1.75, 2.0] {
            let mut scene = PaintScene::new(160, 120, Color::rgb(15, 23, 42));
            scene.scale_factor = scale;
            scene.primitives.push(DrawPrimitive::StyledBox {
                rect: LayoutRect {
                    x: 10.25,
                    y: 14.33,
                    width: 64.0,
                    height: 36.0,
                },
                clip: None,
                transform: Affine2::IDENTITY,
                opacity: 1.0,
                background_color: Color::rgba(255, 255, 255, 40),
                border_color: Color::rgb(59, 130, 246),
                border_width: 1.0,
                corner_radii: [0.0; 4],
                effects: None,
            });
            scene.primitives.push(DrawPrimitive::StyledBox {
                rect: LayoutRect {
                    x: 20.17,
                    y: 60.41,
                    width: 80.5,
                    height: 28.0,
                },
                clip: None,
                transform: Affine2::IDENTITY,
                opacity: 1.0,
                background_color: Color::TRANSPARENT,
                border_color: Color::rgb(249, 115, 22),
                border_width: 1.5,
                corner_radii: [0.0; 4],
                effects: None,
            });
            scene.primitives.push(DrawPrimitive::StyledBox {
                rect: LayoutRect {
                    x: 112.37,
                    y: 12.19,
                    width: 1.0,
                    height: 44.0,
                },
                clip: None,
                transform: Affine2::IDENTITY,
                opacity: 1.0,
                background_color: Color::rgb(226, 232, 240),
                border_color: Color::TRANSPARENT,
                border_width: 0.0,
                corner_radii: [0.0; 4],
                effects: None,
            });
            let _stats = renderer.render_scene(&scene);
            let rgba = renderer.framebuffer_rgba().expect("rendered framebuffer");
            assert!(!rgba.is_empty(), "empty framebuffer at scale {scale}");
        }
    }
}
