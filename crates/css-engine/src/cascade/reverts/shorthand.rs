//! Shorthand-to-longhand overlap mappings and fallback extraction for `revert`/`revert-layer`.

use super::MatchedDecl;
use smallvec::SmallVec;
use std::collections::HashMap;

const SHORTHAND_MAP: &[(&str, &[&str])] = &[
    (
        "margin",
        &[
            "margin-top",
            "margin-right",
            "margin-bottom",
            "margin-left",
            "margin-inline",
            "margin-block",
        ],
    ),
    (
        "margin-inline",
        &[
            "margin-inline-start",
            "margin-inline-end",
            "margin-left",
            "margin-right",
        ],
    ),
    (
        "margin-block",
        &[
            "margin-block-start",
            "margin-block-end",
            "margin-top",
            "margin-bottom",
        ],
    ),
    (
        "padding",
        &[
            "padding-top",
            "padding-right",
            "padding-bottom",
            "padding-left",
            "padding-inline",
            "padding-block",
        ],
    ),
    (
        "padding-inline",
        &[
            "padding-inline-start",
            "padding-inline-end",
            "padding-left",
            "padding-right",
        ],
    ),
    (
        "padding-block",
        &[
            "padding-block-start",
            "padding-block-end",
            "padding-top",
            "padding-bottom",
        ],
    ),
    (
        "inset",
        &[
            "top",
            "right",
            "bottom",
            "left",
            "inset-inline",
            "inset-block",
        ],
    ),
    (
        "inset-inline",
        &["inset-inline-start", "inset-inline-end", "left", "right"],
    ),
    (
        "inset-block",
        &["inset-block-start", "inset-block-end", "top", "bottom"],
    ),
    (
        "border-inline",
        &[
            "border-inline-start",
            "border-inline-end",
            "border-left",
            "border-right",
        ],
    ),
    (
        "border-block",
        &[
            "border-block-start",
            "border-block-end",
            "border-top",
            "border-bottom",
        ],
    ),
    (
        "border-inline-start",
        &[
            "border-left-width",
            "border-left-style",
            "border-left-color",
        ],
    ),
    (
        "border-inline-end",
        &[
            "border-right-width",
            "border-right-style",
            "border-right-color",
        ],
    ),
    (
        "border-block-start",
        &["border-top-width", "border-top-style", "border-top-color"],
    ),
    (
        "border-block-end",
        &[
            "border-bottom-width",
            "border-bottom-style",
            "border-bottom-color",
        ],
    ),
    (
        "border-width",
        &[
            "border-top-width",
            "border-right-width",
            "border-bottom-width",
            "border-left-width",
        ],
    ),
    (
        "border-style",
        &[
            "border-top-style",
            "border-right-style",
            "border-bottom-style",
            "border-left-style",
        ],
    ),
    (
        "border-color",
        &[
            "border-top-color",
            "border-right-color",
            "border-bottom-color",
            "border-left-color",
        ],
    ),
    (
        "border",
        &[
            "border-width",
            "border-style",
            "border-color",
            "border-top",
            "border-right",
            "border-bottom",
            "border-left",
            "border-inline",
            "border-block",
        ],
    ),
    (
        "border-top",
        &["border-top-width", "border-top-style", "border-top-color"],
    ),
    (
        "border-right",
        &[
            "border-right-width",
            "border-right-style",
            "border-right-color",
        ],
    ),
    (
        "border-bottom",
        &[
            "border-bottom-width",
            "border-bottom-style",
            "border-bottom-color",
        ],
    ),
    (
        "border-left",
        &[
            "border-left-width",
            "border-left-style",
            "border-left-color",
        ],
    ),
    (
        "border-radius",
        &[
            "border-top-left-radius",
            "border-top-right-radius",
            "border-bottom-right-radius",
            "border-bottom-left-radius",
        ],
    ),
    (
        "outline",
        &["outline-width", "outline-style", "outline-color"],
    ),
    (
        "background",
        &[
            "background-color",
            "background-image",
            "background-size",
            "background-position",
        ],
    ),
    ("gap", &["row-gap", "column-gap"]),
    ("overflow", &["overflow-x", "overflow-y"]),
    (
        "font",
        &[
            "font-style",
            "font-weight",
            "font-size",
            "line-height",
            "font-family",
        ],
    ),
    ("flex", &["flex-grow", "flex-shrink", "flex-basis"]),
    ("flex-flow", &["flex-direction", "flex-wrap"]),
    ("container", &["container-name", "container-type"]),
    (
        "transition",
        &[
            "transition-property",
            "transition-duration",
            "transition-timing-function",
            "transition-delay",
        ],
    ),
    (
        "animation",
        &[
            "animation-name",
            "animation-duration",
            "animation-timing-function",
            "animation-delay",
            "animation-iteration-count",
            "animation-direction",
            "animation-fill-mode",
            "animation-play-state",
        ],
    ),
    ("grid-column", &["grid-column-start", "grid-column-end"]),
    ("grid-row", &["grid-row-start", "grid-row-end"]),
    ("text-box", &["text-box-trim", "text-box-edge"]),
    (
        "contain-intrinsic-size",
        &["contain-intrinsic-width", "contain-intrinsic-height"],
    ),
    ("place-items", &["align-items", "justify-items"]),
    ("place-self", &["align-self", "justify-self"]),
];

