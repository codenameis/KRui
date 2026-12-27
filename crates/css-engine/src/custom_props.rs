//! CSS Custom Properties (`--*`), `@property` typed syntax registration, `var(--name, fallback)`,
//! cycle detection, and IACVT resolution.

mod property_syntax;
mod var_eval;
mod var_scan;

use crate::rule_index::PropertyDef;
use property_syntax::canonicalize_registered_value;
pub(crate) use property_syntax::validate_registered_syntax;
use std::collections::HashMap;
use std::rc::Rc;
pub(crate) use var_eval::contains_var_ascii;
use var_eval::{eval_custom_prop_entry, expand_var_string, premark_cyclic_custom_props, VarMemo};

const MAX_CUSTOM_PROP_DEPTH: u8 = 16;

/// Parent-chained custom property map (`None` value = guaranteed-invalid / IACVT).
///
/// Elements overriding a few CSS variables share their ancestor's `Rc<CustomPropMap>` instead
/// of cloning the entire `:root` palette. Chains deeper than [`MAX_CUSTOM_PROP_DEPTH`] flatten.
#[derive(Clone, Debug, Default)]
pub(crate) struct CustomPropMap {
    parent: Option<Rc<CustomPropMap>>,
    depth: u8,
    own: HashMap<String, Option<String>>,
}

