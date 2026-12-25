//! Selector-list and compound scoping helpers for [`super::scope_component_css`].

use super::{read_block_inner_slice, slice_between};
use cssparser::{ParseError, Parser, SourcePosition, Token};

pub(super) fn scope_selector_list(list: &str, kebab_tag: &str) -> String {
    let mut parts = Vec::new();
    for sel in split_top_level_commas(list) {
        let trimmed = sel.trim();
        if !trimmed.is_empty() {
            parts.extend(scope_single_selector(trimmed, kebab_tag));
        }
    }
    parts.join(", ")
}

fn split_top_level_commas(list: &str) -> Vec<&str> {
    let mut parser = Parser::new(list);
    let mut out = Vec::new();
    let mut seg_start = parser.position();
    loop {
        let before = parser.position();
        match parser.next_including_whitespace_and_comments() {
            Ok(Token::Comma) => {
                out.push(slice_between(&parser, seg_start, before));
                seg_start = parser.position();
            }
            Ok(
                Token::Function(_)
                | Token::ParenthesisBlock
                | Token::SquareBracketBlock
                | Token::CurlyBracketBlock,
            ) => {
                let _ = read_block_inner_slice(&mut parser);
            }
            Ok(_) => {}
            Err(_) => {
                out.push(parser.slice_from(seg_start));
                break;
            }
        }
    }
    out
}

fn scope_single_selector(sel: &str, kebab_tag: &str) -> Vec<String> {
    let mut parser = Parser::new(sel);
    let mut branches = vec![String::with_capacity(sel.len() + kebab_tag.len() + 16)];
    let mut seg_start = parser.position();
    let mut has_tokens = false;
    loop {
        let before = parser.position();
        match parser.next_including_whitespace_and_comments() {
            Ok(Token::WhiteSpace(_)) => {
                flush_selector_compound(
                    &parser,
                    (seg_start, before),
                    &mut has_tokens,
                    kebab_tag,
                    &mut branches,
                    true,
                );
                seg_start = parser.position();
            }
            Ok(Token::Delim(c)) if matches!(*c, '>' | '+' | '~') => {
                let comb = *c;
                flush_selector_compound(
                    &parser,
                    (seg_start, before),
                    &mut has_tokens,
                    kebab_tag,
                    &mut branches,
                    false,
                );
                for b in &mut branches {
                    if !b.is_empty() && !b.ends_with(' ') {
                        b.push(' ');
                    }
                    b.push(comb);
                    b.push(' ');
                }
                seg_start = parser.position();
            }
            Ok(Token::Comment(_)) => {
                if !has_tokens {
                    seg_start = parser.position();
                }
            }
            Ok(
                Token::Function(_)
                | Token::ParenthesisBlock
                | Token::SquareBracketBlock
                | Token::CurlyBracketBlock,
            ) => {
                if !has_tokens {
                    seg_start = before;
                    has_tokens = true;
                }
                let _ = read_block_inner_slice(&mut parser);
            }
            Ok(_) => {
                if !has_tokens {
                    seg_start = before;
                    has_tokens = true;
                }
            }
            Err(_) => {
                if has_tokens {
                    let compound = parser.slice_from(seg_start).trim();
                    if !compound.is_empty() {
                        append_scoped_compound(compound, kebab_tag, &mut branches);
                    }
                }
                break;
            }
        }
    }
    branches.into_iter().map(|s| s.trim().to_owned()).collect()
}

fn flush_selector_compound(
    parser: &Parser<'_>,
    (seg_start, before): (SourcePosition, SourcePosition),
    has_tokens: &mut bool,
    kebab_tag: &str,
    branches: &mut Vec<String>,
    push_space: bool,
) {
    if !*has_tokens {
        return;
    }
    let compound = slice_between(parser, seg_start, before).trim();
    if !compound.is_empty() {
        append_scoped_compound(compound, kebab_tag, branches);
        if push_space {
            for b in branches.iter_mut() {
                b.push(' ');
            }
        }
    }
    *has_tokens = false;
}

fn append_scoped_compound(compound: &str, kebab_tag: &str, dests: &mut Vec<String>) {
    let expanded = scope_compound(compound, kebab_tag);
    if expanded.len() == 1 {
        for d in dests.iter_mut() {
            d.push_str(&expanded[0]);
        }
        return;
    }
    let prev = std::mem::take(dests);
    for p in &prev {
        for e in &expanded {
            let mut combined = String::with_capacity(p.len() + e.len());
            combined.push_str(p);
            combined.push_str(e);
            dests.push(combined);
        }
    }
}

