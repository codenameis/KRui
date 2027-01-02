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

fn classes_differ(cache: &[String], next: &[&str]) -> bool {
    next.len() != cache.len() || next.iter().zip(cache.iter()).any(|(a, b)| *a != b.as_str())
}

fn replace_class_cache(cache: &mut Vec<String>, next: &[&str]) {
    cache.clear();
    cache.extend(next.iter().map(|s| String::from(*s)));
}

/// Out-of-line text reconciliation helper reducing `ui-macros` generated code size.
#[doc(hidden)]
#[inline(never)]
pub fn sync_text(
    tree: &mut dyn RetainedTreeBridge,
    node: BridgeNodeId,
    cache: &mut Option<String>,
    next: String,
) {
    if cache.as_deref() != Some(next.as_str()) {
        tree.set_text(node, &next);
        *cache = Some(next);
    }
}

/// Out-of-line disabled-state reconciliation helper reducing `ui-macros` generated code size.
#[doc(hidden)]
#[inline(never)]
pub fn sync_disabled(
    tree: &mut dyn RetainedTreeBridge,
    node: BridgeNodeId,
    cache: &mut Option<bool>,
    next: bool,
) {
    if *cache != Some(next) {
        tree.set_disabled(node, next);
        if next {
            tree.set_attr(node, "disabled", "");
        } else {
            tree.remove_attr(node, "disabled");
        }
        *cache = Some(next);
    }
}

/// Out-of-line attribute reconciliation helper comparing borrowed `Cow` before allocating.
#[doc(hidden)]
#[inline(never)]
pub fn sync_attr(
    tree: &mut dyn RetainedTreeBridge,
    node: BridgeNodeId,
    name: &str,
    cache: &mut Option<Option<String>>,
    next: Option<std::borrow::Cow<'_, str>>,
) {
    if cache.as_ref().map(Option::as_deref) != Some(next.as_deref()) {
        match &next {
            Some(val) => tree.set_attr(node, name, val),
            None => tree.remove_attr(node, name),
        }
        *cache = Some(next.map(std::borrow::Cow::into_owned));
    }
}

/// Out-of-line CSS custom property reconciliation helper reducing `ui-macros` generated code size.
#[doc(hidden)]
#[inline(never)]
pub fn sync_css_var(
    tree: &mut dyn RetainedTreeBridge,
    node: BridgeNodeId,
    name: &str,
    cache: &mut Option<String>,
    next: String,
) {
    if cache.as_deref() != Some(next.as_str()) {
        tree.set_css_var(node, name, &next);
        *cache = Some(next);
    }
}

/// Out-of-line two-way `value={...}` reconciliation helper avoiding allocation when unchanged.
#[doc(hidden)]
#[inline(never)]
pub fn sync_bind_value(
    tree: &mut dyn RetainedTreeBridge,
    node: BridgeNodeId,
    cache: &mut Option<Option<String>>,
    next: &str,
) {
    if cache.as_ref().and_then(Option::as_deref) != Some(next) {
        tree.set_attr(node, "value", next);
        *cache = Some(Some(String::from(next)));
    }
}

/// Out-of-line two-way `checked={...}` reconciliation helper.
#[doc(hidden)]
#[inline(never)]
pub fn sync_bind_checked(
    tree: &mut dyn RetainedTreeBridge,
    node: BridgeNodeId,
    cache: &mut Option<Option<String>>,
    checked: bool,
) {
    let next_ref = checked.then_some("");
    if cache.as_ref().map(Option::as_deref) != Some(next_ref) {
        if checked {
            tree.set_attr(node, "checked", "");
            *cache = Some(Some(String::new()));
        } else {
            tree.remove_attr(node, "checked");
            *cache = Some(None);
        }
    }
}

/// Splits a dynamic class attribute value on whitespace and appends tokens into `dst`.
#[doc(hidden)]
#[inline(never)]
pub fn push_dyn_classes(dst: &mut Vec<String>, raw: Option<std::borrow::Cow<'_, str>>) {
    if let Some(raw_str) = raw {
        for tok in raw_str.split_whitespace() {
            dst.push(String::from(tok));
        }
    }
}

/// Out-of-line element class diff/apply helper reducing `ui-macros` generated code size.
#[doc(hidden)]
#[inline(never)]
pub fn sync_element_classes(
    tree: &mut dyn RetainedTreeBridge,
    node: BridgeNodeId,
    cache: &mut Vec<String>,
    base: &[&str],
    toggles: &[(&str, bool)],
    external: &[String],
) {
    let next = merge_class_lists(base, toggles, external);
    if classes_differ(cache, &next) {
        tree.set_classes(node, &next);
        replace_class_cache(cache, &next);
    }
}

