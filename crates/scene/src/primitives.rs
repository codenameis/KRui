//! Compact `<= 96 B` backend-neutral draw primitives, `Arc` side payloads, and `PaintScene`.

use crate::glyphs::{DeferredGlyphSource, PositionedGlyph};
pub use crate::payloads::{BoxEffects, ClipEntry, ImagePayload, LayerExtras, ResolvedClipPath};
use krui_style::{Affine2, BoxShadow, Color, CssFilterEffect, LayoutRect, Mat4};
use krui_ui_types::{CanvasCommand, ImageSource};
use std::sync::Arc;

const MAX_CLIP_INTERN_ENTRIES: usize = 64;

/// Compact (`<= 96 B`) draw item in a frame's `PaintScene`.
#[derive(Clone, Debug)]
pub enum DrawPrimitive {
    /// Styled box (`<div>`, `<button>`, input frame, optional shadow, blur, gradient).
    StyledBox {
        rect: LayoutRect,
        clip: Option<Arc<ClipEntry>>,
        transform: Affine2,
        opacity: f32,
        background_color: Color,
        border_color: Color,
        border_width: f32,
        corner_radii: [f32; 4],
        effects: Option<Arc<BoxEffects>>,
    },
    /// Positioned text glyph run with an optional run-scoped deferred bitmap resolver.
    TextGlyphs {
        origin_x: f32,
        origin_y: f32,
        clip: Option<Arc<ClipEntry>>,
        transform: Affine2,
        opacity: f32,
        color: Color,
        glyphs: Arc<[PositionedGlyph]>,
        glyph_source: Option<Arc<dyn DeferredGlyphSource>>,
    },
    /// 2D vector command batch (`<canvas>`, `<svg>`, vector controls).
    CanvasBatch {
        viewport: LayoutRect,
        clip: Option<Arc<ClipEntry>>,
        transform: Affine2,
        opacity: f32,
        commands: Arc<[CanvasCommand]>,
    },
    /// Raster `<img>` or host `ExternalTexture` draw item.
    Image {
        rect: LayoutRect,
        clip: Option<Arc<ClipEntry>>,
        transform: Affine2,
        opacity: f32,
        payload: Arc<ImagePayload>,
    },
    /// Begins an isolated group-opacity, CSS `filter`, or nested/rotated-clip compositing layer.
    PushLayer {
        bounds: LayoutRect,
        clip: Option<Arc<ClipEntry>>,
        opacity: f32,
        extras: Option<Arc<LayerExtras>>,
    },
    /// Ends the current isolated compositing layer and composites it into its parent.
    PopLayer,
}

/// Borrowed read-only projection of a `DrawPrimitive::StyledBox`.
#[derive(Clone, Copy, Debug)]
pub struct StyledBoxView<'a> {
    pub rect: LayoutRect,
    pub clip: Option<&'a ClipEntry>,
    pub transform: Affine2,
    pub opacity: f32,
    pub background_color: Color,
    pub border_color: Color,
    pub border_width: f32,
    pub corner_radii: [f32; 4],
    pub effects: Option<&'a BoxEffects>,
}

/// Borrowed read-only projection of a `DrawPrimitive::PushLayer`.
#[derive(Clone, Copy, Debug)]
pub struct PushLayerView<'a> {
    pub bounds: LayoutRect,
    pub clip: Option<&'a ClipEntry>,
    pub opacity: f32,
    pub extras: Option<&'a LayerExtras>,
}

impl PushLayerView<'_> {
    #[inline]
    #[must_use]
    pub fn filter(&self) -> CssFilterEffect {
        self.extras.map_or(CssFilterEffect::IDENTITY, |e| e.filter)
    }

    #[inline]
    #[must_use]
    pub fn local_clip(&self) -> Option<(LayoutRect, [f32; 4], Affine2)> {
        self.extras.and_then(|e| e.local_clip)
    }

    #[inline]
    #[must_use]
    pub fn perspective(&self) -> Option<(LayoutRect, Mat4)> {
        self.extras.and_then(|e| e.perspective)
    }

    #[inline]
    #[must_use]
    pub fn clip_path(&self) -> Option<&ResolvedClipPath> {
        self.extras.and_then(|e| e.clip_path.as_ref())
    }
}

