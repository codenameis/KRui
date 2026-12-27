//! Compound, complex, nesting, and attribute selector parsing.

use super::pseudo::{parse_pseudo_class, parse_pseudo_element};
use super::{
    compute_complex_specificity, AttrOp, AttrSelector, Combinator, ComplexSelector,
    CompoundSelector, PseudoClass, SelectorList,
};
use crate::atoms::{AtomId, AtomPool};
use crate::PseudoElementKind;
use cssparser::{ParseError, Parser, Token};

pub(super) fn parse_relative_complex_for_nesting<'i>(
    parser: &mut Parser<'i>,
    parent: &SelectorList,
    atoms: &mut AtomPool,
) -> Result<ComplexSelector, ()> {
    let leading = parse_optional_combinator(parser);
    let mut complex = parse_complex_selector(parser, atoms, true)?;
    let filtered_parent = SelectorList(
        parent
            .0
            .iter()
            .filter(|s| s.pseudo_element.is_none())
            .cloned()
            .collect(),
    );
    if filtered_parent.0.is_empty() {
        return Err(());
    }
    let has_amp = complex.components.iter().any(|c| c.has_nesting_amp);
    if has_amp {
        for comp in &mut complex.components {
            if comp.has_nesting_amp {
                comp.has_nesting_amp = false;
                comp.pseudos.push(PseudoClass::Is(filtered_parent.clone()));
            }
        }
        if let Some(comb) = leading {
            let mut parent_comp = CompoundSelector::default();
            parent_comp.pseudos.push(PseudoClass::Is(filtered_parent));
            complex.components.insert(0, parent_comp);
            complex.combinators.insert(0, comb);
        }
    } else {
        let mut parent_comp = CompoundSelector::default();
        parent_comp.pseudos.push(PseudoClass::Is(filtered_parent));
        complex.components.insert(0, parent_comp);
        complex
            .combinators
            .insert(0, leading.unwrap_or(Combinator::Descendant));
    }
    complex.specificity = compute_complex_specificity(&complex.components, complex.pseudo_element);
    Ok(complex)
}

pub(super) fn parse_optional_combinator<'i>(parser: &mut Parser<'i>) -> Option<Combinator> {
    parser
        .try_parse(|p| match p.next() {
            Ok(Token::Delim('>')) => Ok(Combinator::Child),
            Ok(Token::Delim('+')) => Ok(Combinator::NextSibling),
            Ok(Token::Delim('~')) => Ok(Combinator::SubsequentSibling),
            _ => Err(()),
        })
        .ok()
}

pub(crate) fn parse_complex_selector<'i>(
    parser: &mut Parser<'i>,
    atoms: &mut AtomPool,
    allow_amp: bool,
) -> Result<ComplexSelector, ()> {
    let mut components = Vec::new();
    let mut combinators = Vec::new();
    let mut pseudo_element = None;
    let mut pseudo_never_matches = false;

    let (first, pe, nm) = parse_compound_selector(parser, atoms, allow_amp)?;
    pseudo_element = pseudo_element.or(pe);
    pseudo_never_matches |= nm;
    components.push(first);

    while let Some(comb) = parse_next_combinator(parser)? {
        if pseudo_element.is_some() {
            return Err(());
        }
        let (next_comp, pe, nm) = parse_compound_selector(parser, atoms, allow_amp)?;
        pseudo_element = pseudo_element.or(pe);
        pseudo_never_matches |= nm;
        combinators.push(comb);
        components.push(next_comp);
    }

    let specificity = compute_complex_specificity(&components, pseudo_element);
    Ok(ComplexSelector {
        components,
        combinators,
        pseudo_element,
        pseudo_never_matches,
        specificity,
    })
}

