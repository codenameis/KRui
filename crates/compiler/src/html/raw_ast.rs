//! Raw HTML, `<template>`, `<component>`, and control-flow AST node types before compilation.

use crate::source_span::SourceSpan;
use crate::HtmlTag;

/// Syntactic form of an attribute value in `.krui` markup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttrSyntax {
    /// Standalone flag without `=` (e.g. `disabled`, `<Card active />`).
    BareBool,
    /// Quoted string value (e.g. `class="card"`, `placeholder="총 {n}건"`).
    Quoted,
    /// Unquoted Rust/template expression braces (e.g. `onclick={vm.save}`, `disabled={flag}`).
    Braced,
}

/// Raw parsed attribute tuple: `(name, value, syntax, byte_offset)`.
pub type RawAttr = (String, String, AttrSyntax, usize);
/// Raw parsed opening tag tuple: `(raw_tag_name, attributes, self_closing, byte_offset)`.
pub type ParsedTagOpen = (String, Vec<RawAttr>, bool, usize);

pub(crate) struct OpenTag {
    pub(crate) name: String,
    pub(crate) attributes: Vec<RawAttr>,
    pub(crate) self_closing: bool,
    pub(crate) tag_offset: usize,
}

/// Inline `<component name="Card">...</component>` markup component definition inside a `.krui` file.
#[derive(Clone, Debug)]
pub struct RawTemplateDef {
    pub name: String,
    pub tag_offset: usize,
    pub end_offset: usize,
    pub default_props: Vec<RawAttr>,
    pub body: Vec<RawHtmlNode>,
}

/// Branch inside an unexpanded `<if>` / `<else-if>` / `<else>` AST node.
#[derive(Clone, Debug)]
pub struct RawIfBranch {
    pub condition: Option<(String, usize)>,
    pub children: Vec<RawHtmlNode>,
}

/// Unexpanded HTML/component/control-flow AST node.
#[derive(Clone, Debug)]
pub enum RawHtmlNode {
    Element {
        tag: HtmlTag,
        custom_tag: Option<String>,
        tag_offset: usize,
        end_offset: usize,
        resolved_span: Option<SourceSpan>,
        attributes: Vec<RawAttr>,
        text_content: String,
        text_offset: usize,
        children: Vec<RawHtmlNode>,
    },
    TextRun {
        text: String,
        offset: usize,
        end_offset: usize,
        resolved_span: Option<SourceSpan>,
    },
    Component {
        name: String,
        tag_offset: usize,
        end_offset: usize,
        resolved_span: Option<SourceSpan>,
        attributes: Vec<RawAttr>,
        children: Vec<RawHtmlNode>,
    },
    Slot {
        name: Option<String>,
        fallback: Vec<RawHtmlNode>,
        tag_offset: usize,
        end_offset: usize,
        resolved_span: Option<SourceSpan>,
    },
    If {
        tag_offset: usize,
        end_offset: usize,
        resolved_span: Option<SourceSpan>,
        branches: Vec<RawIfBranch>,
    },
    For {
        tag_offset: usize,
        end_offset: usize,
        resolved_span: Option<SourceSpan>,
        item_var: String,
        list_expr: String,
        key_expr: String,
        body: Vec<RawHtmlNode>,
        empty_body: Vec<RawHtmlNode>,
    },
}

#[derive(Clone, Copy)]
pub(crate) struct HtmlParseState {
    pub(crate) in_text_flow: bool,
    pub(crate) depth: usize,
}

impl HtmlParseState {
    pub(crate) const fn root() -> Self {
        Self {
            in_text_flow: false,
            depth: 0,
        }
    }

    pub(crate) const fn child(self, in_text_flow: bool) -> Self {
        Self {
            in_text_flow,
            depth: self.depth + 1,
        }
    }
}
