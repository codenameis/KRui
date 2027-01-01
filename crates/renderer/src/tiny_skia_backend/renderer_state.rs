//! Owned state, cache handles, and lazy pixmap helpers for [`TinySkiaRenderer`].

use super::tiny_skia_clip_cache::ClipMaskCache;
use super::tiny_skia_glyphs::SkiaGlyphCache;
use super::tiny_skia_images::SkiaImageCache;
use super::tiny_skia_layer_bounds::acquire_pooled_layer_pixmap;
use super::tiny_skia_shadow_cache::ShadowPatchCache;
use crate::png_export::save_premultiplied_rgba_png;
use krui_scene::GpuResourceLimits;
use krui_style::Color;

/// Pure-Rust CPU rasterizer backend built on `tiny-skia` (Section 3.5).
pub struct TinySkiaRenderer {
    pub(super) pixmap: Option<tiny_skia::Pixmap>,
    pub(super) target_width: u32,
    pub(super) target_height: u32,
    pub(super) mask_cache: ClipMaskCache,
    pub(super) shadow_cache: ShadowPatchCache,
    pub(super) image_cache: SkiaImageCache,
    pub(super) glyph_cache: SkiaGlyphCache,
    pub(super) layer_pool: Vec<(tiny_skia::Pixmap, Option<[u32; 4]>)>,
    pub(super) limits: GpuResourceLimits,
    pub(super) has_rendered: bool,
    pub(super) had_active_anims: bool,
    pub(super) last_clear: Option<Color>,
    pub(super) glyph_budget: super::tiny_skia_glyphs::GlyphBudgetState,
    pub(super) composed_scene: Option<krui_scene::PaintScene>,
    pub(super) damage_tile_buf: Vec<u8>,
    pub(super) last_damage_summary: crate::LastDamageSummary,
}

impl TinySkiaRenderer {
    /// Creates a new CPU fallback renderer for `(width, height)` bounded by `limits` (pixmap allocated lazily on first render).
    pub fn new(width: u32, height: u32, limits: GpuResourceLimits) -> Self {
        let limits = limits.normalized();
        let w = width.clamp(1, limits.max_viewport_dimension);
        let h = height.clamp(1, limits.max_viewport_dimension);
        Self {
            pixmap: None,
            target_width: w,
            target_height: h,
            mask_cache: ClipMaskCache::default(),
            shadow_cache: ShadowPatchCache::default(),
            image_cache: SkiaImageCache::default(),
            glyph_cache: SkiaGlyphCache::default(),
            layer_pool: Vec::new(),
            limits,
            has_rendered: false,
            had_active_anims: false,
            last_clear: None,
            glyph_budget: super::tiny_skia_glyphs::GlyphBudgetState::default(),
            composed_scene: None,
            damage_tile_buf: Vec::new(),
            last_damage_summary: crate::LastDamageSummary::default(),
        }
    }

    /// Configures the per-frame deferred glyph rasterization budget (I1).
    pub fn set_glyph_raster_budget(&mut self, budget: u32) {
        self.glyph_budget.budget = budget;
    }

    /// Returns the active per-frame deferred glyph rasterization budget.
    #[must_use]
    pub fn glyph_raster_budget(&self) -> u32 {
        self.glyph_budget.budget
    }

    /// Returns `true` if the most recent compose pass left unrasterized glyphs pending (I1).
    #[must_use]
    pub fn pending_glyphs(&self) -> bool {
        self.glyph_budget.pending
    }

    /// Evaluates closed-form compositor animations at `now` and renders without mutating `scene` (I2, I12).
    pub fn compose_scene_with_anims(
        &mut self,
        scene: &krui_scene::PaintScene,
        layers: &krui_scene::LayerPropsTable,
        anims: &krui_scene::CompositorAnimBatch,
        now: krui_ui_types::Timestamp,
    ) -> crate::ComposeOutcome {
        let (active_anims, stats) = if anims.is_empty() || scene.prim_layer_ids.is_empty() {
            (false, crate::RendererBackend::render_scene(self, scene))
        } else {
            let mut scratch = self.composed_scene.take().unwrap_or_else(|| {
                krui_scene::PaintScene::new(scene.width, scene.height, scene.clear_color)
            });
            let active = krui_scene::apply_compositor_anims_to_scene(
                scene,
                &mut scratch,
                layers,
                anims,
                now,
            );
            let stats = crate::RendererBackend::render_scene(self, &scratch);
            self.composed_scene = Some(scratch);
            (active, stats)
        };
        self.had_active_anims = active_anims;
        crate::ComposeOutcome {
            presented_at: now,
            pending_glyphs: self.glyph_budget.pending,
            active_anims,
            readiness: crate::SurfaceReadiness::Ready,
            status: if self.has_rendered && self.pixmap.is_some() {
                crate::PresentStatus::Presented
            } else {
                crate::PresentStatus::Deferred
            },
            stats,
        }
    }

