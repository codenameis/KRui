//! Deterministic primitive signature hashing for [`super::damage_tracker::DamageTracker`].

mod canvas;

use canvas::{hash_canvas_cmd, hash_path_segments};
use krui_scene::{DrawPrimitive, ResolvedConicGradient, ResolvedRadialGradient};
use krui_style::LayoutRect;
use krui_style::{Affine2, ClipFillRule};
use std::hash::{Hash, Hasher};

pub(super) fn hash_rect(h: &mut impl Hasher, r: LayoutRect) {
    [
        r.x.to_bits(),
        r.y.to_bits(),
        r.width.to_bits(),
        r.height.to_bits(),
    ]
    .hash(h);
}

pub(super) fn hash_affine(h: &mut impl Hasher, t: Affine2) {
    [t.a, t.b, t.c, t.d, t.tx, t.ty].map(f32::to_bits).hash(h);
}

fn hash_clip_opt(h: &mut impl Hasher, clip: Option<&krui_scene::ClipEntry>) {
    if let Some(c) = clip {
        1_u8.hash(h);
        hash_rect(h, c.rect);
        c.radii.map(f32::to_bits).hash(h);
    } else {
        0_u8.hash(h);
    }
}

pub(super) fn hash_image_source(h: &mut impl Hasher, source: &krui_ui_types::ImageSource) {
    match source {
        krui_ui_types::ImageSource::Decoded(img) => {
            1_u8.hash(h);
            img.id.0.hash(h);
        }
        krui_ui_types::ImageSource::External { id, width, height } => {
            2_u8.hash(h);
            id.0.hash(h);
            width.hash(h);
            height.hash(h);
        }
    }
}

fn hash_box_fills(
    h: &mut impl Hasher,
    bg: krui_style::Color,
    lg: &Option<krui_style::LinearGradient>,
    rg: &Option<ResolvedRadialGradient>,
    cg: &Option<ResolvedConicGradient>,
    shadow: &Option<krui_style::BoxShadow>,
) {
    [bg.r, bg.g, bg.b, bg.a].hash(h);
    if let Some(g) = lg {
        1_u8.hash(h);
        g.angle_deg.to_bits().hash(h);
        [
            g.start_color.r,
            g.start_color.g,
            g.start_color.b,
            g.start_color.a,
        ]
        .hash(h);
        [g.end_color.r, g.end_color.g, g.end_color.b, g.end_color.a].hash(h);
        if let Some(mc) = g.mid_color {
            [1_u8, mc.r, mc.g, mc.b, mc.a].hash(h);
        } else {
            0_u8.hash(h);
        }
        g.stop_positions.map(f32::to_bits).hash(h);
        g.extra_stops.cache_key().hash(h);
        g.repeating.hash(h);
    }
    if let Some(r) = rg {
        2_u8.hash(h);
        [
            r.center_dx,
            r.center_dy,
            r.radius_x,
            r.radius_y,
            r.inner_stop,
            r.outer_stop,
        ]
        .map(f32::to_bits)
        .hash(h);
        [
            r.inner_color.r,
            r.inner_color.g,
            r.inner_color.b,
            r.inner_color.a,
        ]
        .hash(h);
        [
            r.outer_color.r,
            r.outer_color.g,
            r.outer_color.b,
            r.outer_color.a,
        ]
        .hash(h);
        r.extra_stops.cache_key().hash(h);
        r.repeating.hash(h);
    }
    if let Some(c) = cg {
        3_u8.hash(h);
        [c.center_dx, c.center_dy, c.from_angle_deg]
            .map(f32::to_bits)
            .hash(h);
        c.stops.cache_key().hash(h);
        c.repeating.hash(h);
    }
    if let Some(s) = shadow {
        4_u8.hash(h);
        [s.color.r, s.color.g, s.color.b, s.color.a].hash(h);
        [s.offset_x, s.offset_y, s.blur_radius, s.spread_radius]
            .map(f32::to_bits)
            .hash(h);
        s.inset.hash(h);
    }
}

const FX_SEED: u64 = 0x517c_c1b7_2722_0a95;

