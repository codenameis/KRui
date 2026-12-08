//! Stylo Servo-profile CSS property extension adapter (`accent-color`, `text-box`, `text-box-trim`,
//! `text-box-edge`). Rewrites those declarations at parse time into internal `--krui-*` custom
//! properties so Stylo cascades, inherits, expands `var()`, and tracks dependencies natively.

use krui_style::{
    parse_text_box_shorthand, Color, ContainIntrinsicAxis, ContainIntrinsicSize, ContentVisibility,
    TextBoxEdge, TextBoxTrim, DEFAULT_FONT_SIZE_PX,
};
use std::borrow::Cow;
use style::properties::ComputedValues;
use style::Atom;
use style_traits::values::ToCss;

const EXT_MAPPINGS: [(&str, &str); 12] = [
    ("accent-color", "--krui-accent-color"),
    ("text-box-trim", "--krui-text-box-trim"),
    ("text-box-edge", "--krui-text-box-edge"),
    ("text-box", "--krui-text-box"),
    ("-webkit-line-clamp", "--krui-line-clamp"),
    ("line-clamp", "--krui-line-clamp"),
    ("content-visibility", "--krui-content-visibility"),
    ("contain-intrinsic-size", "--krui-contain-intrinsic-size"),
    ("contain-intrinsic-width", "--krui-contain-intrinsic-width"),
    (
        "contain-intrinsic-height",
        "--krui-contain-intrinsic-height",
    ),
    (
        "contain-intrinsic-inline-size",
        "--krui-contain-intrinsic-width",
    ),
    (
        "contain-intrinsic-block-size",
        "--krui-contain-intrinsic-height",
    ),
];

fn is_ident_or_selector_prefix(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'#')
}

fn find_kw_colon_end(bytes: &[u8], pos: usize, kw: &[u8]) -> Option<usize> {
    if pos + kw.len() >= bytes.len() {
        return None;
    }
    if pos > 0 && is_ident_or_selector_prefix(bytes[pos - 1]) {
        return None;
    }
    if !bytes[pos..pos + kw.len()].eq_ignore_ascii_case(kw) {
        return None;
    }
    let mut k = pos + kw.len();
    while k < bytes.len() && bytes[k].is_ascii_whitespace() {
        k += 1;
    }
    (k < bytes.len() && bytes[k] == b':').then_some(pos + kw.len())
}

/// Rewrites `accent-color` and `text-box*` declarations into `--krui-*` custom properties,
/// and lowers container-query length units (`cqw`/`cqh`/`cqi`/`cqb`) for Stylo Servo mode.
pub(crate) fn rewrite_servo_extensions(css: &str) -> Cow<'_, str> {
    let bytes = css.as_bytes();
    let mut i = 0_usize;
    let mut out: Option<String> = None;
    let mut copied_until = 0_usize;

    while i < bytes.len() {
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                } else if bytes[i] == quote {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        let matched = EXT_MAPPINGS
            .iter()
            .find_map(|&(kw, rep)| find_kw_colon_end(bytes, i, kw.as_bytes()).map(|e| (e, rep)));
        if let Some((end, rep)) = matched {
            let buf = out.get_or_insert_with(|| String::with_capacity(css.len() + 32));
            buf.push_str(&css[copied_until..i]);
            buf.push_str(rep);
            copied_until = end;
            i = end;
        } else {
            i += 1;
        }
    }
    let stage1: Cow<'_, str> = match out {
        Some(mut buf) => {
            buf.push_str(&css[copied_until..]);
            Cow::Owned(buf)
        }
        None => Cow::Borrowed(css),
    };
    match stage1 {
        Cow::Borrowed(s) => crate::container_queries::rewrite_cq_units(s),
        Cow::Owned(s) => match crate::container_queries::rewrite_cq_units(&s) {
            Cow::Borrowed(_) => Cow::Owned(s),
            Cow::Owned(rewritten) => Cow::Owned(rewritten),
        },
    }
}

fn read_custom_prop(cv: &ComputedValues, name: &str) -> Option<String> {
    cv.custom_properties()
        .get_for_cssom(&Atom::from(name))
        .map(|v| v.to_css_string())
}

