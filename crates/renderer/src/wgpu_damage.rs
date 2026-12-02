//! GPU partial-damage planning, backdrop/shadow rect expansion, and layer-balanced primitive filtering.

use krui_core::{DrawPrimitive, PaintScene, ScrollShiftHint};
use krui_layout::LayoutRect;
use krui_style::{Affine2, Color, DamageRect};

const FULL_REDRAW_AREA_PCT: u64 = 65;
const MAX_GPU_DAMAGE_RECTS: usize = 8;

/// Planned `wgpu` rendering strategy for an incoming [`PaintScene`] and damage payload.
pub(crate) enum DamagePlan {
    NoOp,
    FullRepaint,
    Partial {
        rects: Vec<DamageRect>,
        shifts: Vec<ScrollShiftHint>,
    },
}

/// Checks primitives for live host `ExternalTexture` slots whose contents can mutate in-place on GPU.
fn collect_external_texture_damage(
    prims: &[DrawPrimitive],
    scale: f32,
    vp: (u32, u32),
    out: &mut Vec<DamageRect>,
) {
    for prim in prims {
        if let DrawPrimitive::Image {
            rect,
            transform,
            opacity,
            source: krui_core::ImageSource::External { .. },
            ..
        } = prim
        {
            if *opacity > 0.0 {
                let bounds = transform_bounds_px(*rect, *transform, 3.0, scale, vp);
                if !bounds.is_empty() {
                    out.push(bounds);
                }
            }
        }
    }
}

/// Decides between Case A (`NoOp`), Case B (`FullRepaint`), and Case C (`Partial`),
/// expanding rects for intersecting box shadows and `backdrop-filter` Dual-Kawase blur margins.
pub(crate) fn plan_damage_render(
    scene: &PaintScene,
    dirty: &[DamageRect],
    scroll_shifts: &[ScrollShiftHint],
    vp: (u32, u32),
    scale: f32,
    prev_valid: bool,
    prev_clear: Option<Color>,
) -> DamagePlan {
    let valid_base =
        prev_valid && prev_clear == Some(scene.clear_color) && scene.clear_color.a == 255;
    if !valid_base {
        return DamagePlan::FullRepaint;
    }

    let (vw, vh) = vp;
    let mut rects: Vec<DamageRect> = dirty
        .iter()
        .map(|r| r.clamp_to(vw, vh))
        .filter(|r| !r.is_empty())
        .collect();
    collect_external_texture_damage(&scene.primitives, scale, vp, &mut rects);
    if rects.is_empty() && scroll_shifts.is_empty() {
        return DamagePlan::NoOp;
    }

    let fb_area = (vw as u64) * (vh as u64);
    merge_overlapping_rects(&mut rects);
    let pre_area: u64 = rects.iter().map(|r| r.area()).sum();
    if fb_area == 0 || pre_area.saturating_mul(100) >= fb_area.saturating_mul(FULL_REDRAW_AREA_PCT)
    {
        return DamagePlan::FullRepaint;
    }

    let max_cmds = scene.primitives.len();
    expand_damage_rects(&scene.primitives[..max_cmds], &mut rects, scale, vp);
    merge_damage_rects_in_place(&mut rects);

    let dmg_area: u64 = rects.iter().map(|r| r.area()).sum();
    if dmg_area.saturating_mul(100) >= fb_area.saturating_mul(FULL_REDRAW_AREA_PCT) {
        return DamagePlan::FullRepaint;
    }
    if rects.is_empty() && !scroll_shifts.is_empty() {
        return DamagePlan::FullRepaint;
    }
    DamagePlan::Partial {
        rects,
        shifts: scroll_shifts.to_vec(),
    }
}

