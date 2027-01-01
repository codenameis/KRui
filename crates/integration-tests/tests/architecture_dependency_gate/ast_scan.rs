//! `syn` AST scanners for sibling-module cycle detection and Sans-IO purity enforcement.

use super::metadata_graph::find_sccs;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use syn::visit::{self, Visit};
use syn::{Attribute, Expr, ExprPath, Item, Lit, Meta, Type, UseTree};

fn meta_is_only_test(meta: &Meta) -> bool {
    match meta {
        Meta::Path(p) => p.is_ident("test"),
        Meta::List(ml) if ml.path.is_ident("all") => ml
            .parse_args_with(syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated)
            .is_ok_and(|items| {
                let has_not_test = items.iter().any(|m| {
                    matches!(m, Meta::List(nl) if nl.path.is_ident("not")
                        && nl.parse_args::<Meta>().is_ok_and(|i| matches!(i, Meta::Path(p) if p.is_ident("test"))))
                });
                !has_not_test && items.iter().any(meta_is_only_test)
            }),
        Meta::List(ml) if ml.path.is_ident("any") => ml
            .parse_args_with(syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated)
            .is_ok_and(|items| !items.is_empty() && items.iter().all(meta_is_only_test)),
        _ => false,
    }
}

fn meta_requires_feature(meta: &Meta, feature: &str) -> bool {
    match meta {
        Meta::NameValue(nv) => {
            nv.path.is_ident("feature")
                && matches!(&nv.value, Expr::Lit(el) if matches!(&el.lit, Lit::Str(ls) if ls.value() == feature))
        }
        Meta::List(ml) if ml.path.is_ident("all") => ml
            .parse_args_with(syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated)
            .is_ok_and(|items| items.iter().any(|m| meta_requires_feature(m, feature))),
        Meta::List(ml) if ml.path.is_ident("any") => ml
            .parse_args_with(syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated)
            .is_ok_and(|items| {
                !items.is_empty() && items.iter().all(|m| meta_requires_feature(m, feature))
            }),
        _ => false,
    }
}

fn attr_is_cfg_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("cfg") && a.parse_args::<Meta>().is_ok_and(|m| meta_is_only_test(&m))
    })
}

pub(crate) fn attr_gates_feature(attrs: &[Attribute], feature: &str) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("cfg")
            && a.parse_args::<Meta>()
                .is_ok_and(|m| meta_requires_feature(&m, feature))
    })
}

fn item_attrs(item: &Item) -> &[Attribute] {
    match item {
        Item::Mod(m) => &m.attrs,
        Item::Fn(f) => &f.attrs,
        Item::Impl(i) => &i.attrs,
        Item::Struct(s) => &s.attrs,
        Item::Enum(e) => &e.attrs,
        Item::Const(c) => &c.attrs,
        Item::Static(s) => &s.attrs,
        Item::Trait(t) => &t.attrs,
        Item::Type(t) => &t.attrs,
        Item::Use(u) => &u.attrs,
        _ => &[],
    }
}

pub(crate) fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_rs_files(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

fn collect_dirs(dir: &Path, out: &mut Vec<PathBuf>) {
    out.push(dir.to_path_buf());
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_dirs(&p, out);
        }
    }
}

fn expand_use_tree(
    tree: &UseTree,
    prefix: &mut Vec<String>,
    out: &mut Vec<(Vec<String>, Option<String>)>,
) {
    match tree {
        UseTree::Path(p) => {
            prefix.push(p.ident.to_string());
            expand_use_tree(&p.tree, prefix, out);
            prefix.pop();
        }
        UseTree::Name(n) => {
            let ident = n.ident.to_string();
            if ident == "self" {
                let alias = prefix.last().cloned();
                out.push((prefix.clone(), alias));
            } else {
                let mut segs = prefix.clone();
                segs.push(ident.clone());
                out.push((segs, Some(ident)));
            }
        }
        UseTree::Rename(r) => {
            let orig = r.ident.to_string();
            let segs = if orig == "self" {
                prefix.clone()
            } else {
                let mut s = prefix.clone();
                s.push(orig);
                s
            };
            out.push((segs, Some(r.rename.to_string())));
        }
        UseTree::Glob(_) => out.push((prefix.clone(), None)),
        UseTree::Group(g) => {
            for item in &g.items {
                expand_use_tree(item, prefix, out);
            }
        }
    }
}

