//! AST traversal recording selector dependencies for targeted invalidation.

use super::{CollectMode, HasSelectorDeps, SelectorDeps};
use crate::atoms::{AtomId, AtomPool};
use crate::selector_parse::{
    Combinator, ComplexSelector, CompoundSelector, PseudoClass, SelectorList,
};

pub(crate) fn collect_selector_deps(
    list: &SelectorList,
    atoms: &AtomPool,
    deps: &mut SelectorDeps,
) {
    let mode = CollectMode::base();
    for complex in &list.0 {
        collect_complex_with_mode(complex, atoms, deps, mode);
    }
}

pub(crate) fn collect_selector_deps_as_ancestor(
    list: &SelectorList,
    atoms: &AtomPool,
    deps: &mut SelectorDeps,
) {
    let mode = CollectMode::ancestor_seed();
    for complex in &list.0 {
        collect_complex_with_mode(complex, atoms, deps, mode);
    }
}

fn collect_complex_with_mode(
    complex: &ComplexSelector,
    atoms: &AtomPool,
    deps: &mut SelectorDeps,
    base_mode: CollectMode,
) {
    if !base_mode.in_has() {
        if complex
            .combinators
            .iter()
            .any(|c| matches!(c, Combinator::Descendant | Combinator::Child))
        {
            deps.mark_descendants();
        }
        if complex
            .combinators
            .iter()
            .any(|c| matches!(c, Combinator::NextSibling | Combinator::SubsequentSibling))
        {
            deps.mark_siblings();
        }
    }
    for (idx, comp) in complex.components.iter().enumerate() {
        let next_comb = complex.combinators.get(idx).copied();
        let mode = base_mode.with_combinator(next_comb);
        let sibling_after = has_sibling_combinator_from(&complex.combinators, idx);
        collect_compound(comp, atoms, deps, mode, sibling_after);
    }
}

fn has_sibling_combinator_from(combinators: &[Combinator], idx: usize) -> bool {
    combinators.get(idx..).is_some_and(|slice| {
        slice
            .iter()
            .any(|c| matches!(c, Combinator::NextSibling | Combinator::SubsequentSibling))
    })
}

fn collect_compound(
    comp: &CompoundSelector,
    atoms: &AtomPool,
    deps: &mut SelectorDeps,
    mode: CollectMode,
    sibling_after: bool,
) {
    if let Some(tag) = comp.tag {
        record_tag(deps, tag, mode);
    }
    if let Some(id) = comp.id {
        record_id(deps, id, mode);
    }
    for &cls in &comp.classes {
        record_class(deps, cls, mode);
    }
    for attr in &comp.attrs {
        if attr.name == atoms.wk.class {
            record_class_attr(deps, mode);
        } else if attr.name == atoms.wk.id {
            record_id_attr(deps, mode);
        }
        record_attr(deps, attr.name, mode);
    }
    for p in &comp.pseudos {
        collect_pseudo(p, comp, atoms, deps, mode, sibling_after);
    }
}

fn collect_pseudo(
    p: &PseudoClass,
    host_comp: &CompoundSelector,
    atoms: &AtomPool,
    deps: &mut SelectorDeps,
    mode: CollectMode,
    sibling_after: bool,
) {
    match p {
        PseudoClass::State(st) => record_state(deps, st.bits(), mode),
        PseudoClass::Empty => record_empty(deps, mode),
        PseudoClass::AnyLink => record_attr(deps, atoms.wk.href, mode),
        PseudoClass::DirRtl | PseudoClass::DirLtr => {
            record_attr(deps, atoms.wk.dir, mode);
            deps.ancestor_deps.attrs.insert(atoms.wk.dir);
            deps.mark_descendants();
        }
        PseudoClass::LastChild
        | PseudoClass::OnlyChild
        | PseudoClass::LastOfType
        | PseudoClass::OnlyOfType => {
            deps.mark_siblings();
            deps.mark_reverse_structural();
        }
        PseudoClass::FirstChild | PseudoClass::FirstOfType => deps.mark_siblings(),
        PseudoClass::NthOfType { from_end, .. } => {
            deps.mark_siblings();
            if *from_end {
                deps.mark_reverse_structural();
            }
        }
        PseudoClass::NthChild { from_end, of, .. } => {
            deps.mark_siblings();
            if *from_end {
                deps.mark_reverse_structural();
            }
            if let Some(sub) = of {
                let sib_mode = mode.with_siblings();
                for c in &sub.0 {
                    collect_complex_with_mode(c, atoms, deps, sib_mode);
                }
            }
        }
        PseudoClass::HostFn(sub)
        | PseudoClass::Is(sub)
        | PseudoClass::Where(sub)
        | PseudoClass::Not(sub) => {
            for c in &sub.0 {
                collect_complex_with_mode(c, atoms, deps, mode);
            }
        }
        PseudoClass::Has(has) => {
            deps.mark_has();
            record_has_anchor(host_comp, &mut deps.has_deps);
            if sibling_after {
                deps.has_deps.mark_anchor_sibling_after();
            }
            let has_mode = CollectMode::has_seed();
            for r in &has.rels {
                let leading_sib = matches!(
                    r.leading,
                    Combinator::NextSibling | Combinator::SubsequentSibling
                );
                if leading_sib
                    || r.complex.combinators.iter().any(|c| {
                        matches!(c, Combinator::NextSibling | Combinator::SubsequentSibling)
                    })
                {
                    deps.has_deps.mark_uses_sibling();
                }
                if leading_sib {
                    deps.has_deps.mark_leading_sibling();
                }
                collect_complex_with_mode(&r.complex, atoms, deps, has_mode);
            }
        }
        _ => {}
    }
}

