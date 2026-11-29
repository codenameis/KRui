//! CSS `box-shadow` value representation, parser, and multi-layer elevation compositing.

use crate::color::Color;

/// Elevation or inner shadow specification (`box-shadow`).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct BoxShadow {
    /// Horizontal shadow offset in logical pixels.
    pub offset_x: f32,
    /// Vertical shadow offset in logical pixels.
    pub offset_y: f32,
    /// Gaussian blur radius in logical pixels.
    pub blur_radius: f32,
    /// Shadow expansion/contraction radius in logical pixels.
    pub spread_radius: f32,
    /// Shadow RGBA color.
    pub color: Color,
    /// `true` for inner (`inset`) shadows, `false` for outer drop shadows.
    pub inset: bool,
}

impl BoxShadow {
    /// Composites multiple CSS `box-shadow` layers into a balanced single shadow primitive.
    pub fn composite_layers(layers: &[Option<Self>]) -> Option<Self> {
        let active: Vec<Self> = layers.iter().copied().flatten().collect();
        if active.is_empty() {
            return None;
        }
        if active.len() == 1 {
            return Some(active[0]);
        }
        let inset = active.iter().all(|s| s.inset);
        let subset: Vec<Self> = active
            .iter()
            .copied()
            .filter(|s| s.inset == inset)
            .collect();
        let (mut sum_a, mut ox, mut oy, mut spr, mut max_blur) =
            (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
        let (mut r_acc, mut g_acc, mut b_acc) = (0.0_f32, 0.0_f32, 0.0_f32);
        for sh in &subset {
            let w = (sh.color.a as f32 / 255.0).max(0.01);
            sum_a += sh.color.a as f32 / 255.0;
            ox += sh.offset_x * w;
            oy += sh.offset_y * w;
            spr += sh.spread_radius * w;
            max_blur = max_blur.max(sh.blur_radius);
            r_acc += sh.color.r as f32 * w;
            g_acc += sh.color.g as f32 * w;
            b_acc += sh.color.b as f32 * w;
        }
        let norm_w: f32 = subset
            .iter()
            .map(|s| (s.color.a as f32 / 255.0).max(0.01))
            .sum();
        let combined_a = ((sum_a * 0.62).clamp(0.0, 1.0) * 255.0).round() as u8;
        Some(Self {
            offset_x: ox / norm_w,
            offset_y: oy / norm_w,
            blur_radius: max_blur,
            spread_radius: spr / norm_w,
            color: Color::rgba(
                (r_acc / norm_w).round().clamp(0.0, 255.0) as u8,
                (g_acc / norm_w).round().clamp(0.0, 255.0) as u8,
                (b_acc / norm_w).round().clamp(0.0, 255.0) as u8,
                combined_a,
            ),
            inset,
        })
    }

    /// Parses a CSS `box-shadow` value (`none` or comma-separated `[inset] <ox> <oy> [<blur>] [<spread>] <color>` layers).
    pub fn parse_css(raw: &str) -> Option<Option<Self>> {
        let (primary, _) = Self::parse_css_pair(raw)?;
        Some(primary)
    }

    /// Parses up to two `box-shadow` layers cleanly (preserving key + ambient elevation shadows),
    /// compositing additional `>= 3` layers into `secondary_shadow`.
    pub fn parse_css_pair(raw: &str) -> Option<(Option<Self>, Option<Self>)> {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("none") {
            return Some((None, None));
        }
        let mut layers = Vec::new();
        for part in split_shadow_commas(trimmed) {
            let p = part.trim();
            if p.is_empty() {
                return None;
            }
            layers.push(parse_single_box_shadow(p)?);
        }
        let active: Vec<Self> = layers.into_iter().flatten().collect();
        match active.len() {
            0 => Some((None, None)),
            1 => Some((Some(active[0]), None)),
            2 => Some((Some(active[0]), Some(active[1]))),
            _ => {
                let tail: Vec<Option<Self>> = active[1..].iter().copied().map(Some).collect();
                Some((Some(active[0]), Self::composite_layers(&tail)))
            }
        }
    }
}

fn split_shadow_commas(s: &str) -> Vec<&str> {
    let (mut out, mut start, mut depth) = (Vec::new(), 0_usize, 0_usize);
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

fn parse_single_box_shadow(trimmed: &str) -> Option<Option<BoxShadow>> {
    if trimmed.eq_ignore_ascii_case("none") {
        return Some(None);
    }
    let mut inset = false;
    let mut color: Option<Color> = None;
    let mut lengths: Vec<f32> = Vec::with_capacity(4);
    let mut saw_lengths = false;
    for tok in split_shadow_tokens(trimmed) {
        if !inset && tok.eq_ignore_ascii_case("inset") {
            inset = true;
        } else if !saw_lengths && lengths.len() < 4 && parse_shadow_px(tok).is_some() {
            lengths.push(parse_shadow_px(tok)?);
        } else if color.is_none() {
            saw_lengths = !lengths.is_empty();
            color = Some(Color::parse_css(tok)?);
        } else {
            return None;
        }
    }
    if lengths.len() < 2 || lengths.get(2).is_some_and(|&b| b < 0.0) {
        return None;
    }
    Some(Some(BoxShadow {
        offset_x: lengths[0],
        offset_y: lengths[1],
        blur_radius: lengths.get(2).copied().unwrap_or(0.0),
        spread_radius: lengths.get(3).copied().unwrap_or(0.0),
        color: color?,
        inset,
    }))
}

fn parse_shadow_px(tok: &str) -> Option<f32> {
    if tok == "0" || tok == "0.0" || tok == "-0" {
        return Some(0.0);
    }
    let num = tok
        .strip_suffix("px")
        .or_else(|| tok.strip_suffix("PX"))?
        .trim()
        .parse::<f32>()
        .ok()?;
    num.is_finite().then_some(num)
}

fn split_shadow_tokens(s: &str) -> Vec<&str> {
    let (mut out, mut start, mut depth) = (Vec::new(), None, 0_usize);
    for (i, ch) in s.char_indices() {
        if ch == '(' {
            start.get_or_insert(i);
            depth += 1;
        } else if ch == ')' {
            depth = depth.saturating_sub(1);
        } else if ch.is_whitespace() && depth == 0 {
            if let Some(st) = start.take() {
                out.push(&s[st..i]);
            }
        } else {
            start.get_or_insert(i);
        }
    }
    if let Some(st) = start {
        out.push(&s[st..]);
    }
    out
}
