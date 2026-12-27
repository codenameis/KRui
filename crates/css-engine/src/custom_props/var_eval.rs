//! CSS `var(--name, fallback)` evaluation and cycle detection.

use super::var_scan::{
    advance_css_ignored_span, advance_css_outside_escape, find_matching_paren, is_css_ident_char,
    is_valid_var_name, match_var_call_at, split_first_comma, strip_css_comments_trimmed,
};
use super::CustomPropMap;
use std::collections::HashMap;

const MAX_VAR_EXPANSION_BYTES: usize = 65_536;
const MAX_VAR_DEPTH: usize = 32;

pub(super) type VarMemo = HashMap<String, (Option<String>, usize)>;

enum VarEval {
    Value(String),
    Missing,
    Cycle(usize),
    LimitExceeded,
}

pub(super) fn premark_cyclic_custom_props<'a>(
    keys: impl IntoIterator<Item = &'a str>,
    snapshot: &CustomPropMap,
    memo: &mut VarMemo,
) {
    let nodes: Vec<&'a str> = keys.into_iter().collect();
    if nodes.is_empty() {
        return;
    }
    let idx_of: HashMap<&'a str, usize> = nodes.iter().enumerate().map(|(i, &k)| (k, i)).collect();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut self_loop = vec![false; nodes.len()];
    for (u, &name) in nodes.iter().enumerate() {
        if let Some(Some(raw)) = snapshot.get(name) {
            let mut refs = Vec::new();
            collect_all_var_refs(raw, &mut refs, 0);
            for dep in refs {
                if let Some(&v) = idx_of.get(dep.as_str()) {
                    if v == u {
                        self_loop[u] = true;
                    }
                    adj[u].push(v);
                }
            }
        }
    }
    let mut scc = TarjanScc {
        adj: &adj,
        next_idx: 0,
        index: vec![None; nodes.len()],
        low: vec![0; nodes.len()],
        on_stack: vec![false; nodes.len()],
        stack: Vec::new(),
        cyclic: vec![false; nodes.len()],
    };
    for u in 0..nodes.len() {
        if scc.index[u].is_none() {
            scc.dfs(u);
        }
    }
    for (u, &name) in nodes.iter().enumerate() {
        if scc.cyclic[u] || self_loop[u] {
            memo.insert(name.to_owned(), (None, 0));
        }
    }
}

struct TarjanScc<'a> {
    adj: &'a [Vec<usize>],
    next_idx: usize,
    index: Vec<Option<usize>>,
    low: Vec<usize>,
    on_stack: Vec<bool>,
    stack: Vec<usize>,
    cyclic: Vec<bool>,
}

impl TarjanScc<'_> {
    fn dfs(&mut self, u: usize) {
        let cur = self.next_idx;
        self.next_idx += 1;
        self.index[u] = Some(cur);
        self.low[u] = cur;
        self.stack.push(u);
        self.on_stack[u] = true;
        for &v in &self.adj[u] {
            if let Some(vi) = self.index[v] {
                if self.on_stack[v] {
                    self.low[u] = self.low[u].min(vi);
                }
            } else {
                self.dfs(v);
                self.low[u] = self.low[u].min(self.low[v]);
            }
        }
        if self.low[u] == cur {
            let mut comp = Vec::new();
            while let Some(w) = self.stack.pop() {
                self.on_stack[w] = false;
                comp.push(w);
                if w == u {
                    break;
                }
            }
            if comp.len() >= 2 {
                for w in comp {
                    self.cyclic[w] = true;
                }
            }
        }
    }
}

fn collect_all_var_refs(input: &str, out: &mut Vec<String>, depth: usize) {
    if depth > MAX_VAR_DEPTH || input.len() > MAX_VAR_EXPANSION_BYTES {
        return;
    }
    let bytes = input.as_bytes();
    let mut i = 0_usize;
    let mut prev_is_ident = false;
    while i < bytes.len() {
        if let Some((end, ended_ident)) = advance_css_outside_escape(input, bytes, i, prev_is_ident)
        {
            i = end;
            prev_is_ident = ended_ident;
            continue;
        }
        if let Some(end) = advance_css_ignored_span(bytes, i) {
            i = end;
            prev_is_ident = false;
            continue;
        }
        if let Some(open_paren) = match_var_call_at(input, i, prev_is_ident) {
            let Some(close_paren) = find_matching_paren(input, open_paren) else {
                return;
            };
            let inner = &input[open_paren + 1..close_paren];
            let (var_name_raw, fallback_opt) = split_first_comma(inner);
            let var_name = strip_css_comments_trimmed(var_name_raw);
            if !is_valid_var_name(&var_name) {
                return;
            }
            out.push(var_name.into_owned());
            if let Some(fb) = fallback_opt {
                collect_all_var_refs(fb, out, depth + 1);
            }
            i = close_paren + 1;
            prev_is_ident = false;
        } else if let Some(ch) = input[i..].chars().next() {
            i += ch.len_utf8();
            prev_is_ident = is_css_ident_char(ch);
        } else {
            return;
        }
    }
}

