//! Conversion from Stylo CSS Transforms Level 1 & Level 2 (`transform`,
//! `transform-origin`, `translate`, `rotate`, `scale`) into KRui transform types.

use app_units::Au;
use krui_style::{
    OriginAxis, StandaloneTransform, Transform2D, TransformLength, TransformListRef, TransformOp,
    TranslateAxis,
};
use style::properties::longhands::backface_visibility::computed_value::T as BackfaceVisibility;
use style::properties::ComputedValues;
use style::values::computed::length_percentage::{LengthPercentage, Unpacked};
use style::values::generics::box_::GenericPerspective;
use style::values::generics::transform::{
    GenericPerspectiveFunction, GenericRotate, GenericScale, GenericTranslate, TransformOperation,
    TransformStyle,
};

const CALC_PCT_SAMPLE_SPAN_PX: f32 = 100.0;
const PCT_TO_PERCENT_UNITS: f32 = 100.0;

#[inline]
fn finite_or_zero(val: f32) -> f32 {
    if val.is_finite() {
        val
    } else {
        0.0
    }
}

/// Decomposes a Stylo `LengthPercentage` (`calc(px + %)`) into linear `(px, pct)` components
/// so box-size percentages resolve lazily against actual laid-out box dimensions.
fn decompose_linear_calc_px_pct(lp: &LengthPercentage) -> (f32, f32) {
    let px = finite_or_zero(lp.to_pixel_length(Au::from_f32_px(0.0)).px());
    let at_sample = finite_or_zero(
        lp.to_pixel_length(Au::from_f32_px(CALC_PCT_SAMPLE_SPAN_PX))
            .px(),
    );
    let pct = finite_or_zero(at_sample - px);
    (px, pct)
}

fn lp_to_transform_length(lp: &LengthPercentage) -> TransformLength {
    match lp.unpack() {
        Unpacked::Length(l) => TransformLength::px(finite_or_zero(l.px())),
        Unpacked::Percentage(p) => {
            TransformLength::percent(finite_or_zero(p.0 * PCT_TO_PERCENT_UNITS))
        }
        Unpacked::Calc(_) => {
            let (px, pct) = decompose_linear_calc_px_pct(lp);
            TransformLength { px, pct }
        }
    }
}

fn lp_to_translate_axis(lp: &LengthPercentage) -> TranslateAxis {
    match lp.unpack() {
        Unpacked::Length(l) => TranslateAxis::Px(finite_or_zero(l.px())),
        Unpacked::Percentage(p) => {
            TranslateAxis::Percent(finite_or_zero(p.0 * PCT_TO_PERCENT_UNITS))
        }
        Unpacked::Calc(_) => {
            let (px, pct) = decompose_linear_calc_px_pct(lp);
            TranslateAxis::Calc { px, pct }
        }
    }
}

fn lp_to_origin_axis(lp: &LengthPercentage) -> OriginAxis {
    match lp.unpack() {
        Unpacked::Length(l) => OriginAxis::Px(finite_or_zero(l.px())),
        Unpacked::Percentage(p) => OriginAxis::Percent(finite_or_zero(p.0 * PCT_TO_PERCENT_UNITS)),
        Unpacked::Calc(_) => {
            let (px, pct) = decompose_linear_calc_px_pct(lp);
            OriginAxis::Calc { px, pct }
        }
    }
}

