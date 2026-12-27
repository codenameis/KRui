//! At-rule parsers (`@layer`, `@media`, `@supports`, `@container`, `@scope`, `@property`,
//! `@keyframes`, `@font-face`) shared by stylesheet and nested rule bodies.

use super::decls::parse_raw_decl;
use crate::atoms::AtomPool;
use crate::media_query::{eval_supports_condition, ContainerQuery, MediaQueryList};
use crate::rule_index::{
    PropertyDef, RawDeclaration, RawFontFaceRule, RawKeyframeStop, RawKeyframesRule,
};
use crate::selector_match::ScopeFrame;
use crate::selector_parse::parse_selector_list_str;
use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser,
};

/// Parsed prelude kind for CSS at-rules inside `sheet_parse`.
pub(super) enum AtPrelude {
    Layer(String),
    Media(String),
    Supports(bool),
    Container(String),
    Scope(ScopeFrame),
    Property(String),
    Keyframes(String),
    FontFace,
    Ignore,
}

/// Parses an at-rule prelude string uniformly for top-level and nested rule contexts.
pub(super) fn parse_at_prelude(
    name: &str,
    raw: &str,
    atoms: &mut AtomPool,
    supports_fn: &mut dyn FnMut(&str, &str, &mut AtomPool) -> bool,
) -> AtPrelude {
    let trimmed = raw.trim();
    if name.eq_ignore_ascii_case("layer") {
        AtPrelude::Layer(trimmed.to_owned())
    } else if name.eq_ignore_ascii_case("media") {
        AtPrelude::Media(trimmed.to_owned())
    } else if name.eq_ignore_ascii_case("supports") {
        let ok = eval_supports_condition(trimmed, atoms, supports_fn);
        AtPrelude::Supports(ok)
    } else if name.eq_ignore_ascii_case("container") {
        AtPrelude::Container(trimmed.to_owned())
    } else if name.eq_ignore_ascii_case("scope") {
        parse_scope_prelude(trimmed, atoms)
            .map(AtPrelude::Scope)
            .unwrap_or(AtPrelude::Ignore)
    } else if name.eq_ignore_ascii_case("property") {
        if trimmed.starts_with("--") {
            AtPrelude::Property(trimmed.to_owned())
        } else {
            AtPrelude::Ignore
        }
    } else if name.eq_ignore_ascii_case("keyframes")
        || name.eq_ignore_ascii_case("-webkit-keyframes")
    {
        let kf_name = trimmed.trim_matches(|c| c == '"' || c == '\'').to_owned();
        if kf_name.is_empty() {
            AtPrelude::Ignore
        } else {
            AtPrelude::Keyframes(kf_name)
        }
    } else if name.eq_ignore_ascii_case("font-face") {
        AtPrelude::FontFace
    } else {
        AtPrelude::Ignore
    }
}

/// Expands nested media/container conditions into concrete query objects.
pub(super) fn resolve_media(raw: &str) -> MediaQueryList {
    MediaQueryList::parse(raw)
}

pub(super) fn resolve_container(raw: &str, atoms: &mut AtomPool) -> Option<ContainerQuery> {
    ContainerQuery::parse(raw, atoms).ok()
}

fn parse_scope_prelude(raw: &str, atoms: &mut AtomPool) -> Result<ScopeFrame, ()> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(ScopeFrame {
            start: None,
            limit: None,
        });
    }
    let mut parser = Parser::new(s);
    let start = if matches!(parser.next(), Ok(cssparser::Token::ParenthesisBlock)) {
        let inner = parser
            .parse_nested_block(|p| {
                let st = p.position();
                while p.next_including_whitespace_and_comments().is_ok() {}
                Ok::<_, ParseError<()>>(p.slice_from(st).trim().to_owned())
            })
            .map_err(|_| ())?;
        Some(parse_selector_list_str(&inner, atoms)?)
    } else {
        parser = Parser::new(s);
        None
    };
    let limit = if !parser.is_exhausted() {
        if parser.expect_ident_matching("to").is_err() {
            return Err(());
        }
        parser.expect_parenthesis_block().map_err(|_| ())?;
        let lim_s = parser
            .parse_nested_block(|p| {
                let st = p.position();
                while p.next_including_whitespace_and_comments().is_ok() {}
                Ok::<_, ParseError<()>>(p.slice_from(st).trim().to_owned())
            })
            .map_err(|_| ())?;
        Some(parse_selector_list_str(&lim_s, atoms)?)
    } else {
        None
    };
    if !parser.is_exhausted() {
        return Err(());
    }
    Ok(ScopeFrame { start, limit })
}

