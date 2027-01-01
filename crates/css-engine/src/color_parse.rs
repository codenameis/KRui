//! CSS Color 4/5 parser: `#hex`, named colors, `rgb`, `hsl`, `hwb`, `lab`, `lch`, `oklab`,
//! `oklch`, `color-mix()`, `light-dark()`, and `currentColor`.

mod spaces;

use cssparser::{Parser, Token};
use krui_style::{Color, ColorScheme};
pub(crate) use spaces::{HueMethod, MixSpace, MixWeights, mix_colors};
use spaces::{
    float_rgba_to_color, hsl_to_srgb, lab_to_srgb, oklab_to_srgb, parse_extra_named_color,
};

#[derive(Clone, Copy, Debug)]
pub(crate) struct ColorCtx {
    pub(crate) current_color: Color,
    pub(crate) color_scheme: ColorScheme,
}

impl Default for ColorCtx {
    fn default() -> Self {
        Self {
            current_color: srgb(0, 0, 0),
            color_scheme: ColorScheme::Light,
        }
    }
}

#[inline]
pub(super) const fn srgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color { r, g, b, a }
}

#[inline]
pub(super) const fn srgb(r: u8, g: u8, b: u8) -> Color {
    Color { r, g, b, a: 255 }
}

const MAX_COLOR_NESTING_DEPTH: usize = 64;

thread_local! {
    static COLOR_PARSE_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct ColorDepthGuard;
impl Drop for ColorDepthGuard {
    fn drop(&mut self) {
        COLOR_PARSE_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// Parses a CSS color value with context for `currentColor` and `light-dark()`.
pub(crate) fn parse_color_with_ctx(raw: &str, ctx: ColorCtx) -> Option<Color> {
    let cur = COLOR_PARSE_DEPTH.with(|d| d.get());
    if cur >= MAX_COLOR_NESTING_DEPTH {
        return None;
    }
    COLOR_PARSE_DEPTH.with(|d| d.set(cur + 1));
    let _guard = ColorDepthGuard;
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if s.eq_ignore_ascii_case("currentcolor") {
        return Some(ctx.current_color);
    }
    if s.eq_ignore_ascii_case("transparent") {
        return Some(srgba(0, 0, 0, 0));
    }
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex_color(hex);
    }
    if let Some((fn_name, inner)) = split_outer_function(s) {
        return parse_color_fn(&fn_name.to_ascii_lowercase(), inner, ctx);
    }
    if let Some(c) = Color::parse_css(s) {
        return Some(c);
    }
    parse_extra_named_color(&s.to_ascii_lowercase())
}

fn parse_color_fn(name: &str, inner: &str, ctx: ColorCtx) -> Option<Color> {
    match name {
        "rgb" | "rgba" => parse_rgb_fn(inner),
        "hsl" | "hsla" => parse_hsl_fn(inner),
        "hwb" => parse_hwb_fn(inner),
        "oklab" => parse_oklab_fn(inner),
        "oklch" => parse_oklch_fn(inner),
        "lab" => parse_lab_fn(inner),
        "lch" => parse_lch_fn(inner),
        "color-mix" => parse_color_mix_fn(inner, ctx),
        "light-dark" => parse_light_dark_fn(inner, ctx),
        _ => None,
    }
}

fn hex_byte(slice: &str) -> Option<u8> {
    u8::from_str_radix(slice, 16).ok()
}

fn parse_hex_color(hex: &str) -> Option<Color> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        3 => Some(srgb(
            hex_byte(&hex[0..1])? * 17,
            hex_byte(&hex[1..2])? * 17,
            hex_byte(&hex[2..3])? * 17,
        )),
        4 => Some(srgba(
            hex_byte(&hex[0..1])? * 17,
            hex_byte(&hex[1..2])? * 17,
            hex_byte(&hex[2..3])? * 17,
            hex_byte(&hex[3..4])? * 17,
        )),
        6 => Some(srgb(
            hex_byte(&hex[0..2])?,
            hex_byte(&hex[2..4])?,
            hex_byte(&hex[4..6])?,
        )),
        8 => Some(srgba(
            hex_byte(&hex[0..2])?,
            hex_byte(&hex[2..4])?,
            hex_byte(&hex[4..6])?,
            hex_byte(&hex[6..8])?,
        )),
        _ => None,
    }
}

