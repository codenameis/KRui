//! Declaration block parsing, `@supports` property probes, and viewport-unit detection.

use crate::atoms::AtomPool;
use crate::calc_expr::CalcEvalCtx;
use crate::color_parse::ColorCtx;
use crate::computed_style::ComputedNodeStyle;
use crate::prop_layout::apply_layout_prop;
use crate::prop_paint::apply_paint_prop;
use crate::prop_text::apply_text_prop;
use crate::rule_index::{RawDeclaration, SheetFlags};
use cssparser::{parse_important, Delimiter, ParseError, Parser, Token};

/// Captures a single declaration inside a CSS rule or inline style attribute.
pub(super) fn parse_raw_decl<'i>(
    name: &str,
    input: &mut Parser<'i>,
) -> Result<RawDeclaration, ParseError<()>> {
    let is_custom = name.starts_with("--");
    if !is_custom {
        input.skip_whitespace();
    }
    let start_pos = input.position();
    let mut end_pos = start_pos;
    let mut important = false;

    loop {
        let before = input.state();
        if input.try_parse(parse_important).is_ok() && input.is_exhausted() {
            important = true;
            break;
        }
        input.reset(&before);
        let Ok(tok) = input.next() else {
            if is_custom && !important && end_pos == start_pos {
                end_pos = input.position();
            }
            break;
        };
        if !is_custom && matches!(tok, Token::CurlyBracketBlock) {
            return Err(ParseError::unexpected_token());
        }
        let is_block = matches!(
            tok,
            Token::Function(_)
                | Token::ParenthesisBlock
                | Token::SquareBracketBlock
                | Token::CurlyBracketBlock
        );
        if is_block {
            let _ = input.parse_nested_block(|nested| {
                while nested.next().is_ok() {}
                Ok::<_, ParseError<()>>(())
            });
        }
        end_pos = input.position();
    }

    let raw_slice = input.slice(start_pos..end_pos);
    let trimmed = raw_slice.trim();
    let value = if is_custom && trimmed.is_empty() && !raw_slice.is_empty() {
        " ".to_string()
    } else {
        trimmed.to_string()
    };
    if !is_custom && value.is_empty() {
        return Err(ParseError::unexpected_token());
    }

    Ok(RawDeclaration {
        name: if is_custom {
            name.to_owned()
        } else {
            name.to_ascii_lowercase()
        },
        value,
        important,
    })
}

/// Parses inline `style="..."` declarations (`cssparser::RuleBodyParser`).
pub(crate) fn parse_inline_style(css: &str) -> Vec<RawDeclaration> {
    if css.trim().is_empty() {
        return Vec::new();
    }
    let mut parser = Parser::new(css);
    let mut decls = Vec::new();

    loop {
        parser.skip_whitespace();
        if parser.is_exhausted() {
            break;
        }
        let parsed = parser.parse_until_after(Delimiter::Semicolon, |p| {
            let ident = p.expect_ident().map_err(ParseError::<()>::from)?.clone();
            p.expect_colon().map_err(ParseError::<()>::from)?;
            parse_raw_decl(&ident, p)
        });
        if let Ok(d) = parsed {
            decls.push(d);
        }
    }
    decls
}

