//! Marker and lifecycle traits implemented by `#[derive(Widget)]` and `#[derive(View)]`.

use crate::bridge::{CompletedJob, ComponentId};
use crate::runtime_handle::RuntimeHandle;
use krui_ui_types::{BridgeNodeId, DispatchedEvent, RetainedTreeBridge};

/// Marker trait implemented exclusively by `#[derive(Widget)]` components.
///
/// Generated `Widget` code calls [`assert_widget_node`] on every custom child tag so `#[derive(View)]`
/// components are rejected at compile time across module and crate boundaries.
pub trait WidgetNode {}

/// Anchor coordinates returned by a child component exposing a `<slot />` insertion point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotAnchor {
    pub parent: BridgeNodeId,
    pub anchor: BridgeNodeId,
}

/// Marker trait implemented exclusively by `#[derive(View)]` components that declare zero `Emit<T>` fields.
#[diagnostic::on_unimplemented(
    message = "root `View` `{Self}` cannot declare `Emit<T>` fields because no parent component can receive them",
    label = "remove `Emit<T>` fields or mount `{Self}` as a nested child View"
)]
pub trait RootViewHasNoEmit {}

/// Marker trait implemented exclusively by `#[derive(View)]` components.
///
/// Required by `krui::launch::<RootView, _>(app)` so standalone `Widget`s and emitting child `View`s
/// cannot become app roots.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be mounted as a root `View` (must be `#[derive(View)]` with zero `Emit<T>` fields)",
    label = "use a `#[derive(View)]` without `Emit<T>` fields as the application root"
)]
pub trait ViewRoot<Ctx>: ComponentInstance<Ctx> + RootViewHasNoEmit {}

/// Hidden convention marker discouraging accidental direct calls to generated
/// `__ui_set_prop_*` / `__ui_drain_emit_*` glue outside `ui-macros` expansion.
/// Not a compiler-enforced security boundary because proc-macro expansion runs in the caller crate.
#[derive(Clone, Copy)]
pub struct PortAccessToken(());

/// Issues a [`PortAccessToken`] for `ui-macros` generated component glue.
#[doc(hidden)]
#[inline]
#[must_use]
pub const fn __port_token() -> PortAccessToken {
    PortAccessToken(())
}

/// Strictly restricts `.htmlx` `bind:value` to `String` fields without `#[allow(clippy::ptr_arg)]`.
#[doc(hidden)]
pub trait BindValueField {
    fn as_bind_value(&self) -> &str;
}

impl BindValueField for String {
    #[inline]
    fn as_bind_value(&self) -> &str {
        self.as_str()
    }
}

/// Strictly restricts `.htmlx` `bind:checked` to `bool` fields.
#[doc(hidden)]
pub trait BindCheckedField {
    fn as_bind_checked(&self) -> bool;
}

impl BindCheckedField for bool {
    #[inline]
    fn as_bind_checked(&self) -> bool {
        *self
    }
}

/// Borrows a `String` field for `.htmlx` `bind:value` reconciliation.
#[doc(hidden)]
#[inline]
#[must_use]
pub fn __bind_value_str<T: BindValueField>(value: &T) -> &str {
    value.as_bind_value()
}

/// Assigns an incoming DOM input value back into a bound `String` field.
#[doc(hidden)]
#[inline]
pub fn __assign_bind_value(slot: &mut String, next: String) {
    *slot = next;
}

/// Reads a `bool` field for `.htmlx` `bind:checked` reconciliation.
#[doc(hidden)]
#[inline]
#[must_use]
pub fn __bind_checked_bool<T: BindCheckedField>(checked: &T) -> bool {
    checked.as_bind_checked()
}

/// Assigns an incoming DOM checkbox toggle payload (`"true"` / `"false"`) into a bound `bool`.
#[doc(hidden)]
#[inline]
pub fn __assign_bind_checked(slot: &mut bool, raw: &str) {
    *slot = raw == "true";
}