#[cfg(test)]
pub(in crate::cascade) fn known_shorthand_entries(
) -> &'static [(&'static str, &'static [&'static str])] {
    SHORTHAND_MAP
}

fn resolve_canon(prop: &str, rtl: bool) -> &str {
    crate::logical_props::canonical_physical_prop(prop, rtl).unwrap_or(prop)
}

pub(super) fn shorthand_longhands(name: &str) -> &'static [&'static str] {
    SHORTHAND_MAP
        .iter()
        .find(|(sh, _)| *sh == name)
        .map_or(&[], |(_, lhs)| *lhs)
}

fn shorthand_longhands_dir(name: &str, rtl: bool) -> &'static [&'static str] {
    shorthand_longhands(resolve_canon(name, rtl))
}

fn covers_longhand_depth(sh: &str, prop: &str, rtl: bool, depth: u8) -> bool {
    if depth >= 4 {
        return false;
    }
    let sh_c = resolve_canon(sh, rtl);
    let prop_c = resolve_canon(prop, rtl);
    let lhs = shorthand_longhands(sh_c);
    lhs.iter().any(|&c| resolve_canon(c, rtl) == prop_c)
        || lhs
            .iter()
            .any(|&child| covers_longhand_depth(child, prop_c, rtl, depth + 1))
}

fn covers_longhand(sh: &str, prop: &str, rtl: bool) -> bool {
    covers_longhand_depth(sh, prop, rtl, 0)
}

pub(super) fn collect_transitive_longhands(
    name: &str,
    rtl: bool,
    out: &mut SmallVec<[&'static str; 16]>,
) {
    for &child in shorthand_longhands_dir(name, rtl) {
        let canon = crate::logical_props::canonical_physical_prop(child, rtl).unwrap_or(child);
        if !out.contains(&canon) {
            out.push(canon);
        }
        collect_transitive_longhands(canon, rtl, out);
    }
}

pub(super) fn has_surviving_shorthand_in_scope<'a>(
    out: &[Option<MatchedDecl<'a>>],
    by_prop: &HashMap<&'a str, Vec<usize>>,
    revert_decl: &MatchedDecl<'a>,
    ctx: super::RevertCtx,
) -> bool {
    let prop = resolve_canon(revert_decl.name, ctx.rtl);
    SHORTHAND_MAP.iter().any(|(sh, _)| {
        covers_longhand(sh, prop, ctx.rtl)
            && by_prop.get(sh).is_some_and(|idxs| {
                idxs.iter().any(|&i| {
                    out.get(i).and_then(Option::as_ref).is_some_and(|entry| {
                        super::matches_revert_scope(entry, revert_decl, ctx.is_rev_layer)
                    })
                })
            })
    })
}

fn push_leaf_longhands(prop: &'static str, rtl: bool, leaves: &mut SmallVec<[&'static str; 16]>) {
    let canon = crate::logical_props::canonical_physical_prop(prop, rtl).unwrap_or(prop);
    let sub = shorthand_longhands(canon);
    if sub.is_empty() {
        if !leaves.contains(&canon) {
            leaves.push(canon);
        }
    } else {
        for &child in sub {
            push_leaf_longhands(child, rtl, leaves);
        }
    }
}

pub(super) fn collect_surviving_fallbacks<'a>(
    out: &[Option<MatchedDecl<'a>>],
    revert_decl: &MatchedDecl<'a>,
    ctx: super::RevertCtx,
) -> SmallVec<[MatchedDecl<'a>; 4]> {
    let canon = crate::logical_props::canonical_physical_prop(revert_decl.name, ctx.rtl)
        .unwrap_or(revert_decl.name);
    let sub = shorthand_longhands(canon);
    if sub.is_empty() {
        return smallvec::smallvec![extract_surviving_fallback_for_prop(
            out,
            canon,
            revert_decl,
            ctx,
        )];
    }
    let mut leaves: SmallVec<[&'static str; 16]> = SmallVec::new();
    for &child in sub {
        push_leaf_longhands(child, ctx.rtl, &mut leaves);
    }
    leaves
        .into_iter()
        .map(|prop| extract_surviving_fallback_for_prop(out, prop, revert_decl, ctx))
        .collect()
}

fn extract_surviving_fallback_for_prop<'a>(
    out: &[Option<MatchedDecl<'a>>],
    prop: &'a str,
    revert_decl: &MatchedDecl<'a>,
    ctx: super::RevertCtx,
) -> MatchedDecl<'a> {
    let key = revert_decl.key;
    let prop_canon = resolve_canon(prop, ctx.rtl);
    for entry in out.iter().rev().flatten() {
        if super::matches_revert_scope(entry, revert_decl, ctx.is_rev_layer) {
            continue;
        }
        if resolve_canon(entry.name, ctx.rtl) == prop_canon {
            return MatchedDecl {
                key,
                name: prop,
                value: entry.value,
            };
        }
        if covers_longhand(entry.name, prop_canon, ctx.rtl) {
            if let Some(tok) = super::shorthand_box::extract_side_from_box_shorthand(
                entry.name,
                entry.value,
                prop_canon,
                ctx.rtl,
            )
            .or_else(|| {
                super::shorthand_extract::extract_non_box_longhand(
                    entry.name,
                    entry.value,
                    prop_canon,
                )
            }) {
                return MatchedDecl {
                    key,
                    name: prop,
                    value: tok,
                };
            }
        }
    }
    MatchedDecl {
        key,
        name: prop,
        value: "unset",
    }
}
