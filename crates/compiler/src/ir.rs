//! Intermediate representation (IR) types for a compiled `.krui` document (`CompiledDocument`,
//! `CompiledNode`, `PaintSlot`, `LayoutSlot`, etc.).
//!
//! Shared identically between compile-time `krui-macros` code generation and the dev-time
//! `krui-preview` interpreter; Stylo handles all CSS cascade, selectors, and variable resolution.

pub use krui_style::HtmlTag;

use crate::{CompileWarning, SourceSpan, TemplateExpr};
use std::path::PathBuf;

/// Direct compositor-only paint slot targeted by a `{signal}` interpolation hole.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub enum PaintSlot {
    TranslateX,
    TranslateY,
    TranslateZ,
    ScaleX,
    ScaleY,
    ScaleUniform,
    RotateDeg,
    Opacity,
    /// Binds a `Signal<FastPathTransform>` directly to the node's 2D transform.
    FastTransform,
}

/// Direct layout-triggering slot targeted by a `{signal}` interpolation hole.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub enum LayoutSlot {
    WidthPx,
    HeightPx,
    TopPx,
    LeftPx,
    RightPx,
    BottomPx,
    MarginPx,
    PaddingPx,
    GapPx,
}

/// A compiled direct binding from a template expression to a specific numeric paint slot.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct PaintSlotBinding {
    pub slot: PaintSlot,
    pub signal_ident: String,
    pub expr: TemplateExpr,
}

/// A compiled binding from a template expression to a layout-triggering slot.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct LayoutSlotBinding {
    pub slot: LayoutSlot,
    pub signal_ident: String,
    pub expr: TemplateExpr,
}

/// A segment of text inside a text node or attribute after compile-time `{signal}` splitting.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub enum CompiledTextPart {
    Static(String),
    Dynamic { raw: String, expr: TemplateExpr },
}

/// Compiled boolean attribute (`disabled`, `disabled="true"`, or `disabled={!state.can_save}`).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub enum CompiledBoolAttr {
    Static(bool),
    Dynamic { raw: String, expr: TemplateExpr },
}

/// Supported `<input type="...">` variants preserved in the compiled IR.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub enum CompiledInputType {
    #[default]
    Text,
    Password,
    Number,
    Email,
    Search,
    Checkbox,
    Radio,
    Range,
}

/// Supported `<button type="...">` variants preserved in the compiled IR.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub enum CompiledButtonType {
    #[default]
    Auto,
    Button,
    Submit,
    Reset,
}

/// Compiled static `<option value="..." selected>` child inside a `<select>` element.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct CompiledSelectOption {
    pub value: String,
    pub label: String,
    pub selected: bool,
}

/// Compiled dynamic `<option>` template inside `<select>` (either standalone or inside `<for>`).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct CompiledDynamicSelectOption {
    pub value_parts: Vec<CompiledTextPart>,
    pub label_parts: Vec<CompiledTextPart>,
    pub selected: bool,
}

/// Compiled `<for each={opt in list} key={opt.value}><option ...>...</option></for>` inside `<select>`.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct CompiledSelectFor {
    pub item_var: String,
    pub list_expr: String,
    pub list: TemplateExpr,
    pub key_expr: String,
    pub key: TemplateExpr,
    pub options: Vec<CompiledDynamicSelectOption>,
}

/// Ordered child entry of a `<select>` containing `<for>` or interpolated `<option>`s.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub enum CompiledSelectChild {
    Option(CompiledDynamicSelectOption),
    For(CompiledSelectFor),
}

/// A single `<if>` / `<else-if>` / `<else>` branch in a compiled conditional construct.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct CompiledIfBranch {
    pub condition_expr: Option<String>,
    pub condition: Option<TemplateExpr>,
    pub children: Vec<CompiledNode>,
}

/// Compiled `<if test={...}> ... <else-if test={...}> ... <else> ... </if>` construct.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct CompiledIf {
    pub branches: Vec<CompiledIfBranch>,
}