enum CompoundItem<'a> {
    Simple(&'a str),
    Pseudo {
        name: String,
        arg: Option<&'a str>,
        raw: &'a str,
    },
}

struct CompoundParts<'a> {
    items: Vec<CompoundItem<'a>>,
    lead_tag: Option<String>,
    has_scope_attr: bool,
}

fn parse_compound_parts<'a>(compound: &'a str) -> CompoundParts<'a> {
    let mut parser = Parser::new(compound);
    let mut simple_start: Option<SourcePosition> = None;
    let mut lead_tag = None;
    let mut items = Vec::new();
    let mut has_scope_attr = false;
    let mut at_start = true;
    loop {
        let before = parser.position();
        let Ok(tok) = parser.next() else { break };
        match tok {
            Token::Ident(ref id) if at_start => {
                lead_tag = Some(id.as_ref().to_owned());
                simple_start = Some(before);
                at_start = false;
            }
            Token::SquareBracketBlock => {
                at_start = false;
                if simple_start.is_none() {
                    simple_start = Some(before);
                }
                let inner = read_block_inner_slice(&mut parser).unwrap_or("");
                if inner.contains("data-c=")
                    || inner.contains("data-c-root=")
                    || inner.contains("data-host-c=")
                {
                    has_scope_attr = true;
                }
            }
            Token::Colon => {
                at_start = false;
                if let Some(s) = simple_start.take() {
                    items.push(CompoundItem::Simple(slice_between(&parser, s, before)));
                }
                if let Some((name, arg, raw)) = parse_pseudo_item(&mut parser, before) {
                    items.push(CompoundItem::Pseudo { name, arg, raw });
                }
            }
            _ => {
                at_start = false;
                if simple_start.is_none() {
                    simple_start = Some(before);
                }
            }
        }
    }
    if let Some(s) = simple_start.take() {
        items.push(CompoundItem::Simple(parser.slice_from(s)));
    }
    CompoundParts {
        items,
        lead_tag,
        has_scope_attr,
    }
}

fn split_leading_simple<'a>(items: &'a [CompoundItem<'a>]) -> (&'a str, &'a [CompoundItem<'a>]) {
    match items.first() {
        Some(CompoundItem::Simple(head)) => (head, &items[1..]),
        _ => ("", items),
    }
}

fn parse_pseudo_item<'a>(
    parser: &mut Parser<'a>,
    colon_pos: SourcePosition,
) -> Option<(String, Option<&'a str>, &'a str)> {
    let double_colon = parser.try_parse(|p| match p.next() {
        Ok(Token::Colon) => Ok(()),
        _ => Err(ParseError::<()>::custom(())),
    });
    let prefix = if double_colon.is_ok() { "::" } else { ":" };
    match parser.next() {
        Ok(Token::Function(ref fname)) => {
            let key = format!("{prefix}{}", fname.to_ascii_lowercase());
            let inner = read_block_inner_slice(parser).unwrap_or("");
            let raw = parser.slice_from(colon_pos);
            Some((key, Some(inner), raw))
        }
        Ok(Token::Ident(ref id)) => {
            let key = format!("{prefix}{}", id.to_ascii_lowercase());
            let raw = parser.slice_from(colon_pos);
            Some((key, None, raw))
        }
        _ => None,
    }
}