pub(crate) fn scan_module_deps(
    src: &str,
    prefix: &[&str],
    self_mod: &str,
    super_depth_to_dir: usize,
) -> Result<Vec<String>, String> {
    let ast = syn::parse_file(src).map_err(|e| format!("failed to parse Rust source: {e}"))?;
    struct Collector<'a> {
        prefix: &'a [&'a str],
        self_mod: &'a str,
        super_depth_to_dir: usize,
        deps: BTreeSet<String>,
    }
    impl Collector<'_> {
        fn record(&mut self, segs: &[String]) {
            let target = if segs.len() > self.prefix.len()
                && segs.iter().zip(self.prefix.iter()).all(|(a, b)| a == b)
            {
                Some(&segs[self.prefix.len()])
            } else {
                let hops = segs.iter().take_while(|s| s.as_str() == "super").count();
                (hops > 0 && hops == self.super_depth_to_dir && segs.len() > hops)
                    .then(|| &segs[hops])
            };
            if let Some(t) = target
                && t != self.self_mod
                && t != "self"
                && t != "super"
            {
                self.deps.insert(t.clone());
            }
        }
    }
    impl<'ast> Visit<'ast> for Collector<'_> {
        fn visit_item(&mut self, item: &'ast Item) {
            if attr_is_cfg_test(item_attrs(item)) {
                return;
            }
            if let Item::Use(u) = item {
                let (mut cur, mut expanded) = (Vec::new(), Vec::new());
                expand_use_tree(&u.tree, &mut cur, &mut expanded);
                for (path, _) in expanded {
                    self.record(&path);
                }
                return;
            }
            visit::visit_item(self, item);
        }
        fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
            if m.content.is_some() {
                self.super_depth_to_dir += 1;
                visit::visit_item_mod(self, m);
                self.super_depth_to_dir -= 1;
            } else {
                visit::visit_item_mod(self, m);
            }
        }
        fn visit_path(&mut self, path: &'ast syn::Path) {
            let segs: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
            self.record(&segs);
            visit::visit_path(self, path);
        }
    }
    let mut c = Collector {
        prefix,
        self_mod,
        super_depth_to_dir,
        deps: BTreeSet::new(),
    };
    c.visit_file(&ast);
    Ok(c.deps.into_iter().collect())
}

fn find_dir_sibling_sccs(
    dir: &Path,
    prefix: &[&str],
    is_crate_root: bool,
) -> Result<Vec<Vec<String>>, String> {
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("{}: failed to read directory: {e}", dir.display()))?;
    let mut nodes = BTreeSet::new();
    let mut file_mods = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("rs") {
            if is_crate_root && matches!(fname, "lib.rs" | "main.rs") {
                continue;
            }
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                let mod_name = stem.to_string();
                nodes.insert(mod_name.clone());
                file_mods.push((p, mod_name, 1_usize));
            }
        } else if p.is_dir() {
            let mod_name = fname.to_string();
            nodes.insert(mod_name.clone());
            let mut nested = Vec::new();
            collect_rs_files(&p, &mut nested);
            for nf in nested {
                let rel = nf
                    .strip_prefix(dir)
                    .map_err(|e| format!("{}: strip_prefix failed: {e}", nf.display()))?;
                let depth = rel.components().count();
                file_mods.push((nf, mod_name.clone(), depth));
            }
        }
    }
    let mut graph: BTreeMap<String, BTreeSet<String>> =
        nodes.iter().map(|n| (n.clone(), BTreeSet::new())).collect();
    for (path, mod_name, super_depth) in file_mods {
        let src = fs::read_to_string(&path)
            .map_err(|e| format!("{}: failed to read file: {e}", path.display()))?;
        let deps = scan_module_deps(&src, prefix, &mod_name, super_depth)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        for dep in deps {
            if nodes.contains(&dep)
                && let Some(entry) = graph.get_mut(&mod_name)
            {
                entry.insert(dep);
            }
        }
    }
    Ok(find_sccs(&graph))
}