/// Expands damage rects once for intersecting shadow/outline owners, then to a fixed point
/// for any `backdrop-filter` / layer blur whose Dual-Kawase neighborhood (`(blur*3).max(16) + 4`)
/// overlaps a damaged region.
fn expand_damage_rects(
    prims: &[DrawPrimitive],
    rects: &mut [DamageRect],
    scale: f32,
    vp: (u32, u32),
) {
    for prim in prims {
        if let Some((core, expanded, false)) = classify_prim_expansion(prim, scale, vp) {
            for d in rects.iter_mut() {
                if d.intersects(core) {
                    *d = d.union(expanded);
                }
            }
        }
    }
    for _ in 0..4 {
        let mut grew = false;
        for prim in prims {
            if let Some((_, blur_bounds, true)) = classify_prim_expansion(prim, scale, vp) {
                for d in rects.iter_mut() {
                    if d.intersects(blur_bounds) && d.union(blur_bounds) != *d {
                        *d = d.union(blur_bounds);
                        grew = true;
                    }
                }
            }
        }
        if !grew {
            break;
        }
    }
}

fn classify_prim_expansion(
    prim: &DrawPrimitive,
    scale: f32,
    vp: (u32, u32),
) -> Option<(DamageRect, DamageRect, bool)> {
    match prim {
        DrawPrimitive::StyledBox {
            rect,
            transform,
            opacity,
            box_shadow,
            backdrop_blur_px,
            ..
        } if *opacity > 0.0 => {
            let is_blur = *backdrop_blur_px > 0.5;
            let blur_pad = if is_blur {
                let r_phys = (*backdrop_blur_px * scale).clamp(0.5, 64.0);
                (r_phys * 3.0).max(16.0) + 4.0
            } else {
                0.0
            };
            let shadow_pad = box_shadow.map_or(0.0, |sh| {
                sh.blur_radius.max(0.0) * 3.0 * scale
                    + sh.spread_radius.abs() * scale
                    + sh.offset_x.abs().max(sh.offset_y.abs()) * scale
                    + 4.0
            });
            let pad = blur_pad.max(shadow_pad);
            if pad <= 0.0 {
                return None;
            }
            let core = transform_bounds_px(*rect, *transform, 2.0, scale, vp);
            let exp = transform_bounds_px(*rect, *transform, pad, scale, vp);
            Some((core, exp, is_blur))
        }
        DrawPrimitive::PushLayer { bounds, filter, .. } if filter.blur_px > 0.5 => {
            let pad = (filter.blur_px * scale * 3.0).max(16.0) + 4.0;
            let core = transform_bounds_px(*bounds, Affine2::IDENTITY, 2.0, scale, vp);
            let exp = transform_bounds_px(*bounds, Affine2::IDENTITY, pad, scale, vp);
            Some((core, exp, true))
        }
        _ => None,
    }
}

fn merge_overlapping_rects(rects: &mut Vec<DamageRect>) {
    let mut i = 0;
    while i < rects.len() {
        let mut j = i + 1;
        while j < rects.len() {
            if rects[i].intersects(rects[j]) {
                rects[i] = rects[i].union(rects[j]);
                rects.swap_remove(j);
                j = i + 1;
            } else {
                j += 1;
            }
        }
        i += 1;
    }
}

fn merge_damage_rects_in_place(rects: &mut Vec<DamageRect>) {
    merge_overlapping_rects(rects);
    if rects.len() > MAX_GPU_DAMAGE_RECTS {
        let mut combined = rects[0];
        for &r in &rects[1..] {
            combined = combined.union(r);
        }
        rects.clear();
        rects.push(combined);
    }
}

