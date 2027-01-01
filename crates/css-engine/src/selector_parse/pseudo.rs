//! Pseudo-class and pseudo-element parsing helpers for `selector_parse`.

use super::{PseudoClass, SelectorList, parse_relative_selector_list, parse_selector_list};
use crate::atoms::AtomPool;
use crate::{DomElementState, PseudoElementKind};
use cssparser::{ParseError, Parser, Token};
use std::cell::Cell;

const MAX_SELECTOR_NESTING_DEPTH: usize = 64;

thread_local! {
    static SELECTOR_DEPTH: Cell<usize> = const { Cell::new(0) };
    static IN_HAS_DEPTH: Cell<usize> = const { Cell::new(0) };
}

struct DepthGuard(&'static std::thread::LocalKey<Cell<usize>>);
impl Drop for DepthGuard {
    fn drop(&mut self) {
        self.0.with(|c| c.set(c.get().saturating_sub(1)));
    }
}

fn enter_depth(key: &'static std::thread::LocalKey<Cell<usize>>, max: usize) -> Option<DepthGuard> {
    let cur = key.with(Cell::get);
    if cur >= max {
        return None;
    }
    key.with(|c| c.set(cur + 1));
    Some(DepthGuard(key))
}

pub(super) fn parse_pseudo_element<'i>(
    parser: &mut Parser<'i>,
) -> Result<(Option<PseudoElementKind>, bool), ()> {
    let Ok(Token::Ident(name)) = parser.next_including_whitespace() else {
        return Err(());
    };
    if name.eq_ignore_ascii_case("before") {
        Ok((Some(PseudoElementKind::Before), false))
    } else if name.eq_ignore_ascii_case("after") {
        Ok((Some(PseudoElementKind::After), false))
    } else if name.eq_ignore_ascii_case("selection") {
        Ok((Some(PseudoElementKind::Selection), false))
    } else if name.eq_ignore_ascii_case("placeholder") {
        Ok((Some(PseudoElementKind::Placeholder), false))
    } else if name.eq_ignore_ascii_case("backdrop") {
        Ok((Some(PseudoElementKind::Backdrop), false))
    } else if name.eq_ignore_ascii_case("file-selector-button") {
        Ok((None, true))
    } else {
        Err(())
    }
}

pub(super) fn parse_pseudo_class<'i>(
    parser: &mut Parser<'i>,
    atoms: &mut AtomPool,
    (pseudo_el, has_pseudo_el): (&mut Option<PseudoElementKind>, &mut bool),
    never_matches: &mut bool,
) -> Result<Option<PseudoClass>, ()> {
    let Ok(tok) = parser.next_including_whitespace() else {
        return Err(());
    };
    let tok = tok.clone();
    match tok {
        Token::Ident(name) => {
            if let Some(legacy_el) = legacy_single_colon_pseudo_el(&name) {
                if *has_pseudo_el {
                    return Err(());
                }
                *has_pseudo_el = true;
                *pseudo_el = Some(legacy_el);
                return Ok(None);
            }
            parse_ident_pseudo_class(&name, never_matches)
        }
        Token::Function(name) => parse_fn_pseudo_class(&name, parser, atoms),
        _ => Err(()),
    }
}

fn legacy_single_colon_pseudo_el(name: &str) -> Option<PseudoElementKind> {
    if name.eq_ignore_ascii_case("before") {
        Some(PseudoElementKind::Before)
    } else if name.eq_ignore_ascii_case("after") {
        Some(PseudoElementKind::After)
    } else {
        None
    }
}

fn parse_ident_pseudo_class(
    name: &str,
    never_matches: &mut bool,
) -> Result<Option<PseudoClass>, ()> {
    if let Some(st) = match_state_pseudo(name) {
        return Ok(Some(PseudoClass::State(st)));
    }
    let pc = match name.to_ascii_lowercase().as_str() {
        "root" => PseudoClass::Root,
        "host" => PseudoClass::Host,
        "empty" => PseudoClass::Empty,
        "link" | "any-link" => PseudoClass::AnyLink,
        "visited" => {
            *never_matches = true;
            PseudoClass::NeverMatches
        }
        "first-child" => PseudoClass::FirstChild,
        "last-child" => PseudoClass::LastChild,
        "only-child" => PseudoClass::OnlyChild,
        "first-of-type" => PseudoClass::FirstOfType,
        "last-of-type" => PseudoClass::LastOfType,
        "only-of-type" => PseudoClass::OnlyOfType,
        n if n.starts_with("-moz-") || n.starts_with("-webkit-") => {
            *never_matches = true;
            PseudoClass::NeverMatches
        }
        _ => return Err(()),
    };
    Ok(Some(pc))
}

fn match_state_pseudo(name: &str) -> Option<DomElementState> {
    match name.to_ascii_lowercase().as_str() {
        "hover" => Some(DomElementState::HOVER),
        "focus" => Some(DomElementState::FOCUS),
        "focus-visible" => Some(DomElementState::FOCUS_VISIBLE),
        "focus-within" => Some(DomElementState::FOCUS_WITHIN),
        "active" => Some(DomElementState::ACTIVE),
        "disabled" => Some(DomElementState::DISABLED),
        "enabled" => Some(DomElementState::ENABLED),
        "checked" => Some(DomElementState::CHECKED),
        "indeterminate" => Some(DomElementState::INDETERMINATE),
        "placeholder-shown" => Some(DomElementState::PLACEHOLDER_SHOWN),
        "read-only" => Some(DomElementState::READ_ONLY),
        "read-write" => Some(DomElementState::READ_WRITE),
        "required" => Some(DomElementState::REQUIRED),
        "valid" => Some(DomElementState::VALID),
        "invalid" => Some(DomElementState::INVALID),
        "open" => Some(DomElementState::OPEN),
        "modal" => Some(DomElementState::MODAL),
        _ => None,
    }
}

