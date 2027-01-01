//! Expression evaluator, design-time state seeding, and Studio State drawer mutations.

use crate::workspace_index::{SeedLiteral, SiblingRsMeta};
use krui_htmlx_parser::{
    BinOp, ComponentIr, ElementIr, Expr, ParsedTemplate, TemplateNode, TextPart,
};
use std::collections::{BTreeMap, BTreeSet};

const DEFAULT_EACH_ITEMS: usize = 2;
const MAX_DESIGN_EACH_COUNT: usize = 64;
const MAX_PATH_DEPTH: usize = 16;

/// Dynamic runtime value held inside the preview state store.
#[derive(Clone, Debug, PartialEq)]
pub enum PreviewValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<PreviewValue>),
    Object(BTreeMap<String, PreviewValue>),
}

impl PreviewValue {
    #[must_use]
    pub fn as_bool(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Int(i) => *i != 0,
            Self::Float(f) => *f != 0.0,
            Self::Str(s) => !s.is_empty() && s != "false" && s != "0",
            Self::List(items) => !items.is_empty(),
            Self::Object(map) => !map.is_empty(),
        }
    }

    #[must_use]
    pub fn to_display_string(&self) -> String {
        match self {
            Self::Bool(b) => b.to_string(),
            Self::Int(i) => i.to_string(),
            Self::Float(f) => format!("{f}"),
            Self::Str(s) => s.clone(),
            Self::List(items) => format!("[{} items]", items.len()),
            Self::Object(_) => "{...}".to_string(),
        }
    }

    #[must_use]
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Bool(_) => "bool",
            Self::Int(_) => "int",
            Self::Float(_) => "float",
            Self::Str(_) => "string",
            Self::List(_) => "list",
            Self::Object(_) => "object",
        }
    }
}

/// Snapshot of a field exposed in the VS Code Studio State drawer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StudioFieldSnapshot {
    pub name: String,
    pub kind: String,
    pub role: String,
    pub value: String,
    pub writable: bool,
    pub list_len: Option<usize>,
}

/// Scoped state store backing standalone `.htmlx` rendering and live State drawer edits.
#[derive(Clone, Debug, Default)]
pub struct PreviewStateStore {
    values: BTreeMap<String, PreviewValue>,
    roles: BTreeMap<String, String>,
    list_templates: BTreeMap<String, BTreeMap<String, PreviewValue>>,
    actions: Vec<String>,
    next_item_seq: usize,
}

impl PreviewStateStore {
    /// Seeds defaults from sibling `.rs` metadata and synthesizes missing `.htmlx` bindings.
    #[must_use]
    pub fn seed(template: &ParsedTemplate, rs_meta: &SiblingRsMeta) -> Self {
        let mut store = Self {
            actions: rs_meta.actions.clone(),
            ..Self::default()
        };
        for prop in &rs_meta.prop_fields {
            store.roles.insert(prop.clone(), "prop".to_string());
        }
        for (path, lit) in &rs_meta.scalar_defaults {
            let val = match lit {
                SeedLiteral::Bool(b) => PreviewValue::Bool(*b),
                SeedLiteral::Int(i) => PreviewValue::Int(*i),
                SeedLiteral::Float(f) => PreviewValue::Float(*f),
                SeedLiteral::Str(s) => PreviewValue::Str(s.clone()),
            };
            store.set_path(path, val);
        }
        let mut loop_vars = BTreeSet::new();
        seed_from_element(&template.root, &mut loop_vars, &mut store, 0);
        if store.values.contains_key("svg_src") || store.values.contains_key("icon_src") {
            let needs_default_name = store
                .values
                .get("name")
                .is_none_or(|v| v.to_display_string().trim().is_empty());
            if needs_default_name && store.roles.contains_key("name") {
                store.values.insert(
                    "name".to_string(),
                    PreviewValue::Str("sparkles".to_string()),
                );
            }
            derive_control_icon_props(&mut store.values);
        }
        store
    }