/// Extracts `accent-color` (`Some(None)` = explicit `auto`, `Some(Some(c))` = explicit color, `None` = unset).
pub(crate) fn extract_accent_color(cv: &ComputedValues, current: Color) -> Option<Option<Color>> {
    let raw = read_custom_prop(cv, "krui-accent-color")?;
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("auto") {
        Some(None)
    } else if trimmed.eq_ignore_ascii_case("currentcolor") {
        Some(Some(current))
    } else {
        Color::parse_css(trimmed).map(Some)
    }
}

/// Extracts `text-box`, `text-box-trim`, and `text-box-edge` from Stylo custom properties.
pub(crate) fn extract_text_box(cv: &ComputedValues) -> (TextBoxTrim, TextBoxEdge) {
    let mut trim = TextBoxTrim::None;
    let mut edge = TextBoxEdge::AUTO;
    if let Some(raw_edge) = read_custom_prop(cv, "krui-text-box-edge") {
        if let Some(parsed) = TextBoxEdge::parse_css(&raw_edge) {
            edge = parsed;
        }
    }
    if let Some(raw_trim) = read_custom_prop(cv, "krui-text-box-trim") {
        if let Some(parsed) = TextBoxTrim::parse_css(&raw_trim) {
            trim = parsed;
        }
    }
    if let Some(raw_shorthand) = read_custom_prop(cv, "krui-text-box") {
        if let Some((t, e)) = parse_text_box_shorthand(&raw_shorthand) {
            trim = t;
            edge = e;
        }
    }
    (trim, edge)
}

/// Extracts `line-clamp` / `-webkit-line-clamp` positive integer line count (`None` = `none`).
pub(crate) fn extract_line_clamp(cv: &ComputedValues) -> Option<u16> {
    let raw = read_custom_prop(cv, "krui-line-clamp")?;
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        return None;
    }
    trimmed.parse::<u16>().ok().filter(|&n| n >= 1)
}

/// Returns `true` if `text-box*`, `line-clamp`, `content-visibility`, or `contain-intrinsic-size`
/// extension properties changed between `a` and `b`.
pub(crate) fn text_box_props_differ(a: &ComputedValues, b: &ComputedValues) -> bool {
    extract_text_box(a) != extract_text_box(b)
        || extract_line_clamp(a) != extract_line_clamp(b)
        || extract_content_visibility(a) != extract_content_visibility(b)
        || extract_contain_intrinsic_size(a) != extract_contain_intrinsic_size(b)
}

/// Extracts `content-visibility` (`visible` | `auto` | `hidden`).
pub(crate) fn extract_content_visibility(cv: &ComputedValues) -> ContentVisibility {
    let Some(raw) = read_custom_prop(cv, "krui-content-visibility") else {
        return ContentVisibility::Visible;
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" => ContentVisibility::Auto,
        "hidden" => ContentVisibility::Hidden,
        _ => ContentVisibility::Visible,
    }
}

/// Extracts `contain-intrinsic-size` shorthand and `width`/`height` longhand overrides.
pub(crate) fn extract_contain_intrinsic_size(cv: &ComputedValues) -> ContainIntrinsicSize {
    let elem_fs = cv.get_font().font_size.computed_size().px().max(1.0);
    let mut size = ContainIntrinsicSize::default();
    if let Some(raw) = read_custom_prop(cv, "krui-contain-intrinsic-size") {
        let tokens: Vec<&str> = raw.split_whitespace().collect();
        if let Some((first, next_idx)) = parse_intrinsic_axis(&tokens, 0, elem_fs) {
            if next_idx < tokens.len() {
                if let Some((second, _)) = parse_intrinsic_axis(&tokens, next_idx, elem_fs) {
                    size.width = first;
                    size.height = second;
                }
            } else {
                size.width = first;
                size.height = first;
            }
        }
    }
    if let Some(raw_w) = read_custom_prop(cv, "krui-contain-intrinsic-width") {
        let tokens: Vec<&str> = raw_w.split_whitespace().collect();
        if let Some((axis, next_idx)) = parse_intrinsic_axis(&tokens, 0, elem_fs) {
            if next_idx == tokens.len() {
                size.width = axis;
            }
        }
    }
    if let Some(raw_h) = read_custom_prop(cv, "krui-contain-intrinsic-height") {
        let tokens: Vec<&str> = raw_h.split_whitespace().collect();
        if let Some((axis, next_idx)) = parse_intrinsic_axis(&tokens, 0, elem_fs) {
            if next_idx == tokens.len() {
                size.height = axis;
            }
        }
    }
    size
}