fn convert_transform_op(
    op: &TransformOperation<
        style::values::computed::Angle,
        style::values::computed::Number,
        style::values::computed::Length,
        style::values::computed::Integer,
        LengthPercentage,
    >,
) -> Option<TransformOp> {
    Some(match op {
        TransformOperation::Matrix(m) => TransformOp::Matrix2d([m.a, m.b, m.c, m.d, m.e, m.f]),
        TransformOperation::Matrix3D(m) => TransformOp::Matrix3d([
            m.m11, m.m12, m.m13, m.m14, m.m21, m.m22, m.m23, m.m24, m.m31, m.m32, m.m33, m.m34,
            m.m41, m.m42, m.m43, m.m44,
        ]),
        TransformOperation::Skew(ax, ay) => TransformOp::Skew(ax.degrees(), ay.degrees()),
        TransformOperation::SkewX(ax) => TransformOp::Skew(ax.degrees(), 0.0),
        TransformOperation::SkewY(ay) => TransformOp::Skew(0.0, ay.degrees()),
        TransformOperation::Translate(x, y) => {
            TransformOp::Translate3d(lp_to_transform_length(x), lp_to_transform_length(y), 0.0)
        }
        TransformOperation::TranslateX(x) => {
            TransformOp::Translate3d(lp_to_transform_length(x), TransformLength::px(0.0), 0.0)
        }
        TransformOperation::TranslateY(y) => {
            TransformOp::Translate3d(TransformLength::px(0.0), lp_to_transform_length(y), 0.0)
        }
        TransformOperation::TranslateZ(z) => {
            TransformOp::Translate3d(TransformLength::px(0.0), TransformLength::px(0.0), z.px())
        }
        TransformOperation::Translate3D(x, y, z) => {
            TransformOp::Translate3d(lp_to_transform_length(x), lp_to_transform_length(y), z.px())
        }
        TransformOperation::Scale(sx, sy) => TransformOp::Scale3d(*sx, *sy, 1.0),
        TransformOperation::ScaleX(sx) => TransformOp::Scale3d(*sx, 1.0, 1.0),
        TransformOperation::ScaleY(sy) => TransformOp::Scale3d(1.0, *sy, 1.0),
        TransformOperation::ScaleZ(sz) => TransformOp::Scale3d(1.0, 1.0, *sz),
        TransformOperation::Scale3D(sx, sy, sz) => TransformOp::Scale3d(*sx, *sy, *sz),
        TransformOperation::Rotate(ang) | TransformOperation::RotateZ(ang) => {
            TransformOp::RotateZ(ang.degrees())
        }
        TransformOperation::RotateX(ang) => TransformOp::RotateX(ang.degrees()),
        TransformOperation::RotateY(ang) => TransformOp::RotateY(ang.degrees()),
        TransformOperation::Rotate3D(x, y, z, ang) => {
            TransformOp::Rotate3d(*x, *y, *z, ang.degrees())
        }
        TransformOperation::Perspective(GenericPerspectiveFunction::Length(l)) => {
            TransformOp::Perspective(l.px())
        }
        _ => return None,
    })
}

/// Extracts `Transform2D`, `TransformListRef`, and `StandaloneTransform` from [`ComputedValues`].
#[must_use]
pub(crate) fn extract_transforms(
    style: &ComputedValues,
) -> (Transform2D, TransformListRef, StandaloneTransform) {
    let b = style.get_box();
    let (translate_x, translate_y) = match &b.translate {
        GenericTranslate::None => (TranslateAxis::ZERO, TranslateAxis::ZERO),
        GenericTranslate::Translate(x, y, _z) => (lp_to_translate_axis(x), lp_to_translate_axis(y)),
    };
    let rotate_deg = match b.rotate {
        GenericRotate::None => 0.0,
        GenericRotate::Rotate(ang) => ang.degrees(),
        GenericRotate::Rotate3D(_x, _y, z, ang) => {
            if z < 0.0 {
                -ang.degrees()
            } else {
                ang.degrees()
            }
        }
    };
    let (scale_x, scale_y) = match b.scale {
        GenericScale::None => (1.0, 1.0),
        GenericScale::Scale(sx, sy, _sz) => (sx, sy),
    };
    let perspective_px = match b.perspective {
        GenericPerspective::None => None,
        GenericPerspective::Length(ref l) => Some(l.px()),
    };
    let standalone = StandaloneTransform {
        translate_x,
        translate_y,
        rotate_deg,
        scale_x,
        scale_y,
        origin_x: lp_to_origin_axis(&b.transform_origin.horizontal),
        origin_y: lp_to_origin_axis(&b.transform_origin.vertical),
        perspective_px,
        perspective_origin_x: lp_to_origin_axis(&b.perspective_origin.horizontal),
        perspective_origin_y: lp_to_origin_axis(&b.perspective_origin.vertical),
        preserve_3d: b.transform_style == TransformStyle::Preserve3d,
        backface_visible: b.backface_visibility == BackfaceVisibility::Visible,
    };
    let ops: Vec<TransformOp> = b
        .transform
        .0
        .iter()
        .filter_map(convert_transform_op)
        .collect();
    let transform_list = TransformListRef::from_ops(&ops);
    (Transform2D::IDENTITY, transform_list, standalone)
}

