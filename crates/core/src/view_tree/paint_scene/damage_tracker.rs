//! Optional per-frame damage rectangle tracking (`DirtyFlagOnly` vs `BoundingRects`).

mod merge;
pub(crate) use self::merge::merge_damage_rects;
use self::merge::{diff_snapshots, glyph_run_world_rect, transform_and_clamp};
use super::damage_hash::hash_primitive;
use krui_scene::{DrawPrimitive, PaintScene};
use krui_style::LayoutRect;
use krui_style::{Affine2, Color, DamageRect, DamageTrackingMode};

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
        let cur_snaps = collect_primitive_snaps(scene, scale, phys_w, phys_h);

        let full_invalidate = self.force_full
            || self.prev_vp != (scene.width, scene.height)
            || self.prev_scale_bits != scene.scale_factor.to_bits()
            || self.prev_clear != scene.clear_color;

        let out = if full_invalidate {
            vec![DamageRect::new(0, 0, phys_w, phys_h)]
        } else {
            diff_snapshots(
                &self.prev_snaps,
                &cur_snaps,
                max_rects_per_commit,
                split_area_ratio_x10,
            )
        };

        self.prev_snaps = cur_snaps;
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
            self.prev_snaps = collect_primitive_snaps(scene, scale, phys_w, phys_h);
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
    phys_w: u32,
    phys_h: u32,
) -> Vec<Option<TrackedPrimSnap>> {
    let mut layer_stack: Vec<(bool, f32)> = Vec::new();
    let mut persp_depth = 0_usize;
    let mut blur_pad_sum = 0.0_f32;
    let mut out = Vec::with_capacity(scene.primitives.len());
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
        match prim {
            DrawPrimitive::PushLayer {
                perspective,
                filter,
                ..
            } => {
                let has_p = perspective.is_some();
                let bp = filter.blur_px.max(0.0) * 2.5;
                if has_p {
                    persp_depth += 1;
                }
                blur_pad_sum += bp;
                layer_stack.push((has_p, bp));
            }
            DrawPrimitive::PopLayer => {
                if let Some((has_p, bp)) = layer_stack.pop() {
                    if has_p {
                        persp_depth = persp_depth.saturating_sub(1);
                    }
                    blur_pad_sum = (blur_pad_sum - bp).max(0.0);
                }
            }
            DrawPrimitive::StyledBox { .. }
            | DrawPrimitive::TextGlyphs { .. }
            | DrawPrimitive::CanvasBatch { .. }
            | DrawPrimitive::Image { .. } => {}
        }
        out.push(snap);
    }
    out
}

fn primitive_world_rect(prim: &DrawPrimitive, scale: f32) -> Option<(LayoutRect, Affine2, f32)> {
    match prim {
        DrawPrimitive::StyledBox {
            rect,
            transform,
            box_shadow,
            ..
        } => {
            let pad = box_shadow
                .map(|s| {
                    s.blur_radius.max(0.0) * 2.5
                        + s.spread_radius.abs()
                        + s.offset_x.abs().max(s.offset_y.abs())
                })
                .unwrap_or(0.0);
            Some((*rect, *transform, PRIMITIVE_AA_PAD_PX + pad))
        }
        DrawPrimitive::Image {
            rect, transform, ..
        } => Some((*rect, *transform, PRIMITIVE_AA_PAD_PX)),
        DrawPrimitive::TextGlyphs {
            origin_x,
            origin_y,
            transform,
            glyphs,
            ..
        } => glyph_run_world_rect(*origin_x, *origin_y, *transform, glyphs, scale),
        DrawPrimitive::CanvasBatch {
            viewport,
            transform,
            ..
        } => Some((*viewport, *transform, PRIMITIVE_AA_PAD_PX)),
        DrawPrimitive::PushLayer {
            bounds,
            filter,
            perspective,
            ..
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
                    *bounds,
                    Affine2::IDENTITY,
                    PRIMITIVE_AA_PAD_PX + filter.blur_px.max(0.0) * 2.5,
                ))
            }
        }
        DrawPrimitive::PopLayer => None,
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
            clip_radius: 0.0,
            clip_radii: [0.0; 4],
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: col,
            background_gradient: None,
            radial_gradient: None,
            conic_gradient: None,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            border_radius: 0.0,
            corner_radii: [0.0; 4],
            box_shadow: None,
            backdrop_blur_px: 0.0,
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
                clip_radius: 0.0,
                clip_radii: [0.0; 4],
                local_clip: None,
                clip_path: None,
                perspective: None,
                opacity,
                filter: krui_style::CssFilterEffect {
                    brightness,
                    ..krui_style::CssFilterEffect::IDENTITY
                },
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
            clip_radius: 0.0,
            clip_radii: [0.0; 4],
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
}