/// Compiled `<for each={item in list} key={item.id}> ... </for><empty>...</empty>` construct.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct CompiledFor {
    pub item_var: String,
    pub list_expr: String,
    pub list: TemplateExpr,
    pub key_expr: String,
    pub key: TemplateExpr,
    pub body: Vec<CompiledNode>,
    pub empty_body: Vec<CompiledNode>,
}

/// Dynamic runtime-interpolated HTML attribute binding (`open={...}`, `data-*={...}`, `aria-*={...}`).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct CompiledAttrBinding {
    pub name: String,
    pub parts: Vec<CompiledTextPart>,
}

/// Property passed to a compiled Rust component call (`<MyComp prop={expr} />`).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct CompiledComponentProp {
    pub name: String,
    pub is_two_way: bool,
    pub raw_expr: String,
    pub expr: TemplateExpr,
}

/// Compiled invocation of a Rust `#[component]` struct or function (`<MyComp ...>...</MyComp>`).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct CompiledComponentCall {
    pub name: String,
    pub props: Vec<CompiledComponentProp>,
    pub children: Vec<CompiledNode>,
}

/// Compiled `use:<action>` or `use:<action>={expr}` directive attached to an HTML element.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct CompiledDirective {
    pub name: String,
    pub raw_expr: Option<String>,
    pub expr: Option<TemplateExpr>,
}

/// Discriminates between standard HTML elements, `<if>`/`<for>` control-flow, and Rust component calls.
#[derive(Clone, Debug, PartialEq, Default)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub enum CompiledNodeKind {
    #[default]
    Element,
    If(CompiledIf),
    For(Box<CompiledFor>),
    ComponentCall(Box<CompiledComponentCall>),
}