fn parse_rgb_fn(inner: &str) -> Option<Color> {
    let (channels, alpha_opt) = split_channels_and_alpha(inner)?;
    if channels.len() != 3 {
        return None;
    }
    let ch = |tok: &str| parse_channel(tok, 255.0, 1.0).map(|v| v.clamp(0.0, 255.0));
    let a = parse_alpha_token(alpha_opt)?;
    Some(srgba(
        ch(channels[0])?.round() as u8,
        ch(channels[1])?.round() as u8,
        ch(channels[2])?.round() as u8,
        (a * 255.0).round().clamp(0.0, 255.0) as u8,
    ))
}

fn parse_hsl_fn(inner: &str) -> Option<Color> {
    let (channels, alpha_opt) = split_channels_and_alpha(inner)?;
    if channels.len() != 3 {
        return None;
    }
    let h = parse_hue_deg(channels[0])?;
    let s = parse_channel(channels[1], 1.0, 0.01)?.clamp(0.0, 1.0);
    let l = parse_channel(channels[2], 1.0, 0.01)?.clamp(0.0, 1.0);
    let a = parse_alpha_token(alpha_opt)?;
    let (r, g, b) = hsl_to_srgb(h, s, l);
    Some(float_rgba_to_color([r, g, b, a]))
}

fn parse_hwb_fn(inner: &str) -> Option<Color> {
    let (channels, alpha_opt) = split_channels_and_alpha(inner)?;
    if channels.len() != 3 {
        return None;
    }
    let h = parse_hue_deg(channels[0])?;
    let w = parse_channel(channels[1], 1.0, 0.01)?.clamp(0.0, 1.0);
    let bk = parse_channel(channels[2], 1.0, 0.01)?.clamp(0.0, 1.0);
    let a = parse_alpha_token(alpha_opt)?;
    if w + bk >= 1.0 {
        let gray = w / (w + bk);
        return Some(float_rgba_to_color([gray, gray, gray, a]));
    }
    let (r, g, b) = hsl_to_srgb(h, 1.0, 0.5);
    let scale = 1.0 - w - bk;
    Some(float_rgba_to_color([
        r * scale + w,
        g * scale + w,
        b * scale + w,
        a,
    ]))
}

fn parse_oklab_fn(inner: &str) -> Option<Color> {
    let (channels, alpha_opt) = split_channels_and_alpha(inner)?;
    if channels.len() != 3 {
        return None;
    }
    let l = parse_channel(channels[0], 1.0, 1.0)?.clamp(0.0, 1.0);
    let a = parse_channel(channels[1], 0.4, 1.0)?;
    let b = parse_channel(channels[2], 0.4, 1.0)?;
    let alpha = parse_alpha_token(alpha_opt)?;
    let (r, g, bl) = oklab_to_srgb(l, a, b);
    Some(float_rgba_to_color([r, g, bl, alpha]))
}

fn parse_oklch_fn(inner: &str) -> Option<Color> {
    let (channels, alpha_opt) = split_channels_and_alpha(inner)?;
    if channels.len() != 3 {
        return None;
    }
    let l = parse_channel(channels[0], 1.0, 1.0)?.clamp(0.0, 1.0);
    let c = parse_channel(channels[1], 0.4, 1.0)?.max(0.0);
    let h_deg = parse_hue_deg(channels[2])?;
    let alpha = parse_alpha_token(alpha_opt)?;
    let h_rad = h_deg.to_radians();
    let (r, g, b) = oklab_to_srgb(l, c * h_rad.cos(), c * h_rad.sin());
    Some(float_rgba_to_color([r, g, b, alpha]))
}