fn parse_intrinsic_axis(
    tokens: &[&str],
    idx: usize,
    elem_fs: f32,
) -> Option<(ContainIntrinsicAxis, usize)> {
    let tok = tokens.get(idx)?;
    if tok.eq_ignore_ascii_case("none") {
        return Some((ContainIntrinsicAxis::None, idx + 1));
    }
    if tok.eq_ignore_ascii_case("auto") {
        let next = tokens.get(idx + 1)?;
        if next.eq_ignore_ascii_case("none") {
            return Some((ContainIntrinsicAxis::None, idx + 2));
        }
        let px = parse_intrinsic_px(next, elem_fs)?;
        return Some((ContainIntrinsicAxis::AutoLength(px), idx + 2));
    }
    let px = parse_intrinsic_px(tok, elem_fs)?;
    Some((ContainIntrinsicAxis::Length(px), idx + 1))
}

fn parse_intrinsic_px(tok: &str, elem_fs: f32) -> Option<f32> {
    let lower = tok.trim().to_ascii_lowercase();
    let val = if let Some(n) = lower.strip_suffix("px") {
        n.parse::<f32>().ok()?
    } else if let Some(n) = lower.strip_suffix("rem") {
        n.parse::<f32>().ok()? * DEFAULT_FONT_SIZE_PX
    } else if let Some(n) = lower.strip_suffix("em") {
        n.parse::<f32>().ok()? * elem_fs
    } else if let Ok(n) = lower.parse::<f32>() {
        if n == 0.0 {
            0.0
        } else {
            return None;
        }
    } else {
        return None;
    };
    val.is_finite().then(|| val.max(0.0))
}

#[cfg(test)]
mod tests {
    use crate::{DeviceConfig, PointerKind, StyleSheetOrigin, StyloDomMutation, StyloStyleEngine};
    use krui_style::{ColorScheme, ContainIntrinsicAxis, ContainIntrinsicSize, ContentVisibility};

    #[test]
    fn content_visibility_and_intrinsic_size_do_not_inherit_to_children() {
        let mut engine = StyloStyleEngine::new(DeviceConfig {
            viewport_width: 1280.0,
            viewport_height: 800.0,
            dpr: 1.0,
            color_scheme: ColorScheme::Light,
            pointer: PointerKind::FineHover,
            unstyled: true,
        });
        engine.add_stylesheet(
            StyleSheetOrigin::Author,
            ".card { content-visibility: auto; contain-intrinsic-size: auto 72px; contain-intrinsic-inline-size: 160px; }",
        );
        let root = engine.alloc_element("div");
        let card = engine.alloc_element("div");
        let child = engine.alloc_element("div");
        engine.set_root_element(root);
        engine.apply_mutation(StyloDomMutation::AppendChild {
            parent: root,
            child: card,
        });
        engine.apply_mutation(StyloDomMutation::AppendChild {
            parent: card,
            child,
        });
        engine.apply_mutation(StyloDomMutation::SetClasses {
            node: card,
            classes: vec!["card".to_string()],
        });
        engine.restyle();
        assert!(engine.take_diagnostics().is_empty());

        let card_meta = engine.box_meta(card).expect("card meta present");
        assert_eq!(card_meta.content_visibility, ContentVisibility::Auto);
        assert_eq!(
            card_meta.contain_intrinsic_size,
            ContainIntrinsicSize {
                width: ContainIntrinsicAxis::Length(160.0),
                height: ContainIntrinsicAxis::AutoLength(72.0),
            }
        );

        let child_meta = engine.box_meta(child).expect("child meta present");
        assert_eq!(child_meta.content_visibility, ContentVisibility::Visible);
        assert_eq!(
            child_meta.contain_intrinsic_size,
            ContainIntrinsicSize::default()
        );
    }
}
