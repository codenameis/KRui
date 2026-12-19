//! CSS Custom Properties (`--*`), `@property` typed syntax registration, `var(--name, fallback)`,
//! cycle detection, and IACVT resolution.

use crate::calc_expr::{
    parse_angle_deg, parse_dim_value, parse_duration_ms, parse_length_px, parse_number_expr,
    CalcEvalCtx,
};
use crate::color_parse::{parse_color_with_ctx, ColorCtx};
use crate::rule_index::PropertyDef;
use std::collections::HashMap;
use std::rc::Rc;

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
        let mut own = HashMap::with_capacity(raw_locals.len());
        for (&k, v) in &raw_locals {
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
        let mut memo = HashMap::new();
        for &name in raw_locals.keys() {
            let mut visiting = Vec::new();
            let evaluated = eval_custom_prop_entry(name, &base, &mut visiting, &mut memo);
            resolved_own.insert(name.to_owned(), evaluated);
        }
        return Rc::new(match parent {
            Some(p) => CustomPropMap::with_parent(Rc::clone(p), resolved_own),
            None => CustomPropMap {
                parent: None,
                depth: 0,
                own: resolved_own,
            },
        });
    }

    let mut base = inherit_from_parent(parent_ref, registry);
    for (&k, v) in &raw_locals {
        base.insert(k.to_owned(), v.clone());
    }

    let snapshot = any_var.then(|| base.clone());
    let mut resolved_locals: HashMap<String, Option<String>> = HashMap::new();
    for (&name, raw_opt) in &raw_locals {
        let evaluated = match snapshot.as_ref() {
            Some(snap) => {
                let mut visiting = Vec::new();
                eval_custom_prop_entry(name, snap, &mut visiting, &mut resolved_locals)
            }
            None => raw_opt.clone(),
        };
        let validated = validate_local_custom_prop(name, evaluated, parent_ref, registry);
        base.insert(name.to_owned(), validated);
    }

    Rc::new(base)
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
    expand_var_string(raw, props, &mut visiting, 0, None)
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
    expand_var_string(raw, props, &mut visiting, 0, Some(should_preserve))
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

fn eval_custom_prop_entry(
    name: &str,
    snapshot: &CustomPropMap,
    visiting: &mut Vec<String>,
    memo: &mut HashMap<String, Option<String>>,
) -> Option<String> {
    if let Some(cached) = memo.get(name) {
        return cached.clone();
    }
    if visiting.iter().any(|v| v == name) {
        return None;
    }
    let raw = match snapshot.get(name) {
        Some(Some(s)) => s.clone(),
        _ => return None,
    };
    visiting.push(name.to_owned());
    let res = expand_var_string(&raw, snapshot, visiting, 0, None);
    visiting.pop();
    memo.insert(name.to_owned(), res.clone());
    res
}