fn parse_lab_fn(inner: &str) -> Option<Color> {
    let (channels, alpha_opt) = split_channels_and_alpha(inner)?;
    if channels.len() != 3 {
        return None;
    }
    let l = parse_channel(channels[0], 100.0, 1.0)?.clamp(0.0, 100.0);
    let a = parse_channel(channels[1], 125.0, 1.0)?;
    let b = parse_channel(channels[2], 125.0, 1.0)?;
    let alpha = parse_alpha_token(alpha_opt)?;
    let (r, g, bl) = lab_to_srgb(l, a, b);
    Some(float_rgba_to_color([r, g, bl, alpha]))
}

fn parse_lch_fn(inner: &str) -> Option<Color> {
    let (channels, alpha_opt) = split_channels_and_alpha(inner)?;
    if channels.len() != 3 {
        return None;
    }
    let l = parse_channel(channels[0], 100.0, 1.0)?.clamp(0.0, 100.0);
    let c = parse_channel(channels[1], 150.0, 1.0)?.max(0.0);
    let h_deg = parse_hue_deg(channels[2])?;
    let alpha = parse_alpha_token(alpha_opt)?;
    let h_rad = h_deg.to_radians();
    let (r, g, b) = lab_to_srgb(l, c * h_rad.cos(), c * h_rad.sin());
    Some(float_rgba_to_color([r, g, b, alpha]))
}

fn parse_color_mix_fn(inner: &str, ctx: ColorCtx) -> Option<Color> {
    let args = split_top_level_commas(inner);
    if args.len() != 3 {
        return None;
    }
    let (space, hue_method) = parse_mix_method(args[0])?;
    let (c1, p1) = parse_mix_stop(args[1], ctx)?;
    let (c2, p2) = parse_mix_stop(args[2], ctx)?;
    let (w1, w2, alpha_mult) = normalize_mix_weights(p1, p2)?;
    Some(mix_colors(
        space,
        hue_method,
        c1,
        c2,
        MixWeights { w1, w2, alpha_mult },
    ))
}

fn parse_light_dark_fn(inner: &str, ctx: ColorCtx) -> Option<Color> {
    let args = split_top_level_commas(inner);
    if args.len() != 2 {
        return None;
    }
    let light = parse_color_with_ctx(args[0], ctx)?;
    let dark = parse_color_with_ctx(args[1], ctx)?;
    Some(match ctx.color_scheme {
        ColorScheme::Dark => dark,
        ColorScheme::Light => light,
    })
}

fn parse_mix_method(raw: &str) -> Option<(MixSpace, HueMethod)> {
    let toks: Vec<String> = raw
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    if toks.len() < 2 || toks[0] != "in" {
        return None;
    }
    let space = match toks[1].as_str() {
        "srgb" => MixSpace::Srgb,
        "srgb-linear" => MixSpace::SrgbLinear,
        "oklab" => MixSpace::Oklab,
        "oklch" => MixSpace::Oklch,
        "lab" => MixSpace::Lab,
        "lch" => MixSpace::Lch,
        _ => return None,
    };
    let hue = match toks.len() {
        2 => HueMethod::Shorter,
        4 if toks[3] == "hue" && matches!(space, MixSpace::Oklch | MixSpace::Lch) => {
            match toks[2].as_str() {
                "shorter" => HueMethod::Shorter,
                "longer" => HueMethod::Longer,
                "increasing" => HueMethod::Increasing,
                "decreasing" => HueMethod::Decreasing,
                _ => return None,
            }
        }
        _ => return None,
    };
    Some((space, hue))
}

