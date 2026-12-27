//! CSS `@property` typed syntax canonicalization and value validation.

use crate::calc_expr::{
    parse_angle_deg, parse_dim_value, parse_duration_ms, parse_length_px, parse_number_expr,
    CalcEvalCtx, CssDimValue,
};
use crate::color_parse::{parse_color_with_ctx, ColorCtx};

pub(super) fn canonicalize_registered_value(syntax: &str, value: &str) -> String {
    let syn = syntax.trim();
    if syn == "*" {
        return value.to_owned();
    }
    let mut accepts_length = false;
    let mut accepts_number = false;
    for branch in syn.split('|') {
        let token = branch.trim().trim_end_matches(['+', '#']);
        match token {
            "*" => return value.to_owned(),
            "<length>" | "<length-percentage>" => accepts_length = true,
            "<number>" | "<integer>" => accepts_number = true,
            _ => {}
        }
    }
    if accepts_length && !accepts_number {
        if let Ok(num) = value.trim().parse::<f32>() {
            if num == 0.0 {
                return "0px".to_owned();
            }
        }
    }
    value.to_owned()
}

pub(crate) fn validate_registered_syntax(syntax: &str, value: &str) -> bool {
    let syn = syntax.trim();
    if syn == "*" {
        return !value.is_empty();
    }
    for branch in syn.split('|') {
        let b = branch.trim();
        let matched = if let Some(base) = b.strip_suffix('+') {
            let items = crate::css_split::split_top_level_ws(value);
            !items.is_empty()
                && items
                    .iter()
                    .all(|it| validate_single_syntax_token(base.trim(), it))
        } else if let Some(base) = b.strip_suffix('#') {
            let items = crate::css_split::split_top_level_commas(value);
            !items.is_empty()
                && items
                    .iter()
                    .all(|it| !it.is_empty() && validate_single_syntax_token(base.trim(), it))
        } else {
            validate_single_syntax_token(b, value)
        };
        if matched {
            return true;
        }
    }
    false
}

fn validate_single_syntax_token(token: &str, value: &str) -> bool {
    match token {
        "*" => !value.is_empty(),
        "<color>" => parse_color_with_ctx(value, ColorCtx::default()).is_some(),
        "<length>" => parse_length_px(value, CalcEvalCtx::default()).is_some(),
        "<length-percentage>" => parse_dim_value(value, CalcEvalCtx::default())
            .is_some_and(|d| !matches!(d, CssDimValue::Auto | CssDimValue::None)),
        "<percentage>" => value
            .trim()
            .strip_suffix('%')
            .and_then(|s| s.parse::<f32>().ok())
            .is_some_and(f32::is_finite),
        "<number>" => parse_number_expr(value, CalcEvalCtx::default()).is_some(),
        "<integer>" => value.trim().parse::<i64>().is_ok(),
        "<angle>" => parse_angle_deg(value).is_some(),
        "<time>" => parse_duration_ms(value).is_some(),
        "<custom-ident>" => is_valid_custom_ident(value),
        other if other.starts_with('<') && other.ends_with('>') => false,
        literal => !literal.is_empty() && value.trim() == literal,
    }
}

fn is_valid_custom_ident(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || matches!(
            trimmed.to_ascii_lowercase().as_str(),
            "initial" | "inherit" | "unset" | "revert" | "revert-layer" | "default"
        )
    {
        return false;
    }
    let mut parser = cssparser::Parser::new(trimmed);
    matches!(parser.next(), Ok(cssparser::Token::Ident(_))) && parser.is_exhausted()
}

#[cfg(test)]
mod tests {
    use super::validate_registered_syntax;

    #[test]
    fn validates_plus_and_hash_multiplier_lists() {
        assert!(validate_registered_syntax("<length>+", "10px 20px"));
        assert!(!validate_registered_syntax("<length>+", "10px red"));
        assert!(!validate_registered_syntax("<length>+", ""));
        assert!(validate_registered_syntax(
            "<color>#",
            "rgb(1, 2, 3), rgb(4, 5, 6)"
        ));
        assert!(!validate_registered_syntax("<color>#", "rgb(1, 2, 3), "));
        assert!(!validate_registered_syntax("<color>#", ""));
    }
}