pub(super) type RegValidationCtx<'a> = (
    &'a std::collections::HashMap<String, crate::rule_index::PropertyDef>,
    Option<&'a CustomPropMap>,
);

struct VarEvalEnv<'a> {
    props: &'a CustomPropMap,
    visiting: &'a mut Vec<String>,
    should_preserve: Option<fn(&str) -> bool>,
    memo: &'a mut VarMemo,
    reg_ctx: Option<RegValidationCtx<'a>>,
}

pub(super) fn eval_custom_prop_entry(
    name: &str,
    snapshot: &CustomPropMap,
    visiting: &mut Vec<String>,
    memo: &mut VarMemo,
) -> Option<String> {
    eval_custom_prop_entry_with_reg(name, snapshot, visiting, memo, None)
}

pub(super) fn eval_custom_prop_entry_with_reg(
    name: &str,
    snapshot: &CustomPropMap,
    visiting: &mut Vec<String>,
    memo: &mut VarMemo,
    reg_ctx: Option<RegValidationCtx<'_>>,
) -> Option<String> {
    if let Some((cached, _)) = memo.get(name) {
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
    let mut env = VarEvalEnv {
        props: snapshot,
        visiting,
        should_preserve: None,
        memo,
        reg_ctx,
    };
    let (eval_res, rel_depth) = expand_var_string_inner(&raw, &mut env, 0);
    env.visiting.pop();
    let candidate = match eval_res {
        VarEval::Value(s) => Some(s),
        VarEval::Missing | VarEval::Cycle(_) => None,
        VarEval::LimitExceeded => return None,
    };
    let final_val = match env.reg_ctx {
        Some((registry, parent_ref)) => {
            super::validate_local_custom_prop(name, candidate, parent_ref, registry)
        }
        None => candidate,
    };
    env.memo
        .insert(name.to_owned(), (final_val.clone(), rel_depth));
    final_val
}

pub(super) fn expand_var_string(
    input: &str,
    props: &CustomPropMap,
    visiting: &mut Vec<String>,
    depth: usize,
    should_preserve: Option<fn(&str) -> bool>,
    memo: &mut VarMemo,
) -> Option<String> {
    let mut env = VarEvalEnv {
        props,
        visiting,
        should_preserve,
        memo,
        reg_ctx: None,
    };
    match expand_var_string_inner(input, &mut env, depth).0 {
        VarEval::Value(s) => Some(s),
        VarEval::Missing | VarEval::Cycle(_) | VarEval::LimitExceeded => None,
    }
}

fn expand_var_string_inner(
    input: &str,
    env: &mut VarEvalEnv<'_>,
    depth: usize,
) -> (VarEval, usize) {
    if depth > MAX_VAR_DEPTH || input.len() > MAX_VAR_EXPANSION_BYTES {
        return (VarEval::LimitExceeded, 0);
    }
    let mut out = String::with_capacity(input.len().min(MAX_VAR_EXPANSION_BYTES));
    let mut i = 0_usize;
    let mut max_rel = 0_usize;
    let mut prev_is_ident = false;
    let bytes = input.as_bytes();
    while i < bytes.len() {
        let adv = advance_css_outside_escape(input, bytes, i, prev_is_ident)
            .or_else(|| advance_css_ignored_span(bytes, i).map(|end| (end, false)));
        if let Some((end, ended_ident)) = adv {
            let span = &input[i..end];
            if out.len().saturating_add(span.len()) > MAX_VAR_EXPANSION_BYTES {
                return (VarEval::LimitExceeded, max_rel);
            }
            out.push_str(span);
            i = end;
            prev_is_ident = ended_ident;
            continue;
        }
        if let Some(open_paren) = match_var_call_at(input, i, prev_is_ident) {
            let Some(close_paren) = find_matching_paren(input, open_paren) else {
                return (VarEval::Missing, max_rel);
            };
            let inner = &input[open_paren + 1..close_paren];
            let (call_res, call_rel) = eval_var_call(inner, env, depth + 1);
            max_rel = max_rel.max(call_rel.saturating_add(1));
            let expanded = match call_res {
                VarEval::Value(s) => s,
                VarEval::Missing => return (VarEval::Missing, max_rel),
                VarEval::Cycle(root_idx) => return (VarEval::Cycle(root_idx), max_rel),
                VarEval::LimitExceeded => return (VarEval::LimitExceeded, max_rel),
            };
            if out.len().saturating_add(expanded.len()) > MAX_VAR_EXPANSION_BYTES {
                return (VarEval::LimitExceeded, max_rel);
            }
            out.push_str(&expanded);
            i = close_paren + 1;
            prev_is_ident = false;
        } else {
            let Some(ch) = input[i..].chars().next() else {
                return (VarEval::Missing, max_rel);
            };
            if out.len().saturating_add(ch.len_utf8()) > MAX_VAR_EXPANSION_BYTES {
                return (VarEval::LimitExceeded, max_rel);
            }
            out.push(ch);
            i += ch.len_utf8();
            prev_is_ident = is_css_ident_char(ch);
        }
    }
    (VarEval::Value(out), max_rel)
}

fn eval_var_call(inner: &str, env: &mut VarEvalEnv<'_>, depth: usize) -> (VarEval, usize) {
    let (var_name_raw, fallback_opt) = split_first_comma(inner);
    let var_name_cow = strip_css_comments_trimmed(var_name_raw);
    let var_name = var_name_cow.as_ref();
    if !is_valid_var_name(var_name) {
        return (VarEval::Missing, 0);
    }
    if env.should_preserve.is_some_and(|pred| pred(var_name)) {
        return (VarEval::Value(format!("var({inner})")), 0);
    }
    if let Some(root_idx) = env.visiting.iter().position(|v| v == var_name) {
        return (VarEval::Cycle(root_idx), 0);
    }
    let mut best_rel = 0_usize;
    if env.should_preserve.is_none() {
        if let Some((cached, rel_depth)) = env.memo.get(var_name).cloned() {
            if depth.saturating_add(rel_depth) > MAX_VAR_DEPTH {
                return (VarEval::LimitExceeded, rel_depth);
            }
            return match cached {
                Some(s) => (VarEval::Value(s), rel_depth),
                None => {
                    let (fb_res, fb_rel) = eval_fallback(fallback_opt, env, depth);
                    (fb_res, rel_depth.max(fb_rel))
                }
            };
        }
    }
    if let Some(Some(val)) = env.props.get(var_name) {
        let entry_idx = env.visiting.len();
        env.visiting.push(var_name.to_owned());
        let (eval_res, rel_depth) = expand_var_string_inner(val, env, depth);
        env.visiting.pop();
        best_rel = rel_depth;
        let cycle_root = match eval_res {
            VarEval::Cycle(root_idx) if entry_idx > root_idx => Some(root_idx),
            _ => None,
        };
        let is_cycle_propagate = cycle_root.is_some();
        let raw_cached = match eval_res {
            VarEval::Value(s) => Some(s),
            VarEval::Missing | VarEval::Cycle(_) => None,
            VarEval::LimitExceeded => return (VarEval::LimitExceeded, rel_depth),
        };
        let validated = match (env.reg_ctx, is_cycle_propagate) {
            (Some((registry, parent_ref)), false) => {
                super::validate_local_custom_prop(var_name, raw_cached, parent_ref, registry)
            }
            _ => raw_cached,
        };
        if env.should_preserve.is_none() && !is_cycle_propagate {
            env.memo
                .insert(var_name.to_owned(), (validated.clone(), rel_depth));
        }
        if let Some(s) = validated {
            return (VarEval::Value(s), rel_depth);
        }
        if let Some(root_idx) = cycle_root {
            return (VarEval::Cycle(root_idx), rel_depth);
        }
    }
    let (fb_res, fb_rel) = eval_fallback(fallback_opt, env, depth);
    (fb_res, best_rel.max(fb_rel))
}

fn eval_fallback(
    fallback_opt: Option<&str>,
    env: &mut VarEvalEnv<'_>,
    depth: usize,
) -> (VarEval, usize) {
    match fallback_opt {
        Some(fb) => expand_var_string_inner(fb, env, depth),
        None => (VarEval::Missing, 0),
    }
}

pub(crate) use crate::css_split::contains_var_ascii;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_limit_leaves_memo_clean_and_suppresses_fallback() {
        let mut map = CustomPropMap::new();
        map.insert("--leaf".to_owned(), Some("10px".to_owned()));
        map.insert("--d0".to_owned(), Some("var(--leaf)".to_owned()));
        for i in 1..=35 {
            map.insert(format!("--d{i}"), Some(format!("var(--d{})", i - 1)));
        }
        let mut memo = HashMap::new();
        let mut visiting = Vec::new();
        assert_eq!(
            eval_custom_prop_entry("--d32", &map, &mut visiting, &mut memo),
            None
        );
        assert!(!memo.contains_key("--d32"));
        assert!(!memo.contains_key("--leaf"));
        assert_eq!(
            expand_var_string(
                "var(--d32, 99px)",
                &map,
                &mut Vec::new(),
                0,
                None,
                &mut memo
            ),
            None
        );
        assert_eq!(
            eval_custom_prop_entry("--leaf", &map, &mut Vec::new(), &mut memo),
            Some("10px".to_owned())
        );
    }

    #[test]
    fn byte_limit_leaves_memo_clean_and_suppresses_fallback() {
        let mut map = CustomPropMap::new();
        let seed = "a".repeat(128);
        map.insert("--seed".to_owned(), Some(seed.clone()));
        map.insert(
            "--b0".to_owned(),
            Some("var(--seed) var(--seed)".to_owned()),
        );
        for i in 1..=10 {
            map.insert(
                format!("--b{i}"),
                Some(format!("var(--b{}) var(--b{})", i - 1, i - 1)),
            );
        }
        let mut memo = HashMap::new();
        assert_eq!(
            eval_custom_prop_entry("--b10", &map, &mut Vec::new(), &mut memo),
            None
        );
        assert!(!memo.contains_key("--b10"));
        assert_ne!(memo.get("--seed").map(|(v, _)| v), Some(&None));
        assert_eq!(
            expand_var_string(
                "var(--b10, 99px)",
                &map,
                &mut Vec::new(),
                0,
                None,
                &mut memo
            ),
            None
        );
    }

    #[test]
    fn strings_comments_and_invalid_var_names_do_not_poison_cycles() {
        let mut map = CustomPropMap::new();
        map.insert("--label".to_owned(), Some("\"var(--label)\"".to_owned()));
        map.insert("--target".to_owned(), Some("10px".to_owned()));
        map.insert(
            "--msg".to_owned(),
            Some("\"hello var(--target)\"".to_owned()),
        );
        map.insert("--cmt".to_owned(), Some("/* var(--cmt) */ 10px".to_owned()));
        map.insert("--a".to_owned(), Some("var(foo, var(--b))".to_owned()));
        map.insert("--b".to_owned(), Some("var(--a, 10px)".to_owned()));
        let mut memo = HashMap::new();
        let keys = ["--label", "--target", "--msg", "--cmt", "--a", "--b"];
        premark_cyclic_custom_props(keys, &map, &mut memo);
        assert_eq!(
            eval_custom_prop_entry("--label", &map, &mut Vec::new(), &mut memo),
            Some("\"var(--label)\"".to_owned())
        );
        assert_eq!(
            eval_custom_prop_entry("--msg", &map, &mut Vec::new(), &mut memo),
            Some("\"hello var(--target)\"".to_owned())
        );
        assert_eq!(
            eval_custom_prop_entry("--cmt", &map, &mut Vec::new(), &mut memo),
            Some("/* var(--cmt) */ 10px".to_owned())
        );
        assert_eq!(
            eval_custom_prop_entry("--b", &map, &mut Vec::new(), &mut memo),
            Some(" 10px".to_owned())
        );
    }

    #[test]
    fn comments_quotes_and_newlines_inside_var_calls_and_escapes() {
        let mut map = CustomPropMap::new();
        map.insert("--a".to_owned(), Some("var(--b /* , */, 1px)".to_owned()));
        map.insert("--b".to_owned(), Some("var(--a, 2px)".to_owned()));
        map.insert(
            "--qc".to_owned(),
            Some("var(--missing, /* \" */ 10px)".to_owned()),
        );
        map.insert(
            "--pc".to_owned(),
            Some("var(--missing, /* ) */ 10px)".to_owned()),
        );
        map.insert(
            "--bs".to_owned(),
            Some("var(--missing, \"bad\n) 10px)".to_owned()),
        );
        map.insert(
            "--crlf".to_owned(),
            Some("\"hi\\\r\nvar(--crlf)\"".to_owned()),
        );
        map.insert(
            "--cr".to_owned(),
            Some("\"unclosed\rvar(--cr)\"".to_owned()),
        );
        map.insert(
            "--ff".to_owned(),
            Some("\"unclosed\x0Cvar(--ff)\"".to_owned()),
        );
        let mut memo = HashMap::new();
        let keys = [
            "--a", "--b", "--qc", "--pc", "--bs", "--crlf", "--cr", "--ff",
        ];
        premark_cyclic_custom_props(keys, &map, &mut memo);
        assert_eq!(memo.get("--a").map(|(v, _)| v), Some(&None));
        assert_eq!(memo.get("--b").map(|(v, _)| v), Some(&None));
        assert_eq!(
            eval_custom_prop_entry("--qc", &map, &mut Vec::new(), &mut memo),
            Some(" /* \" */ 10px".to_owned())
        );
        assert_eq!(
            eval_custom_prop_entry("--pc", &map, &mut Vec::new(), &mut memo),
            Some(" /* ) */ 10px".to_owned())
        );
        assert_eq!(
            eval_custom_prop_entry("--bs", &map, &mut Vec::new(), &mut memo),
            Some(" \"bad\n 10px)".to_owned())
        );
        assert_eq!(
            eval_custom_prop_entry("--crlf", &map, &mut Vec::new(), &mut memo),
            Some("\"hi\\\r\nvar(--crlf)\"".to_owned())
        );
        assert_eq!(memo.get("--cr").map(|(v, _)| v), Some(&None));
        assert_eq!(memo.get("--ff").map(|(v, _)| v), Some(&None));
    }

    #[test]
    fn outside_escapes_url_and_strict_custom_prop_names() {
        let mut map = CustomPropMap::new();
        map.insert("--x".to_owned(), Some("10px".to_owned()));
        map.insert("--z".to_owned(), Some("99px".to_owned()));
        map.insert("--y".to_owned(), Some("var(--x, a\\) var(--z))".to_owned()));
        map.insert("--eq".to_owned(), Some("\\\" var(--eq)".to_owned()));
        map.insert("--ec".to_owned(), Some("\\/* var(--ec) */".to_owned()));
        map.insert("--ur".to_owned(), Some("url(a/*b) var(--ur)".to_owned()));
        map.insert("--bad".to_owned(), Some("var(--, var(--ok))".to_owned()));
        map.insert("--ok".to_owned(), Some("var(--bad, 12px)".to_owned()));
        map.insert("--lf".to_owned(), Some("\"hi\\\nvar(--lf)\"".to_owned()));
        map.insert("--sq".to_owned(), Some("'var(--sq)\\'x'".to_owned()));
        map.insert("--u8".to_owned(), Some("가\\나 var(--x)".to_owned()));
        let mut memo = HashMap::new();
        let keys = [
            "--x", "--z", "--y", "--eq", "--ec", "--ur", "--bad", "--ok", "--lf", "--sq", "--u8",
        ];
        premark_cyclic_custom_props(keys, &map, &mut memo);
        assert_eq!(
            eval_custom_prop_entry("--y", &map, &mut Vec::new(), &mut memo),
            Some("10px".to_owned())
        );
        assert_eq!(memo.get("--eq").map(|(v, _)| v), Some(&None));
        assert_eq!(memo.get("--ec").map(|(v, _)| v), Some(&None));
        assert_eq!(memo.get("--ur").map(|(v, _)| v), Some(&None));
        assert_eq!(
            eval_custom_prop_entry("--ok", &map, &mut Vec::new(), &mut memo),
            Some(" 12px".to_owned())
        );
        assert_eq!(
            expand_var_string("var(--, 10px)", &map, &mut Vec::new(), 0, None, &mut memo),
            None
        );
        assert_eq!(
            expand_var_string(
                "var(--a\"/*, 10px)",
                &map,
                &mut Vec::new(),
                0,
                None,
                &mut memo
            ),
            None
        );
        assert_eq!(
            expand_var_string(
                "var(--a:b, 10px)",
                &map,
                &mut Vec::new(),
                0,
                None,
                &mut memo
            ),
            None
        );
        assert_eq!(
            eval_custom_prop_entry("--lf", &map, &mut Vec::new(), &mut memo),
            Some("\"hi\\\nvar(--lf)\"".to_owned())
        );
        assert_eq!(
            eval_custom_prop_entry("--sq", &map, &mut Vec::new(), &mut memo),
            Some("'var(--sq)\\'x'".to_owned())
        );
        assert_eq!(
            eval_custom_prop_entry("--u8", &map, &mut Vec::new(), &mut memo),
            Some("가\\나 10px".to_owned())
        );
    }
}
