//! Incremental `:root` custom-property diff detection avoiding full cascade on theme swaps.

use crate::atoms::AtomId;
use crate::computed_style::ComputedNodeStyle;
use crate::rule_index::{ParsedStylesheet, RawDeclaration, RuleBlock};
use crate::selector_parse::{ComplexSelector, PseudoClass};
use std::collections::HashMap;
use std::rc::Rc;

/// Recomputes only inherited `custom_props` for a clean node whose cascade does not use `var()`.
pub(super) fn apply_vars_only_shortcut(
    old_opt: Option<&Rc<ComputedNodeStyle>>,
    parent_style: Option<&Rc<ComputedNodeStyle>>,
    vars_only_cache: &mut HashMap<(usize, usize), Rc<ComputedNodeStyle>>,
    interner: &mut super::interner::ComputedStyleInterner,
) -> Option<Rc<ComputedNodeStyle>> {
    let old = old_opt?;
    let Some(parent) = parent_style else {
        return Some(Rc::clone(old));
    };
    if Rc::ptr_eq(&old.inherited.custom_props, &parent.inherited.custom_props) {
        return Some(Rc::clone(old));
    }
    let key = (
        Rc::as_ptr(old) as usize,
        Rc::as_ptr(&parent.inherited.custom_props) as usize,
    );
    if let Some(cached) = vars_only_cache.get(&key) {
        return Some(Rc::clone(cached));
    }
    let mut cloned = (**old).clone();
    cloned.inherited.custom_props = Rc::clone(&parent.inherited.custom_props);
    let rc = interner.intern(cloned);
    vars_only_cache.insert(key, Rc::clone(&rc));
    Some(rc)
}

/// Returns `true` when `old_sheets` and `new_sheets` are structurally identical across all
/// selectors, rules, keyframes, `@property`, `@font-face`, `@layer`, and non-custom declarations,
/// differing only in `--*` custom property declarations inside `:root` / `html` rules.
pub(crate) fn is_root_custom_props_only_diff(
    old_sheets: &[&ParsedStylesheet],
    new_sheets: &[&ParsedStylesheet],
    html_atom: Option<AtomId>,
) -> bool {
    if old_sheets.is_empty() || old_sheets.len() != new_sheets.len() {
        return false;
    }
    old_sheets
        .iter()
        .zip(new_sheets.iter())
        .all(|(old, new)| sheet_is_root_vars_only_diff(old, new, html_atom))
}

fn sheet_is_root_vars_only_diff(
    old: &ParsedStylesheet,
    new: &ParsedStylesheet,
    html_atom: Option<AtomId>,
) -> bool {
    if old.layer_decls != new.layer_decls
        || old.properties != new.properties
        || old.keyframes != new.keyframes
        || old.font_faces != new.font_faces
        || old.media_deps != new.media_deps
        || old.flags != new.flags
        || old.rules.len() != new.rules.len()
    {
        return false;
    }
    old.rules
        .iter()
        .zip(new.rules.iter())
        .all(|((os, ob), (ns, nb))| os == ns && rule_block_vars_only_diff(ob, nb, html_atom, os))
}

fn rule_block_vars_only_diff(
    old: &RuleBlock,
    new: &RuleBlock,
    html_atom: Option<AtomId>,
    selectors: &[ComplexSelector],
) -> bool {
    if old == new {
        return true;
    }
    if old.origin != new.origin
        || old.layer_name != new.layer_name
        || old.layer_order != new.layer_order
        || old.source_order != new.source_order
        || old.media != new.media
        || old.containers != new.containers
        || old.scopes != new.scopes
        || !selectors_target_only_root(selectors, html_atom)
    {
        return false;
    }
    non_custom_decls_equal(&old.decls, &new.decls)
}

fn selectors_target_only_root(selectors: &[ComplexSelector], html_atom: Option<AtomId>) -> bool {
    !selectors.is_empty()
        && selectors
            .iter()
            .all(|s| is_single_root_selector(s, html_atom))
}

fn is_single_root_selector(sel: &ComplexSelector, html_atom: Option<AtomId>) -> bool {
    if sel.pseudo_element.is_some() || sel.components.len() != 1 || !sel.combinators.is_empty() {
        return false;
    }
    let comp = &sel.components[0];
    if comp.id.is_some()
        || !comp.classes.is_empty()
        || !comp.attrs.is_empty()
        || comp.has_nesting_amp
    {
        return false;
    }
    let matches_tag = html_atom.is_some_and(|h| comp.tag == Some(h));
    let is_root_pseudo = comp.tag.is_none_or(|t| html_atom == Some(t))
        && comp.pseudos.as_slice() == [PseudoClass::Root];
    let bare_html = matches_tag && comp.pseudos.is_empty();
    is_root_pseudo || bare_html
}