/// Evaluates whether `(prop: value)` in `@supports (...)` is supported by `krui-css-engine`.
pub(crate) fn supports_property_value(prop: &str, val: &str, atoms: &mut AtomPool) -> bool {
    let p = prop.trim();
    let v = val.trim();
    if p.is_empty() || v.is_empty() {
        return false;
    }
    if p.starts_with("--") {
        return true;
    }
    let pl = p.to_ascii_lowercase();
    let vl = v.to_ascii_lowercase();
    if pl.starts_with("-moz-") || (pl.starts_with("-webkit-") && pl != "-webkit-line-clamp") {
        return false;
    }
    if matches!(
        pl.as_str(),
        "margin-trim" | "ruby-position" | "masonry-auto-flow" | "timeline-scope"
    ) {
        return false;
    }
    if vl.contains("-apple-pay-button") {
        return false;
    }
    if matches!(pl.as_str(), "color" | "background-color" | "border-color") && vl.contains("from ")
    {
        return false;
    }
    if matches!(pl.as_str(), "grid-template-rows" | "grid-template-columns")
        && vl.contains("subgrid")
    {
        return false;
    }
    if matches!(
        vl.as_str(),
        "inherit" | "initial" | "unset" | "revert" | "revert-layer"
    ) || vl.contains("var(")
    {
        return is_known_css_property(&pl);
    }
    let mut scratch = ComputedNodeStyle::default();
    let calc_ctx = CalcEvalCtx::default();
    let color_ctx = ColorCtx::default();
    apply_text_prop(&pl, v, 16.0, calc_ctx, color_ctx, &mut scratch)
        || apply_paint_prop(&pl, v, calc_ctx, color_ctx, &mut scratch)
        || apply_layout_prop(&pl, v, calc_ctx, atoms, &mut scratch)
}

pub(super) fn is_tolerated_hint_prop(name: &str) -> bool {
    matches!(
        name,
        "will-change"
            | "touch-action"
            | "scroll-behavior"
            | "scrollbar-color"
            | "caret-color"
            | "resize"
            | "vertical-align"
            | "list-style"
            | "list-style-type"
            | "border-collapse"
            | "text-indent"
            | "-webkit-appearance"
            | "-webkit-text-size-adjust"
            | "-webkit-tap-highlight-color"
            | "-webkit-user-select"
    )
}

pub(super) fn validate_author_decl(name: &str, val: &str, atoms: &mut AtomPool) -> bool {
    if name.starts_with("--") || is_tolerated_hint_prop(name) {
        return true;
    }
    if val.to_ascii_lowercase().contains("attr(") && name == "content" {
        return true;
    }
    supports_property_value(name, val, atoms)
}

const KNOWN_CSS_PROPS: &[&str] = &[
    "all",
    "display",
    "position",
    "box-sizing",
    "overflow",
    "overflow-x",
    "overflow-y",
    "z-index",
    "aspect-ratio",
    "width",
    "height",
    "min-width",
    "min-height",
    "max-width",
    "max-height",
    "inline-size",
    "block-size",
    "min-inline-size",
    "min-block-size",
    "max-inline-size",
    "max-block-size",
    "top",
    "right",
    "bottom",
    "left",
    "inset",
    "inset-inline",
    "inset-inline-start",
    "inset-inline-end",
    "inset-block",
    "inset-block-start",
    "inset-block-end",
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "margin-inline",
    "margin-inline-start",
    "margin-inline-end",
    "margin-block",
    "margin-block-start",
    "margin-block-end",
    "padding",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "padding-inline",
    "padding-inline-start",
    "padding-inline-end",
    "padding-block",
    "padding-block-start",
    "padding-block-end",
    "flex",
    "flex-direction",
    "flex-wrap",
    "flex-flow",
    "flex-grow",
    "flex-shrink",
    "flex-basis",
    "justify-content",
    "align-items",
    "align-self",
    "align-content",
    "justify-items",
    "justify-self",
    "place-items",
    "place-content",
    "place-self",
    "order",
    "gap",
    "row-gap",
    "column-gap",
    "grid",
    "grid-template",
    "grid-template-columns",
    "grid-template-rows",
    "grid-auto-flow",
    "grid-auto-columns",
    "grid-auto-rows",
    "grid-column",
    "grid-column-start",
    "grid-column-end",
    "grid-row",
    "grid-row-start",
    "grid-row-end",
    "grid-area",
    "color",
    "color-scheme",
    "opacity",
    "visibility",
    "pointer-events",
    "user-select",
    "cursor",
    "accent-color",
    "scrollbar-width",
    "object-fit",
    "background",
    "background-color",
    "background-image",
    "background-size",
    "background-position",
    "background-repeat",
    "background-clip",
    "border",
    "border-width",
    "border-style",
    "border-color",
    "border-top",
    "border-right",
    "border-bottom",
    "border-left",
    "border-top-width",
    "border-right-width",
    "border-bottom-width",
    "border-left-width",
    "border-top-style",
    "border-right-style",
    "border-bottom-style",
    "border-left-style",
    "border-top-color",
    "border-right-color",
    "border-bottom-color",
    "border-left-color",
    "border-inline",
    "border-block",
    "border-radius",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-bottom-right-radius",
    "border-bottom-left-radius",
    "border-start-start-radius",
    "border-start-end-radius",
    "border-end-start-radius",
    "border-end-end-radius",
    "outline",
    "outline-width",
    "outline-style",
    "outline-color",
    "outline-offset",
    "box-shadow",
    "filter",
    "backdrop-filter",
    "transform",
    "transform-origin",
    "translate",
    "rotate",
    "scale",
    "clip-path",
    "mix-blend-mode",
    "isolation",
    "transition",
    "transition-property",
    "transition-duration",
    "transition-timing-function",
    "transition-delay",
    "animation",
    "animation-name",
    "animation-duration",
    "animation-timing-function",
    "animation-delay",
    "animation-iteration-count",
    "animation-direction",
    "animation-fill-mode",
    "animation-play-state",
    "font",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "font-variation-settings",
    "line-height",
    "letter-spacing",
    "text-align",
    "direction",
    "text-decoration",
    "text-decoration-line",
    "text-decoration-color",
    "text-transform",
    "white-space",
    "word-break",
    "overflow-wrap",
    "word-wrap",
    "text-overflow",
    "line-clamp",
    "-webkit-line-clamp",
    "text-box",
    "text-box-trim",
    "text-box-edge",
    "content",
    "fill",
    "stroke",
    "stroke-width",
    "container",
    "container-type",
    "container-name",
    "content-visibility",
    "contain-intrinsic-size",
    "tab-size",
];

