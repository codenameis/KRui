//! Optional per-frame damage rectangle tracking (`DirtyFlagOnly` vs `BoundingRects`).

mod merge;
pub(crate) use self::merge::merge_damage_rects;
use self::merge::{diff_snapshots, glyph_run_world_rect, transform_and_clamp};
use super::damage_hash::hash_primitive;
use krui_scene::{DrawPrimitive, PaintScene, PrimBoundsKind};
use krui_style::LayoutRect;
use krui_style::{Affine2, Color};
use krui_ui_types::{DamageRect, DamageTrackingMode};

pub(super) const PRIMITIVE_AA_PAD_PX: f32 = 2.0;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct TrackedPrimSnap {
    pub(super) bounds: DamageRect,
    pub(super) signature: u64,
}

/// Tracks changed viewport damage rectangles between consecutive [`PaintScene`] frames when enabled.
#[derive(Clone, Debug, Default)]
pub struct DamageTracker {
    mode: DamageTrackingMode,
    prev_snaps: Vec<Option<TrackedPrimSnap>>,
    curr_snaps: Vec<Option<TrackedPrimSnap>>,
    layer_stack: Vec<(bool, f32)>,
    prev_vp: (u32, u32),
    prev_scale_bits: u32,
    prev_clear: Color,
    force_full: bool,
}

impl DamageTracker {
    /// Returns the active [`DamageTrackingMode`].
    #[must_use]
    pub const fn mode(&self) -> DamageTrackingMode {
        self.mode
    }

    /// Switches tracking mode, marking the next frame full-damage if bounding tracking is enabled.
    pub fn set_mode(&mut self, mode: DamageTrackingMode) {
        if self.mode != mode {
            self.mode = mode;
            self.prev_snaps.clear();
            self.force_full = true;
        }
    }

    /// Shrinks scratch snapshot buffers when idle without invalidating the active damage baseline.
    pub(crate) fn trim_idle(&mut self) {
        self.curr_snaps.clear();
        self.curr_snaps.shrink_to_fit();
        self.layer_stack.clear();
        self.layer_stack.shrink_to_fit();
        if self.prev_snaps.capacity() > 512
            && self.prev_snaps.len().saturating_mul(4) < self.prev_snaps.capacity()
        {
            self.prev_snaps
                .shrink_to(self.prev_snaps.len().saturating_mul(2).max(256));
        }
    }

    /// Marks the next frame as requiring full framebuffer refresh.
    pub fn invalidate_full(&mut self) {
        self.force_full = true;
    }

    /// Computes structured damage output (rects + `full_repaint`) for `scene`.
    pub fn compute_damage_output(&mut self, scene: &PaintScene) -> krui_scene::FrameDamageOutput {
        let DamageTrackingMode::BoundingRects {
            split_area_ratio_x10,
            max_rects_per_commit,
        } = self.mode
        else {
            self.prev_vp = (scene.width, scene.height);
            self.prev_scale_bits = scene.scale_factor.to_bits();
            self.prev_clear = scene.clear_color;
            self.force_full = false;
            return krui_scene::FrameDamageOutput {
                rects: Vec::new(),
                scroll_shift: None,
                full_repaint: true,
            };
        };

        let scale = if scene.scale_factor.is_finite() {
            scene.scale_factor.clamp(1.0, 4.0)
        } else {
            1.0
        };
        let phys_w = ((scene.width as f32 * scale).round() as u32).max(1);
        let phys_h = ((scene.height as f32 * scale).round() as u32).max(1);
        collect_primitive_snaps(
            scene,
            scale,
            (phys_w, phys_h),
            &mut self.curr_snaps,
            &mut self.layer_stack,
        );

        let full_invalidate = self.force_full
            || self.prev_vp != (scene.width, scene.height)
            || self.prev_scale_bits != scene.scale_factor.to_bits()
            || self.prev_clear != scene.clear_color;

        let out = if full_invalidate {
            vec![DamageRect::new(0, 0, phys_w, phys_h)]
        } else {
            diff_snapshots(
                &self.prev_snaps,
                &self.curr_snaps,
                max_rects_per_commit,
                split_area_ratio_x10,
            )
        };

        std::mem::swap(&mut self.prev_snaps, &mut self.curr_snaps);
        self.prev_vp = (scene.width, scene.height);
        self.prev_scale_bits = scene.scale_factor.to_bits();
        self.prev_clear = scene.clear_color;
        self.force_full = false;
        krui_scene::FrameDamageOutput {
            rects: out,
            scroll_shift: None,
            full_repaint: full_invalidate,
        }
    }