impl CustomPropMap {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn with_parent(
        parent: Rc<CustomPropMap>,
        own: HashMap<String, Option<String>>,
    ) -> Self {
        if own.is_empty() {
            let depth = parent.depth.saturating_add(1);
            return Self {
                parent: Some(parent),
                depth,
                own,
            };
        }
        if parent.depth >= MAX_CUSTOM_PROP_DEPTH {
            let mut flat = parent.collect_effective();
            flat.extend(own);
            return Self {
                parent: None,
                depth: 0,
                own: flat,
            };
        }
        let depth = parent.depth.saturating_add(1);
        Self {
            parent: Some(parent),
            depth,
            own,
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Option<String>> {
        if let Some(val) = self.own.get(key) {
            return Some(val);
        }
        let mut cursor = self.parent.as_deref();
        while let Some(node) = cursor {
            if let Some(val) = node.own.get(key) {
                return Some(val);
            }
            cursor = node.parent.as_deref();
        }
        None
    }

    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub(crate) fn insert(&mut self, key: String, val: Option<String>) {
        self.own.insert(key, val);
    }

    pub(crate) fn collect_effective(&self) -> HashMap<String, Option<String>> {
        let mut chain = Vec::with_capacity(self.depth as usize + 1);
        let mut cursor = Some(self);
        while let Some(node) = cursor {
            chain.push(&node.own);
            cursor = node.parent.as_deref();
        }
        let mut out = HashMap::new();
        for layer in chain.into_iter().rev() {
            for (k, v) in layer {
                out.insert(k.clone(), v.clone());
            }
        }
        out
    }
}

impl PartialEq for CustomPropMap {
    fn eq(&self, other: &Self) -> bool {
        match (&self.parent, &other.parent) {
            (None, None) => self.own == other.own,
            (Some(pa), Some(pb)) if Rc::ptr_eq(pa, pb) => self.own == other.own,
            _ => self.collect_effective() == other.collect_effective(),
        }
    }
}

impl Eq for CustomPropMap {}

fn registry_needs_child_copy(
    parent: Option<&Rc<CustomPropMap>>,
    registry: &HashMap<String, PropertyDef>,
) -> bool {
    if registry.is_empty() {
        return false;
    }
    match parent {
        Some(p) => registry.iter().any(|(name, def)| {
            (!def.inherits && (p.contains_key(name) || def.initial_value.is_some()))
                || (!p.contains_key(name) && def.initial_value.is_some())
        }),
        None => registry.values().any(|def| def.initial_value.is_some()),
    }
}

/// Resolves an element's shared [`CustomPropMap`] given optional parent map, registered
/// `@property` descriptors, and winning local `--*` declarations (in cascade order).
pub(crate) fn resolve_custom_props(
    parent: Option<&Rc<CustomPropMap>>,
    registry: &HashMap<String, PropertyDef>,
    local_custom_decls: &[(&str, &str)],
    empty_map: &Rc<CustomPropMap>,
) -> Rc<CustomPropMap> {
    if local_custom_decls.is_empty() && !registry_needs_child_copy(parent, registry) {
        return parent.map_or_else(|| Rc::clone(empty_map), Rc::clone);
    }

    let parent_ref = parent.map(Rc::as_ref);
    let raw_locals = collect_raw_locals(parent_ref, registry, local_custom_decls);
    let mut any_var = false;
    for v in raw_locals.values() {
        if v.as_deref().is_some_and(contains_var_ascii) {
            any_var = true;
            break;
        }
    }

    // [Perf Why]: Elements overriding a few vars without `@property` share parent `:root` via Rc.
    if registry.is_empty() {
        return resolve_unregistered_custom_props(parent, &raw_locals, any_var);
    }

    let mut base = inherit_from_parent(parent_ref, registry);
    for (&k, v) in &raw_locals {
        base.insert(k.to_owned(), v.clone());
    }

    let snapshot = any_var.then(|| base.clone());
    let mut resolved_locals = VarMemo::new();
    let mut keys: Vec<&str> = raw_locals.keys().copied().collect();
    keys.sort_unstable();
    if let Some(snap) = snapshot.as_ref() {
        resolve_cyclic_registered_fallbacks(
            keys.iter().copied(),
            snap,
            parent_ref,
            registry,
            &mut resolved_locals,
        );
    }
    let reg_ctx = (!registry.is_empty()).then_some((registry, parent_ref));
    for name in keys {
        let evaluated = match snapshot.as_ref() {
            Some(snap) => {
                let mut visiting = Vec::new();
                var_eval::eval_custom_prop_entry_with_reg(
                    name,
                    snap,
                    &mut visiting,
                    &mut resolved_locals,
                    reg_ctx,
                )
            }
            None => raw_locals.get(name).cloned().unwrap_or(None),
        };
        let validated = validate_local_custom_prop(name, evaluated, parent_ref, registry);
        base.insert(name.to_owned(), validated);
    }

    Rc::new(base)
}

fn resolve_unregistered_custom_props(
    parent: Option<&Rc<CustomPropMap>>,
    raw_locals: &HashMap<&str, Option<String>>,
    any_var: bool,
) -> Rc<CustomPropMap> {
    let mut own = HashMap::with_capacity(raw_locals.len());
    for (&k, v) in raw_locals {
        own.insert(k.to_owned(), v.clone());
    }
    let base = match parent {
        Some(p) => CustomPropMap::with_parent(Rc::clone(p), own),
        None => CustomPropMap {
            parent: None,
            depth: 0,
            own,
        },
    };
    if !any_var {
        return Rc::new(base);
    }
    let mut resolved_own = HashMap::with_capacity(raw_locals.len());
    let mut memo = VarMemo::new();
    let mut keys: Vec<&str> = raw_locals.keys().copied().collect();
    keys.sort_unstable();
    premark_cyclic_custom_props(keys.iter().copied(), &base, &mut memo);
    for name in keys {
        let mut visiting = Vec::new();
        let evaluated = eval_custom_prop_entry(name, &base, &mut visiting, &mut memo);
        resolved_own.insert(name.to_owned(), evaluated);
    }
    Rc::new(match parent {
        Some(p) => CustomPropMap::with_parent(Rc::clone(p), resolved_own),
        None => CustomPropMap {
            parent: None,
            depth: 0,
            own: resolved_own,
        },
    })
}

fn resolve_cyclic_registered_fallbacks<'a>(
    keys: impl IntoIterator<Item = &'a str>,
    snap: &CustomPropMap,
    parent_ref: Option<&CustomPropMap>,
    registry: &HashMap<String, PropertyDef>,
    resolved_locals: &mut VarMemo,
) {
    premark_cyclic_custom_props(keys, snap, resolved_locals);
    let cyclic_names: Vec<String> = resolved_locals.keys().cloned().collect();
    for cyc_name in cyclic_names {
        if registry.contains_key(&cyc_name) {
            let fallback = validate_local_custom_prop(&cyc_name, None, parent_ref, registry);
            resolved_locals.insert(cyc_name, (fallback, 0));
        }
    }
}

fn collect_raw_locals<'a>(
    parent: Option<&CustomPropMap>,
    registry: &HashMap<String, PropertyDef>,
    local_custom_decls: &[(&'a str, &'a str)],
) -> HashMap<&'a str, Option<String>> {
    let mut raw_locals: HashMap<&'a str, Option<String>> =
        HashMap::with_capacity(local_custom_decls.len());
    for &(name, val) in local_custom_decls {
        let trimmed = val.trim();
        let entry = if trimmed.eq_ignore_ascii_case("inherit") {
            parent.and_then(|p| p.get(name)).cloned().unwrap_or(None)
        } else if trimmed.eq_ignore_ascii_case("initial") {
            registry.get(name).and_then(|def| {
                def.initial_value
                    .as_deref()
                    .map(|init| canonicalize_registered_value(&def.syntax, init))
            })
        } else if trimmed.eq_ignore_ascii_case("unset")
            || trimmed.eq_ignore_ascii_case("revert")
            || trimmed.eq_ignore_ascii_case("revert-layer")
        {
            inherited_or_initial_prop(name, parent, registry)
        } else if trimmed.is_empty() && val.is_empty() {
            None
        } else {
            Some(val.to_owned())
        };
        raw_locals.insert(name, entry);
    }
    raw_locals
}