/// Converts a bound `.htmlx` attribute value into `Some(value)` (set) or `None` (remove).
pub trait IntoHtmlAttr {
    fn to_html_attr(&self) -> Option<std::borrow::Cow<'_, str>>;
}

impl IntoHtmlAttr for bool {
    #[inline]
    fn to_html_attr(&self) -> Option<std::borrow::Cow<'_, str>> {
        (*self).then_some(std::borrow::Cow::Borrowed(""))
    }
}

impl IntoHtmlAttr for String {
    #[inline]
    fn to_html_attr(&self) -> Option<std::borrow::Cow<'_, str>> {
        Some(std::borrow::Cow::Borrowed(self.as_str()))
    }
}

impl IntoHtmlAttr for &str {
    #[inline]
    fn to_html_attr(&self) -> Option<std::borrow::Cow<'_, str>> {
        Some(std::borrow::Cow::Borrowed(*self))
    }
}

impl IntoHtmlAttr for Option<String> {
    #[inline]
    fn to_html_attr(&self) -> Option<std::borrow::Cow<'_, str>> {
        self.as_deref().map(std::borrow::Cow::Borrowed)
    }
}

impl IntoHtmlAttr for Option<&str> {
    #[inline]
    fn to_html_attr(&self) -> Option<std::borrow::Cow<'_, str>> {
        self.map(std::borrow::Cow::Borrowed)
    }
}

impl<T: IntoHtmlAttr + ?Sized> IntoHtmlAttr for &T {
    #[inline]
    fn to_html_attr(&self) -> Option<std::borrow::Cow<'_, str>> {
        (**self).to_html_attr()
    }
}

macro_rules! impl_display_html_attr {
    ($($ty:ty),* $(,)?) => {
        $(
            impl IntoHtmlAttr for $ty {
                #[inline]
                fn to_html_attr(&self) -> Option<std::borrow::Cow<'_, str>> {
                    Some(std::borrow::Cow::Owned(self.to_string()))
                }
            }
        )*
    };
}

impl_display_html_attr!(
    i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, f32, f64
);

/// Compile-time guard verifying `T` is a pure [`WidgetNode`].
#[inline]
pub const fn assert_widget_node<T: WidgetNode>() {}