    /// Updates cached snapshots for a possibly variable-length `PaintSlot` splice without full O(N) scan.
    pub(crate) fn splice_snapshot_range(
        &mut self,
        (start, old_len): (usize, usize),
        patched: &[DrawPrimitive],
        scale: f32,
        (phys_w, phys_h): (u32, u32),
    ) -> bool {
        if !matches!(self.mode, DamageTrackingMode::BoundingRects { .. })
            || self.force_full
            || start + old_len > self.prev_snaps.len()
        {
            return false;
        }
        if patched.len() == old_len {
            for (i, prim) in patched.iter().enumerate() {
                self.prev_snaps[start + i] = snap_for_primitive(prim, scale, phys_w, phys_h);
            }
        } else {
            let replacement = patched
                .iter()
                .map(|prim| snap_for_primitive(prim, scale, phys_w, phys_h));
            self.prev_snaps.splice(start..start + old_len, replacement);
        }
        true
    }

    /// Synchronizes stored snapshot baseline cleanly after emitting a `ScrollShiftHint`.
    pub(crate) fn sync_without_diff(&mut self, scene: &PaintScene) {
        self.prev_vp = (scene.width, scene.height);
        self.prev_scale_bits = scene.scale_factor.to_bits();
        self.prev_clear = scene.clear_color;
        self.force_full = false;
        if matches!(self.mode, DamageTrackingMode::BoundingRects { .. }) {
            let scale = if scene.scale_factor.is_finite() {
                scene.scale_factor.clamp(1.0, 4.0)
            } else {
                1.0
            };
            let phys_w = ((scene.width as f32 * scale).round() as u32).max(1);
            let phys_h = ((scene.height as f32 * scale).round() as u32).max(1);
            collect_primitive_snaps(
                scene,
                scale,
                (phys_w, phys_h),
                &mut self.prev_snaps,
                &mut self.layer_stack,
            );
        } else {
            self.prev_snaps.clear();
        }
    }
}

pub(crate) fn bounds_of_primitives_px(
    prims: &[DrawPrimitive],
    scale: f32,
    phys_w: u32,
    phys_h: u32,
) -> DamageRect {
    let mut acc = DamageRect::default();
    for prim in prims {
        if let Some((rect, tx, extra_pad)) = primitive_world_rect(prim, scale) {
            let b = transform_and_clamp(rect, tx, extra_pad, scale, phys_w, phys_h);
            if !b.is_empty() {
                acc = if acc.is_empty() { b } else { acc.union(b) };
            }
        }
    }
    acc
}

pub(crate) fn primitive_bounds_px(
    prim: &DrawPrimitive,
    scale: f32,
    phys_w: u32,
    phys_h: u32,
) -> Option<DamageRect> {
    let (rect, tx, extra_pad) = primitive_world_rect(prim, scale)?;
    Some(transform_and_clamp(
        rect, tx, extra_pad, scale, phys_w, phys_h,
    ))
}

fn snap_for_primitive(
    prim: &DrawPrimitive,
    scale: f32,
    phys_w: u32,
    phys_h: u32,
) -> Option<TrackedPrimSnap> {
    let bounds = primitive_bounds_px(prim, scale, phys_w, phys_h)?;
    Some(TrackedPrimSnap {
        bounds,
        signature: hash_primitive(prim),
    })
}