fn non_custom_decls_equal(old: &[RawDeclaration], new: &[RawDeclaration]) -> bool {
    let mut old_non = old.iter().filter(|d| !d.name.starts_with("--"));
    let mut new_non = new.iter().filter(|d| !d.name.starts_with("--"));
    loop {
        match (old_non.next(), new_non.next()) {
            (None, None) => return true,
            (Some(a), Some(b)) if a == b && a.name != "all" => continue,
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{CssDomMutation, CssEngine, CssNodeId, DeviceConfig, StyleSheetOrigin};

    fn build_theme_tree(css: &str) -> (CssEngine, CssNodeId, CssNodeId, CssNodeId) {
        let mut eng = CssEngine::new(DeviceConfig::default());
        eng.add_stylesheet(StyleSheetOrigin::Author, css);
        let html = eng.alloc_element("html");
        let body = eng.alloc_element("body");
        let card = eng.alloc_element("div");
        let plain = eng.alloc_element("span");
        eng.set_root_element(html);
        eng.apply_mutation(CssDomMutation::AppendChild {
            parent: html,
            child: body,
        });
        eng.apply_mutation(CssDomMutation::AppendChild {
            parent: body,
            child: card,
        });
        eng.apply_mutation(CssDomMutation::AppendChild {
            parent: body,
            child: plain,
        });
        eng.apply_mutation(CssDomMutation::SetClasses {
            node: card,
            classes: vec!["card".to_string()],
        });
        eng.apply_mutation(CssDomMutation::SetClasses {
            node: plain,
            classes: vec!["plain".to_string()],
        });
        drop(eng.restyle());
        (eng, card, plain, html)
    }

    #[test]
    fn root_var_diff_fast_path_matches_full_restyle_bit_for_bit() {
        let css_a = ":root { --bg: #0f172a; --fg: #f8fafc; }\n.card { background: var(--bg); color: var(--fg); }\n.plain { padding: 8px; }";
        let css_b = ":root { --bg: #22c55e; --fg: #111827; }\n.card { background: var(--bg); color: var(--fg); }\n.plain { padding: 8px; }";

        let (mut fast_eng, fast_card, fast_plain, _) = build_theme_tree(css_a);
        fast_eng.reset_perf_counters();
        fast_eng.replace_author_stylesheets_batch(&[css_b]);
        let fast_rep = fast_eng.restyle();
        assert_eq!(fast_eng.paint_style(fast_card), {
            let (cold_eng, cold_card, cold_plain, _) = build_theme_tree(css_b);
            assert_eq!(
                fast_eng.paint_style(fast_plain),
                cold_eng.paint_style(cold_plain)
            );
            cold_eng.paint_style(cold_card)
        });
        assert!(!fast_rep.nodes.is_empty());
        assert!(fast_eng.perf_counters().restyle_skipped_by_filter >= 2);
    }

    #[test]
    fn non_root_rule_change_falls_back_to_full_restyle() {
        let css_a =
            ":root { --bg: #0f172a; }\n.card { background: var(--bg); }\n.plain { padding: 8px; }";
        let css_b =
            ":root { --bg: #0f172a; }\n.card { background: var(--bg); }\n.plain { padding: 14px; }";
        let (mut eng, _card, plain, _) = build_theme_tree(css_a);
        eng.replace_author_stylesheets_batch(&[css_b]);
        drop(eng.restyle());
        assert_eq!(eng.layout_style(plain).unwrap().padding.left, 14.0);
    }

    #[test]
    fn quarantined_subtree_restylable_after_root_var_only_swap() {
        let css_a = ":root { --bg: #0f172a; --fg: #f8fafc; }\n.card { background: var(--bg); color: var(--fg); }\n.plain { padding: 8px; }";
        let css_b = ":root { --bg: #22c55e; --fg: #111827; }\n.card { background: var(--bg); color: var(--fg); }\n.plain { padding: 8px; }";

        let (mut eng, card, _plain, _html) = build_theme_tree(css_a);
        let before_bg = eng.paint_style(card).expect("card paint").background_color;
        assert!(!eng.set_subtree_quarantined(card, true));

        eng.replace_author_stylesheets_batch(&[css_b]);
        drop(eng.restyle());
        assert_eq!(
            eng.paint_style(card)
                .expect("quarantined paint")
                .background_color,
            before_bg
        );

        assert!(
            eng.set_subtree_quarantined(card, false),
            "un-quarantining after :root var swap must mark deferred style dirty"
        );
        let rep = eng.restyle();
        assert!(rep.nodes.contains_key(&card));
        let (cold_eng, cold_card, _, _) = build_theme_tree(css_b);
        assert_eq!(eng.paint_style(card), cold_eng.paint_style(cold_card));
        assert_eq!(
            eng.paint_style(card)
                .expect("restyled paint")
                .background_color,
            krui_style::Color {
                r: 0x22,
                g: 0xc5,
                b: 0x5e,
                a: 255,
            }
        );
    }
}