    /// Evaluates `expr` against top-level store values plus optional `props` and `loop_scope`.
    #[must_use]
    pub fn eval_expr(
        &self,
        expr: &Expr,
        props: &BTreeMap<String, PreviewValue>,
        loop_scope: &BTreeMap<String, PreviewValue>,
    ) -> PreviewValue {
        match expr {
            Expr::Bool(b) => PreviewValue::Bool(*b),
            Expr::Int(i) => PreviewValue::Int(*i),
            Expr::Float(f) => PreviewValue::Float(*f),
            Expr::Str(s) => PreviewValue::Str(s.clone()),
            Expr::Not(inner) => {
                PreviewValue::Bool(!self.eval_expr(inner, props, loop_scope).as_bool())
            }
            Expr::Binary { op, lhs, rhs } => {
                let l = self.eval_expr(lhs, props, loop_scope);
                let r = self.eval_expr(rhs, props, loop_scope);
                eval_binary(*op, &l, &r)
            }
            Expr::Path(parts) => self
                .lookup_path(parts, props, loop_scope)
                .unwrap_or(PreviewValue::Str(String::new())),
        }
    }

    /// Evaluates a sequence of text/interpolation parts into a single string.
    #[must_use]
    pub fn eval_text_parts(
        &self,
        parts: &[TextPart],
        props: &BTreeMap<String, PreviewValue>,
        loop_scope: &BTreeMap<String, PreviewValue>,
    ) -> String {
        let mut out = String::new();
        for part in parts {
            match part {
                TextPart::Literal(s) => out.push_str(s),
                TextPart::Expr(expr) => {
                    out.push_str(&self.eval_expr(expr, props, loop_scope).to_display_string())
                }
            }
        }
        out
    }

    /// Mutates a dotted field path from the Studio State drawer or two-way `bind:*` input.
    pub fn mutate_field(&mut self, path: &str, kind: &str, raw: &str) -> bool {
        let next = match kind {
            "bool" => PreviewValue::Bool(matches!(
                raw.trim().to_ascii_lowercase().as_str(),
                "true" | "1" | "on"
            )),
            "int" => {
                let Ok(v) = raw.trim().parse::<i64>() else {
                    return false;
                };
                PreviewValue::Int(v)
            }
            "float" => {
                let Ok(v) = raw.trim().parse::<f64>() else {
                    return false;
                };
                if !v.is_finite() {
                    return false;
                }
                PreviewValue::Float(v)
            }
            _ => PreviewValue::Str(raw.to_string()),
        };
        self.set_path(path, next);
        true
    }

    /// Appends one synthesized item to a list field used by `<template each>`.
    pub fn push_list_item(&mut self, path: &str) -> bool {
        let schema = self.list_templates.get(path).cloned().unwrap_or_default();
        let next_seq = self.next_item_seq.saturating_add(1);
        let Some(PreviewValue::List(items)) = self.get_path_mut(path) else {
            return false;
        };
        if items.len() >= MAX_DESIGN_EACH_COUNT {
            return false;
        }
        items.push(make_sample_item(next_seq, &schema));
        self.next_item_seq = next_seq;
        true
    }

    /// Pops the trailing item from a list field used by `<template each>`.
    pub fn pop_list_item(&mut self, path: &str) -> bool {
        let Some(PreviewValue::List(items)) = self.get_path_mut(path) else {
            return false;
        };
        items.pop().is_some()
    }

    /// Builds Studio State drawer field snapshots in deterministic order.
    #[must_use]
    pub fn field_snapshots(&self) -> Vec<StudioFieldSnapshot> {
        let mut out = Vec::new();
        for (name, val) in &self.values {
            collect_snapshots(name, val, &self.roles, &mut out);
        }
        out
    }

    #[must_use]
    pub fn actions(&self) -> &[String] {
        &self.actions
    }

    pub fn set_path(&mut self, path: &str, value: PreviewValue) {
        let segs: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
        if segs.len() > MAX_PATH_DEPTH {
            return;
        }
        let Some((first, rest)) = segs.split_first() else {
            return;
        };
        if rest.is_empty() {
            self.values.insert((*first).to_string(), value);
            return;
        }
        let mut cur = self
            .values
            .entry((*first).to_string())
            .or_insert_with(|| PreviewValue::Object(BTreeMap::new()));
        for (idx, seg) in rest.iter().enumerate() {
            let is_last = idx + 1 == rest.len();
            if !matches!(cur, PreviewValue::Object(_)) {
                *cur = PreviewValue::Object(BTreeMap::new());
            }
            let PreviewValue::Object(map) = cur else {
                return;
            };
            if is_last {
                map.insert((*seg).to_string(), value);
                return;
            }
            cur = map
                .entry((*seg).to_string())
                .or_insert_with(|| PreviewValue::Object(BTreeMap::new()));
        }
    }