/// Read-only bounds and expansion projection used by damage tracking and culling without
/// scattering `match DrawPrimitive` sites across crates (R1).
#[derive(Clone, Copy, Debug)]
pub enum PrimBoundsKind<'a> {
    StyledBox {
        rect: LayoutRect,
        transform: Affine2,
        opacity: f32,
        border_width: f32,
        box_shadow: Option<BoxShadow>,
        backdrop_blur_px: f32,
    },
    TextGlyphs {
        origin_x: f32,
        origin_y: f32,
        transform: Affine2,
        glyphs: &'a [PositionedGlyph],
    },
    CanvasBatch {
        viewport: LayoutRect,
        transform: Affine2,
    },
    Image {
        rect: LayoutRect,
        transform: Affine2,
    },
    PushLayer {
        bounds: LayoutRect,
        perspective: Option<(LayoutRect, Mat4)>,
        filter: CssFilterEffect,
    },
    PopLayer,
}

impl PartialEq for DrawPrimitive {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::StyledBox {
                    rect: r1,
                    clip: c1,
                    transform: t1,
                    opacity: o1,
                    background_color: bg1,
                    border_color: bc1,
                    border_width: bw1,
                    corner_radii: cr1,
                    effects: e1,
                },
                Self::StyledBox {
                    rect: r2,
                    clip: c2,
                    transform: t2,
                    opacity: o2,
                    background_color: bg2,
                    border_color: bc2,
                    border_width: bw2,
                    corner_radii: cr2,
                    effects: e2,
                },
            ) => {
                (r1, c1, t1, o1, bg1, bc1, bw1, cr1, e1) == (r2, c2, t2, o2, bg2, bc2, bw2, cr2, e2)
            }
            // [Domain Why]: Compare glyph_source by presence only so distinct ViewTrees with
            // identical positioned runs compare equal without forcing eager rasterization.
            (
                Self::TextGlyphs {
                    origin_x: ox1,
                    origin_y: oy1,
                    clip: c1,
                    transform: t1,
                    opacity: o1,
                    color: col1,
                    glyphs: g1,
                    glyph_source: gs1,
                },
                Self::TextGlyphs {
                    origin_x: ox2,
                    origin_y: oy2,
                    clip: c2,
                    transform: t2,
                    opacity: o2,
                    color: col2,
                    glyphs: g2,
                    glyph_source: gs2,
                },
            ) => {
                (ox1, oy1, c1, t1, o1, col1, g1) == (ox2, oy2, c2, t2, o2, col2, g2)
                    && gs1.is_some() == gs2.is_some()
            }
            (
                Self::CanvasBatch {
                    viewport: v1,
                    clip: c1,
                    transform: t1,
                    opacity: o1,
                    commands: cmd1,
                },
                Self::CanvasBatch {
                    viewport: v2,
                    clip: c2,
                    transform: t2,
                    opacity: o2,
                    commands: cmd2,
                },
            ) => (v1, c1, t1, o1, cmd1) == (v2, c2, t2, o2, cmd2),
            (
                Self::Image {
                    rect: r1,
                    clip: c1,
                    transform: t1,
                    opacity: o1,
                    payload: p1,
                },
                Self::Image {
                    rect: r2,
                    clip: c2,
                    transform: t2,
                    opacity: o2,
                    payload: p2,
                },
            ) => (r1, c1, t1, o1, p1) == (r2, c2, t2, o2, p2),
            (
                Self::PushLayer {
                    bounds: b1,
                    clip: c1,
                    opacity: o1,
                    extras: e1,
                },
                Self::PushLayer {
                    bounds: b2,
                    clip: c2,
                    opacity: o2,
                    extras: e2,
                },
            ) => (b1, c1, o1, e1) == (b2, c2, o2, e2),
            (Self::PopLayer, Self::PopLayer) => true,
            _ => false,
        }
    }
}