fn parse_mix_stop(raw: &str, ctx: ColorCtx) -> Option<(Color, Option<f32>)> {
    let toks = split_top_level_ws(raw.trim());
    match toks.as_slice() {
        [c] => Some((parse_color_with_ctx(c, ctx)?, None)),
        [a, b] => {
            if let Some(p) = parse_pct_val(b) {
                Some((parse_color_with_ctx(a, ctx)?, Some(p)))
            } else if let Some(p) = parse_pct_val(a) {
                Some((parse_color_with_ctx(b, ctx)?, Some(p)))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn normalize_mix_weights(p1: Option<f32>, p2: Option<f32>) -> Option<(f32, f32, f32)> {
    let (v1, v2) = match (p1, p2) {
        (None, None) => (50.0, 50.0),
        (Some(a), None) => (a, 100.0 - a),
        (None, Some(b)) => (100.0 - b, b),
        (Some(a), Some(b)) => (a, b),
    };
    let sum = v1 + v2;
    if !sum.is_finite() || sum <= 0.0 || v1 < 0.0 || v2 < 0.0 {
        return None;
    }
    let alpha_mult = if sum < 100.0 { sum * 0.01 } else { 1.0 };
    Some((v1 / sum, v2 / sum, alpha_mult))
}

fn split_channels_and_alpha(inner: &str) -> Option<(Vec<&str>, Option<&str>)> {
    let comma_parts = crate::css_split::split_top_level_commas(inner);
    if comma_parts.len() > 1 {
        if comma_parts.len() == 3 {
            return Some((comma_parts, None));
        }
        if comma_parts.len() == 4 {
            return Some((comma_parts[..3].to_vec(), Some(comma_parts[3])));
        }
        return None;
    }
    let slash_parts = crate::css_split::split_top_level_slash(inner);
    let (main, alpha) = match slash_parts.as_slice() {
        [only] => (only.trim(), None),
        [l, r] => (l.trim(), Some(r.trim())),
        _ => return None,
    };
    Some((crate::css_split::split_top_level_ws(main), alpha))
}

fn parse_alpha_token(opt: Option<&str>) -> Option<f32> {
    let Some(tok) = opt else {
        return Some(1.0);
    };
    parse_channel(tok, 1.0, 1.0).map(|v| v.clamp(0.0, 1.0))
}

/// Parses either `none` (`0.0`), `<pct>%` (`pct * 0.01 * pct_100`), or `<num>` (`num * num_scale`).
fn parse_channel(tok: &str, pct_100: f32, num_scale: f32) -> Option<f32> {
    let t = tok.trim();
    if t.eq_ignore_ascii_case("none") {
        return Some(0.0);
    }
    if let Some(p) = t.strip_suffix('%') {
        return Some(p.trim().parse::<f32>().ok()? * 0.01 * pct_100).filter(|v| v.is_finite());
    }
    if t.contains('(') {
        return crate::calc_expr::parse_number_expr(t, crate::calc_expr::CalcEvalCtx::default())
            .map(|n| n * num_scale)
            .filter(|v| v.is_finite());
    }
    Some(t.parse::<f32>().ok()? * num_scale).filter(|v| v.is_finite())
}

fn parse_pct_val(tok: &str) -> Option<f32> {
    let p = tok.trim().strip_suffix('%')?;
    p.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}

fn parse_hue_deg(tok: &str) -> Option<f32> {
    let s = tok.trim();
    if s.eq_ignore_ascii_case("none") {
        return Some(0.0);
    }
    if s.contains('(') {
        return crate::calc_expr::parse_angle_deg(s).or_else(|| {
            crate::calc_expr::parse_number_expr(s, crate::calc_expr::CalcEvalCtx::default())
        });
    }
    let mut parser = Parser::new(s);
    let deg = match parser.next() {
        Ok(Token::Number { value, .. }) => *value,
        Ok(Token::Dimension { value, unit, .. }) => match unit.to_ascii_lowercase().as_str() {
            "deg" => *value,
            "rad" => value.to_degrees(),
            "grad" => *value * 0.9,
            "turn" => *value * 360.0,
            _ => return None,
        },
        _ => return None,
    };
    parser
        .is_exhausted()
        .then_some(deg)
        .filter(|v| v.is_finite())
}

use crate::css_split::{split_outer_function, split_top_level_commas, split_top_level_ws};
