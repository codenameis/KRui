//! `cssparser 0.38` stylesheet parser with CSS Nesting (`&`), `@layer`, `@media`, `@supports`,
//! `@container`, `@scope`, `@property`, `@keyframes`, and `@font-face`.

pub(super) mod at_rules;
pub(super) mod decls;

use crate::atoms::AtomPool;
use crate::media_query::{ContainerQuery, MediaQueryList};
use crate::rule_index::{ParsedStylesheet, RawDeclaration, RuleBlock};
use crate::selector_match::ScopeFrame;
use crate::selector_parse::{parse_nested_selector_list_str, parse_selector_list, SelectorList};
use crate::{CssDiagnostic, StyleSheetOrigin};
use at_rules::{
    parse_at_prelude, parse_font_face_block, parse_keyframes_block, parse_property_block,
    resolve_container, resolve_media, AtPrelude,
};
use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, StyleSheetParser,
};
use decls::{parse_raw_decl, scan_block_metadata, supports_property_value, validate_author_decl};
use std::sync::Arc;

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

    fn push_layer_decl(&mut self, part: &str) -> String {
        let trimmed = part.trim();
        let full = if self.layer_stack.is_empty() {
            trimmed.to_owned()
        } else {
            format!("{}.{trimmed}", self.layer_stack.join("."))
        };
        if !self.out.layer_decls.contains(&full) {
            self.out.layer_decls.push(full.clone());
        }
        full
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
        let preview: String = slice.trim().chars().take(60).collect();
        self.out.diagnostics.push(CssDiagnostic {
            line: loc.line.saturating_add(1),
            column: loc.column,
            message: format!("ignored malformed CSS near `{preview}`"),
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
    LayerBlock { pushed_count: usize },
    LayerStmt,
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
        Ok(classify_prelude(&name, raw, self.ctx))
    }

    fn rule_without_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
    ) -> Result<(), ()> {
        match prelude {
            TopAtPrelude::LayerStmt => Ok(()),
            TopAtPrelude::LayerBlock { pushed_count } => {
                let new_len = self.ctx.layer_stack.len().saturating_sub(pushed_count);
                self.ctx.layer_stack.truncate(new_len);
                Ok(())
            }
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

fn classify_prelude(name: &str, raw: &str, ctx: &mut ParseCtx<'_>) -> TopAtPrelude {
    match parse_at_prelude(name, raw, ctx.atoms, &mut supports_property_value) {
        AtPrelude::Layer(names_raw) => {
            if names_raw.contains(',') {
                for part in names_raw.split(',') {
                    if !part.trim().is_empty() {
                        ctx.push_layer_decl(part);
                    }
                }
                TopAtPrelude::LayerStmt
            } else if names_raw.trim().is_empty() {
                let anon = ctx.next_anon_layer_part();
                ctx.push_layer_decl(&anon);
                ctx.layer_stack.push(anon);
                TopAtPrelude::LayerBlock { pushed_count: 1 }
            } else {
                // Keep possibility of either `@layer x;` statement or `@layer a.b { ... }` block.
                let segments: Vec<String> = names_raw
                    .split('.')
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect();
                for seg in &segments {
                    ctx.push_layer_decl(seg);
                    ctx.layer_stack.push(seg.clone());
                }
                if segments.is_empty() {
                    TopAtPrelude::Ignore
                } else {
                    TopAtPrelude::LayerBlock {
                        pushed_count: segments.len(),
                    }
                }
            }
        }
        AtPrelude::Media(q) => {
            let mq = resolve_media(&q);
            ctx.out.media_deps.merge(mq.deps);
            TopAtPrelude::Media(mq)
        }
        AtPrelude::Supports(ok) => TopAtPrelude::Supports(ok),
        AtPrelude::Container(c) => {
            ctx.out.flags.set_container_queries();
            TopAtPrelude::Container(resolve_container(&c, ctx.atoms))
        }
        AtPrelude::Scope(frame) => TopAtPrelude::Scope(frame),
        AtPrelude::Property(p) => TopAtPrelude::Property(p),
        AtPrelude::Keyframes(k) => TopAtPrelude::Keyframes(k),
        AtPrelude::FontFace => TopAtPrelude::FontFace,
        AtPrelude::Ignore => TopAtPrelude::Ignore,
    }
}

fn execute_top_at_block<'i>(prelude: TopAtPrelude, input: &mut Parser<'i>, ctx: &mut ParseCtx<'_>) {
    match prelude {
        TopAtPrelude::LayerBlock { pushed_count } => {
            parse_rule_list(input, ctx);
            let new_len = ctx.layer_stack.len().saturating_sub(pushed_count);
            ctx.layer_stack.truncate(new_len);
        }
        TopAtPrelude::LayerStmt => {
            // Unexpected block after comma list; clean up nothing extra needed.
        }
        TopAtPrelude::Media(mq) => {
            ctx.media_stack.push(mq);
            parse_rule_list(input, ctx);
            ctx.media_stack.pop();
        }
        TopAtPrelude::Supports(true) => {
            parse_rule_list(input, ctx);
        }
        TopAtPrelude::Supports(false) | TopAtPrelude::Ignore => while input.next().is_ok() {},
        TopAtPrelude::Container(Some(cq)) => {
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
            if let Some(prop) = parse_property_block(name, input) {
                ctx.out.properties.push(prop);
            }
        }
        TopAtPrelude::Keyframes(name) => {
            if let Some(kf) = parse_keyframes_block(name, input) {
                ctx.out.keyframes.push(kf);
            }
        }
        TopAtPrelude::FontFace => {
            if let Some(ff) = parse_font_face_block(input) {
                ctx.out.font_faces.push(ff);
            }
        }
    }
}

fn parse_style_body<'i>(parent: &SelectorList, input: &mut Parser<'i>, ctx: &mut ParseCtx<'_>) {
    let mut body = BodyRuleParser {
        parent,
        ctx,
        pending_decls: Vec::new(),
    };
    let mut iter = RuleBodyParser::new(input, &mut body);
    while let Some(item) = iter.next() {
        match item {
            Ok(BodyItem::Decl(d)) => iter.parser.pending_decls.push(d),
            Ok(BodyItem::AlreadyHandled) => {}
            Err((_, slice, loc)) => iter.parser.ctx.record_diag(loc, slice),
        }
    }
    let remaining = std::mem::take(&mut body.pending_decls);
    body.ctx.emit_rule(parent, remaining);
}

enum BodyItem {
    Decl(RawDeclaration),
    AlreadyHandled,
}

struct BodyRuleParser<'p, 'ctx, 'a> {
    parent: &'p SelectorList,
    ctx: &'ctx mut ParseCtx<'a>,
    pending_decls: Vec<RawDeclaration>,
}