#[cfg(test)]
mod tests {
    use crate::{DeviceConfig, PointerKind, StyleSheetOrigin, StyloDomMutation, StyloStyleEngine};
    use krui_style::ColorScheme;

    #[test]
    fn deferred_calc_in_transform_and_standalone_translate_resolves_against_box_size() {
        let mut engine = StyloStyleEngine::new(DeviceConfig {
            viewport_width: 1000.0,
            viewport_height: 800.0,
            dpr: 1.0,
            color_scheme: ColorScheme::Light,
            pointer: PointerKind::FineHover,
            unstyled: true,
        });
        engine.add_stylesheet(
            StyleSheetOrigin::Author,
            r#"
            .box-list { width: 400px; height: 200px; transform: translateX(calc(0.5 * (100% - 56px))); }
            .box-t3d { width: 400px; height: 200px; transform: translate3d(calc(50% + 10px), calc(25% - 5px), 12px); }
            .box-standalone { width: 400px; height: 200px; translate: calc(50% - 20px) calc(100% - 10px); transform-origin: calc(50% + 10px) calc(25% + 5px); }
            "#,
        );
        let root = engine.alloc_element("div");
        let n_list = engine.alloc_element("div");
        let n_t3d = engine.alloc_element("div");
        let n_st = engine.alloc_element("div");
        engine.set_root_element(root);
        for &(node, cls) in &[
            (n_list, "box-list"),
            (n_t3d, "box-t3d"),
            (n_st, "box-standalone"),
        ] {
            engine.apply_mutation(StyloDomMutation::AppendChild {
                parent: root,
                child: node,
            });
            engine.apply_mutation(StyloDomMutation::SetClasses {
                node,
                classes: vec![cls.to_string()],
            });
        }
        engine.restyle();

        let p_list = engine.paint_style(n_list).expect("n_list paint");
        let m_list = p_list.effective_affine_for_rect(0.0, 0.0, 400.0, 200.0);
        assert!(
            (m_list.tx - 172.0).abs() < 1e-3,
            "expected calc(0.5 * (100% - 56px)) at 400px -> 172.0px, got {}",
            m_list.tx
        );

        let p_t3d = engine.paint_style(n_t3d).expect("n_t3d paint");
        let m_t3d = p_t3d.effective_mat4_for_rect(0.0, 0.0, 400.0, 200.0);
        assert!((m_t3d.0[12] - 210.0).abs() < 1e-3, "tx={}", m_t3d.0[12]);
        assert!((m_t3d.0[13] - 45.0).abs() < 1e-3, "ty={}", m_t3d.0[13]);
        assert!((m_t3d.0[14] - 12.0).abs() < 1e-3, "tz={}", m_t3d.0[14]);

        let p_st = engine.paint_style(n_st).expect("n_st paint");
        let m_st = p_st.effective_affine_for_rect(0.0, 0.0, 400.0, 200.0);
        assert!((m_st.tx - 180.0).abs() < 1e-3, "st tx={}", m_st.tx);
        assert!((m_st.ty - 190.0).abs() < 1e-3, "st ty={}", m_st.ty);
        assert!(
            (p_st.standalone_transform.origin_x.resolve(0.0, 400.0) - 210.0).abs() < 1e-3
        );
        assert!(
            (p_st.standalone_transform.origin_y.resolve(0.0, 200.0) - 55.0).abs() < 1e-3
        );
    }
}