fn parse_fn_pseudo_class<'i>(
    name: &str,
    parser: &mut Parser<'i>,
    atoms: &mut AtomPool,
) -> Result<Option<PseudoClass>, ()> {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "is" | "matches" | "-webkit-any" | "-moz-any" => {
            let list = parse_nested_list(parser, atoms, true)?;
            Ok(Some(PseudoClass::Is(list)))
        }
        "where" => {
            let list = parse_nested_list(parser, atoms, true)?;
            Ok(Some(PseudoClass::Where(list)))
        }
        "not" => {
            let list = parse_nested_list(parser, atoms, false)?;
            Ok(Some(PseudoClass::Not(list)))
        }
        "has" => {
            if IN_HAS_DEPTH.with(Cell::get) > 0 {
                return Err(());
            }
            let _has_guard = enter_depth(&IN_HAS_DEPTH, 1).ok_or(())?;
            let _depth_guard = enter_depth(&SELECTOR_DEPTH, MAX_SELECTOR_NESTING_DEPTH).ok_or(())?;
            let Ok(rels) = parser.parse_nested_block(|p| {
                parse_relative_selector_list(p, atoms).map_err(|()| ParseError::<()>::custom(()))
            }) else {
                return Err(());
            };
            Ok(Some(PseudoClass::Has(super::HasSelectorList::new(rels))))
        }
        "nth-child" => parse_nth_child_fn(parser, atoms, false).map(Some),
        "nth-last-child" => parse_nth_child_fn(parser, atoms, true).map(Some),
        "nth-of-type" => parse_nth_type_fn(parser, false).map(Some),
        "nth-last-of-type" => parse_nth_type_fn(parser, true).map(Some),
        "dir" => parse_dir_fn(parser).map(Some),
        "host" => {
            let list = parse_nested_list(parser, atoms, false)?;
            Ok(Some(PseudoClass::HostFn(list)))
        }
        _ => Err(()),
    }
}

fn parse_nested_list<'i>(
    parser: &mut Parser<'i>,
    atoms: &mut AtomPool,
    forgiving: bool,
) -> Result<SelectorList, ()> {
    let _depth_guard = enter_depth(&SELECTOR_DEPTH, MAX_SELECTOR_NESTING_DEPTH).ok_or(())?;
    let mut list = parser
        .parse_nested_block(|p| {
            parse_selector_list(p, atoms, forgiving).map_err(|()| ParseError::<()>::custom(()))
        })
        .ok()
        .ok_or(())?;
    if forgiving {
        list.0.retain(|sel| sel.pseudo_element.is_none());
    } else if list.0.iter().any(|sel| sel.pseudo_element.is_some()) {
        return Err(());
    }
    Ok(list)
}

fn parse_nth_child_fn<'i>(
    parser: &mut Parser<'i>,
    atoms: &mut AtomPool,
    from_end: bool,
) -> Result<PseudoClass, ()> {
    parser
        .parse_nested_block(|p| {
            let (a, b) = cssparser::parse_nth(p).map_err(ParseError::<()>::from)?;
            let of = if p.is_exhausted() {
                None
            } else {
                let kw = p.expect_ident().map_err(ParseError::<()>::from)?;
                if !kw.eq_ignore_ascii_case("of") {
                    return Err(ParseError::<()>::custom(()));
                }
                let of_list = parse_selector_list(p, atoms, false)
                    .map_err(|()| ParseError::<()>::custom(()))?;
                if of_list.0.iter().any(|sel| sel.pseudo_element.is_some()) {
                    return Err(ParseError::<()>::custom(()));
                }
                Some(of_list)
            };
            Ok::<_, ParseError<()>>(PseudoClass::NthChild { a, b, from_end, of })
        })
        .ok()
        .ok_or(())
}

fn parse_nth_type_fn<'i>(parser: &mut Parser<'i>, from_end: bool) -> Result<PseudoClass, ()> {
    parser
        .parse_nested_block(|p| {
            let (a, b) = cssparser::parse_nth(p).map_err(ParseError::<()>::from)?;
            p.expect_exhausted().map_err(ParseError::<()>::from)?;
            Ok::<_, ParseError<()>>(PseudoClass::NthOfType { a, b, from_end })
        })
        .ok()
        .ok_or(())
}

fn parse_dir_fn<'i>(parser: &mut Parser<'i>) -> Result<PseudoClass, ()> {
    parser
        .parse_nested_block(|p| {
            let dir = p.expect_ident().map_err(ParseError::<()>::from)?.clone();
            p.expect_exhausted().map_err(ParseError::<()>::from)?;
            if dir.eq_ignore_ascii_case("rtl") {
                Ok::<_, ParseError<()>>(PseudoClass::DirRtl)
            } else if dir.eq_ignore_ascii_case("ltr") {
                Ok::<_, ParseError<()>>(PseudoClass::DirLtr)
            } else {
                Ok::<_, ParseError<()>>(PseudoClass::NeverMatches)
            }
        })
        .ok()
        .ok_or(())
}