fn is_known_css_property(name: &str) -> bool {
    KNOWN_CSS_PROPS.contains(&name)
}

fn scan_value_unit_flags(raw: &str) -> (bool, bool, bool) {
    let bytes = raw.as_bytes();
    let (mut has_w, mut has_h, mut has_cq) = (false, false, false);
    for (i, b) in bytes.iter().enumerate() {
        if i == 0 || !bytes[i - 1].is_ascii_digit() || !b.is_ascii_alphabetic() {
            continue;
        }
        let tail = &bytes[i..];
        let unit_len = tail.iter().take_while(|c| c.is_ascii_alphabetic()).count();
        if !(2..=5).contains(&unit_len) {
            continue;
        }
        if bytes
            .get(i + unit_len)
            .is_some_and(u8::is_ascii_alphanumeric)
        {
            continue;
        }
        match tail[..unit_len].to_ascii_lowercase().as_slice() {
            b"vw" | b"dvw" | b"svw" | b"lvw" | b"vi" => has_w = true,
            b"vh" | b"dvh" | b"svh" | b"lvh" | b"vb" => has_h = true,
            b"vmin" | b"vmax" => {
                has_w = true;
                has_h = true;
            }
            b"cqw" | b"cqi" | b"cqh" | b"cqb" | b"cqmin" | b"cqmax" => has_cq = true,
            _ => {}
        }
        if has_w && has_h && has_cq {
            break;
        }
    }
    (has_w, has_h, has_cq)
}

/// Inspects a declaration list to update stylesheet metadata (`has_size_containers`, `uses_viewport_units`).
pub(crate) fn scan_block_metadata(decls: &[RawDeclaration], flags: &mut SheetFlags) {
    for d in decls {
        let (has_w, has_h, has_cq) = scan_value_unit_flags(&d.value);
        if has_w {
            flags.set_viewport_w();
        }
        if has_h {
            flags.set_viewport_h();
        }
        if has_cq {
            flags.set_container_units();
        }
        if !flags.has_size_containers()
            && (d.name == "container-type" || d.name == "container")
            && (d.value.contains("inline-size") || d.value.contains("size"))
        {
            flags.set_size_containers();
        }
    }
}
