//! `cssparser 0.38` stylesheet parser with CSS Nesting (`&`), `@layer`, `@media`, `@supports`,
//! `@container`, `@scope`, `@property`, `@keyframes`, and `@font-face`.

pub(super) mod at_rules;
pub(super) mod decls;
mod rules;

use crate::atoms::AtomPool;
use crate::media_query::{ContainerQuery, MediaQueryList};
use crate::rule_index::{ParsedStylesheet, RawDeclaration, RuleBlock};
use crate::selector_match::ScopeFrame;
use crate::selector_parse::{parse_selector_list, SelectorList};
use crate::{CssDiagnostic, StyleSheetOrigin};
use at_rules::{
    parse_at_prelude, parse_font_face_block, parse_keyframes_block, parse_property_block,
    resolve_container, resolve_media, AtPrelude,
};
use cssparser::{
    AtRuleParser, CowRcStr, ParseError, Parser, ParserState, QualifiedRuleParser, StyleSheetParser,
};
use decls::{scan_block_metadata, supports_property_value};
use rules::parse_style_body;
use std::sync::Arc;

const MAX_SHEET_DIAGNOSTICS: usize = 256;

/// Parses a complete stylesheet string into rules, `@property`, `@keyframes`, `@font-face`, and diagnostics.
pub(crate) fn parse_stylesheet(
    css: &str,
    origin: StyleSheetOrigin,
    atoms: &mut AtomPool,
) -> ParsedStylesheet {
    let mut ctx = ParseCtx::new(origin, atoms);
    let mut parser = Parser::new(css);
    parse_rule_list(&mut parser, &mut ctx);
    ctx.out
}

/// Parses inline `style="..."` declarations.
pub(crate) fn parse_inline_declarations(css: &str) -> Vec<RawDeclaration> {
    decls::parse_inline_style(css)
}

struct ParseCtx<'a> {
    origin: StyleSheetOrigin,
    atoms: &'a mut AtomPool,
    layer_stack: Vec<String>,
    media_stack: Vec<MediaQueryList>,
    container_stack: Vec<ContainerQuery>,
    scope_stack: Vec<ScopeFrame>,
    anon_layer_seq: u32,
    out: ParsedStylesheet,
}

impl<'a> ParseCtx<'a> {
    fn new(origin: StyleSheetOrigin, atoms: &'a mut AtomPool) -> Self {
        Self {
            origin,
            atoms,
            layer_stack: Vec::new(),
            media_stack: Vec::new(),
            container_stack: Vec::new(),
            scope_stack: Vec::new(),
            anon_layer_seq: 0,
            out: ParsedStylesheet::default(),
        }
    }

    fn current_layer_name(&self) -> Option<String> {
        (!self.layer_stack.is_empty()).then(|| self.layer_stack.join("."))
    }

    fn next_anon_layer_part(&mut self) -> String {
        let id = self.anon_layer_seq;
        self.anon_layer_seq = self.anon_layer_seq.saturating_add(1);
        format!("__anon_{id}")
    }

    fn emit_rule(&mut self, selectors: &SelectorList, decls: Vec<RawDeclaration>) {
        if decls.is_empty() {
            return;
        }
        scan_block_metadata(&decls, &mut self.out.flags);
        let block = Arc::new(RuleBlock {
            origin: self.origin,
            layer_name: self.current_layer_name(),
            layer_order: None,
            source_order: 0,
            media: self.media_stack.clone(),
            containers: self.container_stack.clone(),
            scopes: self.scope_stack.clone(),
            decls,
        });
        let sels = selectors.0.iter().cloned().collect();
        self.out.rules.push((sels, block));
    }

    fn record_diag(&mut self, loc: cssparser::SourceLocation, slice: &str) {
        if self.out.diagnostics.len() >= MAX_SHEET_DIAGNOSTICS {
            return;
        }
        let preview: String = slice.trim().chars().take(60).collect();
        self.out.diagnostics.push(CssDiagnostic {
            line: loc.line.saturating_add(1),
            column: loc.column,
            message: format!("ignored malformed CSS near `{preview}`"),
        });
    }