/// Out-of-line root external class sync helper applying merged classes unconditionally.
#[doc(hidden)]
#[inline(never)]
pub fn sync_root_external_classes(
    tree: &mut dyn RetainedTreeBridge,
    node: BridgeNodeId,
    cache: &mut Vec<String>,
    base: &[&str],
    toggles: &[(&str, bool)],
    external: &[String],
) {
    let merged = merge_class_lists(base, toggles, external);
    tree.set_classes(node, &merged);
    replace_class_cache(cache, &merged);
}

/// Out-of-line component class diff/apply helper delegating writes to `apply`.
#[doc(hidden)]
#[inline(never)]
pub fn sync_classes_with(
    cache: &mut Vec<String>,
    base: &[&str],
    toggles: &[(&str, bool)],
    external: &[String],
    apply: &mut dyn FnMut(&[&str]),
) {
    let next = merge_class_lists(base, toggles, external);
    if classes_differ(cache, &next) {
        apply(&next);
        replace_class_cache(cache, &next);
    }
}

/// Marker for zero-argument event handlers (`fn(&mut self)`).
#[doc(hidden)]
pub struct ZeroArgEvent;

/// Marker for single-payload event handlers (`fn(&mut self, Payload)`).
#[doc(hidden)]
pub struct OneArgEvent;

/// Marker for key event handlers accepting the key name as `String` (`fn(&mut self, String)`).
#[doc(hidden)]
pub struct KeyStringEvent;

/// Zero-cost event handler auto-dispatch matching `fn(&mut self)`, `fn(&mut self, Payload)`,
/// and (for `KeyEvent`) `fn(&mut self, String)` without `$value` / `$event` annotations.
#[doc(hidden)]
pub trait UiEventDispatch<C, P, Marker> {
    fn call(self, comp: &mut C, payload: P);
}

impl<C, P, F: FnOnce(&mut C)> UiEventDispatch<C, P, ZeroArgEvent> for F {
    #[inline]
    fn call(self, comp: &mut C, _payload: P) {
        self(comp);
    }
}

impl<C, P, F: FnOnce(&mut C, P)> UiEventDispatch<C, P, OneArgEvent> for F {
    #[inline]
    fn call(self, comp: &mut C, payload: P) {
        self(comp, payload);
    }
}

impl<C, F: FnOnce(&mut C, String)> UiEventDispatch<C, krui_ui_types::KeyEvent, KeyStringEvent>
    for F
{
    #[inline]
    fn call(self, comp: &mut C, payload: krui_ui_types::KeyEvent) {
        self(comp, payload.key);
    }
}

/// Dispatches an event payload to a component handler via [`UiEventDispatch`].
#[doc(hidden)]
#[inline]
pub fn dispatch_event_handler<C, P, M, F: UiEventDispatch<C, P, M>>(
    comp: &mut C,
    payload: P,
    handler: F,
) {
    handler.call(comp, payload);
}

/// Fallback trait for inherent-vs-trait auto two-way binding on native `<input>` / `<textarea>`.
#[doc(hidden)]
pub trait AutoBindFallback {
    #[inline]
    fn __assign_input(&mut self, _next: String) -> bool {
        false
    }

    #[inline]
    fn __assign_checked(&mut self, _raw: &str) -> bool {
        false
    }
}

/// Slot wrapper enabling automatic two-way sync on `<input value={field}>` when `field: String`.
#[doc(hidden)]
pub struct AutoBindValueSlot<'a, T>(pub &'a mut T);

impl AutoBindValueSlot<'_, String> {
    #[inline]
    pub fn __assign_input(&mut self, next: String) -> bool {
        if *self.0 == next {
            return false;
        }
        *self.0 = next;
        true
    }
}

impl<T> AutoBindFallback for AutoBindValueSlot<'_, T> {}

/// Slot wrapper enabling automatic two-way sync on `<input type="checkbox" checked={field}>` when `field: bool`.
#[doc(hidden)]
pub struct AutoBindCheckedSlot<'a, T>(pub &'a mut T);

impl AutoBindCheckedSlot<'_, bool> {
    #[inline]
    pub fn __assign_checked(&mut self, raw: &str) -> bool {
        let next = matches!(raw, "true" | "1" | "on");
        if *self.0 == next {
            return false;
        }
        *self.0 = next;
        true
    }
}

impl<T> AutoBindFallback for AutoBindCheckedSlot<'_, T> {}