fn inherited_or_initial_prop(
    name: &str,
    parent: Option<&CustomPropMap>,
    registry: &HashMap<String, PropertyDef>,
) -> Option<String> {
    let Some(def) = registry.get(name) else {
        return parent.and_then(|p| p.get(name)).cloned().unwrap_or(None);
    };
    let init_canon = def
        .initial_value
        .as_deref()
        .map(|init| canonicalize_registered_value(&def.syntax, init));
    if def.inherits {
        parent
            .and_then(|p| p.get(name))
            .cloned()
            .unwrap_or(init_canon)
    } else {
        init_canon
    }
}

fn validate_local_custom_prop(
    name: &str,
    evaluated: Option<String>,
    parent: Option<&CustomPropMap>,
    registry: &HashMap<String, PropertyDef>,
) -> Option<String> {
    let Some(def) = registry.get(name) else {
        return evaluated;
    };
    if let Some(ref s) = evaluated {
        if validate_registered_syntax(&def.syntax, s) {
            return Some(canonicalize_registered_value(&def.syntax, s));
        }
    }
    let init_canon = def
        .initial_value
        .as_deref()
        .map(|init| canonicalize_registered_value(&def.syntax, init));
    if def.inherits {
        parent
            .and_then(|p| p.get(name))
            .cloned()
            .unwrap_or(init_canon)
    } else {
        init_canon
    }
}

/// Expands all `var(--name[, fallback])` calls in a standard property value.
/// Returns `None` if a `var()` triggers IACVT (missing/cyclic without fallback, or invalid fallback).
pub(crate) fn substitute_var_refs(raw: &str, props: &CustomPropMap) -> Option<String> {
    if !contains_var_ascii(raw) {
        return Some(raw.to_owned());
    }
    let mut visiting = Vec::new();
    let mut memo = HashMap::new();
    expand_var_string(raw, props, &mut visiting, 0, None, &mut memo)
}

/// Expands `var()` calls while keeping variables matching `should_preserve` verbatim.
pub(crate) fn substitute_var_refs_preserving(
    raw: &str,
    props: &CustomPropMap,
    should_preserve: fn(&str) -> bool,
) -> Option<String> {
    if !contains_var_ascii(raw) {
        return Some(raw.to_owned());
    }
    let mut visiting = Vec::new();
    let mut memo = HashMap::new();
    expand_var_string(
        raw,
        props,
        &mut visiting,
        0,
        Some(should_preserve),
        &mut memo,
    )
}

/// Returns `true` for bridge-managed pointer CSS variables kept symbolic until paint resolution.
#[inline]
pub(crate) fn is_krui_pointer_var(name: &str) -> bool {
    name.starts_with("--krui-pointer-") || name.starts_with("--krui-hover-")
}