    fn ensure_missing_path(&mut self, parts: &[String], default: PreviewValue) {
        if self.lookup_from_map(&self.values, parts).is_some() {
            return;
        }
        self.set_path(&parts.join("."), default);
    }

    fn lookup_path(
        &self,
        parts: &[String],
        props: &BTreeMap<String, PreviewValue>,
        loop_scope: &BTreeMap<String, PreviewValue>,
    ) -> Option<PreviewValue> {
        if let Some(v) = self.lookup_from_map(loop_scope, parts) {
            return Some(v);
        }
        if let Some(v) = self.lookup_from_map(props, parts) {
            return Some(v);
        }
        self.lookup_from_map(&self.values, parts)
    }

    fn lookup_from_map(
        &self,
        root: &BTreeMap<String, PreviewValue>,
        parts: &[String],
    ) -> Option<PreviewValue> {
        let (first, rest) = parts.split_first()?;
        let mut cur = root.get(first)?;
        for seg in rest {
            let PreviewValue::Object(map) = cur else {
                return None;
            };
            cur = map.get(seg)?;
        }
        Some(cur.clone())
    }

    fn get_path_mut(&mut self, path: &str) -> Option<&mut PreviewValue> {
        let segs: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
        let (first, rest) = segs.split_first()?;
        let mut cur = self.values.get_mut(*first)?;
        for seg in rest {
            let PreviewValue::Object(map) = cur else {
                return None;
            };
            cur = map.get_mut(*seg)?;
        }
        Some(cur)
    }
}

/// Applies `krui_controls::icons::resolve_icon_src` for `<ui-button>`/`<ui-icon>` props in preview.
pub fn derive_control_icon_props(props: &mut BTreeMap<String, PreviewValue>) {
    let icon_val = props
        .get("icon")
        .or_else(|| props.get("name"))
        .map(PreviewValue::to_display_string)
        .unwrap_or_default();
    if let Some(resolved) = krui_controls::icons::resolve_icon_src(&icon_val) {
        props.insert("icon_src".to_string(), PreviewValue::Str(resolved.clone()));
        props.insert("svg_src".to_string(), PreviewValue::Str(resolved));
        props.insert("has_icon_svg".to_string(), PreviewValue::Bool(true));
    } else {
        props
            .entry("has_icon_svg".to_string())
            .or_insert(PreviewValue::Bool(false));
    }
}

fn eval_binary(op: BinOp, lhs: &PreviewValue, rhs: &PreviewValue) -> PreviewValue {
    let b = match op {
        BinOp::Or => lhs.as_bool() || rhs.as_bool(),
        BinOp::And => lhs.as_bool() && rhs.as_bool(),
        BinOp::Eq => values_equal(lhs, rhs),
        BinOp::Ne => !values_equal(lhs, rhs),
        BinOp::Lt => compare_values(lhs, rhs) == Some(std::cmp::Ordering::Less),
        BinOp::Le => matches!(
            compare_values(lhs, rhs),
            Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
        ),
        BinOp::Gt => compare_values(lhs, rhs) == Some(std::cmp::Ordering::Greater),
        BinOp::Ge => matches!(
            compare_values(lhs, rhs),
            Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)
        ),
    };
    PreviewValue::Bool(b)
}

fn values_equal(lhs: &PreviewValue, rhs: &PreviewValue) -> bool {
    match (lhs, rhs) {
        (PreviewValue::Bool(a), PreviewValue::Bool(b)) => a == b,
        (PreviewValue::Int(a), PreviewValue::Int(b)) => a == b,
        (PreviewValue::Float(a), PreviewValue::Float(b)) => (a - b).abs() < 1e-6,
        (PreviewValue::Int(a), PreviewValue::Float(b)) => (*a as f64 - b).abs() < 1e-6,
        (PreviewValue::Float(a), PreviewValue::Int(b)) => (a - *b as f64).abs() < 1e-6,
        (PreviewValue::Str(a), PreviewValue::Str(b)) => a == b,
        _ => lhs.to_display_string() == rhs.to_display_string(),
    }
}