fn scope_compound(compound: &str, kebab_tag: &str) -> Vec<String> {
    let root_attr = format!("[data-c-root=\"{kebab_tag}\"]");
    let scope_attr = format!("[data-c=\"{kebab_tag}\"]");
    let host_attr = format!("[data-host-c=\"{kebab_tag}\"]");
    let parts = parse_compound_parts(compound);

    if let Some(CompoundItem::Pseudo {
        name: first_name,
        arg: first_arg,
        ..
    }) = parts.items.first()
    {
        if first_name == ":root" {
            return vec![compound.to_owned()];
        }
        if first_name == ":host" {
            let tail = render_compound_items(&parts.items[1..], kebab_tag);
            if let Some(arg) = first_arg {
                return split_top_level_commas(arg)
                    .into_iter()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|branch| scope_host_branch(branch, &root_attr, kebab_tag, &tail))
                    .collect();
            }
            return vec![format!("{root_attr}{tail}")];
        }
    }

    if let Some(part_idx) = parts
        .items
        .iter()
        .position(|it| matches!(it, CompoundItem::Pseudo { name, .. } if name == "::part"))
    {
        let arg_opt = match parts.items[part_idx] {
            CompoundItem::Pseudo { arg, .. } => arg,
            CompoundItem::Simple(_) => None,
        };
        let part_match: String = arg_opt
            .unwrap_or("")
            .split_whitespace()
            .map(|p| format!("[part~=\"{p}\"]"))
            .collect();
        let (before_head, before_rest) = split_leading_simple(&parts.items[..part_idx]);
        let before_tail = render_compound_items(before_rest, kebab_tag);
        let after_tail = render_compound_items(&parts.items[part_idx + 1..], kebab_tag);
        let host_head = rewrite_host_head(before_head, parts.lead_tag.as_deref(), &host_attr);
        return vec![
            format!("{host_head}{before_tail} {part_match}{after_tail}"),
            format!("{host_head}{before_tail}{part_match}{after_tail}"),
        ];
    }

    let (lead_head, rest) = split_leading_simple(&parts.items);
    let tail = render_compound_items(rest, kebab_tag);
    if parts.lead_tag.as_deref().is_some_and(|t| t.contains('-')) {
        let host_head = rewrite_host_head(lead_head, parts.lead_tag.as_deref(), &host_attr);
        return vec![format!("{host_head}{tail}")];
    }
    if parts.has_scope_attr {
        return vec![format!("{lead_head}{tail}")];
    }
    vec![format!("{lead_head}{scope_attr}{tail}")]
}

fn rewrite_host_head(head: &str, lead_tag: Option<&str>, host_attr: &str) -> String {
    if let Some(lead) = lead_tag.filter(|t| t.contains('-')) {
        let rest = head.strip_prefix(lead).unwrap_or("");
        return format!("[data-tag=\"{lead}\"]{rest}{host_attr}");
    }
    format!("{head}{host_attr}")
}

fn scope_host_branch(branch: &str, root_attr: &str, kebab_tag: &str, tail: &str) -> String {
    let bparts = parse_compound_parts(branch);
    let (bhead, brest) = split_leading_simple(&bparts.items);
    let btail = render_compound_items(brest, kebab_tag);
    format!("{bhead}{root_attr}{btail}{tail}")
}

fn render_compound_items(items: &[CompoundItem<'_>], kebab_tag: &str) -> String {
    let mut out = String::new();
    for item in items {
        match item {
            CompoundItem::Simple(s) => out.push_str(s),
            CompoundItem::Pseudo { name, arg, raw } => {
                if let Some(inner) = arg {
                    if matches!(name.as_str(), ":is" | ":where" | ":not" | ":has") {
                        let scoped = scope_selector_list(inner, kebab_tag);
                        out.push_str(name);
                        out.push('(');
                        out.push_str(&scoped);
                        out.push(')');
                        continue;
                    }
                }
                out.push_str(raw);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{parse_compound_parts, scope_selector_list, CompoundItem};

    #[test]
    fn host_multi_branch_distributes_child_selector() {
        let p = parse_compound_parts(":host(.a, .b)");
        assert_eq!(p.items.len(), 1);
        match &p.items[0] {
            CompoundItem::Pseudo { name, arg, .. } => {
                assert_eq!(name, ":host");
                assert_eq!(*arg, Some(".a, .b"));
            }
            CompoundItem::Simple(s) => panic!("expected pseudo, got simple {s}"),
        }
        assert_eq!(
            scope_selector_list(":host(.a, .b) .child", "my-card"),
            ".a[data-c-root=\"my-card\"] .child[data-c=\"my-card\"], .b[data-c-root=\"my-card\"] .child[data-c=\"my-card\"]"
        );
    }

    #[test]
    fn compound_preserves_simple_selectors_after_pseudos() {
        assert_eq!(
            scope_selector_list(".btn:hover.active, input:not([disabled])[readonly]", "x"),
            ".btn[data-c=\"x\"]:hover.active, input[data-c=\"x\"]:not([disabled][data-c=\"x\"])[readonly]"
        );
    }
}