pub(crate) fn find_all_nested_sibling_sccs(
    crate_name: &str,
    crate_src_dir: &Path,
) -> Result<Vec<String>, String> {
    let mut dirs = Vec::new();
    collect_dirs(crate_src_dir, &mut dirs);
    let mut violations = Vec::new();
    for dir in dirs {
        let rel = dir
            .strip_prefix(crate_src_dir)
            .map_err(|e| format!("{}: strip_prefix failed: {e}", dir.display()))?;
        let mut prefix_owned = vec!["crate".to_string()];
        for comp in rel.components() {
            prefix_owned.push(comp.as_os_str().to_string_lossy().to_string());
        }
        let prefix_refs: Vec<&str> = prefix_owned.iter().map(String::as_str).collect();
        let is_root = rel.as_os_str().is_empty();
        for scc in find_dir_sibling_sccs(&dir, &prefix_refs, is_root)? {
            violations.push(format!(
                "{crate_name} ({}): sibling cycle {}",
                prefix_refs.join("::"),
                scc.join(" <-> ")
            ));
        }
    }
    Ok(violations)
}

fn is_forbidden_sans_io_path(segs: &[String]) -> Option<String> {
    let s: Vec<&str> = segs.iter().map(String::as_str).collect();
    let bad = matches!(
        s.as_slice(),
        ["std", "fs" | "env" | "process" | "net", ..]
            | [
                "std",
                "thread",
                "spawn" | "Builder" | "sleep" | "scope" | "park_timeout" | "sleep_ms",
                ..
            ]
            | ["std", "time", "Instant", "now", ..]
            | ["Instant", "now", ..]
            | ["std", "time", "SystemTime", ..]
            | ["SystemTime", ..]
    );
    bad.then(|| segs.join("::"))
}

fn resolve_with_aliases(segs: &[String], aliases: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let Some((first, rest)) = segs.split_first() else {
        return Vec::new();
    };
    let Some(base) = aliases.get(first) else {
        return segs.to_vec();
    };
    let mut resolved = base.clone();
    resolved.extend_from_slice(rest);
    resolved
}

pub(crate) fn scan_sans_io_file(label: &str, src: &str, skip_system_fonts: bool) -> Vec<String> {
    let Ok(ast) = syn::parse_file(src) else {
        return vec![format!("{label}: failed to parse Rust source")];
    };
    struct Scanner<'a> {
        label: &'a str,
        skip_system_fonts: bool,
        aliases: BTreeMap<String, Vec<String>>,
        violations: Vec<String>,
    }
    impl Scanner<'_> {
        fn check_resolved(&mut self, kind: &str, segs: &[String]) {
            let resolved = resolve_with_aliases(segs, &self.aliases);
            if let Some(bad) = is_forbidden_sans_io_path(&resolved) {
                self.violations
                    .push(format!("{}: forbidden Sans-IO {kind} `{bad}`", self.label));
            }
        }
    }
    impl<'ast> Visit<'ast> for Scanner<'_> {
        fn visit_item(&mut self, item: &'ast Item) {
            let attrs = item_attrs(item);
            if attr_is_cfg_test(attrs)
                || (self.skip_system_fonts && attr_gates_feature(attrs, "system-fonts"))
            {
                return;
            }
            if let Item::ExternCrate(ec) = item {
                if ec.ident == "std"
                    && let Some((_, rename)) = &ec.rename
                {
                    self.aliases
                        .insert(rename.to_string(), vec!["std".to_string()]);
                }
                return;
            }
            if let Item::Use(u) = item {
                let (mut cur, mut expanded) = (Vec::new(), Vec::new());
                expand_use_tree(&u.tree, &mut cur, &mut expanded);
                let mut globs = Vec::new();
                collect_use_globs(&u.tree, &mut Vec::new(), &mut globs);
                for g in globs {
                    let resolved = resolve_with_aliases(&g, &self.aliases);
                    let rs: Vec<&str> = resolved.iter().map(String::as_str).collect();
                    if matches!(rs.as_slice(), ["std"] | ["std", "thread"] | ["std", "time"]) {
                        self.violations.push(format!(
                            "{}: forbidden Sans-IO glob use `{}::*`",
                            self.label,
                            resolved.join("::")
                        ));
                    }
                }
                for (path, alias) in expanded {
                    let resolved = resolve_with_aliases(&path, &self.aliases);
                    if let Some(bad) = is_forbidden_sans_io_path(&resolved) {
                        self.violations
                            .push(format!("{}: forbidden Sans-IO use `{bad}`", self.label));
                    }
                    if resolved.first().is_some_and(|s| s == "std")
                        && let Some(local) = alias
                    {
                        self.aliases.insert(local, resolved);
                    }
                }
                return;
            }
            if matches!(item, Item::Mod(_) | Item::Fn(_)) {
                let saved = self.aliases.clone();
                visit::visit_item(self, item);
                self.aliases = saved;
                return;
            }
            visit::visit_item(self, item);
        }
        fn visit_block(&mut self, block: &'ast syn::Block) {
            let saved = self.aliases.clone();
            visit::visit_block(self, block);
            self.aliases = saved;
        }
        fn visit_macro(&mut self, mac: &'ast syn::Macro) {
            scan_macro_tokens(self.label, &self.aliases, &mac.tokens, &mut self.violations);
            visit::visit_macro(self, mac);
        }
        fn visit_expr_path(&mut self, node: &'ast ExprPath) {
            if let Some(qself) = &node.qself
                && qself.position == 0
                && let Type::Path(tp) = &*qself.ty
            {
                let mut combined: Vec<String> = tp
                    .path
                    .segments
                    .iter()
                    .map(|s| s.ident.to_string())
                    .collect();
                combined.extend(node.path.segments.iter().map(|s| s.ident.to_string()));
                self.check_resolved("UFCS path", &combined);
            }
            visit::visit_expr_path(self, node);
        }
        fn visit_path(&mut self, path: &'ast syn::Path) {
            let segs: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
            self.check_resolved("path", &segs);
            visit::visit_path(self, path);
        }
    }
    let mut s = Scanner {
        label,
        skip_system_fonts,
        aliases: BTreeMap::new(),
        violations: Vec::new(),
    };
    s.visit_file(&ast);
    s.violations
}