fn transform_bounds_px(
    rect: LayoutRect,
    tx: Affine2,
    pad_phys: f32,
    scale: f32,
    (vw, vh): (u32, u32),
) -> DamageRect {
    let (min_x_f, min_y_f, max_x_f, max_y_f) = if tx.a == 1.0
        && tx.b == 0.0
        && tx.c == 0.0
        && tx.d == 1.0
        && rect.width >= 0.0
        && rect.height >= 0.0
    {
        (
            (rect.x + tx.tx) * scale - pad_phys,
            (rect.y + tx.ty) * scale - pad_phys,
            (rect.x + rect.width + tx.tx) * scale + pad_phys,
            (rect.y + rect.height + tx.ty) * scale + pad_phys,
        )
    } else {
        let pts = [
            tx.transform_point(rect.x, rect.y),
            tx.transform_point(rect.x + rect.width, rect.y),
            tx.transform_point(rect.x + rect.width, rect.y + rect.height),
            tx.transform_point(rect.x, rect.y + rect.height),
        ];
        (
            pts[..4].iter().map(|p| p.0).fold(f32::INFINITY, f32::min) * scale - pad_phys,
            pts[..4].iter().map(|p| p.1).fold(f32::INFINITY, f32::min) * scale - pad_phys,
            pts[..4]
                .iter()
                .map(|p| p.0)
                .fold(f32::NEG_INFINITY, f32::max)
                * scale
                + pad_phys,
            pts[..4]
                .iter()
                .map(|p| p.1)
                .fold(f32::NEG_INFINITY, f32::max)
                * scale
                + pad_phys,
        )
    };
    let min_x = min_x_f.floor().max(0.0) as u32;
    let min_y = min_y_f.floor().max(0.0) as u32;
    let max_x = max_x_f.ceil().max(0.0) as u32;
    let max_y = max_y_f.ceil().max(0.0) as u32;
    DamageRect::new(
        min_x,
        min_y,
        max_x.saturating_sub(min_x),
        max_y.saturating_sub(min_y),
    )
    .clamp_to(vw, vh)
}

fn glyph_batch_bounds(
    origin_x: f32,
    origin_y: f32,
    glyphs: &[krui_text::RasterizedGlyph],
) -> Option<LayoutRect> {
    if glyphs.is_empty() {
        return None;
    }
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    );
    for g in glyphs {
        let (gx, gy) = (origin_x + g.x, origin_y + g.y);
        min_x = min_x.min(gx);
        min_y = min_y.min(gy);
        max_x = max_x.max(gx + g.width as f32);
        max_y = max_y.max(gy + g.height as f32);
    }
    Some(LayoutRect {
        x: min_x,
        y: min_y,
        width: (max_x - min_x).max(0.0),
        height: (max_y - min_y).max(0.0),
    })
}

fn primitive_overlaps_rect(
    prim: &DrawPrimitive,
    dmg: DamageRect,
    scale: f32,
    vp: (u32, u32),
) -> bool {
    let bounds = match prim {
        DrawPrimitive::StyledBox {
            rect,
            transform,
            box_shadow,
            backdrop_blur_px,
            ..
        } => {
            let shadow_pad = box_shadow.map_or(0.0, |s| {
                s.blur_radius.max(0.0) * 3.0 * scale
                    + s.spread_radius.abs() * scale
                    + s.offset_x.abs().max(s.offset_y.abs()) * scale
            });
            let blur_pad = if *backdrop_blur_px > 0.5 {
                (*backdrop_blur_px * scale * 3.0).max(16.0) + 4.0
            } else {
                0.0
            };
            transform_bounds_px(*rect, *transform, 3.0 + shadow_pad.max(blur_pad), scale, vp)
        }
        DrawPrimitive::Image {
            rect, transform, ..
        } => transform_bounds_px(*rect, *transform, 3.0, scale, vp),
        DrawPrimitive::TextGlyphs {
            origin_x,
            origin_y,
            transform,
            glyphs,
            ..
        } => {
            let Some(r) = glyph_batch_bounds(*origin_x, *origin_y, glyphs) else {
                return false;
            };
            transform_bounds_px(r, *transform, 3.0, scale, vp)
        }
        DrawPrimitive::CanvasBatch {
            viewport,
            transform,
            ..
        } => transform_bounds_px(*viewport, *transform, 3.0, scale, vp),
        DrawPrimitive::PushLayer { bounds, filter, .. } => {
            let pad = if filter.blur_px > 0.5 {
                (filter.blur_px * scale * 3.0).max(16.0) + 4.0
            } else {
                3.0
            };
            transform_bounds_px(*bounds, Affine2::IDENTITY, pad, scale, vp)
        }
        DrawPrimitive::PopLayer => return false,
    };
    bounds.intersects(dmg)
}

