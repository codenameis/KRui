//! Declaration block parsing, `@supports` property probes, and viewport-unit detection.

use crate::atoms::AtomPool;
use crate::calc_expr::CalcEvalCtx;
use crate::color_parse::ColorCtx;
use crate::computed_style::ComputedNodeStyle;
use crate::prop_layout::apply_layout_prop;
use crate::prop_paint::apply_paint_prop;
use crate::prop_text::{FontInheritCtx, apply_text_prop};
mod supports;

#[cfg(test)]
pub(crate) use self::supports::KNOWN_CSS_PROPS;
pub(crate) use self::supports::scan_block_metadata;
use self::supports::{has_valid_var_syntax, is_known_css_property};
use crate::rule_index::RawDeclaration;
use cssparser::{Delimiter, ParseError, Parser, Token, parse_important};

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
            drop(input.parse_nested_block(|nested| {
                while nested.next().is_ok() {}
                Ok::<_, ParseError<()>>(())
            }));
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
    if pl.starts_with("-moz-") {
        return false;
    }
    if matches!(pl.as_str(), "color" | "background-color" | "border-color")
        && supports::has_relative_color_from(v)
    {
        return false;
    }
    if matches!(pl.as_str(), "grid-template-rows" | "grid-template-columns")
        && supports::has_css_ident_token(v, "subgrid")
    {
        return false;
    }
    if matches!(
        vl.as_str(),
        "inherit" | "initial" | "unset" | "revert" | "revert-layer"
    ) {
        return is_known_css_property(&pl);
    }
    if supports::contains_css_var_function(v) {
        return is_known_css_property(&pl) && has_valid_var_syntax(v);
    }
    let mut scratch = ComputedNodeStyle::default();
    let calc_ctx = CalcEvalCtx::default();
    let color_ctx = ColorCtx::default();
    apply_text_prop(
        &pl,
        v,
        FontInheritCtx::new(16.0, 400),
        calc_ctx,
        color_ctx,
        &mut scratch,
    ) || apply_paint_prop(&pl, v, calc_ctx, color_ctx, &mut scratch)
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
            | "appearance"
            | "isolation"
            | "text-rendering"
            | "font-feature-settings"
            | "font-variation-settings"
            | "tab-size"
            | "-webkit-appearance"
            | "-webkit-text-size-adjust"
            | "-webkit-tap-highlight-color"
            | "-webkit-user-select"
            | "-webkit-font-smoothing"
            | "-moz-osx-font-smoothing"
            | "-moz-user-select"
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
