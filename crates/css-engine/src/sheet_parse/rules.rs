//! Qualified style rule body parsing with CSS Nesting (`&`) and nested at-rules.

use super::decls::{parse_raw_decl, validate_author_decl};
use super::{classify_prelude, commit_layer_stmt, push_layer_block, ParseCtx, TopAtPrelude};
use crate::rule_index::RawDeclaration;
use crate::selector_parse::{parse_nested_selector_list_str, SelectorList};
use crate::StyleSheetOrigin;
use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser,
};

pub(super) fn parse_style_body<'i>(
    parent: &SelectorList,
    input: &mut Parser<'i>,
    ctx: &mut ParseCtx<'_>,
) {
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
            self.ctx.record_invalid_decl(loc, &decl.name, &decl.value);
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
        let clean = crate::css_split::strip_css_comments(raw);
        Ok(classify_prelude(&name, &clean, self.ctx))
    }

    fn rule_without_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
    ) -> Result<Self::AtRule, ()> {
        match prelude {
            TopAtPrelude::Layer(raw) => {
                commit_layer_stmt(&raw, self.ctx).map(|()| BodyItem::AlreadyHandled)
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
            TopAtPrelude::Layer(raw) => {
                if let Some(pushed_count) = push_layer_block(&raw, self.ctx) {
                    parse_style_body(self.parent, input, self.ctx);
                    let new_len = self.ctx.layer_stack.len().saturating_sub(pushed_count);
                    self.ctx.layer_stack.truncate(new_len);
                } else {
                    while input.next().is_ok() {}
                }
            }
            TopAtPrelude::Media(mq) => {
                self.ctx.out.media_deps.merge(mq.deps);
                self.ctx.media_stack.push(mq);
                parse_style_body(self.parent, input, self.ctx);
                self.ctx.media_stack.pop();
            }
            TopAtPrelude::Supports(true) => {
                parse_style_body(self.parent, input, self.ctx);
            }
            TopAtPrelude::Container(Some(cq)) => {
                self.ctx.out.flags.set_container_queries();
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