fn collect_use_globs(tree: &UseTree, prefix: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    match tree {
        UseTree::Path(p) => {
            prefix.push(p.ident.to_string());
            collect_use_globs(&p.tree, prefix, out);
            prefix.pop();
        }
        UseTree::Glob(_) => out.push(prefix.clone()),
        UseTree::Group(g) => {
            for item in &g.items {
                collect_use_globs(item, prefix, out);
            }
        }
        UseTree::Name(_) | UseTree::Rename(_) => {}
    }
}

pub(crate) fn scan_env_only_file(label: &str, src: &str) -> Vec<String> {
    scan_sans_io_file(label, src, false)
        .into_iter()
        .filter(|msg| msg.contains("std::env"))
        .collect()
}

fn scan_macro_tokens(
    label: &str,
    aliases: &BTreeMap<String, Vec<String>>,
    tokens: &proc_macro2::TokenStream,
    violations: &mut Vec<String>,
) {
    use proc_macro2::TokenTree;
    let trees: Vec<TokenTree> = tokens.clone().into_iter().collect();
    let mut i = 0;
    while i < trees.len() {
        match &trees[i] {
            TokenTree::Group(g) => {
                scan_macro_tokens(label, aliases, &g.stream(), violations);
                i += 1;
            }
            TokenTree::Ident(id) => {
                let mut segs = vec![id.to_string()];
                let mut j = i + 1;
                while j + 2 < trees.len() {
                    let is_colons = matches!(
                        (&trees[j], &trees[j + 1]),
                        (TokenTree::Punct(p1), TokenTree::Punct(p2))
                            if p1.as_char() == ':'
                                && p2.as_char() == ':'
                                && p1.spacing() == proc_macro2::Spacing::Joint
                    );
                    let TokenTree::Ident(next_id) = &trees[j + 2] else {
                        break;
                    };
                    if !is_colons {
                        break;
                    }
                    segs.push(next_id.to_string());
                    j += 3;
                }
                let resolved = resolve_with_aliases(&segs, aliases);
                if let Some(bad) = is_forbidden_sans_io_path(&resolved) {
                    violations.push(format!("{label}: forbidden Sans-IO macro path `{bad}`"));
                }
                i = j;
            }
            _ => i += 1,
        }
    }
}

pub(crate) fn verify_text_font_loader_gating(text_lib_src: &str) -> Vec<String> {
    let Ok(ast) = syn::parse_file(text_lib_src) else {
        return vec!["crates/text/src/lib.rs: failed to parse Rust source".into()];
    };
    let mut violations = Vec::new();
    for mod_name in ["linux_font_loader", "windows_font_loader"] {
        let mods: Vec<_> = ast
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Mod(m) if m.ident == mod_name => Some(m),
                _ => None,
            })
            .collect();
        if mods.is_empty()
            || !mods
                .iter()
                .all(|m| attr_gates_feature(&m.attrs, "system-fonts"))
        {
            violations.push(format!(
                "crates/text/src/lib.rs: every `mod {mod_name}` declaration must exist and be strictly gated by feature=\"system-fonts\""
            ));
        }
    }
    violations
}