/// Compiled DOM node representation emitted at build time for Stylo + `ViewTree`.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct CompiledNode {
    pub kind: CompiledNodeKind,
    pub tag: HtmlTag,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub class_parts: Vec<CompiledTextPart>,
    pub static_inline_style: Option<String>,
    pub dynamic_inline_style_parts: Vec<CompiledTextPart>,
    pub paint_bindings: Vec<PaintSlotBinding>,
    pub layout_bindings: Vec<LayoutSlotBinding>,
    pub text_parts: Vec<CompiledTextPart>,
    pub placeholder_parts: Vec<CompiledTextPart>,
    pub title_parts: Vec<CompiledTextPart>,
    pub img_src: Vec<CompiledTextPart>,
    pub img_alt: Vec<CompiledTextPart>,
    pub link_href: Vec<CompiledTextPart>,
    #[cfg_attr(feature = "preview", serde(default))]
    pub svg_src: Vec<CompiledTextPart>,
    pub svg_data: Option<crate::CompiledSvgData>,
    pub on_click: Option<TemplateExpr>,
    pub on_focus: Option<TemplateExpr>,
    pub on_blur: Option<TemplateExpr>,
    pub on_pointer_down: Option<TemplateExpr>,
    pub on_pointer_up: Option<TemplateExpr>,
    pub on_pointer_move: Option<TemplateExpr>,
    #[cfg_attr(feature = "preview", serde(default))]
    pub on_context_menu: Option<TemplateExpr>,
    #[cfg_attr(feature = "preview", serde(default))]
    pub on_wheel: Option<TemplateExpr>,
    #[cfg_attr(feature = "preview", serde(default))]
    pub on_swipe: Option<TemplateExpr>,
    #[cfg_attr(feature = "preview", serde(default))]
    pub on_pinch: Option<TemplateExpr>,
    #[cfg_attr(feature = "preview", serde(default))]
    pub on_long_press: Option<TemplateExpr>,
    pub on_scroll: Option<TemplateExpr>,
    pub on_input: Option<TemplateExpr>,
    pub on_change: Option<TemplateExpr>,
    pub on_keydown: Option<TemplateExpr>,
    pub on_submit: Option<TemplateExpr>,
    pub on_reset: Option<TemplateExpr>,
    pub bind_value: Option<TemplateExpr>,
    pub canvas_draw: Option<TemplateExpr>,
    pub input_type: CompiledInputType,
    pub button_type: CompiledButtonType,
    pub is_secret_input: bool,
    pub disabled: Option<CompiledBoolAttr>,
    pub required: Option<CompiledBoolAttr>,
    pub checked: Option<CompiledBoolAttr>,
    pub bind_checked: Option<TemplateExpr>,
    pub label_for: Option<String>,
    pub control_name: Option<String>,
    pub range_bounds: Option<(f32, f32, f32)>,
    pub select_options: Vec<CompiledSelectOption>,
    pub select_children: Vec<CompiledSelectChild>,
    pub aria_label: Option<String>,
    pub aria_label_parts: Vec<CompiledTextPart>,
    pub static_attrs: Vec<(String, String)>,
    pub dynamic_attrs: Vec<CompiledAttrBinding>,
    pub custom_tag: Option<String>,
    /// 1-based source line of this element's opening tag (`0` for virtual control-flow nodes).
    pub source_line: u32,
    /// 1-based UTF-16 source column of this element's opening tag (`0` for virtual control-flow nodes).
    pub source_column: u32,
    /// 1-based closing line covering through the closing tag or `/>` (`0` if unknown).
    #[cfg_attr(feature = "preview", serde(default))]
    pub end_line: u32,
    /// 1-based exclusive UTF-16 closing column right after closing `>` (`0` if unknown).
    #[cfg_attr(feature = "preview", serde(default))]
    pub end_column: u32,
    /// Canonical/normalized originating `.krui` file path, when known.
    #[cfg_attr(feature = "preview", serde(default))]
    pub source_file: Option<String>,
    /// Enclosing caller `.krui` tag span when expanded from a `<Component />` invocation.
    #[cfg_attr(feature = "preview", serde(default))]
    pub call_site: Option<SourceSpan>,
    /// `true` for compiler-synthesized inline `<span>` text-run wrappers.
    #[cfg_attr(feature = "preview", serde(default))]
    pub is_synthetic_text_run: bool,
    /// Enclosing component scope tag when expanded from `<component>` or invoked as `<ComponentCall>`.
    #[cfg_attr(feature = "preview", serde(default))]
    pub component_scope: Option<String>,
    /// Compiled `use:*` element directives attached in declaration order.
    #[cfg_attr(feature = "preview", serde(default))]
    pub directives: Vec<CompiledDirective>,
    /// Enables keyed `<for>` FLIP reorder transitions (`animate:flip`).
    #[cfg_attr(feature = "preview", serde(default))]
    pub animate_flip: bool,
    pub children: Vec<CompiledNode>,
    pub rich_spans: Vec<CompiledRichSpan>,
}

/// Compiled inline span belonging to a collapsed rich-text paragraph ([`CompiledNode::rich_spans`]).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct CompiledRichSpan {
    pub parts: Vec<CompiledTextPart>,
    pub font_weight: u16,
    pub italic: bool,
    pub font_family: krui_style::FontFamilyStack,
    pub color: Option<krui_style::Color>,
}

impl CompiledNode {
    /// Creates a `CompiledNode` with default DOM/event/style fields for `kind`.
    pub fn from_kind(kind: CompiledNodeKind) -> Self {
        Self {
            kind,
            tag: HtmlTag::Div,
            id: None,
            classes: Vec::new(),
            class_parts: Vec::new(),
            static_inline_style: None,
            dynamic_inline_style_parts: Vec::new(),
            paint_bindings: Vec::new(),
            layout_bindings: Vec::new(),
            text_parts: Vec::new(),
            placeholder_parts: Vec::new(),
            title_parts: Vec::new(),
            img_src: Vec::new(),
            img_alt: Vec::new(),
            link_href: Vec::new(),
            svg_src: Vec::new(),
            svg_data: None,
            on_click: None,
            on_focus: None,
            on_blur: None,
            on_pointer_down: None,
            on_pointer_up: None,
            on_pointer_move: None,
            on_context_menu: None,
            on_wheel: None,
            on_swipe: None,
            on_pinch: None,
            on_long_press: None,
            on_scroll: None,
            on_input: None,
            on_change: None,
            on_keydown: None,
            on_submit: None,
            on_reset: None,
            bind_value: None,
            canvas_draw: None,
            input_type: CompiledInputType::Text,
            button_type: CompiledButtonType::Auto,
            is_secret_input: false,
            disabled: None,
            required: None,
            checked: None,
            bind_checked: None,
            label_for: None,
            control_name: None,
            range_bounds: None,
            select_options: Vec::new(),
            select_children: Vec::new(),
            aria_label: None,
            aria_label_parts: Vec::new(),
            static_attrs: Vec::new(),
            dynamic_attrs: Vec::new(),
            custom_tag: None,
            source_line: 0,
            source_column: 0,
            end_line: 0,
            end_column: 0,
            source_file: None,
            call_site: None,
            is_synthetic_text_run: false,
            component_scope: None,
            directives: Vec::new(),
            animate_flip: false,
            children: Vec::new(),
            rich_spans: Vec::new(),
        }
    }