impl<'p, 'ctx, 'a> BodyRuleParser<'p, 'ctx, 'a> {
    fn flush_pending(&mut self) {
        let decls = std::mem::take(&mut self.pending_decls);
        self.ctx.emit_rule(self.parent, decls);
    }
}

impl<'i> DeclarationParser<'i> for BodyRuleParser<'_, '_, '_> {
    type Declaration = BodyItem;
    type Error = ();

    fn parse_value(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        _start: &ParserState,
    ) -> Result<Self::Declaration, ParseError<()>> {
        let decl = parse_raw_decl(&name, input)?;
        if self.ctx.origin == StyleSheetOrigin::Author
            && !validate_author_decl(&decl.name, &decl.value, self.ctx.atoms)
        {
            let loc = input.current_source_location();
            self.ctx.out.diagnostics.push(CssDiagnostic {
                line: loc.line.saturating_add(1),
                column: loc.column,
                message: format!(
                    "ignored unsupported or invalid declaration `{}: {}`",
                    decl.name, decl.value
                ),
            });
            return Ok(BodyItem::AlreadyHandled);
        }
        Ok(BodyItem::Decl(decl))
    }
}

impl<'i> QualifiedRuleParser<'i> for BodyRuleParser<'_, '_, '_> {
    type Prelude = SelectorList;
    type QualifiedRule = BodyItem;
    type Error = ();

    fn parse_prelude(&mut self, input: &mut Parser<'i>) -> Result<Self::Prelude, ParseError<()>> {
        let start = input.position();
        while input.next().is_ok() {}
        let raw = input.slice_from(start);
        parse_nested_selector_list_str(raw, self.parent, self.ctx.atoms)
            .map_err(|()| ParseError::custom(()))
    }

    fn parse_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Self::QualifiedRule, ParseError<()>> {
        self.flush_pending();
        parse_style_body(&prelude, input, self.ctx);
        Ok(BodyItem::AlreadyHandled)
    }
}

impl<'i> AtRuleParser<'i> for BodyRuleParser<'_, '_, '_> {
    type Prelude = TopAtPrelude;
    type AtRule = BodyItem;
    type Error = ();

    fn parse_prelude(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
    ) -> Result<Self::Prelude, ParseError<()>> {
        let start = input.position();
        while input.next().is_ok() {}
        let raw = input.slice_from(start);
        Ok(classify_prelude(&name, raw, self.ctx))
    }

    fn rule_without_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
    ) -> Result<Self::AtRule, ()> {
        match prelude {
            TopAtPrelude::LayerStmt => Ok(BodyItem::AlreadyHandled),
            TopAtPrelude::LayerBlock { pushed_count } => {
                let new_len = self.ctx.layer_stack.len().saturating_sub(pushed_count);
                self.ctx.layer_stack.truncate(new_len);
                Ok(BodyItem::AlreadyHandled)
            }
            _ => Err(()),
        }
    }

    fn parse_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Self::AtRule, ParseError<()>> {
        self.flush_pending();
        match prelude {
            TopAtPrelude::LayerBlock { pushed_count } => {
                parse_style_body(self.parent, input, self.ctx);
                let new_len = self.ctx.layer_stack.len().saturating_sub(pushed_count);
                self.ctx.layer_stack.truncate(new_len);
            }
            TopAtPrelude::Media(mq) => {
                self.ctx.media_stack.push(mq);
                parse_style_body(self.parent, input, self.ctx);
                self.ctx.media_stack.pop();
            }
            TopAtPrelude::Supports(true) => {
                parse_style_body(self.parent, input, self.ctx);
            }
            TopAtPrelude::Container(Some(cq)) => {
                self.ctx.container_stack.push(cq);
                parse_style_body(self.parent, input, self.ctx);
                self.ctx.container_stack.pop();
            }
            TopAtPrelude::Scope(frame) => {
                self.ctx.scope_stack.push(frame);
                parse_style_body(self.parent, input, self.ctx);
                self.ctx.scope_stack.pop();
            }
            _ => while input.next().is_ok() {},
        }
        Ok(BodyItem::AlreadyHandled)
    }
}

impl<'i> RuleBodyItemParser<'i, BodyItem, ()> for BodyRuleParser<'_, '_, '_> {
    fn parse_declarations(&self) -> bool {
        true
    }
    fn parse_qualified(&self) -> bool {
        true
    }
}