    /// Evaluates compositor animations at `input.now`, rendering full viewport while active
    /// and incremental damaged rects once settled so settled layers never snap back.
    pub fn render_composed_damaged_report(
        &mut self,
        input: crate::CompositorSceneInput<'_>,
        dirty: &[krui_ui_types::DamageRect],
        scroll_shifts: &[krui_scene::ScrollShiftHint],
    ) -> (crate::ComposeOutcome, crate::DamagedRenderReport) {
        let had_active = self.had_active_anims;
        let (active_anims, report) =
            if input.anims.is_empty() || input.scene.prim_layer_ids.is_empty() {
                let report = if had_active {
                    let stats = crate::RendererBackend::render_scene(self, input.scene);
                    let full_rect = krui_ui_types::DamageRect::new(
                        0,
                        0,
                        self.physical_width(),
                        self.physical_height(),
                    );
                    crate::DamagedRenderReport {
                        stats,
                        did_full_redraw: true,
                        rendered_rects: vec![full_rect],
                    }
                } else {
                    self.render_scene_damaged_with_shifts_report(input.scene, dirty, scroll_shifts)
                };
                (false, report)
            } else {
                let mut scratch = self.composed_scene.take().unwrap_or_else(|| {
                    krui_scene::PaintScene::new(
                        input.scene.width,
                        input.scene.height,
                        input.scene.clear_color,
                    )
                });
                let active = krui_scene::apply_compositor_anims_to_scene(
                    input.scene,
                    &mut scratch,
                    input.layers,
                    input.anims,
                    input.now,
                );
                let report = if active || had_active {
                    let stats = crate::RendererBackend::render_scene(self, &scratch);
                    let full_rect = krui_ui_types::DamageRect::new(
                        0,
                        0,
                        self.physical_width(),
                        self.physical_height(),
                    );
                    crate::DamagedRenderReport {
                        stats,
                        did_full_redraw: true,
                        rendered_rects: vec![full_rect],
                    }
                } else {
                    self.render_scene_damaged_with_shifts_report(&scratch, dirty, scroll_shifts)
                };
                self.composed_scene = Some(scratch);
                (active, report)
            };
        self.had_active_anims = active_anims;
        (
            crate::ComposeOutcome {
                presented_at: input.now,
                pending_glyphs: self.glyph_budget.pending,
                active_anims,
                readiness: crate::SurfaceReadiness::Ready,
                status: if self.has_rendered && self.pixmap.is_some() {
                    crate::PresentStatus::Presented
                } else {
                    crate::PresentStatus::Deferred
                },
                stats: report.stats,
            },
            report,
        )
    }

    /// Exports the current RGBA framebuffer as a PNG image.
    pub fn save_png(&self, path: impl AsRef<std::path::Path>) -> Result<(), String> {
        let Some(pm) = self.pixmap.as_ref() else {
            return Err("TinySkiaRenderer has not rendered a frame yet".to_owned());
        };
        save_premultiplied_rgba_png(pm.width(), pm.height(), pm.data(), path)
    }

    /// Returns the physical width of the current RGBA framebuffer in pixels.
    pub fn physical_width(&self) -> u32 {
        self.pixmap
            .as_ref()
            .map_or(self.target_width, tiny_skia::Pixmap::width)
    }

    /// Returns the physical height of the current RGBA framebuffer in pixels.
    pub fn physical_height(&self) -> u32 {
        self.pixmap
            .as_ref()
            .map_or(self.target_height, tiny_skia::Pixmap::height)
    }

    /// Returns `(cache_hits, mask_allocations)` for the reusable clip `Mask` LRU cache.
    pub fn clip_mask_stats(&self) -> (u64, u64) {
        self.mask_cache.stats()
    }

    /// Releases idle cached clip/shadow masks and scratch layers while keeping the active
    /// framebuffer and warm glyph cache (I13).
    pub fn trim_idle_resources(&mut self) {
        self.mask_cache.clear();
        self.shadow_cache.clear();
        self.image_cache.clear();
        if self.layer_pool.len() > 1 {
            self.layer_pool.drain(1..);
        }
        if self.damage_tile_buf.capacity() > 4 * 1024 * 1024 {
            self.damage_tile_buf = Vec::new();
        }
    }