fn compare_values(lhs: &PreviewValue, rhs: &PreviewValue) -> Option<std::cmp::Ordering> {
    match (lhs, rhs) {
        (PreviewValue::Int(a), PreviewValue::Int(b)) => Some(a.cmp(b)),
        (PreviewValue::Float(a), PreviewValue::Float(b)) => a.partial_cmp(b),
        (PreviewValue::Int(a), PreviewValue::Float(b)) => (*a as f64).partial_cmp(b),
        (PreviewValue::Float(a), PreviewValue::Int(b)) => a.partial_cmp(&(*b as f64)),
        (PreviewValue::Str(a), PreviewValue::Str(b)) => Some(a.cmp(b)),
        _ => None,
    }
}

fn seed_from_element(
    el: &ElementIr,
    loop_vars: &mut BTreeSet<String>,
    store: &mut PreviewStateStore,
    depth: usize,
) {
    for (_, expr) in &el.attrs.bound_attrs {
        seed_from_expr(expr, loop_vars, store, PreviewValue::Str(String::new()));
    }
    for (_, expr) in &el.attrs.class_toggles {
        seed_from_expr(expr, loop_vars, store, PreviewValue::Bool(false));
    }
    for (var_name, expr) in &el.attrs.css_vars {
        let lower = var_name.to_ascii_lowercase();
        let default = if lower.contains("deg") {
            "240deg"
        } else if lower.contains("pct") || lower.contains("percent") || lower.contains("progress") {
            "64%"
        } else {
            "16px"
        };
        seed_from_expr(
            expr,
            loop_vars,
            store,
            PreviewValue::Str(default.to_string()),
        );
    }
    for bind in &el.attrs.two_way_binds {
        let default = match bind.kind {
            krui_htmlx_parser::TwoWayBindKind::Value => PreviewValue::Str(String::new()),
            krui_htmlx_parser::TwoWayBindKind::Checked => PreviewValue::Bool(false),
        };
        if bind.path.first().is_some_and(|r| !loop_vars.contains(r)) {
            store.ensure_missing_path(&bind.path, default);
        }
    }
    if let Some(parts) = &el.inline_text {
        seed_from_text_parts(parts, loop_vars, store);
    }
    seed_from_nodes(&el.children, loop_vars, store, depth + 1);
}

fn seed_from_component(
    comp: &ComponentIr,
    loop_vars: &mut BTreeSet<String>,
    store: &mut PreviewStateStore,
    depth: usize,
) {
    for (_, expr) in &comp.attrs.bound_attrs {
        seed_from_expr(expr, loop_vars, store, PreviewValue::Str(String::new()));
    }
    for (_, slot_nodes) in &comp.slots {
        seed_from_nodes(slot_nodes, loop_vars, store, depth + 1);
    }
}

fn seed_from_nodes(
    nodes: &[TemplateNode],
    loop_vars: &mut BTreeSet<String>,
    store: &mut PreviewStateStore,
    depth: usize,
) {
    let single_node = nodes.len() == 1;
    for node in nodes {
        match node {
            TemplateNode::Element(el) => seed_from_element(el, loop_vars, store, depth),
            TemplateNode::Component(comp) => seed_from_component(comp, loop_vars, store, depth),
            TemplateNode::If {
                cond,
                then_children,
                else_children,
                ..
            } => {
                // [Domain Why]: Root-only single-branch overlays (e.g. snackbar/dialog) default
                // visible in standalone preview so opening the widget shows its UI instead of blank.
                let cond_hint = if depth <= 1
                    && single_node
                    && else_children.is_empty()
                    && matches!(cond, Expr::Path(_))
                {
                    PreviewValue::Bool(true)
                } else {
                    PreviewValue::Bool(false)
                };
                seed_from_expr(cond, loop_vars, store, cond_hint);
                seed_from_nodes(then_children, loop_vars, store, depth + 1);
                seed_from_nodes(else_children, loop_vars, store, depth + 1);
            }
            TemplateNode::Each {
                item_var,
                list_expr,
                key_expr,
                children,
                design_count,
                ..
            } => {
                seed_each_list(
                    EachSeedSpec {
                        item_var,
                        list_expr,
                        key_expr,
                        children,
                        design_count: *design_count,
                    },
                    loop_vars,
                    store,
                );
            }
            TemplateNode::Text(parts, _) => seed_from_text_parts(parts, loop_vars, store),
            TemplateNode::Slot { .. } => {}
        }
    }
}

struct EachSeedSpec<'a> {
    item_var: &'a str,
    list_expr: &'a Expr,
    key_expr: &'a Expr,
    children: &'a [TemplateNode],
    design_count: Option<u32>,
}

