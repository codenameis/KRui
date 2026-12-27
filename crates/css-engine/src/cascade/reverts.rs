//! Cascade precedence keys, `!important`/`revert`/`revert-layer`, and `attr(...)` expansion.

pub(super) mod shorthand;
mod shorthand_anim;
mod shorthand_box;
pub(crate) use self::shorthand_box::canonical_physical_prop;
mod shorthand_extract;
use self::shorthand::{
    collect_surviving_fallbacks, collect_transitive_longhands, has_surviving_shorthand_in_scope,
};

use crate::atoms::{AtomId, AtomPool};
use crate::rule_index::{IndexedRule, RawDeclaration};
use crate::StyleSheetOrigin;
use smallvec::SmallVec;
use std::collections::HashMap;

/// Sort key enforcing exact CSS Cascade 5 precedence (`Ord` ascending -> later item wins).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct CascadeKey {
    /// `0=UA normal, 1=Author normal, 2=Inline normal, 3=Author !important, 4=Inline !important, 5=UA !important`.
    pub(super) band: u8,
    /// Author layer rank (normal: layer idx or `i32::MAX` unlayered; `!important`: `i32::MIN` unlayered or `-layer idx`).
    pub(super) layer_rank: i32,
    /// Packed `(id << 16) | (cls << 8) | tag` specificity (`0` for inline styles).
    pub(super) specificity: u32,
    /// `u16::MAX - scope_proximity` so smaller proximity to `@scope` root wins.
    pub(super) inv_scope_prox: u16,
    /// Monotonic stylesheet/rule encounter order.
    pub(super) source_order: u32,
    /// Declaration index inside the rule block.
    pub(super) decl_order: u32,
}

#[derive(Clone)]
pub(crate) struct MatchedDecl<'a> {
    pub(super) key: CascadeKey,
    pub(crate) name: &'a str,
    pub(crate) value: &'a str,
}

pub(super) fn is_pass1_context_prop(name: &str) -> bool {
    matches!(name, "direction" | "color-scheme" | "font-size" | "color")
}

pub(super) fn is_krui_bridge_custom_prop(name: &str) -> bool {
    matches!(
        name,
        "--krui-text-box"
            | "--krui-text-box-trim"
            | "--krui-text-box-edge"
            | "--krui-line-clamp"
            | "--krui-content-visibility"
            | "--krui-contain-intrinsic-size"
            | "--krui-contain-intrinsic-width"
            | "--krui-contain-intrinsic-height"
    )
}

pub(super) fn matches_revert_scope(
    entry: &MatchedDecl<'_>,
    d: &MatchedDecl<'_>,
    is_rev_layer: bool,
) -> bool {
    if is_rev_layer {
        match d.key.band {
            2 => entry.key.band == 2 || (entry.key.band == 1 && entry.key.layer_rank == i32::MAX),
            4 => entry.key.band == 4 || (entry.key.band == 3 && entry.key.layer_rank == i32::MIN),
            _ => entry.key.band == d.key.band && entry.key.layer_rank == d.key.layer_rank,
        }
    } else {
        (matches!(entry.key.band, 1..=4) && matches!(d.key.band, 1..=4))
            || (matches!(entry.key.band, 0 | 5) && matches!(d.key.band, 0 | 5))
    }
}

#[derive(Clone, Copy)]
pub(super) struct RevertCtx {
    pub(super) is_rev_layer: bool,
    pub(super) rtl: bool,
}

fn prune_prop_indices<'a>(
    out: &mut [Option<MatchedDecl<'a>>],
    by_prop: &mut HashMap<&'a str, Vec<usize>>,
    prop: &str,
    d: &MatchedDecl<'a>,
    ctx: RevertCtx,
) {
    let canon = shorthand_box::canonical_physical_prop(prop, ctx.rtl).unwrap_or(prop);
    for (&k, indices) in by_prop.iter_mut() {
        if shorthand_box::canonical_physical_prop(k, ctx.rtl).unwrap_or(k) != canon {
            continue;
        }
        indices.retain(|&idx| {
            let keep = out[idx]
                .as_ref()
                .is_none_or(|e| !matches_revert_scope(e, d, ctx.is_rev_layer));
            if !keep {
                out[idx] = None;
            }
            keep
        });
    }
}