/// Out-of-line component initial class helper applying non-empty merged classes on mount.
#[doc(hidden)]
#[inline(never)]
pub fn mount_component_classes(
    base: &[&str],
    toggles: &[(&str, bool)],
    external: &[String],
    apply: &mut dyn FnMut(&[&str]),
) -> Vec<String> {
    let init = merge_class_lists(base, toggles, external);
    if !init.is_empty() {
        apply(&init);
    }
    init.iter().map(|s| String::from(*s)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_ui_types::{EventModifiers, EventTargetId, UiDomEventKind};
    use std::borrow::Cow;

    #[derive(Default)]
    struct RecordingBridge {
        next_id: u32,
        ops: Vec<String>,
    }

    impl RetainedTreeBridge for RecordingBridge {
        fn register_scoped_stylesheet(&mut self, _scope_key: &'static str, _css: &str) {}
        fn create_element(
            &mut self,
            _parent: Option<BridgeNodeId>,
            _tag: &'static str,
        ) -> BridgeNodeId {
            let id = self.next_id;
            self.next_id += 1;
            BridgeNodeId::new(id, 0)
        }
        fn create_anchor(&mut self, _parent: Option<BridgeNodeId>) -> BridgeNodeId {
            self.create_element(None, "anchor")
        }
        fn place_nodes_before_anchor(
            &mut self,
            _parent: Option<BridgeNodeId>,
            _anchor: BridgeNodeId,
            _nodes: &[BridgeNodeId],
        ) {
        }
        fn unmount(&mut self, _node: BridgeNodeId) {}
        fn set_text(&mut self, _node: BridgeNodeId, text: &str) {
            self.ops.push(format!("text:{text}"));
        }
        fn set_attr(&mut self, _node: BridgeNodeId, name: &str, value: &str) {
            self.ops.push(format!("set:{name}={value}"));
        }
        fn remove_attr(&mut self, _node: BridgeNodeId, name: &str) {
            self.ops.push(format!("rm:{name}"));
        }
        fn set_classes(&mut self, _node: BridgeNodeId, classes: &[&str]) {
            self.ops.push(format!("cls:{}", classes.join(",")));
        }
        fn set_css_var(&mut self, _node: BridgeNodeId, name: &str, value: &str) {
            self.ops.push(format!("var:{name}={value}"));
        }
        fn set_disabled(&mut self, _node: BridgeNodeId, disabled: bool) {
            self.ops.push(format!("dis:{disabled}"));
        }
        fn set_event_listener(
            &mut self,
            _node: BridgeNodeId,
            _kind: UiDomEventKind,
            _modifiers: EventModifiers,
            _target: EventTargetId,
        ) {
        }
        fn drain_events(&mut self) -> Vec<DispatchedEvent> {
            Vec::new()
        }
    }

    #[test]
    fn sync_helpers_skip_redundant_bridge_writes() {
        let mut bridge = RecordingBridge::default();
        let node = bridge.create_element(None, "div");

        let mut text_cache = None;
        sync_text(&mut bridge, node, &mut text_cache, "hi".to_string());
        sync_text(&mut bridge, node, &mut text_cache, "hi".to_string());

        let mut dis_cache = None;
        sync_disabled(&mut bridge, node, &mut dis_cache, true);
        sync_disabled(&mut bridge, node, &mut dis_cache, true);
        sync_disabled(&mut bridge, node, &mut dis_cache, false);

        let mut attr_cache = None;
        sync_attr(
            &mut bridge,
            node,
            "title",
            &mut attr_cache,
            Some(Cow::Borrowed("a")),
        );
        sync_attr(
            &mut bridge,
            node,
            "title",
            &mut attr_cache,
            Some(Cow::Borrowed("a")),
        );
        sync_attr(&mut bridge, node, "title", &mut attr_cache, None);

        let mut var_cache = None;
        sync_css_var(
            &mut bridge,
            node,
            "--gap",
            &mut var_cache,
            "4px".to_string(),
        );
        sync_css_var(
            &mut bridge,
            node,
            "--gap",
            &mut var_cache,
            "4px".to_string(),
        );

        let mut val_cache = None;
        sync_bind_value(&mut bridge, node, &mut val_cache, "abc");
        sync_bind_value(&mut bridge, node, &mut val_cache, "abc");

        let mut chk_cache = None;
        sync_bind_checked(&mut bridge, node, &mut chk_cache, true);
        sync_bind_checked(&mut bridge, node, &mut chk_cache, true);
        sync_bind_checked(&mut bridge, node, &mut chk_cache, false);

        let mut cls_cache = Vec::new();
        let mut dyn_cls = Vec::new();
        push_dyn_classes(&mut dyn_cls, Some(Cow::Borrowed(" extra  one ")));
        sync_element_classes(
            &mut bridge,
            node,
            &mut cls_cache,
            &["base"],
            &[("on", true)],
            &dyn_cls,
        );
        sync_element_classes(
            &mut bridge,
            node,
            &mut cls_cache,
            &["base"],
            &[("on", true)],
            &dyn_cls,
        );

        assert_eq!(
            bridge.ops,
            vec![
                "text:hi",
                "dis:true",
                "set:disabled=",
                "dis:false",
                "rm:disabled",
                "set:title=a",
                "rm:title",
                "var:--gap=4px",
                "set:value=abc",
                "set:checked=",
                "rm:checked",
                "cls:base,on,extra,one",
            ]
        );
    }
}