/// Word-width safe FxHash64 replacing byte-by-byte FNV-1a (`C3`: ~8-20x faster damage diffing).
#[derive(Default)]
struct FxHasher64(u64);

impl FxHasher64 {
    #[inline]
    fn add_word(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(FX_SEED);
    }
}

impl Hasher for FxHasher64 {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &c in chunks {
            self.add_word(u64::from_ne_bytes(c));
        }
        if !rem.is_empty() {
            let mut tail = [0_u8; 8];
            tail[..rem.len()].copy_from_slice(rem);
            self.add_word(u64::from_ne_bytes(tail));
        }
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add_word(u64::from(i));
    }

    #[inline]
    fn write_u16(&mut self, i: u16) {
        self.add_word(u64::from(i));
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add_word(u64::from(i));
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add_word(i);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add_word(i as u64);
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

fn hash_styled_box(h: &mut impl Hasher, prim: &DrawPrimitive) {
    let DrawPrimitive::StyledBox {
        rect,
        clip,
        transform,
        opacity,
        background_color,
        border_color,
        border_width,
        corner_radii,
        effects,
    } = prim
    else {
        return;
    };
    1_u8.hash(h);
    hash_rect(h, *rect);
    hash_clip_opt(h, clip.as_deref());
    opacity.to_bits().hash(h);
    if let Some(fx) = effects {
        1_u8.hash(h);
        hash_box_fills(
            h,
            *background_color,
            &fx.background_gradient,
            &fx.radial_gradient,
            &fx.conic_gradient,
            &fx.box_shadow,
        );
        fx.backdrop_blur_px.to_bits().hash(h);
    } else {
        0_u8.hash(h);
        [
            background_color.r,
            background_color.g,
            background_color.b,
            background_color.a,
        ]
        .hash(h);
    }
    [
        border_color.r,
        border_color.g,
        border_color.b,
        border_color.a,
    ]
    .hash(h);
    border_width.to_bits().hash(h);
    corner_radii.map(f32::to_bits).hash(h);
    hash_affine(h, *transform);
}

fn hash_text_glyphs(h: &mut impl Hasher, prim: &DrawPrimitive) {
    let DrawPrimitive::TextGlyphs {
        origin_x,
        origin_y,
        clip,
        transform,
        opacity,
        color,
        glyphs,
        glyph_source,
    } = prim
    else {
        return;
    };
    2_u8.hash(h);
    [origin_x.to_bits(), origin_y.to_bits(), opacity.to_bits()].hash(h);
    hash_clip_opt(h, clip.as_deref());
    hash_affine(h, *transform);
    [color.r, color.g, color.b, color.a].hash(h);
    glyph_source.is_some().hash(h);
    glyphs.len().hash(h);
    for g in glyphs.iter() {
        g.cache_key.hash(h);
        [g.x.to_bits(), g.y.to_bits()].hash(h);
        if let Some(gc) = g.glyph_color {
            [1_u8, gc.r, gc.g, gc.b, gc.a].hash(h);
        } else {
            0_u8.hash(h);
        }
    }
}

fn hash_image(h: &mut impl Hasher, prim: &DrawPrimitive) {
    let DrawPrimitive::Image {
        rect,
        clip,
        transform,
        opacity,
        payload,
    } = prim
    else {
        return;
    };
    3_u8.hash(h);
    hash_rect(h, *rect);
    payload.uv_rect.map(f32::to_bits).hash(h);
    hash_clip_opt(h, clip.as_deref());
    hash_affine(h, *transform);
    [opacity.to_bits(), payload.border_radius.to_bits()].hash(h);
    hash_image_source(h, &payload.source);
}

fn hash_canvas_batch(h: &mut impl Hasher, prim: &DrawPrimitive) {
    let DrawPrimitive::CanvasBatch {
        viewport,
        clip,
        transform,
        opacity,
        commands,
    } = prim
    else {
        return;
    };
    4_u8.hash(h);
    hash_rect(h, *viewport);
    hash_clip_opt(h, clip.as_deref());
    hash_affine(h, *transform);
    opacity.to_bits().hash(h);
    commands.len().hash(h);
    for cmd in commands.iter() {
        hash_canvas_cmd(h, cmd);
    }
}

fn hash_push_layer(h: &mut impl Hasher, prim: &DrawPrimitive) {
    let DrawPrimitive::PushLayer {
        bounds,
        clip,
        opacity,
        extras,
    } = prim
    else {
        return;
    };
    5_u8.hash(h);
    hash_rect(h, *bounds);
    hash_clip_opt(h, clip.as_deref());
    opacity.to_bits().hash(h);
    if let Some(ex) = extras {
        1_u8.hash(h);
        if let Some((lc, lr, ltx)) = &ex.local_clip {
            2_u8.hash(h);
            hash_rect(h, *lc);
            lr.map(f32::to_bits).hash(h);
            hash_affine(h, *ltx);
        }
        if let Some(cp) = &ex.clip_path {
            3_u8.hash(h);
            match cp.fill_rule {
                ClipFillRule::NonZero => 0_u8,
                ClipFillRule::EvenOdd => 1_u8,
            }
            .hash(h);
            hash_path_segments(h, &cp.segments);
            hash_affine(h, cp.transform);
        }
        if let Some((pr, mat)) = &ex.perspective {
            4_u8.hash(h);
            hash_rect(h, *pr);
            mat.0.map(f32::to_bits).hash(h);
        }
        let f = &ex.filter;
        [
            f.invert,
            f.grayscale,
            f.brightness,
            f.contrast,
            f.saturate,
            f.sepia,
            f.opacity,
            f.blur_px,
        ]
        .map(f32::to_bits)
        .hash(h);
    } else {
        0_u8.hash(h);
    }
}

pub(super) fn hash_primitive(prim: &DrawPrimitive) -> u64 {
    let mut h = FxHasher64::default();
    match prim {
        DrawPrimitive::StyledBox { .. } => hash_styled_box(&mut h, prim),
        DrawPrimitive::TextGlyphs { .. } => hash_text_glyphs(&mut h, prim),
        DrawPrimitive::Image { .. } => hash_image(&mut h, prim),
        DrawPrimitive::CanvasBatch { .. } => hash_canvas_batch(&mut h, prim),
        DrawPrimitive::PushLayer { .. } => hash_push_layer(&mut h, prim),
        DrawPrimitive::PopLayer => 6_u8.hash(&mut h),
    }
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_style::{Color, LinearGradient};
    use krui_ui_types::CanvasCommand;
    use krui_ui_types::{CanvasFillRule, CanvasLineCap, CanvasTextAlign, PathSegment};
    use krui_ui_types::{ExternalTextureId, ImageSource};
    use std::sync::Arc;

    fn sample_rect(x: f32) -> LayoutRect {
        LayoutRect {
            x,
            y: 0.0,
            width: 40.0,
            height: 20.0,
        }
    }

    fn batch_prim(cmd: CanvasCommand) -> DrawPrimitive {
        DrawPrimitive::CanvasBatch {
            viewport: sample_rect(0.0),
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            commands: Arc::from([cmd]),
        }
    }

    #[test]
    fn text_and_image_hash_all_clip_transform_and_radius_fields() {
        let base_text = DrawPrimitive::TextGlyphs {
            origin_x: 1.0,
            origin_y: 2.0,
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            color: Color::BLACK,
            glyphs: Arc::from([]),
            glyph_source: None,
        };
        let mut tx_text = base_text.clone();
        if let DrawPrimitive::TextGlyphs { transform, .. } = &mut tx_text {
            *transform = Affine2::translation(8.0, 0.0);
        }
        let mut clip_text = base_text.clone();
        if let DrawPrimitive::TextGlyphs { clip, .. } = &mut clip_text {
            *clip = Some(Arc::new(krui_scene::ClipEntry::new(
                sample_rect(0.0),
                [0.0; 4],
            )));
        }
        assert_ne!(hash_primitive(&base_text), hash_primitive(&tx_text));
        assert_ne!(hash_primitive(&base_text), hash_primitive(&clip_text));

        let base_img = DrawPrimitive::Image {
            rect: sample_rect(0.0),
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            payload: Arc::new(krui_scene::ImagePayload {
                source: ImageSource::External {
                    id: ExternalTextureId(1),
                    width: 10,
                    height: 10,
                },
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                border_radius: 0.0,
            }),
        };
        let mut clip_img = base_img.clone();
        if let DrawPrimitive::Image { clip, .. } = &mut clip_img {
            *clip = Some(Arc::new(krui_scene::ClipEntry::new(
                sample_rect(4.0),
                [0.0; 4],
            )));
        }
        let mut rad_img = base_img.clone();
        if let DrawPrimitive::Image { payload, .. } = &mut rad_img {
            *payload = Arc::new(krui_scene::ImagePayload {
                border_radius: 6.0,
                ..(**payload).clone()
            });
        }
        assert_ne!(hash_primitive(&base_img), hash_primitive(&clip_img));
        assert_ne!(hash_primitive(&base_img), hash_primitive(&rad_img));
    }

    #[test]
    fn canvas_hash_includes_src_rect_rules_caps_and_align() {
        let img = ImageSource::External {
            id: ExternalTextureId(2),
            width: 32,
            height: 32,
        };
        let img_a = batch_prim(CanvasCommand::DrawImage {
            source: img.clone(),
            src_rect: None,
            dst_rect: sample_rect(0.0),
            alpha: 1.0,
        });
        let img_b = batch_prim(CanvasCommand::DrawImage {
            source: img,
            src_rect: Some([0.0, 0.0, 16.0, 16.0]),
            dst_rect: sample_rect(0.0),
            alpha: 1.0,
        });
        assert_ne!(hash_primitive(&img_a), hash_primitive(&img_b));

        let segs = vec![
            PathSegment::MoveTo(0.0, 0.0),
            PathSegment::LineTo(10.0, 0.0),
        ];
        let fp_a = batch_prim(CanvasCommand::FillPath {
            segments: segs.clone(),
            fill_rule: CanvasFillRule::NonZero,
            color: Color::BLACK,
        });
        let fp_b = batch_prim(CanvasCommand::FillPath {
            segments: segs.clone(),
            fill_rule: CanvasFillRule::EvenOdd,
            color: Color::BLACK,
        });
        assert_ne!(hash_primitive(&fp_a), hash_primitive(&fp_b));

        let sp_a = batch_prim(CanvasCommand::StrokePath {
            segments: segs.clone(),
            line_width: 2.0,
            line_cap: CanvasLineCap::Butt,
            line_join: krui_ui_types::CanvasLineJoin::Miter,
            color: Color::BLACK,
        });
        let sp_b = batch_prim(CanvasCommand::StrokePath {
            segments: segs,
            line_width: 2.0,
            line_cap: CanvasLineCap::Round,
            line_join: krui_ui_types::CanvasLineJoin::Miter,
            color: Color::BLACK,
        });
        assert_ne!(hash_primitive(&sp_a), hash_primitive(&sp_b));

        let tx_a = batch_prim(CanvasCommand::DrawText {
            text: "A".into(),
            x: 0.0,
            y: 0.0,
            font_size: 12.0,
            font_weight: 400,
            color: Color::BLACK,
            align: CanvasTextAlign::Left,
        });
        let tx_b = batch_prim(CanvasCommand::DrawText {
            text: "A".into(),
            x: 0.0,
            y: 0.0,
            font_size: 12.0,
            font_weight: 400,
            color: Color::BLACK,
            align: CanvasTextAlign::Center,
        });
        assert_ne!(hash_primitive(&tx_a), hash_primitive(&tx_b));
    }

    #[test]
    fn linear_gradient_hash_includes_mid_color() {
        let styled = |mid_color| DrawPrimitive::StyledBox {
            rect: sample_rect(0.0),
            clip: None,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            background_color: Color::TRANSPARENT,
            border_color: Color::TRANSPARENT,
            border_width: 0.0,
            corner_radii: [0.0; 4],
            effects: Some(Arc::new(krui_scene::BoxEffects {
                background_gradient: Some(LinearGradient {
                    mid_color,
                    ..LinearGradient::default()
                }),
                ..krui_scene::BoxEffects::default()
            })),
        };
        assert_ne!(
            hash_primitive(&styled(None)),
            hash_primitive(&styled(Some(Color::rgb(0, 255, 0))))
        );
    }
}