    fn record_invalid_decl(&mut self, loc: cssparser::SourceLocation, name: &str, value: &str) {
        if self.out.diagnostics.len() >= MAX_SHEET_DIAGNOSTICS {
            return;
        }
        self.out.diagnostics.push(CssDiagnostic {
            line: loc.line.saturating_add(1),
            column: loc.column,
            message: format!("ignored unsupported or invalid declaration `{name}: {value}`"),
        });
    }
}

fn parse_rule_list<'i>(input: &mut Parser<'i>, ctx: &mut ParseCtx<'_>) {
    let mut top = TopRuleParser { ctx };
    let mut iter = StyleSheetParser::new(input, &mut top);
    while let Some(item) = iter.next() {
        if let Err((_, slice, loc)) = item {
            iter.parser.ctx.record_diag(loc, slice);
        }
    }
}

struct TopRuleParser<'ctx, 'a> {
    ctx: &'ctx mut ParseCtx<'a>,
}

enum TopAtPrelude {
    Layer(String),
    Media(MediaQueryList),
    Supports(bool),
    Container(Option<ContainerQuery>),
    Scope(ScopeFrame),
    Property(String),
    Keyframes(String),
    FontFace,
    Ignore,
}

impl<'i> QualifiedRuleParser<'i> for TopRuleParser<'_, '_> {
    type Prelude = SelectorList;
    type QualifiedRule = ();
    type Error = ();

    fn parse_prelude(&mut self, input: &mut Parser<'i>) -> Result<Self::Prelude, ParseError<()>> {
        parse_selector_list(input, self.ctx.atoms, false).map_err(|()| ParseError::custom(()))
    }

    fn parse_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<(), ParseError<()>> {
        parse_style_body(&prelude, input, self.ctx);
        Ok(())
    }
}

impl<'i> AtRuleParser<'i> for TopRuleParser<'_, '_> {
    type Prelude = TopAtPrelude;
    type AtRule = ();
    type Error = ();

    fn parse_prelude(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
    ) -> Result<Self::Prelude, ParseError<()>> {
        let start = input.position();
        while input.next().is_ok() {}
        let raw = input.slice_from(start);
        let clean = crate::css_split::strip_css_comments(raw);
        Ok(classify_prelude(&name, &clean, self.ctx))
    }

    fn rule_without_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
    ) -> Result<(), ()> {
        match prelude {
            TopAtPrelude::Layer(raw) => commit_layer_stmt(&raw, self.ctx),
            _ => Err(()),
        }
    }

    fn parse_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<(), ParseError<()>> {
        execute_top_at_block(prelude, input, self.ctx);
        Ok(())
    }
}

fn is_valid_layer_ident(seg: &str) -> bool {
    let mut chars = seg.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let first_ok = first.is_ascii_alphabetic() || first == '_' || first == '-' || !first.is_ascii();
    first_ok && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || !c.is_ascii())
}

fn parse_valid_layer_segments(raw: &str) -> Option<Vec<String>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for seg in trimmed.split('.') {
        if !is_valid_layer_ident(seg) {
            return None;
        }
        out.push(seg.to_owned());
    }
    (!out.is_empty()).then_some(out)
}

fn commit_layer_stmt(raw: &str, ctx: &mut ParseCtx<'_>) -> Result<(), ()> {
    if raw.trim().is_empty() {
        return Err(());
    }
    let mut groups = Vec::new();
    for part in raw.split(',') {
        groups.push(parse_valid_layer_segments(part).ok_or(())?);
    }
    let base_prefix = ctx.current_layer_name();
    for segs in groups {
        let mut running = base_prefix.clone();
        for seg in segs {
            let full = match running {
                Some(ref p) => format!("{p}.{seg}"),
                None => seg,
            };
            if !ctx.out.layer_decls.contains(&full) {
                ctx.out.layer_decls.push(full.clone());
            }
            running = Some(full);
        }
    }
    Ok(())
}

