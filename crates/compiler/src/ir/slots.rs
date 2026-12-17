//! Leaf slot, binding, option, directive, and bool attribute IR data structures.

use crate::TemplateExpr;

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

/// Compiled `use:<action>` or `use:<action>={expr}` directive attached to an HTML element.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "preview", derive(serde::Serialize, serde::Deserialize))]
pub struct CompiledDirective {
    pub name: String,
    pub raw_expr: Option<String>,
    pub expr: Option<TemplateExpr>,
}