    /// Collects all unique reactive binding root/member paths referenced directly by this node.
    pub fn collect_binding_paths(&self) -> Vec<String> {
        let mut paths = Vec::new();
        let _ = visit_direct_element_exprs::<()>(self, &mut |expr| {
            push_expr_binding_paths(expr, &mut paths);
            Ok(())
        });
        if let CompiledNodeKind::ComponentCall(call) = &self.kind {
            for prop in &call.props {
                push_expr_binding_paths(&prop.expr, &mut paths);
            }
        }
        paths
    }
}

/// Visits every reactive [`TemplateExpr`] directly attached to an element node (non-recursive).
fn visit_direct_element_exprs<E>(
    node: &CompiledNode,
    f: &mut impl FnMut(&TemplateExpr) -> Result<(), E>,
) -> Result<(), E> {
    for part in node
        .text_parts
        .iter()
        .chain(&node.class_parts)
        .chain(&node.placeholder_parts)
        .chain(&node.title_parts)
        .chain(&node.aria_label_parts)
        .chain(&node.img_src)
        .chain(&node.img_alt)
        .chain(&node.link_href)
        .chain(&node.svg_src)
        .chain(&node.dynamic_inline_style_parts)
        .chain(node.dynamic_attrs.iter().flat_map(|b| b.parts.iter()))
    {
        if let CompiledTextPart::Dynamic { expr, .. } = part {
            f(expr)?;
        }
    }
    for b in &node.paint_bindings {
        f(&b.expr)?;
    }
    for b in &node.layout_bindings {
        f(&b.expr)?;
    }
    visit_element_event_and_bool_exprs(node, f)?;
    for dir in &node.directives {
        if let Some(expr) = &dir.expr {
            f(expr)?;
        }
    }
    for sp in &node.rich_spans {
        for part in &sp.parts {
            if let CompiledTextPart::Dynamic { expr, .. } = part {
                f(expr)?;
            }
        }
    }
    Ok(())
}

fn visit_element_event_and_bool_exprs<E>(
    node: &CompiledNode,
    f: &mut impl FnMut(&TemplateExpr) -> Result<(), E>,
) -> Result<(), E> {
    for expr in [
        &node.on_click,
        &node.on_focus,
        &node.on_blur,
        &node.on_pointer_down,
        &node.on_pointer_up,
        &node.on_pointer_move,
        &node.on_context_menu,
        &node.on_wheel,
        &node.on_swipe,
        &node.on_pinch,
        &node.on_long_press,
        &node.on_scroll,
        &node.on_input,
        &node.on_change,
        &node.on_keydown,
        &node.on_submit,
        &node.on_reset,
        &node.bind_value,
        &node.bind_checked,
        &node.canvas_draw,
    ]
    .into_iter()
    .flatten()
    {
        f(expr)?;
    }
    for bool_attr in [&node.disabled, &node.required, &node.checked]
        .into_iter()
        .flatten()
    {
        if let CompiledBoolAttr::Dynamic { expr, .. } = bool_attr {
            f(expr)?;
        }
    }
    Ok(())
}