impl DrawPrimitive {
    #[inline]
    #[must_use]
    pub fn clip_entry(&self) -> Option<&ClipEntry> {
        match self {
            Self::StyledBox { clip, .. }
            | Self::TextGlyphs { clip, .. }
            | Self::CanvasBatch { clip, .. }
            | Self::Image { clip, .. }
            | Self::PushLayer { clip, .. } => clip.as_deref(),
            Self::PopLayer => None,
        }
    }

    #[inline]
    #[must_use]
    pub fn clip_rect(&self) -> Option<LayoutRect> {
        self.clip_entry().map(|c| c.rect)
    }

    #[inline]
    #[must_use]
    pub fn clip_radii(&self) -> [f32; 4] {
        self.clip_entry().map_or([0.0; 4], |c| c.radii)
    }

    #[inline]
    #[must_use]
    pub fn clip_max_radius(&self) -> f32 {
        self.clip_entry().map_or(0.0, ClipEntry::max_radius)
    }

    #[inline]
    #[must_use]
    pub const fn opacity(&self) -> f32 {
        match self {
            Self::StyledBox { opacity, .. }
            | Self::TextGlyphs { opacity, .. }
            | Self::CanvasBatch { opacity, .. }
            | Self::Image { opacity, .. }
            | Self::PushLayer { opacity, .. } => *opacity,
            Self::PopLayer => 1.0,
        }
    }

    #[inline]
    #[must_use]
    pub const fn is_push_layer(&self) -> bool {
        matches!(self, Self::PushLayer { .. })
    }

    #[inline]
    #[must_use]
    pub const fn is_pop_layer(&self) -> bool {
        matches!(self, Self::PopLayer)
    }

    #[inline]
    #[must_use]
    pub const fn is_layer_op(&self) -> bool {
        matches!(self, Self::PushLayer { .. } | Self::PopLayer)
    }

    #[must_use]
    pub fn is_layer_boundary(&self) -> bool {
        match self {
            Self::PushLayer { .. } | Self::PopLayer => true,
            Self::StyledBox { effects, .. } => effects
                .as_ref()
                .is_some_and(|e| e.backdrop_blur_px.is_finite() && e.backdrop_blur_px > 0.0),
            Self::TextGlyphs { .. } | Self::CanvasBatch { .. } | Self::Image { .. } => false,
        }
    }

    #[must_use]
    pub fn uses_backdrop_blur(&self) -> bool {
        matches!(
            self,
            Self::StyledBox {
                opacity,
                effects: Some(e),
                ..
            } if opacity.is_finite()
                && *opacity > 0.0
                && e.backdrop_blur_px.is_finite()
                && e.backdrop_blur_px > 0.5
        )
    }

    #[must_use]
    pub fn uses_stencil_clip(&self) -> bool {
        matches!(
            self,
            Self::PushLayer { extras: Some(e), .. } if e.clip_path.is_some()
        )
    }

    #[must_use]
    pub fn has_rounded_canvas_clip(&self, surface_scale: f32) -> bool {
        matches!(
            self,
            Self::CanvasBatch {
                clip: Some(c),
                opacity,
                ..
            } if opacity.is_finite()
                && *opacity > 0.0
                && (c.radii.iter().copied().filter(|v| v.is_finite()).fold(0.0_f32, f32::max)
                    * surface_scale)
                    > 0.5
        )
    }

    #[must_use]
    pub fn is_translucent_stacked_gradient(&self) -> bool {
        let Self::StyledBox {
            opacity,
            effects: Some(e),
            ..
        } = self
        else {
            return false;
        };
        let op = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        op < 0.999
            && usize::from(e.background_gradient.is_some())
                + usize::from(e.radial_gradient.is_some())
                + usize::from(e.conic_gradient.is_some())
                >= 2
    }