fn seed_each_list(
    spec: EachSeedSpec<'_>,
    loop_vars: &mut BTreeSet<String>,
    store: &mut PreviewStateStore,
) {
    let mut item_fields = BTreeMap::new();
    collect_loop_subfields(spec.key_expr, spec.item_var, &mut item_fields);
    collect_loop_subfields_nodes(spec.children, spec.item_var, &mut item_fields);
    let count = spec
        .design_count
        .map_or(DEFAULT_EACH_ITEMS, |n| n as usize)
        .min(MAX_DESIGN_EACH_COUNT);
    if let Expr::Path(parts) = spec.list_expr
        && parts.first().is_some_and(|r| !loop_vars.contains(r))
    {
        let key_path = parts.join(".");
        store
            .list_templates
            .entry(key_path.clone())
            .or_insert_with(|| item_fields.clone());
        let mut items = Vec::with_capacity(count);
        for idx in 1..=count {
            items.push(make_sample_item(idx, &item_fields));
        }
        store.ensure_missing_path(parts, PreviewValue::List(items));
        store.next_item_seq = store.next_item_seq.max(count);
    }
    loop_vars.insert(spec.item_var.to_string());
    seed_from_nodes(spec.children, loop_vars, store, 2);
    loop_vars.remove(spec.item_var);
}

fn seed_from_text_parts(
    parts: &[TextPart],
    loop_vars: &BTreeSet<String>,
    store: &mut PreviewStateStore,
) {
    for part in parts {
        if let TextPart::Expr(expr) = part {
            let hint = match expr {
                Expr::Path(p) => p
                    .last()
                    .map_or_else(|| "Sample".to_string(), |s| friendly_field_placeholder(s)),
                _ => "Sample".to_string(),
            };
            seed_from_expr(expr, loop_vars, store, PreviewValue::Str(hint));
        }
    }
}

fn friendly_field_placeholder(leaf: &str) -> String {
    if leaf.len() <= 3 {
        return leaf.to_string();
    }
    let spaced = leaf.replace('_', " ");
    let mut chars = spaced.chars();
    let Some(first) = chars.next() else {
        return "Sample".to_string();
    };
    let mut out = String::with_capacity(spaced.len());
    out.push(first.to_ascii_uppercase());
    out.push_str(chars.as_str());
    out
}

fn seed_from_expr(
    expr: &Expr,
    loop_vars: &BTreeSet<String>,
    store: &mut PreviewStateStore,
    hint: PreviewValue,
) {
    match expr {
        Expr::Path(parts) => {
            if parts.first().is_some_and(|r| !loop_vars.contains(r)) {
                store.ensure_missing_path(parts, hint);
            }
        }
        Expr::Not(inner) => seed_from_expr(inner, loop_vars, store, PreviewValue::Bool(false)),
        Expr::Binary { op, lhs, rhs } => {
            if *op == BinOp::Eq {
                match (lhs.as_ref(), rhs.as_ref()) {
                    (Expr::Path(parts), Expr::Str(lit)) | (Expr::Str(lit), Expr::Path(parts))
                        if !lit.is_empty()
                            && parts.first().is_some_and(|r| !loop_vars.contains(r)) =>
                    {
                        store.ensure_missing_path(parts, PreviewValue::Str(lit.clone()));
                        return;
                    }
                    _ => {}
                }
            }
            if *op == BinOp::Ne
                && (matches!(lhs.as_ref(), Expr::Str(s) if s.is_empty())
                    || matches!(rhs.as_ref(), Expr::Str(s) if s.is_empty()))
            {
                // [Domain Why]: Skip seeding empty string on `x != ''` so inline text or
                // non-empty `== 'literal'` branches determine a visible default label.
                return;
            }
            let rhs_hint = literal_hint(rhs).or_else(|| literal_hint(lhs));
            let next_hint = match op {
                BinOp::And | BinOp::Or => PreviewValue::Bool(false),
                _ => rhs_hint.unwrap_or(PreviewValue::Int(0)),
            };
            seed_from_expr(lhs, loop_vars, store, next_hint.clone());
            seed_from_expr(rhs, loop_vars, store, next_hint);
        }
        Expr::Bool(_) | Expr::Int(_) | Expr::Float(_) | Expr::Str(_) => {}
    }
}

fn literal_hint(expr: &Expr) -> Option<PreviewValue> {
    match expr {
        Expr::Bool(_) => Some(PreviewValue::Bool(false)),
        Expr::Int(_) => Some(PreviewValue::Int(0)),
        Expr::Float(_) => Some(PreviewValue::Float(0.0)),
        Expr::Str(_) => Some(PreviewValue::Str(String::new())),
        _ => None,
    }
}