    pub(super) fn ensure_pixmap(&mut self, width: u32, height: u32) -> bool {
        let max_dim = self.limits.max_viewport_dimension.max(1);
        let w = width.clamp(1, max_dim);
        let h = height.clamp(1, max_dim);
        self.target_width = w;
        self.target_height = h;
        let needs_alloc = self
            .pixmap
            .as_ref()
            .is_none_or(|pm| pm.width() != w || pm.height() != h);
        if needs_alloc {
            let Some(new_pm) = tiny_skia::Pixmap::new(w, h) else {
                return false;
            };
            self.pixmap = Some(new_pm);
            self.layer_pool.clear();
        }
        true
    }

    pub(super) fn acquire_layer_pixmap(&mut self, w: u32, h: u32) -> Option<tiny_skia::Pixmap> {
        acquire_pooled_layer_pixmap(&mut self.layer_pool, w, h)
    }
}

pub(super) struct SkiaRenderCaches<'a> {
    pub(super) mask: &'a mut ClipMaskCache,
    pub(super) shadow: &'a mut ShadowPatchCache,
    pub(super) image: &'a mut SkiaImageCache,
    pub(super) glyph: &'a mut SkiaGlyphCache,
    pub(super) glyph_budget: &'a mut super::tiny_skia_glyphs::GlyphBudgetState,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RendererBackend;
    use krui_scene::{
        AnimCurve, AnimTarget, CompositorAnimBatch, CompositorAnimSpec, DrawPrimitive, LayerId,
        LayerPropsTable, PaintScene,
    };
    use krui_style::{Affine2, LayoutRect};
    use krui_ui_types::Timestamp;

    #[test]
    fn render_composed_damaged_forces_settle_frame_on_active_to_idle_with_empty_dirty() {
        let mut r = TinySkiaRenderer::new(200, 80, GpuResourceLimits::default());
        let mut scene = PaintScene::new(200, 80, Color::BLACK);
        scene.primitives.push(DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x: 10.0,
                y: 10.0,
                width: 20.0,
                height: 20.0,
            },
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::rgb(255, 0, 0),
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [0.0; 4],
            effects: None,
        });
        scene.prim_layer_ids.push(Some(LayerId(1)));
        let layers = LayerPropsTable::default();
        let mut anims = CompositorAnimBatch::default();
        anims.upsert(CompositorAnimSpec {
            layer_id: LayerId(1),
            target: AnimTarget::TranslateX,
            start_at: Timestamp(0),
            duration_us: 100_000,
            from: 0.0,
            to: 100.0,
            curve: AnimCurve::Linear,
        });
        let (out1, rep1) = r.render_composed_damaged_report(
            crate::CompositorSceneInput {
                scene: &scene,
                layers: &layers,
                anims: &anims,
                now: Timestamp(50_000),
            },
            &[],
            &[],
        );
        assert!(out1.active_anims && rep1.did_full_redraw);

        let (out2, rep2) = r.render_composed_damaged_report(
            crate::CompositorSceneInput {
                scene: &scene,
                layers: &layers,
                anims: &anims,
                now: Timestamp(100_000),
            },
            &[],
            &[],
        );
        assert!(!out2.active_anims && rep2.did_full_redraw);
        let fb = r.framebuffer_rgba().expect("fb");
        let off = (20 * 200 + 120) * 4;
        assert!(fb[off] > 200 && fb[off + 3] == 255);

        let (out3, rep3) = r.render_composed_damaged_report(
            crate::CompositorSceneInput {
                scene: &scene,
                layers: &layers,
                anims: &anims,
                now: Timestamp(120_000),
            },
            &[],
            &[],
        );
        assert!(!out3.active_anims && !rep3.did_full_redraw && rep3.rendered_rects.is_empty());
    }

    #[test]
    fn glyph_clock_lru_evicts_at_entry_cap() {
        use super::super::tiny_skia_glyphs::{
            GlyphBudgetState, MAX_GLYPH_CACHE_ENTRIES, SkiaGlyphCache, SkiaGlyphLookup,
        };
        use krui_scene::{DecodedGlyphBitmap, DeferredGlyphSource, GlyphResolve};
        #[derive(Debug)]
        struct SolidSource;
        impl DeferredGlyphSource for SolidSource {
            fn resolve_glyph(&self, _: usize, _: u64) -> GlyphResolve {
                GlyphResolve::Ready(DecodedGlyphBitmap {
                    alpha_mask: std::sync::Arc::from(vec![255_u8; 4]),
                    color_rgba: None,
                    is_color: false,
                })
            }
        }
        let mut cache = SkiaGlyphCache::default();
        let mut budget = GlyphBudgetState {
            budget: 4096,
            ..Default::default()
        };
        let src = SolidSource;
        for key in 0..(MAX_GLYPH_CACHE_ENTRIES as u64 + 64) {
            assert!(matches!(
                cache.get_or_insert(0, key, Some(&src), &mut budget),
                SkiaGlyphLookup::Hit(_, _)
            ));
        }
        assert_eq!(cache.entry_count(), MAX_GLYPH_CACHE_ENTRIES);
    }

    #[test]
    fn huge_glyph_dimensions_do_not_overflow_or_consume_budget() {
        use krui_scene::{
            DecodedGlyphBitmap, DeferredGlyphSource, DrawPrimitive, GlyphResolve, PaintScene,
            PositionedGlyph,
        };
        use krui_style::{Affine2, Color};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        #[derive(Debug)]
        struct CountingGlyph(Arc<AtomicUsize>, Arc<[u8]>);
        impl DeferredGlyphSource for CountingGlyph {
            fn resolve_glyph(&self, _: usize, _: u64) -> GlyphResolve {
                self.0.fetch_add(1, Ordering::Relaxed);
                GlyphResolve::Ready(DecodedGlyphBitmap {
                    alpha_mask: Arc::clone(&self.1),
                    color_rgba: None,
                    is_color: false,
                })
            }
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let mask = Arc::from(vec![255_u8; 16]);
        let src: Arc<dyn DeferredGlyphSource> = Arc::new(CountingGlyph(Arc::clone(&calls), mask));
        let mut r = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
        let mut t_max = PaintScene::new(160, 120, Color::BLACK);
        t_max.primitives.push(DrawPrimitive::TextGlyphs {
            origin_x: 0.0,
            origin_y: 0.0,
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            color: Color::WHITE,
            glyphs: Arc::from([PositionedGlyph {
                cache_key: 0,
                x: 0.0,
                y: 0.0,
                width: u32::MAX,
                height: 10,
                is_notdef: false,
                is_color: false,
                span_index: 0,
                char_start: 0,
                char_end: 1,
                glyph_color: None,
            }]),
            glyph_source: Some(Arc::clone(&src)),
        });
        r.render_scene(&t_max);
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        assert!(!r.glyph_budget.pending);
        let mut t_scene = PaintScene::new(160, 120, Color::BLACK);
        t_scene.primitives.push(DrawPrimitive::TextGlyphs {
            origin_x: 0.0,
            origin_y: 0.0,
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            color: Color::WHITE,
            glyphs: Arc::from([PositionedGlyph {
                cache_key: 1,
                x: 0.0,
                y: 0.0,
                width: 0x4000_0000,
                height: 5,
                is_notdef: false,
                is_color: false,
                span_index: 0,
                char_start: 0,
                char_end: 1,
                glyph_color: None,
            }]),
            glyph_source: Some(Arc::clone(&src)),
        });
        r.render_scene(&t_scene);
        let fb = r.framebuffer_rgba().expect("fb");
        assert_eq!(fb[(4 * 160) * 4], 0);
        let before = calls.load(Ordering::Relaxed);
        let mut a_scene = PaintScene::new(160, 120, Color::BLACK);
        a_scene.primitives.push(DrawPrimitive::TextGlyphs {
            origin_x: 0.0,
            origin_y: 0.0,
            clip: None,
            transform: Affine2::rotation_deg(1.0),
            opacity: 1.0,
            color: Color::WHITE,
            glyphs: Arc::from([PositionedGlyph {
                cache_key: 2,
                x: 0.0,
                y: 0.0,
                width: u32::MAX,
                height: 10,
                is_notdef: false,
                is_color: false,
                span_index: 0,
                char_start: 0,
                char_end: 1,
                glyph_color: None,
            }]),
            glyph_source: Some(src),
        });
        r.render_scene(&a_scene);
        assert_eq!(calls.load(Ordering::Relaxed), before);
        assert!(!r.glyph_budget.pending);
    }

    #[test]
    fn zero_opacity_glyphs_do_not_consume_budget() {
        use krui_scene::{
            DecodedGlyphBitmap, DeferredGlyphSource, DrawPrimitive, GlyphResolve, PaintScene,
            PositionedGlyph,
        };
        use krui_style::{Affine2, Color};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        #[derive(Debug)]
        struct CountingGlyph(Arc<AtomicUsize>, Arc<[u8]>);
        impl DeferredGlyphSource for CountingGlyph {
            fn resolve_glyph(&self, _: usize, _: u64) -> GlyphResolve {
                self.0.fetch_add(1, Ordering::Relaxed);
                GlyphResolve::Ready(DecodedGlyphBitmap {
                    alpha_mask: Arc::clone(&self.1),
                    color_rgba: None,
                    is_color: false,
                })
            }
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let mut r = TinySkiaRenderer::new(160, 120, GpuResourceLimits::default());
        let mut z_scene = PaintScene::new(160, 120, Color::BLACK);
        z_scene.primitives.push(DrawPrimitive::TextGlyphs {
            origin_x: 0.0,
            origin_y: 0.0,
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 0.0,
            color: Color::WHITE,
            glyphs: Arc::from([PositionedGlyph {
                cache_key: 3,
                x: 0.0,
                y: 0.0,
                width: 4,
                height: 4,
                is_notdef: false,
                is_color: false,
                span_index: 0,
                char_start: 0,
                char_end: 1,
                glyph_color: None,
            }]),
            glyph_source: Some(Arc::new(CountingGlyph(
                Arc::clone(&calls),
                Arc::from(vec![255_u8; 16]),
            ))),
        });
        r.render_scene(&z_scene);
        assert_eq!(calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn swar_blend_and_gamma_lut_match_reference() {
        use super::super::tiny_skia_glyphs::{blend_premul_swar, glyph_gamma_lut};
        for sa in [0_u32, 1, 17, 64, 127, 128, 200, 254, 255] {
            for d in [0_u8, 1, 100, 200, 255] {
                for s in [0_u32, 50, 128, 255] {
                    let mut dst = [d, d, d, d];
                    blend_premul_swar(&mut dst, s, s, s, sa);
                    let inv = 255 - sa;
                    let ref_ch = (((s * sa + 127) / 255) + ((u32::from(d) * inv + 127) / 255))
                        .min(255) as u8;
                    let ref_a = (sa + ((u32::from(d) * inv + 127) / 255)).min(255) as u8;
                    assert_eq!(dst, [ref_ch, ref_ch, ref_ch, ref_a]);
                }
            }
        }
        let lut = glyph_gamma_lut();
        for (bucket, row) in lut.iter().enumerate() {
            let luma = ((bucket as f32 + 0.5) / 64.0).clamp(0.0, 1.0);
            let exp = 1.25 + (0.60 - 1.25) * luma;
            for (cov, &v) in row.iter().enumerate() {
                let ref_v = if cov == 0 || cov == 255 {
                    cov as u8
                } else {
                    ((cov as f32 / 255.0).powf(exp) * 255.0).round() as u8
                };
                assert!(v.abs_diff(ref_v) <= 1);
            }
        }
    }

    #[test]
    fn direct_damaged_render_after_active_anim_forces_full_redraw_and_clears_stale_pixels() {
        use krui_scene::{
            AnimCurve, AnimTarget, CompositorAnimBatch, CompositorAnimSpec, DrawPrimitive, LayerId,
            LayerPropsTable, PaintScene,
        };
        use krui_style::{Affine2, Color, LayoutRect};
        use krui_ui_types::Timestamp;

        let mut r = TinySkiaRenderer::new(64, 64, GpuResourceLimits::default());
        let mut scene = PaintScene::new(64, 64, Color::BLACK);
        scene.primitives.push(DrawPrimitive::StyledBox {
            rect: LayoutRect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::WHITE,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [0.0; 4],
            effects: None,
        });
        scene.prim_layer_ids.push(Some(LayerId(1)));
        let layers = LayerPropsTable::default();
        let mut anims = CompositorAnimBatch::default();
        anims.upsert(CompositorAnimSpec {
            layer_id: LayerId(1),
            target: AnimTarget::TranslateX,
            start_at: Timestamp(0),
            duration_us: 1_000_000,
            from: 0.0,
            to: 40.0,
            curve: AnimCurve::Linear,
        });
        let out =
            r.compose_scene_with_anims(&scene, &layers, &anims, Timestamp::from_micros(500_000));
        assert!(out.active_anims);
        let px = |fb: &[u8], x: usize, y: usize| fb[(y * 64 + x) * 4];
        let fb1 = r.framebuffer_rgba().expect("fb1");
        assert!(px(fb1, 25, 5) > 200);
        assert_eq!(px(fb1, 5, 5), 0);

        let report = r.render_scene_damaged_with_shifts_report(&scene, &[], &[]);
        assert!(report.did_full_redraw);
        let fb2 = r.framebuffer_rgba().expect("fb2");
        assert!(px(fb2, 5, 5) > 200);
        assert_eq!(px(fb2, 25, 5), 0);
    }
}
