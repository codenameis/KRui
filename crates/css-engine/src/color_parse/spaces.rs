//! Color-space conversion math (`oklab`, `lab`, `hsl`, `sRGB`), `color-mix()` interpolation,
//! and extended CSS named color lookup.

use super::{srgb, srgba};
use krui_style::Color;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MixSpace {
    Srgb,
    SrgbLinear,
    Oklab,
    Oklch,
    Lab,
    Lch,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HueMethod {
    Shorter,
    Longer,
    Increasing,
    Decreasing,
}

#[derive(Clone, Copy)]
pub(crate) struct MixWeights {
    pub(crate) w1: f32,
    pub(crate) w2: f32,
    pub(crate) alpha_mult: f32,
}

pub(crate) fn mix_colors(
    space: MixSpace,
    hue: HueMethod,
    c1: Color,
    c2: Color,
    w: MixWeights,
) -> Color {
    match space {
        MixSpace::Srgb => mix_premul_rgb(c1, c2, w, false),
        MixSpace::SrgbLinear => mix_premul_rgb(c1, c2, w, true),
        MixSpace::Oklab => mix_oklab(c1, c2, w),
        MixSpace::Lab => mix_lab(c1, c2, w),
        MixSpace::Oklch => mix_polar(c1, c2, w, hue, true),
        MixSpace::Lch => mix_polar(c1, c2, w, hue, false),
    }
}

fn mix_premul_rgb(c1: Color, c2: Color, w: MixWeights, linear: bool) -> Color {
    let f1 = c1.to_f32_array();
    let f2 = c2.to_f32_array();
    let a = f1[3] * w.w1 + f2[3] * w.w2;
    if a <= 1e-6 {
        return srgba(0, 0, 0, 0);
    }
    let to_space = |v: f32| if linear { srgb_to_lin(v) } else { v };
    let from_space = |v: f32| if linear { lin_to_srgb(v) } else { v };
    let mut out = [0.0_f32; 3];
    for idx in 0..3 {
        let pm = to_space(f1[idx]) * f1[3] * w.w1 + to_space(f2[idx]) * f2[3] * w.w2;
        out[idx] = from_space(pm / a);
    }
    float_rgba_to_color([out[0], out[1], out[2], a * w.alpha_mult])
}

fn mix_oklab(c1: Color, c2: Color, w: MixWeights) -> Color {
    let f1 = c1.to_f32_array();
    let f2 = c2.to_f32_array();
    let a = f1[3] * w.w1 + f2[3] * w.w2;
    if a <= 1e-6 {
        return srgba(0, 0, 0, 0);
    }
    let ok1 = srgb_to_oklab(f1[0], f1[1], f1[2]);
    let ok2 = srgb_to_oklab(f2[0], f2[1], f2[2]);
    let l = (ok1.0 * f1[3] * w.w1 + ok2.0 * f2[3] * w.w2) / a;
    let ca = (ok1.1 * f1[3] * w.w1 + ok2.1 * f2[3] * w.w2) / a;
    let cb = (ok1.2 * f1[3] * w.w1 + ok2.2 * f2[3] * w.w2) / a;
    let (r, g, b) = oklab_to_srgb(l, ca, cb);
    float_rgba_to_color([r, g, b, a * w.alpha_mult])
}

fn mix_lab(c1: Color, c2: Color, w: MixWeights) -> Color {
    let f1 = c1.to_f32_array();
    let f2 = c2.to_f32_array();
    let a = f1[3] * w.w1 + f2[3] * w.w2;
    if a <= 1e-6 {
        return srgba(0, 0, 0, 0);
    }
    let lb1 = srgb_to_lab(f1[0], f1[1], f1[2]);
    let lb2 = srgb_to_lab(f2[0], f2[1], f2[2]);
    let l = (lb1.0 * f1[3] * w.w1 + lb2.0 * f2[3] * w.w2) / a;
    let ca = (lb1.1 * f1[3] * w.w1 + lb2.1 * f2[3] * w.w2) / a;
    let cb = (lb1.2 * f1[3] * w.w1 + lb2.2 * f2[3] * w.w2) / a;
    let (r, g, b) = lab_to_srgb(l, ca, cb);
    float_rgba_to_color([r, g, b, a * w.alpha_mult])
}

fn mix_polar(c1: Color, c2: Color, w: MixWeights, hue_method: HueMethod, is_oklch: bool) -> Color {
    let f1 = c1.to_f32_array();
    let f2 = c2.to_f32_array();
    let a = f1[3] * w.w1 + f2[3] * w.w2;
    if a <= 1e-6 {
        return srgba(0, 0, 0, 0);
    }
    let (l1, a1, b1) = if is_oklch {
        srgb_to_oklab(f1[0], f1[1], f1[2])
    } else {
        srgb_to_lab(f1[0], f1[1], f1[2])
    };
    let (l2, a2, b2) = if is_oklch {
        srgb_to_oklab(f2[0], f2[1], f2[2])
    } else {
        srgb_to_lab(f2[0], f2[1], f2[2])
    };
    let (c1_ch, h1) = (a1.hypot(b1), b1.atan2(a1).to_degrees().rem_euclid(360.0));
    let (c2_ch, h2) = (a2.hypot(b2), b2.atan2(a2).to_degrees().rem_euclid(360.0));
    let l = (l1 * f1[3] * w.w1 + l2 * f2[3] * w.w2) / a;
    let c = (c1_ch * f1[3] * w.w1 + c2_ch * f2[3] * w.w2) / a;
    let h = if c1_ch < 1e-5 {
        h2
    } else if c2_ch < 1e-5 {
        h1
    } else {
        interpolate_hue(h1, h2, w.w2, hue_method)
    };
    let hr = h.to_radians();
    let (r, g, b) = if is_oklch {
        oklab_to_srgb(l, c * hr.cos(), c * hr.sin())
    } else {
        lab_to_srgb(l, c * hr.cos(), c * hr.sin())
    };
    float_rgba_to_color([r, g, b, a * w.alpha_mult])
}

fn interpolate_hue(mut h1: f32, mut h2: f32, t: f32, method: HueMethod) -> f32 {
    let diff = h2 - h1;
    match method {
        HueMethod::Shorter => {
            if diff > 180.0 {
                h1 += 360.0;
            } else if diff < -180.0 {
                h2 += 360.0;
            }
        }
        HueMethod::Longer => {
            if diff > 0.0 && diff < 180.0 {
                h1 += 360.0;
            } else if diff <= 0.0 && diff > -180.0 {
                h2 += 360.0;
            }
        }
        HueMethod::Increasing => {
            if h2 < h1 {
                h2 += 360.0;
            }
        }
        HueMethod::Decreasing => {
            if h1 < h2 {
                h1 += 360.0;
            }
        }
    }
    (h1 + (h2 - h1) * t).rem_euclid(360.0)
}

#[inline]
pub(super) fn srgb_to_lin(c: f32) -> f32 {
    let a = c.abs();
    let lin = if a <= 0.04045 {
        a / 12.92
    } else {
        ((a + 0.055) / 1.055).powf(2.4)
    };
    lin.copysign(c)
}

#[inline]
pub(super) fn lin_to_srgb(c: f32) -> f32 {
    let clamped = c.clamp(0.0, 1.0);
    if clamped <= 0.003_130_8 {
        12.92 * clamped
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    }
}

pub(super) fn oklab_to_srgb(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let lc = l_ * l_ * l_;
    let mc = m_ * m_ * m_;
    let sc = s_ * s_ * s_;
    let r = 4.076_741_7 * lc - 3.307_711_6 * mc + 0.230_969_94 * sc;
    let g = -1.268_438 * lc + 2.609_757_4 * mc - 0.341_319_4 * sc;
    let bl = -0.004_196_086_3 * lc - 0.703_418_6 * mc + 1.707_614_7 * sc;
    (lin_to_srgb(r), lin_to_srgb(g), lin_to_srgb(bl))
}

pub(super) fn srgb_to_oklab(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let rl = srgb_to_lin(r);
    let gl = srgb_to_lin(g);
    let bl = srgb_to_lin(b);
    let l = (0.412_221_46 * rl + 0.536_332_55 * gl + 0.051_445_995 * bl).cbrt();
    let m = (0.211_903_5 * rl + 0.680_699_5 * gl + 0.107_396_96 * bl).cbrt();
    let s = (0.088_302_46 * rl + 0.281_718_85 * gl + 0.629_978_7 * bl).cbrt();
    (
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    )
}

pub(super) fn lab_to_srgb(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let fy = (l + 16.0) / 116.0;
    let fx = a / 500.0 + fy;
    let fz = fy - b / 200.0;
    let f_inv = |t: f32| {
        if t.powi(3) > 0.008_856 {
            t.powi(3)
        } else {
            (116.0 * t - 16.0) / 903.3
        }
    };
    let x = f_inv(fx) * 0.964_22;
    let y = if l > 8.0 { fy.powi(3) } else { l / 903.3 };
    let z = f_inv(fz) * 0.825_21;
    let r = 3.133_856 * x - 1.616_866_7 * y - 0.490_614_6 * z;
    let g = -0.978_768_4 * x + 1.916_141_5 * y + 0.033_454 * z;
    let bl = 0.071_945_3 * x - 0.228_991_4 * y + 1.405_242_7 * z;
    (lin_to_srgb(r), lin_to_srgb(g), lin_to_srgb(bl))
}

pub(super) fn srgb_to_lab(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let rl = srgb_to_lin(r);
    let gl = srgb_to_lin(g);
    let bl = srgb_to_lin(b);
    let x = (0.436_074_7 * rl + 0.385_064_9 * gl + 0.143_080_4 * bl) / 0.964_22;
    let y = 0.222_504_5 * rl + 0.716_878_6 * gl + 0.060_616_9 * bl;
    let z = (0.013_932_2 * rl + 0.097_104_5 * gl + 0.714_173_3 * bl) / 0.825_21;
    let f = |t: f32| {
        if t > 0.008_856 {
            t.cbrt()
        } else {
            (903.3 * t + 16.0) / 116.0
        }
    };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz))
}