fn collect_primitive_snaps(
    scene: &PaintScene,
    scale: f32,
    (phys_w, phys_h): (u32, u32),
    out: &mut Vec<Option<TrackedPrimSnap>>,
    layer_stack: &mut Vec<(bool, f32)>,
) {
    layer_stack.clear();
    out.clear();
    if out.capacity() < scene.primitives.len() {
        out.reserve(scene.primitives.len() - out.capacity());
    }
    let mut persp_depth = 0_usize;
    let mut blur_pad_sum = 0.0_f32;
    for prim in &scene.primitives {
        let mut snap = snap_for_primitive(prim, scale, phys_w, phys_h);
        if persp_depth > 0 {
            snap = Some(TrackedPrimSnap {
                bounds: DamageRect::new(0, 0, phys_w, phys_h),
                signature: hash_primitive(prim),
            });
        } else if blur_pad_sum > 0.0
            && let Some(ref mut s) = snap
        {
            let pad = (blur_pad_sum * scale).ceil().max(0.0) as u32;
            let x0 = s.bounds.x.saturating_sub(pad);
            let y0 = s.bounds.y.saturating_sub(pad);
            let x1 = s
                .bounds
                .x
                .saturating_add(s.bounds.width)
                .saturating_add(pad)
                .min(phys_w);
            let y1 = s
                .bounds
                .y
                .saturating_add(s.bounds.height)
                .saturating_add(pad)
                .min(phys_h);
            s.bounds = DamageRect::new(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0));
        }
        if let Some(pl) = prim.push_layer_view() {
            let has_p = pl.perspective().is_some();
            let raw_bp = finite_blur_pad(pl.filter().blur_px);
            layer_stack.push((has_p, blur_pad_sum));
            if has_p {
                persp_depth += 1;
            }
            let next_sum = blur_pad_sum + raw_bp;
            if next_sum.is_finite() {
                blur_pad_sum = next_sum;
            }
        } else if prim.is_pop_layer()
            && let Some((has_p, prev_bp)) = layer_stack.pop()
        {
            if has_p {
                persp_depth = persp_depth.saturating_sub(1);
            }
            blur_pad_sum = prev_bp;
        }
        out.push(snap);
    }
}

const MAX_FINITE_SHADOW_COORD: f32 = 1e30;

#[inline]
fn finite_blur_pad(blur_px: f32) -> f32 {
    if blur_px.is_finite() {
        blur_px.clamp(0.0, 64.0) * 3.0
    } else {
        0.0
    }
}

#[inline]
fn shadow_metrics_in_bounds(s: krui_style::BoxShadow) -> bool {
    s.blur_radius.is_finite()
        && s.blur_radius.abs() <= MAX_FINITE_SHADOW_COORD
        && s.spread_radius.is_finite()
        && s.spread_radius.abs() <= MAX_FINITE_SHADOW_COORD
        && s.offset_x.is_finite()
        && s.offset_x.abs() <= MAX_FINITE_SHADOW_COORD
        && s.offset_y.is_finite()
        && s.offset_y.abs() <= MAX_FINITE_SHADOW_COORD
}