fn collect_loop_subfields(expr: &Expr, item_var: &str, out: &mut BTreeMap<String, PreviewValue>) {
    match expr {
        Expr::Path(parts)
            if parts.first().map(String::as_str) == Some(item_var) && parts.len() >= 2 =>
        {
            out.entry(parts[1].clone())
                .or_insert_with(|| PreviewValue::Str(parts[1].clone()));
        }
        Expr::Not(inner) => collect_loop_subfields(inner, item_var, out),
        Expr::Binary { lhs, rhs, .. } => {
            collect_loop_subfields(lhs, item_var, out);
            collect_loop_subfields(rhs, item_var, out);
        }
        _ => {}
    }
}

fn collect_loop_subfields_nodes(
    nodes: &[TemplateNode],
    item_var: &str,
    out: &mut BTreeMap<String, PreviewValue>,
) {
    for node in nodes {
        match node {
            TemplateNode::Element(el) => {
                for (_, e) in &el.attrs.bound_attrs {
                    collect_loop_subfields(e, item_var, out);
                }
                for (_, e) in &el.attrs.class_toggles {
                    collect_loop_subfields(e, item_var, out);
                }
                if let Some(parts) = &el.inline_text {
                    for p in parts {
                        if let TextPart::Expr(e) = p {
                            collect_loop_subfields(e, item_var, out);
                        }
                    }
                }
                collect_loop_subfields_nodes(&el.children, item_var, out);
            }
            TemplateNode::Component(comp) => {
                for (_, e) in &comp.attrs.bound_attrs {
                    collect_loop_subfields(e, item_var, out);
                }
                for (_, sn) in &comp.slots {
                    collect_loop_subfields_nodes(sn, item_var, out);
                }
            }
            TemplateNode::If {
                cond,
                then_children,
                else_children,
                ..
            } => {
                collect_loop_subfields(cond, item_var, out);
                collect_loop_subfields_nodes(then_children, item_var, out);
                collect_loop_subfields_nodes(else_children, item_var, out);
            }
            TemplateNode::Each {
                list_expr,
                key_expr,
                children,
                ..
            } => {
                collect_loop_subfields(list_expr, item_var, out);
                collect_loop_subfields(key_expr, item_var, out);
                collect_loop_subfields_nodes(children, item_var, out);
            }
            TemplateNode::Text(parts, _) => {
                for p in parts {
                    if let TextPart::Expr(e) = p {
                        collect_loop_subfields(e, item_var, out);
                    }
                }
            }
            TemplateNode::Slot { .. } => {}
        }
    }
}

fn make_sample_item(seq: usize, schema: &BTreeMap<String, PreviewValue>) -> PreviewValue {
    if schema.is_empty() {
        return PreviewValue::Str(format!("Item {seq}"));
    }
    let mut obj = BTreeMap::new();
    for field in schema.keys() {
        let val = if field == "id" {
            PreviewValue::Int(seq as i64)
        } else {
            PreviewValue::Str(format!("{field} {seq}"))
        };
        obj.insert(field.clone(), val);
    }
    PreviewValue::Object(obj)
}

fn collect_snapshots(
    prefix: &str,
    val: &PreviewValue,
    roles: &BTreeMap<String, String>,
    out: &mut Vec<StudioFieldSnapshot>,
) {
    match val {
        PreviewValue::Object(map) => {
            for (k, v) in map {
                collect_snapshots(&format!("{prefix}.{k}"), v, roles, out);
            }
        }
        PreviewValue::List(items) => {
            out.push(StudioFieldSnapshot {
                name: prefix.to_string(),
                kind: "list".to_string(),
                role: roles
                    .get(prefix)
                    .cloned()
                    .unwrap_or_else(|| "state".to_string()),
                value: format!("{}", items.len()),
                writable: true,
                list_len: Some(items.len()),
            });
        }
        scalar => {
            out.push(StudioFieldSnapshot {
                name: prefix.to_string(),
                kind: scalar.kind_name().to_string(),
                role: roles
                    .get(prefix)
                    .cloned()
                    .unwrap_or_else(|| "state".to_string()),
                value: scalar.to_display_string(),
                writable: true,
                list_len: None,
            });
        }
    }
}