    #[must_use]
    pub fn requires_gpu_acceleration(&self) -> bool {
        match self {
            Self::StyledBox { .. } => self.uses_backdrop_blur(),
            Self::PushLayer {
                extras: Some(e), ..
            } => {
                (e.filter.blur_px.is_finite() && e.filter.blur_px > 0.5) || e.perspective.is_some()
            }
            Self::Image { payload, .. } => {
                matches!(payload.source, ImageSource::External { .. })
            }
            Self::PushLayer { .. }
            | Self::TextGlyphs { .. }
            | Self::CanvasBatch { .. }
            | Self::PopLayer => false,
        }
    }

    #[must_use]
    pub fn external_image_rect_and_transform(&self) -> Option<(LayoutRect, Affine2)> {
        match self {
            Self::Image {
                rect,
                transform,
                opacity,
                payload,
                ..
            } if opacity.is_finite()
                && *opacity > 0.0
                && matches!(payload.source, ImageSource::External { .. }) =>
            {
                Some((*rect, *transform))
            }
            Self::StyledBox { .. }
            | Self::TextGlyphs { .. }
            | Self::CanvasBatch { .. }
            | Self::Image { .. }
            | Self::PushLayer { .. }
            | Self::PopLayer => None,
        }
    }

    #[must_use]
    pub fn styled_box_view(&self) -> Option<StyledBoxView<'_>> {
        match self {
            Self::StyledBox {
                rect,
                clip,
                transform,
                opacity,
                background_color,
                border_color,
                border_width,
                corner_radii,
                effects,
            } => Some(StyledBoxView {
                rect: *rect,
                clip: clip.as_deref(),
                transform: *transform,
                opacity: *opacity,
                background_color: *background_color,
                border_color: *border_color,
                border_width: *border_width,
                corner_radii: *corner_radii,
                effects: effects.as_deref(),
            }),
            Self::TextGlyphs { .. }
            | Self::CanvasBatch { .. }
            | Self::Image { .. }
            | Self::PushLayer { .. }
            | Self::PopLayer => None,
        }
    }

    #[must_use]
    pub fn push_layer_view(&self) -> Option<PushLayerView<'_>> {
        match self {
            Self::PushLayer {
                bounds,
                clip,
                opacity,
                extras,
            } => Some(PushLayerView {
                bounds: *bounds,
                clip: clip.as_deref(),
                opacity: *opacity,
                extras: extras.as_deref(),
            }),
            Self::StyledBox { .. }
            | Self::TextGlyphs { .. }
            | Self::CanvasBatch { .. }
            | Self::Image { .. }
            | Self::PopLayer => None,
        }
    }

    #[must_use]
    pub fn is_simple_opaque_scroll_rect(&self) -> bool {
        match self {
            Self::StyledBox {
                effects, opacity, ..
            } => {
                opacity.is_finite()
                    && *opacity >= 0.999
                    && effects.as_ref().is_none_or(|e| {
                        e.box_shadow.is_none()
                            && e.backdrop_blur_px <= 0.0
                            && e.background_gradient.is_none()
                            && e.radial_gradient.is_none()
                            && e.conic_gradient.is_none()
                    })
            }
            Self::TextGlyphs { .. }
            | Self::CanvasBatch { .. }
            | Self::Image { .. }
            | Self::PushLayer { .. }
            | Self::PopLayer => false,
        }
    }

    #[must_use]
    pub fn bounds_kind(&self) -> PrimBoundsKind<'_> {
        match self {
            Self::StyledBox {
                rect,
                transform,
                opacity,
                border_width,
                effects,
                ..
            } => PrimBoundsKind::StyledBox {
                rect: *rect,
                transform: *transform,
                opacity: *opacity,
                border_width: *border_width,
                box_shadow: effects.as_ref().and_then(|e| e.box_shadow),
                backdrop_blur_px: effects.as_ref().map_or(0.0, |e| e.backdrop_blur_px),
            },
            Self::TextGlyphs {
                origin_x,
                origin_y,
                transform,
                glyphs,
                ..
            } => PrimBoundsKind::TextGlyphs {
                origin_x: *origin_x,
                origin_y: *origin_y,
                transform: *transform,
                glyphs,
            },
            Self::CanvasBatch {
                viewport,
                transform,
                ..
            } => PrimBoundsKind::CanvasBatch {
                viewport: *viewport,
                transform: *transform,
            },
            Self::Image {
                rect, transform, ..
            } => PrimBoundsKind::Image {
                rect: *rect,
                transform: *transform,
            },
            Self::PushLayer { bounds, extras, .. } => PrimBoundsKind::PushLayer {
                bounds: *bounds,
                perspective: extras.as_ref().and_then(|e| e.perspective),
                filter: extras
                    .as_ref()
                    .map_or(CssFilterEffect::IDENTITY, |e| e.filter),
            },
            Self::PopLayer => PrimBoundsKind::PopLayer,
        }
    }

    /// Clones this primitive with `delta` composed onto its transform if its clip matches.
    #[must_use]
    pub fn try_reproject(&self, delta: Affine2, expected_clip: Option<LayoutRect>) -> Option<Self> {
        let mut cloned = self.clone();
        match &mut cloned {
            Self::StyledBox {
                clip, transform, ..
            }
            | Self::TextGlyphs {
                clip, transform, ..
            }
            | Self::CanvasBatch {
                clip, transform, ..
            }
            | Self::Image {
                clip, transform, ..
            } => {
                if clip.as_deref().map(|c| c.rect) != expected_clip {
                    return None;
                }
                *transform = delta * *transform;
                Some(cloned)
            }
            Self::PushLayer { .. } | Self::PopLayer => None,
        }
    }

    /// Shifts a scroll-relocatable cached primitive by `(dx, dy)` and swaps its ancestor clip.
    pub fn shift_for_scroll_replay(&mut self, dx: f32, dy: f32, new_clip: Option<Arc<ClipEntry>>) {
        match self {
            Self::StyledBox { rect, clip, .. } | Self::Image { rect, clip, .. } => {
                rect.x += dx;
                rect.y += dy;
                *clip = new_clip;
            }
            Self::TextGlyphs {
                origin_x,
                origin_y,
                clip,
                ..
            } => {
                *origin_x += dx;
                *origin_y += dy;
                *clip = new_clip;
            }
            Self::CanvasBatch { viewport, clip, .. } => {
                viewport.x += dx;
                viewport.y += dy;
                *clip = new_clip;
            }
            Self::PushLayer { bounds, clip, .. } => {
                bounds.x += dx;
                bounds.y += dy;
                *clip = new_clip;
            }
            Self::PopLayer => {}
        }
    }

    /// Applies a compositor-lane transform and opacity delta without duplicating `match` sites.
    pub fn apply_compositor_delta(&mut self, delta_tx: Affine2, delta_op: f32) {
        let finite_tx = delta_tx.a.is_finite()
            && delta_tx.b.is_finite()
            && delta_tx.c.is_finite()
            && delta_tx.d.is_finite()
            && delta_tx.tx.is_finite()
            && delta_tx.ty.is_finite();
        let has_tx = finite_tx && delta_tx != Affine2::IDENTITY;
        let apply_op = |op: f32| {
            if delta_op.is_finite() {
                (op * delta_op).clamp(0.0, 1.0)
            } else {
                op
            }
        };
        match self {
            Self::StyledBox {
                transform, opacity, ..
            }
            | Self::TextGlyphs {
                transform, opacity, ..
            }
            | Self::CanvasBatch {
                transform, opacity, ..
            }
            | Self::Image {
                transform, opacity, ..
            } => {
                if has_tx {
                    *transform = delta_tx * *transform;
                }
                *opacity = apply_op(*opacity);
            }
            Self::PushLayer {
                bounds,
                opacity,
                extras,
                ..
            } => {
                *opacity = apply_op(*opacity);
                if has_tx {
                    let x0 = bounds.x;
                    let y0 = bounds.y;
                    let x1 = x0 + bounds.width;
                    let y1 = y0 + bounds.height;
                    let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| {
                        (
                            delta_tx.a * x + delta_tx.c * y + delta_tx.tx,
                            delta_tx.b * x + delta_tx.d * y + delta_tx.ty,
                        )
                    });
                    let min_x = corners.iter().fold(f32::INFINITY, |a, p| a.min(p.0));
                    let min_y = corners.iter().fold(f32::INFINITY, |a, p| a.min(p.1));
                    let max_x = corners.iter().fold(f32::NEG_INFINITY, |a, p| a.max(p.0));
                    let max_y = corners.iter().fold(f32::NEG_INFINITY, |a, p| a.max(p.1));
                    let width = (max_x - min_x).max(0.0);
                    let height = (max_y - min_y).max(0.0);
                    if min_x.is_finite()
                        && min_y.is_finite()
                        && width.is_finite()
                        && height.is_finite()
                    {
                        *bounds = LayoutRect {
                            x: min_x,
                            y: min_y,
                            width,
                            height,
                        };
                    }
                    if let Some(ex) = extras.as_mut() {
                        let ex = Arc::make_mut(ex);
                        if let Some((_, _, lc_tx)) = &mut ex.local_clip {
                            *lc_tx = delta_tx * *lc_tx;
                        }
                        if let Some(cp) = &mut ex.clip_path {
                            cp.transform = delta_tx * cp.transform;
                        }
                        if let Some((_, persp_mat)) = &mut ex.perspective {
                            let m = Mat4::from_matrix2d([
                                delta_tx.a,
                                delta_tx.b,
                                delta_tx.c,
                                delta_tx.d,
                                delta_tx.tx,
                                delta_tx.ty,
                            ]);
                            *persp_mat = m * *persp_mat;
                        }
                    }
                }
            }
            Self::PopLayer => {}
        }
    }
}