fn record_has_anchor(comp: &CompoundSelector, has: &mut HasSelectorDeps) {
    if let Some(id) = comp.id {
        has.anchor_ids.insert(id);
        return;
    }
    if let Some(&cls) = comp.classes.first() {
        has.anchor_classes.insert(cls);
        return;
    }
    if let Some(tag) = comp.tag {
        has.anchor_tags.insert(tag);
        return;
    }
    let mut found_specific = false;
    for p in &comp.pseudos {
        if let PseudoClass::Is(list) | PseudoClass::Where(list) = p {
            for complex in &list.0 {
                if let Some(last) = complex.components.last() {
                    record_has_anchor(last, has);
                    found_specific = true;
                }
            }
        }
    }
    if !found_specific {
        has.mark_anchor_universal();
    }
}

fn record_tag(deps: &mut SelectorDeps, tag: AtomId, mode: CollectMode) {
    if mode.in_has() {
        deps.has_deps.arg_deps.tags.insert(tag);
        return;
    }
    if mode.to_ancestors() {
        deps.ancestor_deps.tags.insert(tag);
    }
    if mode.to_siblings() {
        deps.sibling_deps.tags.insert(tag);
    }
}

fn record_id(deps: &mut SelectorDeps, id: AtomId, mode: CollectMode) {
    if mode.in_has() {
        deps.has_deps.arg_deps.ids.insert(id);
        return;
    }
    deps.ids.insert(id);
    if mode.to_ancestors() {
        deps.ancestor_deps.ids.insert(id);
    }
    if mode.to_siblings() {
        deps.sibling_deps.ids.insert(id);
    }
}

fn record_class(deps: &mut SelectorDeps, cls: AtomId, mode: CollectMode) {
    if mode.in_has() {
        deps.has_deps.arg_deps.classes.insert(cls);
        return;
    }
    deps.classes.insert(cls);
    if mode.to_ancestors() {
        deps.ancestor_deps.classes.insert(cls);
    }
    if mode.to_siblings() {
        deps.sibling_deps.classes.insert(cls);
    }
}

fn record_attr(deps: &mut SelectorDeps, attr: AtomId, mode: CollectMode) {
    if mode.in_has() {
        deps.has_deps.arg_deps.attrs.insert(attr);
        return;
    }
    deps.attrs.insert(attr);
    if mode.to_ancestors() {
        deps.ancestor_deps.attrs.insert(attr);
    }
    if mode.to_siblings() {
        deps.sibling_deps.attrs.insert(attr);
    }
}

fn record_class_attr(deps: &mut SelectorDeps, mode: CollectMode) {
    if mode.in_has() {
        deps.has_deps.arg_deps.mark_class_attr();
        return;
    }
    deps.mark_class_attr();
    if mode.to_ancestors() {
        deps.ancestor_deps.mark_class_attr();
    }
    if mode.to_siblings() {
        deps.sibling_deps.mark_class_attr();
    }
}

fn record_id_attr(deps: &mut SelectorDeps, mode: CollectMode) {
    if mode.in_has() {
        deps.has_deps.arg_deps.mark_id_attr();
        return;
    }
    if mode.to_ancestors() {
        deps.ancestor_deps.mark_id_attr();
    }
    if mode.to_siblings() {
        deps.sibling_deps.mark_id_attr();
    }
}

fn record_state(deps: &mut SelectorDeps, bits: u32, mode: CollectMode) {
    if mode.in_has() {
        deps.has_deps.arg_deps.states |= bits;
        return;
    }
    deps.pseudo_states |= bits;
    if mode.to_ancestors() {
        deps.ancestor_deps.states |= bits;
    }
    if mode.to_siblings() {
        deps.sibling_deps.states |= bits;
    }
}

fn record_empty(deps: &mut SelectorDeps, mode: CollectMode) {
    if mode.in_has() {
        deps.has_deps.arg_deps.mark_empty();
        return;
    }
    deps.mark_empty();
    if mode.to_ancestors() {
        deps.ancestor_deps.mark_empty();
    }
    if mode.to_siblings() {
        deps.sibling_deps.mark_empty();
    }
}