fn primitive_world_rect(prim: &DrawPrimitive, scale: f32) -> Option<(LayoutRect, Affine2, f32)> {
    match prim.bounds_kind() {
        PrimBoundsKind::StyledBox {
            rect,
            transform,
            box_shadow,
            ..
        } => {
            let pad = box_shadow
                .filter(|&s| shadow_metrics_in_bounds(s))
                .map_or(0.0, |s| {
                    s.blur_radius.max(0.0) * 3.0
                        + s.spread_radius.abs()
                        + s.offset_x.abs().max(s.offset_y.abs())
                });
            Some((rect, transform, PRIMITIVE_AA_PAD_PX + pad))
        }
        PrimBoundsKind::Image { rect, transform } => Some((rect, transform, PRIMITIVE_AA_PAD_PX)),
        PrimBoundsKind::TextGlyphs {
            origin_x,
            origin_y,
            transform,
            glyphs,
        } => glyph_run_world_rect(origin_x, origin_y, transform, glyphs, scale),
        PrimBoundsKind::CanvasBatch {
            viewport,
            transform,
        } => Some((viewport, transform, PRIMITIVE_AA_PAD_PX)),
        PrimBoundsKind::PushLayer {
            bounds,
            filter,
            perspective,
        } => {
            if perspective.is_some() {
                Some((
                    LayoutRect {
                        x: 0.0,
                        y: 0.0,
                        width: 16_384.0,
                        height: 16_384.0,
                    },
                    Affine2::IDENTITY,
                    0.0,
                ))
            } else {
                Some((
                    bounds,
                    Affine2::IDENTITY,
                    PRIMITIVE_AA_PAD_PX + finite_blur_pad(filter.blur_px),
                ))
            }
        }
        PrimBoundsKind::PopLayer => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_box(x: f32, y: f32, w: f32, h: f32, col: Color) -> DrawPrimitive {
        DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x,
                y,
                width: w,
                height: h,
            },
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: col,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [0.0; 4],
            effects: None,
        }
    }

    #[test]
    fn damage_tracker_respects_mode_and_isolates_changed_widget() {
        let mut dt = DamageTracker::default();
        let mut s = PaintScene::new(480, 320, Color::BLACK);
        s.primitives.push(mk_box(
            10.0,
            10.0,
            40.0,
            20.0,
            Color {
                r: 255,
                g: 0,
                b: 0,
                a: 255,
            },
        ));
        assert!(compute_damage(&mut dt, &s).is_empty());

        dt.set_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 8,
        });
        assert_eq!(
            compute_damage(&mut dt, &s),
            vec![DamageRect::new(0, 0, 480, 320)]
        );
        assert!(compute_damage(&mut dt, &s).is_empty());

        s.primitives[0] = mk_box(
            10.0,
            10.0,
            40.0,
            20.0,
            Color {
                r: 0,
                g: 255,
                b: 0,
                a: 255,
            },
        );
        let partial = compute_damage(&mut dt, &s);
        assert_eq!(partial, vec![DamageRect::new(8, 8, 44, 24)]);
    }

    fn compute_damage(dt: &mut DamageTracker, scene: &PaintScene) -> Vec<DamageRect> {
        dt.compute_damage_output(scene).rects
    }

    #[test]
    fn damage_tracker_detects_push_layer_group_opacity_and_filter_changes() {
        let mut dt = DamageTracker::default();
        dt.set_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 8,
        });
        let make_layered_scene = |opacity: f32, brightness: f32| {
            let mut s = PaintScene::new(480, 320, Color::BLACK);
            s.primitives.push(DrawPrimitive::PushLayer {
                bounds: LayoutRect {
                    x: 20.0,
                    y: 30.0,
                    width: 60.0,
                    height: 40.0,
                },
                clip: None,
                opacity,
                extras: Some(std::sync::Arc::new(krui_scene::LayerExtras {
                    filter: krui_style::CssFilterEffect {
                        brightness,
                        ..krui_style::CssFilterEffect::IDENTITY
                    },
                    ..krui_scene::LayerExtras::default()
                })),
            });
            s.primitives
                .push(mk_box(20.0, 30.0, 60.0, 40.0, Color::WHITE));
            s.primitives.push(DrawPrimitive::PopLayer);
            s
        };
        let s1 = make_layered_scene(0.8, 1.0);
        assert_eq!(
            compute_damage(&mut dt, &s1),
            vec![DamageRect::new(0, 0, 480, 320)]
        );
        assert!(compute_damage(&mut dt, &s1).is_empty());

        let s2 = make_layered_scene(0.4, 1.0);
        assert_eq!(
            compute_damage(&mut dt, &s2),
            vec![DamageRect::new(18, 28, 64, 44)]
        );

        let s3 = make_layered_scene(0.4, 1.3);
        assert_eq!(
            compute_damage(&mut dt, &s3),
            vec![DamageRect::new(18, 28, 64, 44)]
        );
    }

    #[test]
    fn patch_snapshot_range_stays_aligned_after_poplayer() {
        let mut dt = DamageTracker::default();
        dt.set_mode(DamageTrackingMode::BoundingRects {
            split_area_ratio_x10: 15,
            max_rects_per_commit: 8,
        });
        let mut s = PaintScene::new(480, 320, Color::BLACK);
        s.primitives.push(DrawPrimitive::PopLayer);
        s.primitives
            .push(mk_box(20.0, 20.0, 30.0, 20.0, Color::WHITE));
        s.primitives
            .push(mk_box(200.0, 200.0, 30.0, 20.0, Color::WHITE));
        drop(dt.compute_damage_output(&s));
        let patched = [mk_box(20.0, 20.0, 30.0, 20.0, Color::BLACK)];
        s.primitives[1] = patched[0].clone();
        assert!(dt.splice_snapshot_range((1, patched.len()), &patched, 1.0, (480, 320)));
        assert!(dt.compute_damage_output(&s).rects.is_empty());
        s.primitives[2] = mk_box(200.0, 200.0, 30.0, 20.0, Color::BLACK);
        assert_eq!(
            dt.compute_damage_output(&s).rects,
            vec![DamageRect::new(198, 198, 34, 24)]
        );
    }

    #[test]
    fn merge_damage_rects_honors_split_area_ratio_and_cap() {
        let a = DamageRect::new(0, 0, 10, 10);
        let b = DamageRect::new(15, 0, 10, 10);
        let c = DamageRect::new(100, 100, 10, 10);

        let mut split = vec![a, b];
        merge_damage_rects(&mut split, 4, 10);
        assert_eq!(split.len(), 2);

        let mut merged = vec![a, b];
        merge_damage_rects(&mut merged, 4, 20);
        assert_eq!(merged, vec![a.union(b)]);

        let mut kept = vec![a, b, c];
        merge_damage_rects(&mut kept, 4, 10);
        assert_eq!(kept.len(), 3);

        let mut capped = vec![a, b, c];
        merge_damage_rects(&mut capped, 2, 10);
        assert_eq!(capped, vec![a.union(b).union(c)]);
    }

    #[test]
    fn hidpi_text_damage_divides_glyph_physical_size_by_scale() {
        let g = krui_scene::PositionedGlyph {
            cache_key: 1,
            x: 10.0,
            y: 20.0,
            width: 40,
            height: 30,
            is_notdef: false,
            is_color: false,
            span_index: 0,
            char_start: 0,
            char_end: 1,
            glyph_color: None,
        };
        let prim = DrawPrimitive::TextGlyphs {
            origin_x: 0.0,
            origin_y: 0.0,
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            color: Color::WHITE,
            glyphs: std::sync::Arc::from([g]),
            glyph_source: None,
        };
        let bounds = primitive_bounds_px(&prim, 2.0, 400, 400).expect("bounds");
        // Logical glyph is 20x15; at 2x physical size is 40x30 plus 2x(2.0*2.0)=8px AA pad => 48x38.
        assert_eq!(bounds.width, 48);
        assert_eq!(bounds.height, 38);
    }

    #[test]
    fn infinite_inner_blur_preserves_outer_finite_blur_padding() {
        let outer = DrawPrimitive::PushLayer {
            bounds: LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 200.0,
            },
            clip: None,
            opacity: 1.0,
            extras: Some(std::sync::Arc::new(krui_scene::LayerExtras {
                filter: krui_style::CssFilterEffect {
                    blur_px: 4.0,
                    ..krui_style::CssFilterEffect::default()
                },
                ..krui_scene::LayerExtras::default()
            })),
        };
        let inner = DrawPrimitive::PushLayer {
            bounds: LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            },
            clip: None,
            opacity: 1.0,
            extras: Some(std::sync::Arc::new(krui_scene::LayerExtras {
                filter: krui_style::CssFilterEffect {
                    blur_px: f32::INFINITY,
                    ..krui_style::CssFilterEffect::default()
                },
                ..krui_scene::LayerExtras::default()
            })),
        };
        let leaf = DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x: 50.0,
                y: 50.0,
                width: 20.0,
                height: 20.0,
            },
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::WHITE,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [0.0; 4],
            effects: None,
        };
        let mut scene = PaintScene::new(200, 200, Color::BLACK);
        scene.primitives = vec![
            outer,
            inner,
            DrawPrimitive::PopLayer,
            leaf,
            DrawPrimitive::PopLayer,
        ];
        let mut out = Vec::new();
        let mut layer_stack = Vec::new();
        collect_primitive_snaps(&scene, 1.0, (200, 200), &mut out, &mut layer_stack);
        let leaf_bounds = out[3].as_ref().expect("leaf bounds").bounds;
        assert!(
            leaf_bounds.x <= 40 && leaf_bounds.width >= 40,
            "outer 4px blur pad (10px) must survive inner inf blur, got {leaf_bounds:?}"
        );
    }

    #[test]
    fn infinite_shadow_on_rotated_box_and_push_layer_blur_keep_finite_damage() {
        let rot90 = Affine2 {
            a: 0.0,
            b: 1.0,
            c: -1.0,
            d: 0.0,
            tx: 100.0,
            ty: 40.0,
        };
        let shadowed = DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 30.0,
                height: 20.0,
            },
            clip: None,
            transform: rot90,
            opacity: 1.0,
            background_color: Color::WHITE,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [0.0; 4],
            effects: Some(std::sync::Arc::new(krui_scene::BoxEffects {
                box_shadow: Some(krui_style::BoxShadow {
                    offset_x: 0.0,
                    offset_y: 0.0,
                    blur_radius: f32::INFINITY,
                    spread_radius: 0.0,
                    color: Color::BLACK,
                    inset: false,
                }),
                ..krui_scene::BoxEffects::default()
            })),
        };
        let box_bounds = primitive_bounds_px(&shadowed, 1.0, 300, 300).expect("non-empty bounds");
        assert!(box_bounds.width > 0 && box_bounds.height > 0);

        let inf_layer = DrawPrimitive::PushLayer {
            bounds: LayoutRect {
                x: 20.0,
                y: 20.0,
                width: 40.0,
                height: 30.0,
            },
            clip: None,
            opacity: 1.0,
            extras: Some(std::sync::Arc::new(krui_scene::LayerExtras {
                filter: krui_style::CssFilterEffect {
                    blur_px: f32::INFINITY,
                    ..krui_style::CssFilterEffect::default()
                },
                ..krui_scene::LayerExtras::default()
            })),
        };
        let layer_bounds = primitive_bounds_px(&inf_layer, 1.0, 300, 300).expect("layer bounds");
        assert!(layer_bounds.width < 100 && layer_bounds.height < 100);
    }

    #[test]
    fn huge_inner_finite_blur_restores_exact_outer_blur_padding() {
        let mk_layer = |blur_px: f32| DrawPrimitive::PushLayer {
            bounds: LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 200.0,
            },
            clip: None,
            opacity: 1.0,
            extras: Some(std::sync::Arc::new(krui_scene::LayerExtras {
                filter: krui_style::CssFilterEffect {
                    blur_px,
                    ..krui_style::CssFilterEffect::default()
                },
                ..krui_scene::LayerExtras::default()
            })),
        };
        let leaf = mk_box(50.0, 50.0, 20.0, 20.0, Color::WHITE);
        let mut scene = PaintScene::new(200, 200, Color::BLACK);
        scene.primitives = vec![
            mk_layer(4.0),
            mk_layer(1e8),
            DrawPrimitive::PopLayer,
            leaf,
            DrawPrimitive::PopLayer,
        ];
        let mut out = Vec::new();
        let mut layer_stack = Vec::new();
        collect_primitive_snaps(&scene, 1.0, (200, 200), &mut out, &mut layer_stack);
        let leaf_bounds = out[3].as_ref().expect("leaf bounds").bounds;
        assert!(
            leaf_bounds.x <= 40 && leaf_bounds.width >= 40,
            "outer 4px blur pad (10px) must survive inner 1e8 blur, got {leaf_bounds:?}"
        );

        // Audit #22 M1: finite overflow blur_px (2e38) clamps to 64.0 * 3.0 = 192px pad;
        // finite overflow box_shadow (2e38) skips pad without dropping box bounds.
        let mut overflow_scene = PaintScene::new(500, 500, Color::BLACK);
        overflow_scene.primitives = vec![
            mk_layer(2e38),
            mk_box(220.0, 220.0, 20.0, 20.0, Color::WHITE),
            DrawPrimitive::PopLayer,
        ];
        collect_primitive_snaps(&overflow_scene, 1.0, (500, 500), &mut out, &mut layer_stack);
        let ov_leaf = out[1].as_ref().expect("overflow leaf").bounds;
        assert!(ov_leaf.x <= 28 && ov_leaf.width >= 404, "got {ov_leaf:?}");
        let ov_shadow = DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x: 100.0,
                y: 100.0,
                width: 20.0,
                height: 20.0,
            },
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::WHITE,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [0.0; 4],
            effects: Some(std::sync::Arc::new(krui_scene::BoxEffects {
                box_shadow: Some(krui_style::BoxShadow {
                    offset_x: 0.0,
                    offset_y: 0.0,
                    blur_radius: 2e38,
                    spread_radius: 0.0,
                    color: Color::BLACK,
                    inset: false,
                }),
                ..krui_scene::BoxEffects::default()
            })),
        };
        let sh_b = primitive_bounds_px(&ov_shadow, 1.0, 500, 500).expect("shadow box bounds");
        assert!(sh_b.width > 0 && sh_b.width < 40, "got {sh_b:?}");
    }
}
