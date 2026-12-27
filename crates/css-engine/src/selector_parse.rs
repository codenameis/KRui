//! CSS selector AST representation and `cssparser 0.38` parser.

pub(super) mod deps;
pub(super) mod pseudo;

pub(crate) use deps::{collect_selector_deps, collect_selector_deps_as_ancestor, SelectorDeps};

use crate::atoms::{AtomId, AtomPool};
use crate::{DomElementState, PseudoElementKind};
use cssparser::{Parser, Token};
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
    HostFn(SelectorList),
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
    pub(crate) id_count: u8,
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

mod parse;
pub(crate) use self::parse::parse_complex_selector;
use self::parse::{parse_optional_combinator, parse_relative_complex_for_nesting};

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
    let mut id_c = u32::from(c.id_count);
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
            PseudoClass::HostFn(list) => {
                cls_c += 1;
                let best = max_list_specificity(list);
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