/// Visits every [`TemplateExpr`] inside a `<select>` child subtree.
pub fn visit_select_children_exprs<E>(
    children: &[CompiledSelectChild],
    loop_vars: &[String],
    f: &mut impl FnMut(&TemplateExpr, &[String], bool) -> Result<(), E>,
) -> Result<(), E> {
    for child in children {
        match child {
            CompiledSelectChild::Option(opt) => {
                for p in opt.value_parts.iter().chain(&opt.label_parts) {
                    if let CompiledTextPart::Dynamic { expr, .. } = p {
                        f(expr, loop_vars, false)?;
                    }
                }
            }
            CompiledSelectChild::For(sfor) => {
                f(&sfor.list, loop_vars, false)?;
                let mut inner = loop_vars.to_vec();
                inner.push(sfor.item_var.clone());
                f(&sfor.key, &inner, false)?;
                for opt in &sfor.options {
                    for p in opt.value_parts.iter().chain(&opt.label_parts) {
                        if let CompiledTextPart::Dynamic { expr, .. } = p {
                            f(expr, &inner, false)?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// Recursively walks every [`TemplateExpr`] in `nodes`, passing `(expr, active_loop_vars, is_component_prop)`.
pub fn visit_nodes_template_exprs<E>(
    nodes: &[CompiledNode],
    loop_vars: &[String],
    f: &mut impl FnMut(&TemplateExpr, &[String], bool) -> Result<(), E>,
) -> Result<(), E> {
    for node in nodes {
        visit_node_template_exprs(node, loop_vars, f)?;
    }
    Ok(())
}

/// Recursively walks every [`TemplateExpr`] in `node` and its descendants, passing
/// `(expr, active_loop_vars, is_component_prop)`.
pub fn visit_node_template_exprs<E>(
    node: &CompiledNode,
    loop_vars: &[String],
    f: &mut impl FnMut(&TemplateExpr, &[String], bool) -> Result<(), E>,
) -> Result<(), E> {
    match &node.kind {
        CompiledNodeKind::If(cif) => {
            for br in &cif.branches {
                if let Some(cond) = &br.condition {
                    f(cond, loop_vars, false)?;
                }
                visit_nodes_template_exprs(&br.children, loop_vars, f)?;
            }
        }
        CompiledNodeKind::For(cfor) => {
            f(&cfor.list, loop_vars, false)?;
            let mut inner = loop_vars.to_vec();
            inner.push(cfor.item_var.clone());
            f(&cfor.key, &inner, false)?;
            visit_nodes_template_exprs(&cfor.body, &inner, f)?;
            visit_nodes_template_exprs(&cfor.empty_body, loop_vars, f)?;
        }
        CompiledNodeKind::ComponentCall(call) => {
            for prop in &call.props {
                f(&prop.expr, loop_vars, true)?;
            }
            visit_nodes_template_exprs(&call.children, loop_vars, f)?;
        }
        CompiledNodeKind::Element => {
            visit_direct_element_exprs(node, &mut |expr| f(expr, loop_vars, false))?;
            visit_select_children_exprs(&node.select_children, loop_vars, f)?;
            visit_nodes_template_exprs(&node.children, loop_vars, f)?;
        }
    }
    Ok(())
}

fn push_expr_binding_paths(expr: &TemplateExpr, out: &mut Vec<String>) {
    match expr {
        TemplateExpr::Path(segs) if !segs.is_empty() => {
            let joined = segs.join(".");
            if !out.contains(&joined) {
                out.push(joined);
            }
        }
        TemplateExpr::Unary { expr, .. } => push_expr_binding_paths(expr, out),
        TemplateExpr::Binary { left, right, .. } => {
            push_expr_binding_paths(left, out);
            push_expr_binding_paths(right, out);
        }
        TemplateExpr::Call { receiver, args, .. } => {
            if !receiver.is_empty() {
                let joined = receiver.join(".");
                if !out.contains(&joined) {
                    out.push(joined);
                }
            }
            for arg in args {
                push_expr_binding_paths(arg, out);
            }
        }
        _ => {}
    }
}

const CLONE_WORKER_STACK_BYTES: usize = 16 * 1024 * 1024;

fn node_exceeds_depth(node: &CompiledNode, remaining_depth: usize) -> bool {
    if remaining_depth == 0 {
        return true;
    }
    let next = remaining_depth - 1;
    match &node.kind {
        CompiledNodeKind::If(cif) => cif
            .branches
            .iter()
            .any(|b| nodes_exceed_depth(&b.children, next)),
        CompiledNodeKind::For(cfor) => {
            nodes_exceed_depth(&cfor.body, next) || nodes_exceed_depth(&cfor.empty_body, next)
        }
        CompiledNodeKind::ComponentCall(call) => nodes_exceed_depth(&call.children, next),
        CompiledNodeKind::Element => nodes_exceed_depth(&node.children, next),
    }
}

pub(crate) fn nodes_exceed_depth(nodes: &[CompiledNode], remaining_depth: usize) -> bool {
    nodes.iter().any(|n| node_exceeds_depth(n, remaining_depth))
}

/// Clones a [`CompiledNode`] slice using a 16 MiB stack in debug builds when tree depth would risk
/// overflowing a 1 MiB main thread stack.
pub fn clone_compiled_nodes_stack_safe(nodes: &[CompiledNode]) -> Vec<CompiledNode> {
    if !(cfg!(debug_assertions) && nodes_exceed_depth(nodes, 2)) {
        return nodes.to_vec();
    }
    std::thread::scope(|scope| {
        let builder = std::thread::Builder::new()
            .name("krui-ir-clone".to_string())
            .stack_size(CLONE_WORKER_STACK_BYTES);
        match builder.spawn_scoped(scope, || nodes.to_vec()) {
            Ok(handle) => match handle.join() {
                Ok(cloned) => cloned,
                Err(payload) => std::panic::resume_unwind(payload),
            },
            Err(_) => nodes.to_vec(),
        }
    })
}

/// Complete compiled document artifact produced from a `.krui` document or `krui!` macro block.
#[derive(Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct CompiledDocument {
    /// Whether `<link rel="krui-preset" href="krui://preset/unstyled">` or `CompileOptions::unstyled` was requested.
    pub unstyled: bool,
    /// Ordered CSS stylesheets to register in Stylo (`@layer components` sheets first, then author sheets).
    pub stylesheets: Vec<String>,
    /// Local `@font-face` files rewritten to `"krui://inline/<key>"` for compile-time `include_bytes!`.
    pub embedded_font_files: Vec<(String, PathBuf)>,
    pub roots: Vec<CompiledNode>,
    pub warnings: Vec<CompileWarning>,
    pub source_path: Option<PathBuf>,
    pub external_css_paths: Vec<PathBuf>,
    pub external_component_paths: Vec<PathBuf>,
}

impl Clone for CompiledDocument {
    fn clone(&self) -> Self {
        Self {
            unstyled: self.unstyled,
            stylesheets: self.stylesheets.clone(),
            embedded_font_files: self.embedded_font_files.clone(),
            roots: clone_compiled_nodes_stack_safe(&self.roots),
            warnings: self.warnings.clone(),
            source_path: self.source_path.clone(),
            external_css_paths: self.external_css_paths.clone(),
            external_component_paths: self.external_component_paths.clone(),
        }
    }
}

impl Drop for CompiledDocument {
    fn drop(&mut self) {
        if !nodes_exceed_depth(&self.roots, 24) {
            return;
        }
        let mut stack = std::mem::take(&mut self.roots);
        while let Some(mut node) = stack.pop() {
            stack.append(&mut node.children);
            match &mut node.kind {
                CompiledNodeKind::If(cif) => {
                    for br in &mut cif.branches {
                        stack.append(&mut br.children);
                    }
                }
                CompiledNodeKind::For(cfor) => {
                    stack.append(&mut cfor.body);
                    stack.append(&mut cfor.empty_body);
                }
                CompiledNodeKind::ComponentCall(call) => {
                    stack.append(&mut call.children);
                }
                CompiledNodeKind::Element => {}
            }
        }
    }
}
