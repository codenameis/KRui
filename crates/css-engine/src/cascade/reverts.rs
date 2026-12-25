//! Cascade precedence keys, `!important`/`revert`/`revert-layer`, and `attr(...)` expansion.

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

pub(super) fn resolve_cascade_reverts<'a>(
    all_decls: SmallVec<[MatchedDecl<'a>; 16]>,
) -> SmallVec<[MatchedDecl<'a>; 16]> {
    let any_revert = all_decls.iter().any(|d| {
        !(d.name.starts_with("--") && !is_krui_bridge_custom_prop(d.name)) && {
            let kw = d.value.trim();
            kw.len() <= 12
                && (kw.eq_ignore_ascii_case("revert") || kw.eq_ignore_ascii_case("revert-layer"))
        }
    });
    if !any_revert {
        return all_decls;
    }
    let mut out: Vec<Option<MatchedDecl<'a>>> = Vec::with_capacity(all_decls.len());
    let mut by_prop: HashMap<&'a str, Vec<usize>> = HashMap::new();
    for d in all_decls {
        if d.name.starts_with("--") && !is_krui_bridge_custom_prop(d.name) {
            out.push(Some(d));
            continue;
        }
        let kw = d.value.trim();
        let is_rev_layer = kw.eq_ignore_ascii_case("revert-layer");
        let is_rev = !is_rev_layer && kw.eq_ignore_ascii_case("revert");
        if is_rev_layer || is_rev {
            let same_origin = |a: u8, b: u8| {
                (matches!(a, 1 | 3) && matches!(b, 1 | 3))
                    || (matches!(a, 0 | 5) && matches!(b, 0 | 5))
            };
            let matches_scope = |entry: &MatchedDecl<'a>| {
                if is_rev_layer {
                    entry.key.band == d.key.band && entry.key.layer_rank == d.key.layer_rank
                } else {
                    same_origin(entry.key.band, d.key.band)
                }
            };
            if d.name == "all" {
                for indices in by_prop.values_mut() {
                    indices.retain(|&idx| {
                        let keep = out[idx].as_ref().is_none_or(|e| !matches_scope(e));
                        if !keep {
                            out[idx] = None;
                        }
                        keep
                    });
                }
            } else if let Some(indices) = by_prop.get_mut(d.name) {
                indices.retain(|&idx| {
                    let keep = out[idx].as_ref().is_none_or(|e| !matches_scope(e));
                    if !keep {
                        out[idx] = None;
                    }
                    keep
                });
            }
            continue;
        }
        let idx = out.len();
        by_prop.entry(d.name).or_default().push(idx);
        out.push(Some(d));
    }
    out.into_iter().flatten().collect()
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
            let mut end = 1;
            let bytes = rest.as_bytes();
            while end < bytes.len() {
                if bytes[end] == b'\\' {
                    end += 2;
                    continue;
                }
                if bytes[end] as char == q {
                    result.push_str(&rest[1..end]);
                    end += 1;
                    break;
                }
                end += 1;
            }
            rest = &rest[end.min(rest.len())..];
        } else if rest.len() >= 5
            && rest[..4].eq_ignore_ascii_case("attr")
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
            rest = &rest[next_ws..];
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
