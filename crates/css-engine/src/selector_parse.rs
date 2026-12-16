//! CSS selector AST representation and `cssparser 0.38` parser.

pub(super) mod deps;
pub(super) mod pseudo;

pub(crate) use deps::{collect_selector_deps, collect_selector_deps_as_ancestor, SelectorDeps};

use crate::atoms::{AtomId, AtomPool};
use crate::{DomElementState, PseudoElementKind};
use cssparser::{ParseError, Parser, Token};
use pseudo::{parse_pseudo_class, parse_pseudo_element};
use smallvec::SmallVec;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Combinator {
    Descendant,
    Child,
    NextSibling,
    SubsequentSibling,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AttrOp {
    Exists,
    Exact,
    Includes,
    DashMatch,
    Prefix,
    Suffix,
    Substring,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct AttrSelector {
    pub(crate) name: AtomId,
    pub(crate) op: AttrOp,
    pub(crate) value: String,
    pub(crate) case_insensitive: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RelativeSelector {
    pub(crate) leading: Combinator,
    pub(crate) complex: ComplexSelector,
}

/// Relative selector list for `:has(...)` paired with a structural 128-bit digest for cross-rule memoization.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct HasSelectorList {
    pub(crate) rels: Vec<RelativeSelector>,
    pub(crate) hash: u128,
}

impl HasSelectorList {
    pub(crate) fn new(rels: Vec<RelativeSelector>) -> Self {
        use std::hash::{Hash, Hasher};
        let mut h1 = std::collections::hash_map::DefaultHasher::new();
        0x9e37_79b9_7f4a_7c15_u64.hash(&mut h1);
        rels.hash(&mut h1);
        let hi = h1.finish();
        let mut h2 = std::collections::hash_map::DefaultHasher::new();
        0xc2b2_ae3d_27d4_eb4f_u64.hash(&mut h2);
        rels.hash(&mut h2);
        let lo = h2.finish();
        Self {
            rels,
            hash: (u128::from(hi) << 64) | u128::from(lo),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PseudoClass {
    State(DomElementState),
    Root,
    Host,
    Empty,
    AnyLink,
    DirRtl,
    DirLtr,
    FirstChild,
    LastChild,
    OnlyChild,
    FirstOfType,
    LastOfType,
    OnlyOfType,
    NthChild {
        a: i32,
        b: i32,
        from_end: bool,
        of: Option<SelectorList>,
    },
    NthOfType {
        a: i32,
        b: i32,
        from_end: bool,
    },
    Is(SelectorList),
    Where(SelectorList),
    Not(SelectorList),
    Has(HasSelectorList),
    NeverMatches,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct CompoundSelector {
    pub(crate) tag: Option<AtomId>,
    pub(crate) id: Option<AtomId>,
    pub(crate) classes: SmallVec<[AtomId; 2]>,
    pub(crate) attrs: SmallVec<[AttrSelector; 1]>,
    pub(crate) pseudos: SmallVec<[PseudoClass; 1]>,
    pub(crate) has_nesting_amp: bool,
}

impl CompoundSelector {
    pub(crate) fn is_empty(&self) -> bool {
        self.tag.is_none()
            && self.id.is_none()
            && self.classes.is_empty()
            && self.attrs.is_empty()
            && self.pseudos.is_empty()
            && !self.has_nesting_amp
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ComplexSelector {
    /// Ordered left-to-right; `combinators[i]` links `components[i]` and `components[i + 1]`.
    pub(crate) components: Vec<CompoundSelector>,
    pub(crate) combinators: Vec<Combinator>,
    pub(crate) pseudo_element: Option<PseudoElementKind>,
    pub(crate) pseudo_never_matches: bool,
    pub(crate) specificity: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SelectorList(pub(crate) SmallVec<[ComplexSelector; 1]>);

pub(crate) fn parse_selector_list_str(css: &str, atoms: &mut AtomPool) -> Result<SelectorList, ()> {
    let mut parser = Parser::new(css);
    parse_selector_list(&mut parser, atoms, false)
}

pub(crate) fn parse_nested_selector_list_str(
    css: &str,
    parent: &SelectorList,
    atoms: &mut AtomPool,
) -> Result<SelectorList, ()> {
    let mut parser = Parser::new(css);
    let mut list = SmallVec::new();
    loop {
        let complex = parse_relative_complex_for_nesting(&mut parser, parent, atoms)?;
        list.push(complex);
        match parser.next() {
            Ok(Token::Comma) => continue,
            Err(_) => break,
            Ok(_) => return Err(()),
        }
    }
    if list.is_empty() {
        Err(())
    } else {
        Ok(SelectorList(list))
    }
}

pub(crate) fn parse_selector_list<'i>(
    parser: &mut Parser<'i>,
    atoms: &mut AtomPool,
    forgiving: bool,
) -> Result<SelectorList, ()> {
    let mut list = SmallVec::new();
    loop {
        let mut failed = false;
        let parsed = parser.try_parse(|p| parse_complex_selector(p, atoms, false));
        match parsed {
            Ok(sel) => list.push(sel),
            Err(()) if forgiving => {
                failed = true;
            }
            Err(()) => return Err(()),
        }
        if failed {
            skip_until_comma_or_end(parser);
        }
        match parser.next() {
            Ok(Token::Comma) => continue,
            Err(_) => break,
            Ok(_) if forgiving => skip_until_comma_or_end(parser),
            Ok(_) => return Err(()),
        }
    }
    if list.is_empty() && !forgiving {
        Err(())
    } else {
        Ok(SelectorList(list))
    }
}

pub(crate) fn parse_relative_selector_list<'i>(
    parser: &mut Parser<'i>,
    atoms: &mut AtomPool,
) -> Result<Vec<RelativeSelector>, ()> {
    let mut out = Vec::new();
    loop {
        let leading = parse_optional_combinator(parser).unwrap_or(Combinator::Descendant);
        let complex = parse_complex_selector(parser, atoms, false)?;
        if complex.pseudo_element.is_some() {
            return Err(());
        }
        out.push(RelativeSelector { leading, complex });
        match parser.next() {
            Ok(Token::Comma) => continue,
            Err(_) => break,
            Ok(_) => return Err(()),
        }
    }
    if out.is_empty() {
        Err(())
    } else {
        Ok(out)
    }
}

fn parse_relative_complex_for_nesting<'i>(
    parser: &mut Parser<'i>,
    parent: &SelectorList,
    atoms: &mut AtomPool,
) -> Result<ComplexSelector, ()> {
    let leading = parse_optional_combinator(parser);
    let mut complex = parse_complex_selector(parser, atoms, true)?;
    let has_amp = complex.components.iter().any(|c| c.has_nesting_amp);
    if has_amp {
        for comp in &mut complex.components {
            if comp.has_nesting_amp {
                comp.has_nesting_amp = false;
                comp.pseudos.push(PseudoClass::Is(parent.clone()));
            }
        }
    } else {
        let mut parent_comp = CompoundSelector::default();
        parent_comp.pseudos.push(PseudoClass::Is(parent.clone()));
        complex.components.insert(0, parent_comp);
        complex
            .combinators
            .insert(0, leading.unwrap_or(Combinator::Descendant));
    }
    complex.specificity = compute_complex_specificity(&complex.components, complex.pseudo_element);
    Ok(complex)
}

fn parse_optional_combinator<'i>(parser: &mut Parser<'i>) -> Option<Combinator> {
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
        if pseudo_element.is_some() || pseudo_never_matches {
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
            Ok(Token::IDHash(id)) => comp.id = Some(atoms.intern(id)),
            Ok(Token::Delim('.')) => comp.classes.push(parse_ident_after_dot(parser, atoms)?),
            Ok(Token::SquareBracketBlock) => {
                let Ok(attr) = parser.parse_nested_block(|p| parse_attr_selector(p, atoms)) else {
                    return Err(());
                };
                comp.attrs.push(attr);
            }
            Ok(Token::Colon) => {
                if !handle_colon_token(
                    parser,
                    atoms,
                    &mut comp,
                    &mut pseudo_el,
                    &mut never_matches,
                )? {
                    return Err(());
                }
            }
            Ok(Token::Delim('&')) if allow_amp => comp.has_nesting_amp = true,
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
    pseudo_el: &mut Option<PseudoElementKind>,
    never_matches: &mut bool,
) -> Result<bool, ()> {
    let state = parser.state();
    if matches!(parser.next_including_whitespace(), Ok(Token::Colon)) {
        if pseudo_el.is_some() || *never_matches {
            return Ok(false);
        }
        let (kind, nm) = parse_pseudo_element(parser)?;
        *pseudo_el = kind;
        *never_matches |= nm;
        return Ok(true);
    }
    parser.reset(&state);
    let pc = parse_pseudo_class(parser, atoms, pseudo_el, never_matches)?;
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

pub(crate) fn compute_complex_specificity(
    components: &[CompoundSelector],
    pseudo_el: Option<PseudoElementKind>,
) -> u32 {
    let (mut id_c, mut cls_c, mut tag_c) = (0_u32, 0_u32, u32::from(pseudo_el.is_some()));
    for c in components {
        let (ci, cc, ct) = compound_specificity(c);
        id_c = id_c.saturating_add(ci);
        cls_c = cls_c.saturating_add(cc);
        tag_c = tag_c.saturating_add(ct);
    }
    pack_specificity(id_c, cls_c, tag_c)
}

fn compound_specificity(c: &CompoundSelector) -> (u32, u32, u32) {
    let mut id_c = u32::from(c.id.is_some());
    let mut cls_c = (c.classes.len() + c.attrs.len()) as u32;
    let mut tag_c = u32::from(c.tag.is_some());
    for p in &c.pseudos {
        match p {
            PseudoClass::Where(_) | PseudoClass::NeverMatches => {}
            PseudoClass::Is(list) | PseudoClass::Not(list) => {
                let best = max_list_specificity(list);
                id_c += best >> 16;
                cls_c += (best >> 8) & 0xff;
                tag_c += best & 0xff;
            }
            PseudoClass::Has(has) => {
                let best = has
                    .rels
                    .iter()
                    .map(|r| r.complex.specificity)
                    .max()
                    .unwrap_or(0);
                id_c += best >> 16;
                cls_c += (best >> 8) & 0xff;
                tag_c += best & 0xff;
            }
            PseudoClass::NthChild { of: Some(list), .. } => {
                cls_c += 1;
                let best = max_list_specificity(list);
                id_c += best >> 16;
                cls_c += (best >> 8) & 0xff;
                tag_c += best & 0xff;
            }
            _ => cls_c += 1,
        }
    }
    (id_c, cls_c, tag_c)
}

fn max_list_specificity(list: &SelectorList) -> u32 {
    list.0.iter().map(|s| s.specificity).max().unwrap_or(0)
}

#[inline]
const fn pack_specificity(id_c: u32, cls_c: u32, tag_c: u32) -> u32 {
    let i = if id_c > 255 { 255 } else { id_c };
    let c = if cls_c > 255 { 255 } else { cls_c };
    let t = if tag_c > 255 { 255 } else { tag_c };
    (i << 16) | (c << 8) | t
}

fn skip_until_comma_or_end<'i>(parser: &mut Parser<'i>) {
    loop {
        let state = parser.state();
        match parser.next() {
            Ok(Token::Comma) => {
                parser.reset(&state);
                break;
            }
            Err(_) => break,
            Ok(_) => continue,
        }
    }
}