/// Filters `prims` to those overlapping `dmg` while keeping `PushLayer`/`PopLayer` pairs balanced.
pub(crate) fn filter_primitives_for_damage(
    prims: &[DrawPrimitive],
    dmg: DamageRect,
    scale: f32,
    vp: (u32, u32),
) -> Vec<DrawPrimitive> {
    let mut out = Vec::with_capacity(prims.len().min(64));
    let mut layer_stack: Vec<(usize, bool)> = Vec::new();
    for prim in prims {
        match prim {
            DrawPrimitive::PushLayer { .. } => {
                let start = out.len();
                let hit = primitive_overlaps_rect(prim, dmg, scale, vp);
                out.push(prim.clone());
                layer_stack.push((start, hit));
            }
            DrawPrimitive::PopLayer => {
                if let Some((start, hit)) = layer_stack.pop() {
                    if hit {
                        out.push(DrawPrimitive::PopLayer);
                        if let Some((_, parent_hit)) = layer_stack.last_mut() {
                            *parent_hit = true;
                        }
                    } else {
                        out.truncate(start);
                    }
                }
            }
            _ => {
                let inside_layer = !layer_stack.is_empty();
                let hits = primitive_overlaps_rect(prim, dmg, scale, vp);
                if inside_layer || hits {
                    if hits {
                        for (_, h) in &mut layer_stack {
                            *h = true;
                        }
                    }
                    out.push(prim.clone());
                }
            }
        }
    }
    while let Some((_, hit)) = layer_stack.pop() {
        if hit {
            out.push(DrawPrimitive::PopLayer);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_style::{BoxShadow, Color};

    #[test]
    fn expand_damage_rects_preserves_large_box_shadow_with_backdrop_blur() {
        let prims = [DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x: 100.0,
                y: 80.0,
                width: 60.0,
                height: 40.0,
            },
            clip: None,
            clip_radius: 0.0,
            clip_radii: [0.0; 4],
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::WHITE,
            background_gradient: None,
            radial_gradient: None,
            conic_gradient: None,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            border_radius: 0.0,
            corner_radii: [0.0; 4],
            box_shadow: Some(BoxShadow {
                offset_x: 32.0,
                offset_y: 28.0,
                blur_radius: 12.0,
                spread_radius: 4.0,
                color: Color::BLACK,
                inset: false,
            }),
            backdrop_blur_px: 4.0,
        }];
        let mut rects = [DamageRect::new(110, 90, 20, 20)];
        expand_damage_rects(&prims, &mut rects, 1.0, (400, 300));
        assert!(rects[0].x <= 28 && rects[0].y <= 8);
        assert!(rects[0].x + rects[0].width >= 232);
        assert!(rects[0].y + rects[0].height >= 192);
    }

    fn external_image_scene(w: u32, h: u32, img_rect: LayoutRect) -> PaintScene {
        let mut scene = PaintScene::new(w, h, Color::BLACK);
        scene.primitives.push(DrawPrimitive::Image {
            rect: img_rect,
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            clip: None,
            clip_radius: 0.0,
            clip_radii: [0.0; 4],
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            border_radius: 0.0,
            source: krui_core::ImageSource::External {
                id: krui_core::ExternalTextureId(42),
                width: img_rect.width as u32,
                height: img_rect.height as u32,
            },
        });
        scene
    }

    #[test]
    fn plan_damage_render_repaints_external_texture_on_empty_or_disjoint_damage() {
        let small = external_image_scene(
            400,
            300,
            LayoutRect {
                x: 10.0,
                y: 10.0,
                width: 80.0,
                height: 60.0,
            },
        );
        match plan_damage_render(&small, &[], &[], (400, 300), 1.0, true, Some(Color::BLACK)) {
            DamagePlan::Partial { rects, .. } => {
                assert!(rects
                    .iter()
                    .any(|r| r.intersects(DamageRect::new(10, 10, 80, 60))));
            }
            _ => panic!("expected Partial damage plan for <65% ExternalTexture"),
        }

        let large = external_image_scene(
            400,
            300,
            LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 380.0,
                height: 280.0,
            },
        );
        assert!(matches!(
            plan_damage_render(&large, &[], &[], (400, 300), 1.0, true, Some(Color::BLACK)),
            DamagePlan::FullRepaint
        ));
    }
}