/// Parses `@property --name { syntax: ...; inherits: ...; initial-value: ...; }`.
pub(super) fn parse_property_block<'i>(
    name: String,
    input: &mut Parser<'i>,
) -> Option<PropertyDef> {
    let decls = collect_descriptor_decls(input);
    let mut syntax = None;
    let mut inherits = None;
    let mut initial_value = None;
    for d in decls {
        match d.name.as_str() {
            "syntax" => {
                let raw = d.value.trim();
                let quoted = raw.len() >= 2
                    && ((raw.starts_with('"') && raw.ends_with('"'))
                        || (raw.starts_with('\'') && raw.ends_with('\'')));
                if !quoted {
                    return None;
                }
                let inner = raw[1..raw.len() - 1].trim();
                if inner.is_empty() {
                    return None;
                }
                syntax = Some(inner.to_owned());
            }
            "inherits" => {
                if d.value.eq_ignore_ascii_case("true") {
                    inherits = Some(true);
                } else if d.value.eq_ignore_ascii_case("false") {
                    inherits = Some(false);
                } else {
                    return None;
                }
            }
            "initial-value" => initial_value = Some(d.value),
            _ => {}
        }
    }
    let syn = syntax?;
    let inh = inherits?;
    if syn != "*" {
        let iv = initial_value.as_deref()?;
        if !crate::custom_props::validate_registered_syntax(&syn, iv) {
            return None;
        }
    }
    Some(PropertyDef {
        name,
        syntax: syn,
        inherits: inh,
        initial_value,
        media: Vec::new(),
    })
}

/// Parses `@font-face { ... }`.
pub(super) fn parse_font_face_block<'i>(input: &mut Parser<'i>) -> Option<RawFontFaceRule> {
    let decls = collect_descriptor_decls(input);
    let mut out = RawFontFaceRule::default();
    for d in decls {
        match d.name.as_str() {
            "font-family" => out.family = unquote_descriptor(&d.value),
            "src" => out.src = d.value,
            "font-weight" => out.weight = d.value,
            "font-style" => out.style = d.value,
            "unicode-range" => out.unicode_range = d.value,
            "ascent-override" => out.ascent_override = d.value,
            "descent-override" => out.descent_override = d.value,
            "line-gap-override" => out.line_gap_override = d.value,
            _ => {}
        }
    }
    (!out.family.is_empty()).then_some(out)
}