pub(super) fn hsl_to_srgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let hue = h.rem_euclid(360.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
    let m = l - c * 0.5;
    let (r1, g1, b1) = match (hue / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (r1 + m, g1 + m, b1 + m)
}

#[inline]
pub(super) fn float_rgba_to_color(rgba: [f32; 4]) -> Color {
    srgba(
        (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

const EXTRA_NAMED_COLORS: &[(&str, [u8; 3])] = &[
    ("antiquewhite", [250, 235, 215]),
    ("azure", [240, 255, 255]),
    ("bisque", [255, 228, 196]),
    ("blanchedalmond", [255, 235, 205]),
    ("blueviolet", [138, 43, 226]),
    ("burlywood", [222, 184, 135]),
    ("cadetblue", [95, 158, 160]),
    ("chartreuse", [127, 255, 0]),
    ("cornflowerblue", [100, 149, 237]),
    ("cornsilk", [255, 248, 220]),
    ("darkcyan", [0, 139, 139]),
    ("darkgoldenrod", [184, 134, 11]),
    ("darkkhaki", [189, 183, 107]),
    ("darkmagenta", [139, 0, 139]),
    ("darkolivegreen", [85, 107, 47]),
    ("darkorange", [255, 140, 0]),
    ("darkorchid", [153, 50, 204]),
    ("darksalmon", [233, 150, 122]),
    ("darkseagreen", [143, 188, 143]),
    ("darkslateblue", [72, 61, 139]),
    ("darkturquoise", [0, 206, 209]),
    ("darkviolet", [148, 0, 211]),
    ("floralwhite", [255, 250, 240]),
    ("gainsboro", [220, 220, 220]),
    ("ghostwhite", [248, 248, 255]),
    ("goldenrod", [218, 165, 32]),
    ("greenyellow", [173, 255, 47]),
    ("honeydew", [240, 255, 240]),
    ("indianred", [205, 92, 92]),
    ("lavenderblush", [255, 240, 245]),
    ("lawngreen", [124, 252, 0]),
    ("lemonchiffon", [255, 250, 205]),
    ("lightblue", [173, 216, 230]),
    ("lightcoral", [240, 128, 128]),
    ("lightcyan", [224, 255, 255]),
    ("lightgoldenrodyellow", [250, 250, 210]),
    ("lightgreen", [144, 238, 144]),
    ("lightpink", [255, 182, 193]),
    ("lightsalmon", [255, 160, 122]),
    ("lightseagreen", [32, 178, 170]),
    ("lightskyblue", [135, 206, 250]),
    ("lightslategray", [119, 136, 153]),
    ("lightslategrey", [119, 136, 153]),
    ("lightsteelblue", [176, 196, 222]),
    ("lightyellow", [255, 255, 224]),
    ("linen", [250, 240, 230]),
    ("mediumaquamarine", [102, 205, 170]),
    ("mediumblue", [0, 0, 205]),
    ("mediumorchid", [186, 85, 211]),
    ("mediumpurple", [147, 112, 219]),
    ("mediumseagreen", [60, 179, 113]),
    ("mediumslateblue", [123, 104, 238]),
    ("mediumspringgreen", [0, 250, 154]),
    ("mediumturquoise", [72, 209, 204]),
    ("mediumvioletred", [199, 21, 133]),
    ("midnightblue", [25, 25, 112]),
    ("mintcream", [245, 255, 250]),
    ("mistyrose", [255, 228, 225]),
    ("moccasin", [255, 228, 181]),
    ("navajowhite", [255, 222, 173]),
    ("oldlace", [253, 245, 230]),
    ("olivedrab", [107, 142, 35]),
    ("palegoldenrod", [238, 232, 170]),
    ("palegreen", [152, 251, 152]),
    ("paleturquoise", [175, 238, 238]),
    ("palevioletred", [219, 112, 147]),
    ("papayawhip", [255, 239, 213]),
    ("peachpuff", [255, 218, 185]),
    ("peru", [205, 133, 63]),
    ("powderblue", [176, 224, 230]),
    ("rosybrown", [188, 143, 143]),
    ("saddlebrown", [139, 69, 19]),
    ("sandybrown", [244, 164, 96]),
    ("seashell", [255, 245, 238]),
    ("sienna", [160, 82, 45]),
    ("slateblue", [106, 90, 205]),
    ("snow", [255, 250, 250]),
    ("thistle", [216, 191, 216]),
    ("yellowgreen", [154, 205, 50]),
];

pub(super) fn parse_extra_named_color(lower: &str) -> Option<Color> {
    let idx = EXTRA_NAMED_COLORS
        .binary_search_by(|(name, _)| (*name).cmp(lower))
        .ok()?;
    let [r, g, b] = EXTRA_NAMED_COLORS[idx].1;
    Some(srgb(r, g, b))
}