fn parse_next_combinator<'i>(parser: &mut Parser<'i>) -> Result<Option<Combinator>, ()> {
    let mut saw_ws = false;
    loop {
        let state = parser.state();
        match parser.next_including_whitespace() {
            Ok(Token::WhiteSpace(_)) => {
                saw_ws = true;
            }
            Ok(Token::Delim('>')) => return Ok(Some(Combinator::Child)),
            Ok(Token::Delim('+')) => return Ok(Some(Combinator::NextSibling)),
            Ok(Token::Delim('~')) => return Ok(Some(Combinator::SubsequentSibling)),
            Ok(Token::Comma) | Err(_) => {
                parser.reset(&state);
                return Ok(None);
            }
            Ok(_) => {
                parser.reset(&state);
                return if saw_ws {
                    Ok(Some(Combinator::Descendant))
                } else {
                    Err(())
                };
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PrefixToken {
    None,
    Consumed,
    Peeked,
}

fn parse_compound_selector<'i>(
    parser: &mut Parser<'i>,
    atoms: &mut AtomPool,
    allow_amp: bool,
) -> Result<(CompoundSelector, Option<PseudoElementKind>, bool), ()> {
    let mut comp = CompoundSelector::default();
    let mut pseudo_el = None;
    let mut has_pseudo_el = false;
    let mut never_matches = false;

    skip_leading_whitespace(parser);
    let prefix = parse_optional_type_or_amp(parser, atoms, allow_amp, &mut comp)?;
    if prefix == PrefixToken::None {
        return Err(());
    }
    let saw_token = prefix == PrefixToken::Consumed;

    loop {
        let state = parser.state();
        match parser.next_including_whitespace() {
            Ok(Token::IDHash(id)) => {
                if has_pseudo_el {
                    return Err(());
                }
                let atom = atoms.intern(id);
                comp.id_count = comp.id_count.saturating_add(1);
                if let Some(existing) = comp.id {
                    if existing != atom {
                        never_matches = true;
                    }
                } else {
                    comp.id = Some(atom);
                }
            }
            Ok(Token::Delim('.')) => {
                if has_pseudo_el {
                    return Err(());
                }
                comp.classes.push(parse_ident_after_dot(parser, atoms)?);
            }
            Ok(Token::SquareBracketBlock) => {
                if has_pseudo_el {
                    return Err(());
                }
                let Ok(attr) = parser.parse_nested_block(|p| parse_attr_selector(p, atoms)) else {
                    return Err(());
                };
                comp.attrs.push(attr);
            }
            Ok(Token::Colon) => {
                if has_pseudo_el {
                    return Err(());
                }
                if !handle_colon_token(
                    parser,
                    atoms,
                    &mut comp,
                    (&mut pseudo_el, &mut has_pseudo_el),
                    &mut never_matches,
                )? {
                    return Err(());
                }
            }
            Ok(Token::Delim('&')) if allow_amp => {
                if has_pseudo_el {
                    return Err(());
                }
                comp.has_nesting_amp = true;
            }
            Ok(Token::WhiteSpace(_) | Token::Delim('>' | '+' | '~') | Token::Comma) | Err(_) => {
                parser.reset(&state);
                break;
            }
            Ok(_) => {
                parser.reset(&state);
                break;
            }
        }
    }
    if !saw_token && comp.is_empty() && pseudo_el.is_none() && !never_matches {
        return Err(());
    }
    Ok((comp, pseudo_el, never_matches))
}

fn skip_leading_whitespace<'i>(parser: &mut Parser<'i>) {
    loop {
        let state = parser.state();
        match parser.next_including_whitespace() {
            Ok(Token::WhiteSpace(_)) => continue,
            _ => {
                parser.reset(&state);
                break;
            }
        }
    }
}

fn parse_optional_type_or_amp<'i>(
    parser: &mut Parser<'i>,
    atoms: &mut AtomPool,
    allow_amp: bool,
    comp: &mut CompoundSelector,
) -> Result<PrefixToken, ()> {
    let state = parser.state();
    match parser.next_including_whitespace() {
        Ok(Token::Ident(tag)) => {
            comp.tag = Some(atoms.intern_ascii_lower(tag));
            Ok(PrefixToken::Consumed)
        }
        Ok(Token::Delim('*')) => Ok(PrefixToken::Consumed),
        Ok(Token::Delim('&')) if allow_amp => {
            comp.has_nesting_amp = true;
            Ok(PrefixToken::Consumed)
        }
        Ok(Token::IDHash(_) | Token::Delim('.') | Token::SquareBracketBlock | Token::Colon) => {
            parser.reset(&state);
            Ok(PrefixToken::Peeked)
        }
        _ => {
            parser.reset(&state);
            Ok(PrefixToken::None)
        }
    }
}

fn parse_ident_after_dot<'i>(parser: &mut Parser<'i>, atoms: &mut AtomPool) -> Result<AtomId, ()> {
    match parser.next_including_whitespace() {
        Ok(Token::Ident(cls)) => Ok(atoms.intern(cls)),
        _ => Err(()),
    }
}

fn handle_colon_token<'i>(
    parser: &mut Parser<'i>,
    atoms: &mut AtomPool,
    comp: &mut CompoundSelector,
    (pseudo_el, has_pseudo_el): (&mut Option<PseudoElementKind>, &mut bool),
    never_matches: &mut bool,
) -> Result<bool, ()> {
    let state = parser.state();
    if matches!(parser.next_including_whitespace(), Ok(Token::Colon)) {
        if *has_pseudo_el {
            return Ok(false);
        }
        let (kind, nm) = parse_pseudo_element(parser)?;
        *has_pseudo_el = true;
        *pseudo_el = kind;
        *never_matches |= nm;
        return Ok(true);
    }
    parser.reset(&state);
    let pc = parse_pseudo_class(parser, atoms, (pseudo_el, has_pseudo_el), never_matches)?;
    if let Some(p) = pc {
        comp.pseudos.push(p);
    }
    Ok(true)
}

fn parse_attr_selector<'i>(
    parser: &mut Parser<'i>,
    atoms: &mut AtomPool,
) -> Result<AttrSelector, ParseError<()>> {
    let name_str = parser.expect_ident()?.clone();
    let name = atoms.intern_ascii_lower(&name_str);
    if parser.is_exhausted() {
        return Ok(AttrSelector {
            name,
            op: AttrOp::Exists,
            value: String::new(),
            case_insensitive: false,
        });
    }
    let op = match parser.next()? {
        Token::Delim('=') => AttrOp::Exact,
        Token::IncludeMatch => AttrOp::Includes,
        Token::DashMatch => AttrOp::DashMatch,
        Token::PrefixMatch => AttrOp::Prefix,
        Token::SuffixMatch => AttrOp::Suffix,
        Token::SubstringMatch => AttrOp::Substring,
        _tok => return Err(ParseError::unexpected_token()),
    };
    let value = match parser.next()? {
        Token::Ident(v) | Token::QuotedString(v) => v.to_string(),
        _tok => return Err(ParseError::unexpected_token()),
    };
    let mut case_insensitive = false;
    if !parser.is_exhausted() {
        let flag = parser.expect_ident()?;
        if flag.eq_ignore_ascii_case("i") {
            case_insensitive = true;
        } else if !flag.eq_ignore_ascii_case("s") {
            return Err(ParseError::custom(()));
        }
    }
    parser.expect_exhausted()?;
    Ok(AttrSelector {
        name,
        op,
        value,
        case_insensitive,
    })
}