/// Complete per-frame paint scene submitted to the active `RendererBackend`.
#[derive(Clone, Debug)]
pub struct PaintScene {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
    pub clear_color: Color,
    pub primitives: Vec<DrawPrimitive>,
    /// Optional per-primitive compositor layer tags (empty when no compositor anims are active).
    pub prim_layer_ids: Vec<Option<crate::LayerId>>,
    clip_intern: Vec<Arc<ClipEntry>>,
}

impl PartialEq for PaintScene {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.scale_factor == other.scale_factor
            && self.clear_color == other.clear_color
            && self.primitives == other.primitives
            && self.prim_layer_ids == other.prim_layer_ids
    }
}

impl PaintScene {
    /// Creates an empty `PaintScene` sized to `(width, height)` logical pixels.
    #[must_use]
    pub fn new(width: u32, height: u32, clear_color: Color) -> Self {
        Self {
            width,
            height,
            scale_factor: 1.0,
            clear_color,
            primitives: Vec::with_capacity(64),
            prim_layer_ids: Vec::new(),
            clip_intern: Vec::new(),
        }
    }

    /// Interns `(rect, radii)` into a small retained clip cache for 0-alloc shared `Arc<ClipEntry>`.
    #[inline]
    pub fn intern_clip(
        &mut self,
        rect: Option<LayoutRect>,
        radii: [f32; 4],
    ) -> Option<Arc<ClipEntry>> {
        let rect = rect?;
        let candidate = ClipEntry::new(rect, radii);
        if let Some(existing) = self.clip_intern.iter().find(|e| ***e == candidate) {
            return Some(Arc::clone(existing));
        }
        let arc = Arc::new(candidate);
        if self.clip_intern.len() >= MAX_CLIP_INTERN_ENTRIES {
            self.clip_intern.clear();
        }
        self.clip_intern.push(Arc::clone(&arc));
        Some(arc)
    }

    /// Copies metadata and primitives from `src` while retaining heap capacities (0 allocs).
    pub fn copy_from_reusing_capacity(&mut self, src: &Self) {
        self.width = src.width;
        self.height = src.height;
        self.scale_factor = src.scale_factor;
        self.clear_color = src.clear_color;
        self.primitives.clear();
        self.primitives.extend_from_slice(&src.primitives);
        self.prim_layer_ids.clear();
        if !src.prim_layer_ids.is_empty() {
            self.prim_layer_ids.extend_from_slice(&src.prim_layer_ids);
        }
    }
}