/// Parses `@keyframes <name> { from { ... } 50% { ... } to { ... } }`.
pub(super) fn parse_keyframes_block<'i>(
    name: String,
    input: &mut Parser<'i>,
) -> Option<RawKeyframesRule> {
    struct KfParser;
    impl<'i> QualifiedRuleParser<'i> for KfParser {
        type Prelude = Vec<f32>;
        type QualifiedRule = Vec<RawKeyframeStop>;
        type Error = ();

        fn parse_prelude(
            &mut self,
            input: &mut Parser<'i>,
        ) -> Result<Self::Prelude, ParseError<()>> {
            let start = input.position();
            while input.next().is_ok() {}
            let offsets = parse_keyframe_offsets(input.slice_from(start));
            if offsets.is_empty() {
                Err(ParseError::unexpected_token())
            } else {
                Ok(offsets)
            }
        }

        fn parse_block(
            &mut self,
            prelude: Self::Prelude,
            _start: &ParserState,
            input: &mut Parser<'i>,
        ) -> Result<Self::QualifiedRule, ParseError<()>> {
            let decls = collect_descriptor_decls(input);
            let easing_raw = decls
                .iter()
                .rfind(|d| d.name == "animation-timing-function")
                .map(|d| d.value.clone());
            Ok(prelude
                .into_iter()
                .map(|offset| RawKeyframeStop {
                    offset,
                    easing_raw: easing_raw.clone(),
                    decls: decls.clone(),
                })
                .collect())
        }
    }
    impl<'i> AtRuleParser<'i> for KfParser {
        type Prelude = ();
        type AtRule = Vec<RawKeyframeStop>;
        type Error = ();
    }

    let mut parser = KfParser;
    let mut stops = Vec::new();
    for mut list in cssparser::StyleSheetParser::new(input, &mut parser).flatten() {
        stops.append(&mut list);
    }
    stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    let merged = merge_equal_keyframe_stops(stops);
    Some(RawKeyframesRule {
        name,
        stops: merged,
        media: Vec::new(),
    })
}

fn merge_equal_keyframe_stops(stops: Vec<RawKeyframeStop>) -> Vec<RawKeyframeStop> {
    let mut merged: Vec<RawKeyframeStop> = Vec::with_capacity(stops.len());
    for mut stop in stops {
        if let Some(prev) = merged.last_mut() {
            if (prev.offset - stop.offset).abs() < 1e-5 {
                prev.decls.append(&mut stop.decls);
                if stop.easing_raw.is_some() {
                    prev.easing_raw = stop.easing_raw;
                }
                continue;
            }
        }
        merged.push(stop);
    }
    merged
}

fn parse_keyframe_offsets(raw: &str) -> Vec<f32> {
    let clean = crate::css_split::strip_css_comments(raw);
    let mut out = Vec::new();
    for part in clean.split(',') {
        let p = part.trim();
        if p.eq_ignore_ascii_case("from") {
            out.push(0.0);
        } else if p.eq_ignore_ascii_case("to") {
            out.push(1.0);
        } else if let Some(num_s) = p.strip_suffix('%') {
            if let Ok(pct) = num_s.trim().parse::<f32>() {
                if pct.is_finite() && (0.0..=100.0).contains(&pct) {
                    out.push(pct * 0.01);
                }
            }
        }
    }
    out
}

fn collect_descriptor_decls<'i>(input: &mut Parser<'i>) -> Vec<RawDeclaration> {
    struct DescParser;
    impl<'i> DeclarationParser<'i> for DescParser {
        type Declaration = RawDeclaration;
        type Error = ();
        fn parse_value(
            &mut self,
            name: CowRcStr<'i>,
            input: &mut Parser<'i>,
            _start: &ParserState,
        ) -> Result<Self::Declaration, ParseError<()>> {
            parse_raw_decl(&name, input)
        }
    }
    impl<'i> AtRuleParser<'i> for DescParser {
        type Prelude = ();
        type AtRule = RawDeclaration;
        type Error = ();
    }
    impl<'i> QualifiedRuleParser<'i> for DescParser {
        type Prelude = ();
        type QualifiedRule = RawDeclaration;
        type Error = ();
    }
    impl<'i> RuleBodyItemParser<'i, RawDeclaration, ()> for DescParser {
        fn parse_declarations(&self) -> bool {
            true
        }
        fn parse_qualified(&self) -> bool {
            false
        }
    }

    let mut parser = DescParser;
    let mut out = Vec::new();
    for d in RuleBodyParser::new(input, &mut parser).flatten() {
        if !d.important {
            out.push(d);
        }
    }
    out
}

fn unquote_descriptor(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        t[1..t.len() - 1].to_owned()
    } else {
        t.to_owned()
    }
}
