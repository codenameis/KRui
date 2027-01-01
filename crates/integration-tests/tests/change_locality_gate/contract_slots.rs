//! Slot-aware pattern matcher detecting unguarded catch-all arms on contract enums inside tuples/structs.

use crate::CONTRACT_ENUMS;
use std::collections::BTreeMap;
use syn::Pat;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SlotStep {
    Tuple(usize),
    TupleStruct(String, usize),
    Struct(String, String),
}

fn path_last_ident(path: &syn::Path) -> String {
    path.segments
        .last()
        .map_or_else(String::new, |s| s.ident.to_string())
}

fn member_key(member: &syn::Member) -> String {
    match member {
        syn::Member::Named(id) => id.to_string(),
        syn::Member::Unnamed(idx) => idx.index.to_string(),
    }
}

pub(crate) fn collect_contract_slots(
    pat: &Pat,
    path: &mut Vec<SlotStep>,
    out: &mut BTreeMap<Vec<SlotStep>, &'static str>,
) {
    match pat {
        Pat::Path(p) => {
            if let Some(en) = path_contract_enum(&p.path) {
                out.entry(path.clone()).or_insert(en);
            }
        }
        Pat::Struct(p) => {
            if let Some(en) = path_contract_enum(&p.path) {
                out.entry(path.clone()).or_insert(en);
                return;
            }
            let name = path_last_ident(&p.path);
            for fp in &p.fields {
                path.push(SlotStep::Struct(name.clone(), member_key(&fp.member)));
                collect_contract_slots(&fp.pat, path, out);
                path.pop();
            }
        }
        Pat::TupleStruct(p) => {
            if let Some(en) = path_contract_enum(&p.path) {
                out.entry(path.clone()).or_insert(en);
                return;
            }
            let name = path_last_ident(&p.path);
            for (i, elem) in p.elems.iter().enumerate() {
                path.push(SlotStep::TupleStruct(name.clone(), i));
                collect_contract_slots(elem, path, out);
                path.pop();
            }
        }
        Pat::Or(po) => {
            for case in &po.cases {
                collect_contract_slots(case, path, out);
            }
        }
        Pat::Tuple(pt) => {
            for (i, elem) in pt.elems.iter().enumerate() {
                path.push(SlotStep::Tuple(i));
                collect_contract_slots(elem, path, out);
                path.pop();
            }
        }
        Pat::Reference(pr) => collect_contract_slots(&pr.pat, path, out),
        Pat::Paren(pp) => collect_contract_slots(&pp.pat, path, out),
        Pat::Type(pt) => collect_contract_slots(&pt.pat, path, out),
        Pat::Ident(pi) => {
            if let Some((_, sub)) = &pi.subpat {
                collect_contract_slots(sub, path, out);
            }
        }
        _ => {}
    }
}

fn path_contract_enum(path: &syn::Path) -> Option<&'static str> {
    for seg in &path.segments {
        if let Some(&name) = CONTRACT_ENUMS.iter().find(|&&e| seg.ident == e) {
            return Some(name);
        }
    }
    None
}

pub(crate) fn pat_is_catch_all_at_slot(pat: &Pat, slot: &[SlotStep]) -> bool {
    match pat {
        Pat::Wild(_) | Pat::Rest(_) => true,
        Pat::Or(po) => po.cases.iter().any(|c| pat_is_catch_all_at_slot(c, slot)),
        Pat::Reference(pr) => pat_is_catch_all_at_slot(&pr.pat, slot),
        Pat::Paren(pp) => pat_is_catch_all_at_slot(&pp.pat, slot),
        Pat::Type(pt) => pat_is_catch_all_at_slot(&pt.pat, slot),
        Pat::Ident(pi) => {
            if let Some((_, sub)) = &pi.subpat {
                pat_is_catch_all_at_slot(sub, slot)
            } else {
                pi.ident
                    .to_string()
                    .starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
            }
        }
        _ => {
            let Some((head, rest)) = slot.split_first() else {
                return false;
            };
            match (head, pat) {
                (SlotStep::Tuple(i), Pat::Tuple(pt)) => pt.elems.get(*i).map_or_else(
                    || pt.elems.iter().any(|e| matches!(e, Pat::Rest(_))),
                    |el| pat_is_catch_all_at_slot(el, rest),
                ),
                (SlotStep::TupleStruct(name, i), Pat::TupleStruct(pts))
                    if path_last_ident(&pts.path) == *name =>
                {
                    pts.elems.get(*i).map_or_else(
                        || pts.elems.iter().any(|e| matches!(e, Pat::Rest(_))),
                        |el| pat_is_catch_all_at_slot(el, rest),
                    )
                }
                (SlotStep::Struct(name, field), Pat::Struct(ps))
                    if path_last_ident(&ps.path) == *name =>
                {
                    ps.fields
                        .iter()
                        .find(|fp| member_key(&fp.member) == *field)
                        .map_or(ps.rest.is_some(), |fp| {
                            pat_is_catch_all_at_slot(&fp.pat, rest)
                        })
                }
                _ => false,
            }
        }
    }
}