fn push_layer_block(raw: &str, ctx: &mut ParseCtx<'_>) -> Option<usize> {
    if raw.contains(',') {
        return None;
    }
    let base_prefix = ctx.current_layer_name();
    let segments = if raw.trim().is_empty() {
        vec![ctx.next_anon_layer_part()]
    } else {
        parse_valid_layer_segments(raw)?
    };
    let mut running = base_prefix;
    for seg in &segments {
        let full = match running {
            Some(ref p) => format!("{p}.{seg}"),
            None => seg.clone(),
        };
        if !ctx.out.layer_decls.contains(&full) {
            ctx.out.layer_decls.push(full.clone());
        }
        ctx.layer_stack.push(seg.clone());
        running = Some(full);
    }
    Some(segments.len())
}

fn classify_prelude(name: &str, raw: &str, ctx: &mut ParseCtx<'_>) -> TopAtPrelude {
    match parse_at_prelude(name, raw, ctx.atoms, &mut supports_property_value) {
        AtPrelude::Layer(names_raw) => TopAtPrelude::Layer(names_raw),
        AtPrelude::Media(q) => TopAtPrelude::Media(resolve_media(&q)),
        AtPrelude::Supports(ok) => TopAtPrelude::Supports(ok),
        AtPrelude::Container(c) => TopAtPrelude::Container(resolve_container(&c, ctx.atoms)),
        AtPrelude::Scope(frame) => TopAtPrelude::Scope(frame),
        AtPrelude::Property(p) => TopAtPrelude::Property(p),
        AtPrelude::Keyframes(k) => TopAtPrelude::Keyframes(k),
        AtPrelude::FontFace => TopAtPrelude::FontFace,
        AtPrelude::Ignore => TopAtPrelude::Ignore,
    }
}

fn execute_top_at_block<'i>(prelude: TopAtPrelude, input: &mut Parser<'i>, ctx: &mut ParseCtx<'_>) {
    match prelude {
        TopAtPrelude::Layer(raw) => {
            if let Some(pushed_count) = push_layer_block(&raw, ctx) {
                parse_rule_list(input, ctx);
                let new_len = ctx.layer_stack.len().saturating_sub(pushed_count);
                ctx.layer_stack.truncate(new_len);
            } else {
                while input.next().is_ok() {}
            }
        }
        TopAtPrelude::Media(mq) => {
            ctx.out.media_deps.merge(mq.deps);
            ctx.media_stack.push(mq);
            parse_rule_list(input, ctx);
            ctx.media_stack.pop();
        }
        TopAtPrelude::Supports(true) => {
            parse_rule_list(input, ctx);
        }
        TopAtPrelude::Supports(false) | TopAtPrelude::Ignore => while input.next().is_ok() {},
        TopAtPrelude::Container(Some(cq)) => {
            ctx.out.flags.set_container_queries();
            ctx.container_stack.push(cq);
            parse_rule_list(input, ctx);
            ctx.container_stack.pop();
        }
        TopAtPrelude::Container(None) => while input.next().is_ok() {},
        TopAtPrelude::Scope(frame) => {
            ctx.scope_stack.push(frame);
            parse_rule_list(input, ctx);
            ctx.scope_stack.pop();
        }
        TopAtPrelude::Property(name) => {
            if let Some(mut prop) = parse_property_block(name, input) {
                prop.media = ctx.media_stack.clone();
                ctx.out.properties.push(prop);
            }
        }
        TopAtPrelude::Keyframes(name) => {
            if let Some(mut kf) = parse_keyframes_block(name, input) {
                kf.media = ctx.media_stack.clone();
                ctx.out.keyframes.push(kf);
            }
        }
        TopAtPrelude::FontFace => {
            if let Some(mut ff) = parse_font_face_block(input) {
                ff.media = ctx.media_stack.clone();
                ctx.out.font_faces.push(ff);
            }
        }
    }
}