pub(crate) fn compute_effective_rtl(decls: &[MatchedDecl<'_>], parent_rtl: bool) -> bool {
    let mut dir_out: Vec<Option<MatchedDecl<'_>>> = Vec::new();
    for d in decls.iter().filter(|d| d.name == "direction") {
        let kw = d.value.trim();
        let is_rev_layer = kw.eq_ignore_ascii_case("revert-layer");
        let is_rev = !is_rev_layer && kw.eq_ignore_ascii_case("revert");
        if is_rev_layer || is_rev {
            for slot in &mut dir_out {
                if slot
                    .as_ref()
                    .is_some_and(|e| matches_revert_scope(e, d, is_rev_layer))
                {
                    *slot = None;
                }
            }
        } else {
            dir_out.push(Some(d.clone()));
        }
    }
    let Some(win) = dir_out.into_iter().rev().flatten().next() else {
        return parent_rtl;
    };
    let v = win.value.trim();
    if v.eq_ignore_ascii_case("rtl") {
        true
    } else if v.eq_ignore_ascii_case("ltr") || v.eq_ignore_ascii_case("initial") {
        false
    } else {
        parent_rtl
    }
}

pub(super) fn resolve_cascade_reverts<'a>(
    all_decls: SmallVec<[MatchedDecl<'a>; 16]>,
    parent_rtl: bool,
) -> SmallVec<[MatchedDecl<'a>; 16]> {
    let any_revert = all_decls.iter().any(|d| {
        let kw = d.value.trim();
        kw.len() <= 12
            && (kw.eq_ignore_ascii_case("revert") || kw.eq_ignore_ascii_case("revert-layer"))
    });
    if !any_revert {
        return all_decls;
    }
    let rtl = compute_effective_rtl(&all_decls, parent_rtl);
    let mut out: Vec<Option<MatchedDecl<'a>>> = Vec::with_capacity(all_decls.len());
    let mut by_prop: HashMap<&'a str, Vec<usize>> = HashMap::new();
    for d in all_decls {
        let kw = d.value.trim();
        let is_rev_layer = kw.eq_ignore_ascii_case("revert-layer");
        let is_rev = !is_rev_layer && kw.eq_ignore_ascii_case("revert");
        if is_rev_layer || is_rev {
            if d.name == "all" {
                for (&prop, indices) in &mut by_prop {
                    if prop == "direction" || prop == "unicode-bidi" || prop.starts_with("--") {
                        continue;
                    }
                    indices.retain(|&idx| {
                        let keep = out[idx]
                            .as_ref()
                            .is_none_or(|e| !matches_revert_scope(e, &d, is_rev_layer));
                        if !keep {
                            out[idx] = None;
                        }
                        keep
                    });
                }
            } else {
                let ctx = RevertCtx { is_rev_layer, rtl };
                prune_prop_indices(&mut out, &mut by_prop, d.name, &d, ctx);
                let mut longhands: SmallVec<[&'static str; 16]> = SmallVec::new();
                collect_transitive_longhands(d.name, rtl, &mut longhands);
                for lh in longhands {
                    prune_prop_indices(&mut out, &mut by_prop, lh, &d, ctx);
                }
                if has_surviving_shorthand_in_scope(&out, &by_prop, &d, ctx) {
                    for restored in collect_surviving_fallbacks(&out, &d, ctx) {
                        let idx = out.len();
                        by_prop.entry(restored.name).or_default().push(idx);
                        out.push(Some(restored));
                    }
                }
            }
            continue;
        }
        let idx = out.len();
        by_prop.entry(d.name).or_default().push(idx);
        out.push(Some(d));
    }
    out.into_iter().flatten().collect()
}

pub(super) fn resolve_custom_prop_reverts<'a>(
    decls: &[MatchedDecl<'a>],
) -> Option<SmallVec<[MatchedDecl<'a>; 16]>> {
    let any_cp_rev = decls.iter().any(|d| {
        d.name.starts_with("--") && {
            let kw = d.value.trim();
            kw.len() <= 12
                && (kw.eq_ignore_ascii_case("revert") || kw.eq_ignore_ascii_case("revert-layer"))
        }
    });
    if !any_cp_rev {
        return None;
    }
    let mut out: Vec<Option<MatchedDecl<'a>>> = Vec::with_capacity(decls.len());
    let mut by_prop: HashMap<&'a str, Vec<usize>> = HashMap::new();
    for d in decls {
        let kw = d.value.trim();
        let is_rev_layer = kw.eq_ignore_ascii_case("revert-layer");
        let is_rev = !is_rev_layer && kw.eq_ignore_ascii_case("revert");
        if d.name.starts_with("--") && (is_rev_layer || is_rev) {
            prune_prop_indices(
                &mut out,
                &mut by_prop,
                d.name,
                d,
                RevertCtx {
                    is_rev_layer,
                    rtl: false,
                },
            );
            continue;
        }
        let idx = out.len();
        by_prop.entry(d.name).or_default().push(idx);
        out.push(Some(d.clone()));
    }
    Some(out.into_iter().flatten().collect())
}

pub(super) fn resolve_all_reverts<'a>(
    decls: &[MatchedDecl<'a>],
    custom_props: &crate::custom_props::CustomPropMap,
    parent_rtl: bool,
) -> Option<SmallVec<[MatchedDecl<'a>; 16]>> {
    let mut any_revert = false;
    let mut patches: SmallVec<[(usize, &'static str); 4]> = SmallVec::new();
    for (idx, d) in decls.iter().enumerate() {
        let kw = d.value.trim();
        if kw.len() <= 12
            && (kw.eq_ignore_ascii_case("revert") || kw.eq_ignore_ascii_case("revert-layer"))
        {
            any_revert = true;
            continue;
        }
        if d.name.starts_with("--") || !super::context::contains_var_call(d.value) {
            continue;
        }
        let Some(sub) = crate::custom_props::substitute_var_refs(d.value, custom_props) else {
            continue;
        };
        let tr = sub.trim();
        if tr.eq_ignore_ascii_case("revert-layer") {
            patches.push((idx, "revert-layer"));
            any_revert = true;
        } else if tr.eq_ignore_ascii_case("revert") {
            patches.push((idx, "revert"));
            any_revert = true;
        } else if d.name == "direction" {
            if tr.eq_ignore_ascii_case("rtl") {
                patches.push((idx, "rtl"));
            } else if tr.eq_ignore_ascii_case("ltr") {
                patches.push((idx, "ltr"));
            } else if tr.eq_ignore_ascii_case("initial") {
                patches.push((idx, "initial"));
            }
        }
    }
    if !any_revert {
        return None;
    }
    let mut patched: SmallVec<[MatchedDecl<'a>; 16]> = decls.iter().cloned().collect();
    for (idx, kw) in patches {
        if let Some(slot) = patched.get_mut(idx) {
            slot.value = kw;
        }
    }
    Some(resolve_cascade_reverts(patched, parent_rtl))
}

pub(super) fn contains_attr_ascii(s: &str) -> bool {
    s.as_bytes().windows(5).any(|w| {
        w[0].eq_ignore_ascii_case(&b'a')
            && w[1].eq_ignore_ascii_case(&b't')
            && w[2].eq_ignore_ascii_case(&b't')
            && w[3].eq_ignore_ascii_case(&b'r')
            && w[4] == b'('
    })
}

pub(super) fn expand_content_attr(
    raw: &str,
    slot_attrs: &[(AtomId, String)],
    atoms: &mut AtomPool,
) -> String {
    let mut result = String::new();
    let mut rest = raw.trim();
    while !rest.is_empty() {
        rest = rest.trim_start();
        if rest.starts_with('"') || rest.starts_with('\'') {
            let q = rest.as_bytes()[0] as char;
            let mut end = rest.len();
            let mut iter = rest[1..].char_indices();
            while let Some((off, ch)) = iter.next() {
                if ch == '\\' {
                    if let Some((_, esc)) = iter.next() {
                        result.push(esc);
                    }
                    continue;
                }
                if ch == q {
                    end = 1 + off + ch.len_utf8();
                    break;
                }
                result.push(ch);
            }
            rest = &rest[end.min(rest.len())..];
        } else if rest.len() >= 5
            && rest.as_bytes()[..4].eq_ignore_ascii_case(b"attr")
            && rest.as_bytes()[4] == b'('
        {
            if let Some(close) = rest[5..].find(')') {
                let attr_name = rest[5..5 + close].trim();
                let ident = attr_name.split_whitespace().next().unwrap_or(attr_name);
                let atom = atoms.intern_ascii_lower(ident);
                if let Some((_, val)) = slot_attrs.iter().find(|(k, _)| *k == atom) {
                    result.push_str(val);
                }
                rest = &rest[6 + close..];
            } else {
                break;
            }
        } else {
            let next_ws = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let step = if next_ws == 0 {
                rest.chars().next().map_or(1, char::len_utf8)
            } else {
                next_ws
            };
            rest = &rest[step..];
        }
    }
    let escaped = result.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

#[inline]
pub(super) fn build_rule_cascade_key(
    rule: &IndexedRule,
    decl: &RawDeclaration,
    inv_scope_prox: u16,
    decl_order: u32,
) -> CascadeKey {
    let origin = rule.block.origin;
    let important = decl.important;
    let layer_order = rule.block.layer_order;
    let specificity = rule.selector.specificity;
    let source_order = rule.block.source_order;
    let band = match (origin, important) {
        (StyleSheetOrigin::UserAgent, false) => 0,
        (StyleSheetOrigin::Author, false) => 1,
        (StyleSheetOrigin::Author, true) => 3,
        (StyleSheetOrigin::UserAgent, true) => 5,
    };
    let layer_rank = if important {
        layer_order.map_or(i32::MIN, |idx| -(idx as i32))
    } else {
        layer_order.map_or(i32::MAX, |idx| idx as i32)
    };
    CascadeKey {
        band,
        layer_rank,
        specificity,
        inv_scope_prox,
        source_order,
        decl_order,
    }
}