fn expand_var_string(
    input: &str,
    props: &CustomPropMap,
    visiting: &mut Vec<String>,
    depth: usize,
    should_preserve: Option<fn(&str) -> bool>,
) -> Option<String> {
    if depth > 32 {
        return None;
    }
    let mut out = String::with_capacity(input.len());
    let mut i = 0_usize;
    let bytes = input.as_bytes();
    while i < bytes.len() {
        if let Some(open_paren) = match_var_call_at(input, i) {
            let close_paren = find_matching_paren(input, open_paren)?;
            let inner = &input[open_paren + 1..close_paren];
            let expanded = eval_var_call(inner, props, visiting, depth + 1, should_preserve)?;
            out.push_str(&expanded);
            i = close_paren + 1;
        } else {
            let ch = input[i..].chars().next()?;
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    Some(out)
}

fn eval_var_call(
    inner: &str,
    props: &CustomPropMap,
    visiting: &mut Vec<String>,
    depth: usize,
    should_preserve: Option<fn(&str) -> bool>,
) -> Option<String> {
    let (var_name_raw, fallback_opt) = split_first_comma(inner);
    let var_name = var_name_raw.trim();
    if !var_name.starts_with("--") {
        return None;
    }
    if should_preserve.is_some_and(|pred| pred(var_name)) {
        return Some(format!("var({inner})"));
    }
    if visiting.iter().any(|v| v == var_name) {
        return None;
    }
    if let Some(Some(val)) = props.get(var_name) {
        visiting.push(var_name.to_owned());
        let expanded = expand_var_string(val, props, visiting, depth, should_preserve);
        visiting.pop();
        if let Some(s) = expanded {
            return Some(s);
        }
    }
    match fallback_opt {
        Some(fb) => expand_var_string(fb, props, visiting, depth, should_preserve),
        None => None,
    }
}

fn canonicalize_registered_value(syntax: &str, value: &str) -> String {
    let syn = syntax.trim();
    if syn == "*" {
        return value.to_owned();
    }
    let mut accepts_length = false;
    let mut accepts_number = false;
    for branch in syn.split('|') {
        let token = branch.trim().trim_end_matches(['+', '#']);
        match token {
            "*" => return value.to_owned(),
            "<length>" | "<length-percentage>" => accepts_length = true,
            "<number>" | "<integer>" => accepts_number = true,
            _ => {}
        }
    }
    if accepts_length && !accepts_number {
        if let Ok(num) = value.trim().parse::<f32>() {
            if num == 0.0 {
                return "0px".to_owned();
            }
        }
    }
    value.to_owned()
}

fn validate_registered_syntax(syntax: &str, value: &str) -> bool {
    let syn = syntax.trim();
    if syn == "*" {
        return !value.is_empty();
    }
    for branch in syn.split('|') {
        let token = branch.trim().trim_end_matches(['+', '#']);
        let matched = match token {
            "*" => !value.is_empty(),
            "<color>" => parse_color_with_ctx(value, ColorCtx::default()).is_some(),
            "<length>" => parse_length_px(value, CalcEvalCtx::default()).is_some(),
            "<length-percentage>" => {
                parse_dim_value(value, CalcEvalCtx::default()).is_some_and(|d| {
                    !matches!(
                        d,
                        crate::calc_expr::CssDimValue::Auto | crate::calc_expr::CssDimValue::None
                    )
                })
            }
            "<percentage>" => value
                .trim()
                .strip_suffix('%')
                .and_then(|s| s.trim().parse::<f32>().ok())
                .is_some(),
            "<number>" => parse_number_expr(value, CalcEvalCtx::default()).is_some(),
            "<integer>" => value.trim().parse::<i64>().is_ok(),
            "<angle>" => parse_angle_deg(value).is_some(),
            "<time>" => parse_duration_ms(value).is_some(),
            _ => true,
        };
        if matched {
            return true;
        }
    }
    false
}

pub(crate) fn contains_var_ascii(s: &str) -> bool {
    let b = s.as_bytes();
    b.windows(4).any(|w| {
        w[0].eq_ignore_ascii_case(&b'v')
            && w[1].eq_ignore_ascii_case(&b'a')
            && w[2].eq_ignore_ascii_case(&b'r')
            && w[3] == b'('
    })
}

fn match_var_call_at(s: &str, pos: usize) -> Option<usize> {
    let b = s.as_bytes();
    if pos + 4 > b.len() {
        return None;
    }
    if !(b[pos].eq_ignore_ascii_case(&b'v')
        && b[pos + 1].eq_ignore_ascii_case(&b'a')
        && b[pos + 2].eq_ignore_ascii_case(&b'r')
        && b[pos + 3] == b'(')
    {
        return None;
    }
    let prev_ok =
        pos == 0 || !matches!(b[pos - 1], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_');
    prev_ok.then_some(pos + 3)
}

fn find_matching_paren(s: &str, open_pos: usize) -> Option<usize> {
    let mut depth = 0_u32;
    let mut quote: Option<u8> = None;
    let bytes = s.as_bytes();
    let mut i = open_pos;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'(' => depth += 1,
                b')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn split_first_comma(s: &str) -> (&str, Option<&str>) {
    let mut depth = 0_u32;
    let mut quote: Option<u8> = None;
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                b',' if depth == 0 => return (&s[..i], Some(&s[i + 1..])),
                _ => {}
            }
        }
        i += 1;
    }
    (s, None)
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
}