fn inherit_from_parent(
    parent: Option<&CustomPropMap>,
    registry: &HashMap<String, PropertyDef>,
) -> CustomPropMap {
    let mut out = CustomPropMap::new();
    if let Some(p) = parent {
        for (k, v) in p.collect_effective() {
            let inherits = registry.get(&k).is_none_or(|d| d.inherits);
            if inherits {
                out.insert(k, v);
            }
        }
    }
    for (name, def) in registry {
        if (!def.inherits || parent.is_none()) && !out.contains_key(name) {
            if let Some(ref init) = def.initial_value {
                out.insert(
                    name.clone(),
                    Some(canonicalize_registered_value(&def.syntax, init)),
                );
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_prop_map_shares_parent_and_shadows_none() {
        let empty = Rc::new(CustomPropMap::new());
        let reg = HashMap::new();
        let mut root = CustomPropMap::new();
        for i in 0..200 {
            root.insert(format!("--tok-{i}"), Some(format!("{i}px")));
        }
        let root_rc = Rc::new(root);

        let child = resolve_custom_props(Some(&root_rc), &reg, &[("--tok-5", "999px")], &empty);
        assert_eq!(child.own.len(), 1);
        assert_eq!(child.get("--tok-5"), Some(&Some("999px".to_owned())));
        assert_eq!(child.get("--tok-199"), Some(&Some("199px".to_owned())));

        let unset = resolve_custom_props(Some(&child), &reg, &[("--tok-5", "")], &empty);
        assert_eq!(unset.own.len(), 1);
        assert_eq!(unset.get("--tok-5"), Some(&None));
        assert_eq!(
            substitute_var_refs("var(--tok-5, fallback)", &unset),
            Some(" fallback".to_owned())
        );

        let var_child = resolve_custom_props(
            Some(&root_rc),
            &reg,
            &[("--derived", "var(--tok-7)")],
            &empty,
        );
        assert_eq!(var_child.own.len(), 1);
        assert_eq!(var_child.get("--derived"), Some(&Some("7px".to_owned())));
    }

    #[test]
    fn custom_prop_map_flattens_past_max_depth() {
        let empty = Rc::new(CustomPropMap::new());
        let reg = HashMap::new();
        let mut cur = resolve_custom_props(None, &reg, &[("--v0", "base")], &empty);
        for d in 1..=(MAX_CUSTOM_PROP_DEPTH as usize + 1) {
            let name = format!("--v{d}");
            let val = format!("{d}");
            cur = resolve_custom_props(Some(&cur), &reg, &[(&name, &val)], &empty);
        }
        assert_eq!(cur.depth, 0);
        assert_eq!(cur.get("--v0"), Some(&Some("base".to_owned())));
    }

    #[test]
    fn round8_token_boundaries_and_comment_escapes() {
        let mut map = CustomPropMap::new();
        map.insert("--x".to_owned(), Some("10px".to_owned()));
        map.insert("--a\\\"".to_owned(), Some("7px".to_owned()));
        map.insert("--a\\ ".to_owned(), Some("8px".to_owned()));
        map.insert("--ab".to_owned(), Some("99px".to_owned()));
        assert_eq!(
            substitute_var_refs("가var(--x)", &map),
            Some("가var(--x)".to_owned())
        );
        assert_eq!(
            substitute_var_refs("\\\\var(--x)", &map),
            Some("\\\\var(--x)".to_owned())
        );
        assert_eq!(
            substitute_var_refs("a\\)var(--x)", &map),
            Some("a\\)var(--x)".to_owned())
        );
        assert_eq!(
            substitute_var_refs("가url(a var(--x))", &map),
            Some("가url(a 10px)".to_owned())
        );
        assert_eq!(
            substitute_var_refs("url(a/*,b) var(--x)", &map),
            Some("url(a/*,b) 10px".to_owned())
        );
        assert_eq!(
            substitute_var_refs("var(--a\\\"/*c*/, 99px)", &map),
            Some("7px".to_owned())
        );
        assert_eq!(
            substitute_var_refs("var(--a\\ , 99px)", &map),
            Some("8px".to_owned())
        );
        assert_eq!(
            substitute_var_refs("var(/*c*/--x)", &map),
            Some("10px".to_owned())
        );
        assert_eq!(
            substitute_var_refs("var( /*c*/ --x)", &map),
            Some("10px".to_owned())
        );
        assert_eq!(substitute_var_refs("var(--a/*c*/b, 99px)", &map), None);
    }

    #[test]
    fn round8_depth_memo_and_percentage_syntax() {
        let mut map = CustomPropMap::new();
        map.insert("--leaf".to_owned(), Some("10px".to_owned()));
        map.insert("--d0".to_owned(), Some("var(--leaf)".to_owned()));
        for i in 1..=32 {
            map.insert(format!("--d{i}"), Some(format!("var(--d{})", i - 1)));
        }
        assert!(!validate_registered_syntax("<percentage>", "NaN%"));
        assert!(!validate_registered_syntax("<percentage>", "10 %"));
        assert!(validate_registered_syntax("<percentage>", "12.5%"));
        let mut memo = VarMemo::new();
        assert_eq!(
            eval_custom_prop_entry("--d10", &map, &mut Vec::new(), &mut memo),
            Some("10px".to_owned())
        );
        assert_eq!(
            expand_var_string("var(--d10)", &map, &mut Vec::new(), 20, None, &mut memo),
            Some("10px".to_owned())
        );
        assert_eq!(
            expand_var_string("var(--d10)", &map, &mut Vec::new(), 21, None, &mut memo),
            None
        );
        assert_eq!(
            eval_custom_prop_entry("--d31", &map, &mut Vec::new(), &mut memo),
            Some("10px".to_owned())
        );
        assert_eq!(
            eval_custom_prop_entry("--d32", &map, &mut Vec::new(), &mut memo),
            None
        );
    }
}