/// Lifecycle contract emitted by `#[derive(Widget)]` and `#[derive(View)]`.
pub trait ComponentInstance<Ctx>: Sized + 'static {
    /// Retained DOM node IDs, child hosts, control-flow states, and binding caches.
    type MountState;

    /// Constructs a fresh component instance with default local state and statically provided services.
    fn create(ctx: &Ctx, owner_id: ComponentId, runtime: &RuntimeHandle) -> Self;

    /// Mounts the component's single HTML5 root element and subtree under `parent`.
    fn mount(
        &mut self,
        owner_id: ComponentId,
        tree: &mut dyn RetainedTreeBridge,
        parent: Option<BridgeNodeId>,
        ctx: &Ctx,
        runtime: &RuntimeHandle,
    ) -> Self::MountState;

    /// Returns the component's single standard HTML5 host root node.
    fn root_node(state: &Self::MountState) -> BridgeNodeId;

    /// Merges parent-supplied `:class.*` toggles onto the component's single host root node.
    fn set_external_classes(
        &mut self,
        state: &mut Self::MountState,
        classes: &[&str],
        tree: &mut dyn RetainedTreeBridge,
    );

    /// Routes a buffered retained-DOM event to this component or a mounted child.
    fn dispatch_event(
        &mut self,
        state: &mut Self::MountState,
        event: &DispatchedEvent,
        ctx: &Ctx,
        runtime: &RuntimeHandle,
    ) -> bool;

    /// Routes a completed background job by `owner_id`, clearing the `Job` slot before invoking `on_done`.
    fn apply_completed_job(
        &mut self,
        state: &mut Self::MountState,
        job: CompletedJob,
    ) -> Option<CompletedJob>;

    /// Drains queued child `Emit<T>` payloads into their direct parent handlers.
    /// Returns `true` if any emit handler ran.
    fn drain_child_emits(&mut self, state: &mut Self::MountState) -> bool;

    /// Discards any remaining queued `Emit<T>` payloads on `self` and mounted descendants.
    fn clear_pending_emits(&mut self, _state: &mut Self::MountState) {}

    /// Returns `true` when this component or one of its descendants requires `reconcile` (`W3`).
    fn needs_reconcile(&self, _state: &Self::MountState) -> bool {
        true
    }

    /// Marks this component dirty after a parent `Prop<T>` update changed a value (`W3`).
    fn mark_self_dirty(&mut self, _state: &mut Self::MountState) {}

    /// Diffs bindings, `Prop<T>` updates, `<template if>`, and keyed `<template each>` lists into `tree`.
    fn reconcile(
        &mut self,
        state: &mut Self::MountState,
        tree: &mut dyn RetainedTreeBridge,
        ctx: &Ctx,
        runtime: &RuntimeHandle,
    );

    /// Unmounts owned DOM nodes and drops the component instance (cancelling any active `Job`).
    fn unmount(self, state: Self::MountState, tree: &mut dyn RetainedTreeBridge);

    /// Drains queued [`crate::NodeRef`] commands after reconciliation (`Step 3.5`).
    fn flush_node_commands(
        &mut self,
        _state: &mut Self::MountState,
        _tree: &mut dyn RetainedTreeBridge,
    ) {
    }

    /// Returns the currently mounted insertion anchor for `slot_name` (`""` for default `<slot />`).
    #[doc(hidden)]
    fn __slot_anchor(_state: &Self::MountState, _slot_name: &str) -> Option<SlotAnchor> {
        None
    }
}

/// Static element metadata passed to [`mount_static_el`] by `ui-macros` generated code.
pub struct StaticElSpec {
    pub tag: &'static str,
    pub scope_tag: &'static str,
    pub is_root: bool,
    pub is_viewport: bool,
    pub attrs: &'static [(&'static str, &'static str)],
    pub classes: &'static [&'static str],
}

/// Out-of-line static element creation helper reducing `ui-macros` generated code size.
#[doc(hidden)]
#[inline(never)]
pub fn mount_static_el(
    tree: &mut dyn RetainedTreeBridge,
    parent: Option<BridgeNodeId>,
    spec: &StaticElSpec,
) -> BridgeNodeId {
    let id = tree.create_element(parent, spec.tag);
    tree.set_attr(id, "data-c", spec.scope_tag);
    if spec.is_root {
        tree.set_attr(id, "data-c-root", spec.scope_tag);
    }
    if spec.is_viewport {
        tree.set_attr(id, "data-krui-viewport", "true");
    }
    for &(k, v) in spec.attrs {
        if k == "disabled" {
            tree.set_disabled(id, true);
            tree.set_attr(id, "disabled", "");
        } else {
            tree.set_attr(id, k, v);
        }
    }
    if !spec.classes.is_empty() {
        tree.set_classes(id, spec.classes);
    }
    id
}

/// Combines static class names, active local `:class.*` toggles, and parent external classes
/// into a deduplicated slice vector suitable for `RetainedTreeBridge::set_classes`.
pub fn merge_class_lists<'a>(
    base: &[&'a str],
    toggles: &[(&'a str, bool)],
    external: &'a [String],
) -> Vec<&'a str> {
    let mut out = Vec::with_capacity(base.len() + toggles.len() + external.len());
    for &c in base {
        if !c.is_empty() && !out.contains(&c) {
            out.push(c);
        }
    }
    for &(c, enabled) in toggles {
        if enabled && !c.is_empty() && !out.contains(&c) {
            out.push(c);
        }
    }
    for c in external {
        let s = c.as_str();
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}
