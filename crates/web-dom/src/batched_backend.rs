//! Turn-batched [`DomBackend`] wrapper (`W6` / `I11`), `u16` string interning,
//! and static template cloning (`instantiate_static`).

use crate::backend::{
    BatchFlushStep, DeferredDomEffect, DomBackend, DomEventCallback, DomEventKind, DomMutation,
    DomNodeId, EffectDispatchMode, ListenerId, ReconciledDomOrderOp,
};
use crate::tree::{StaticTemplateSpec, WebDomTree};
use krui_style::ColorSchemePreference;
use krui_ui_types::{CanvasCommand, Size, SvgVectorTemplate};
use std::any::Any;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

/// Compact `u16`-indexed interning table avoiding repeated heap copies for static DOM tokens.
#[derive(Clone, Debug, Default)]
pub struct StringInternTable {
    entries: Vec<String>,
    lookup: HashMap<String, u16>,
}

impl StringInternTable {
    /// Interns `value` and returns its `u16` token, or `None` if the 65,535-entry cap is reached.
    pub fn intern(&mut self, value: &str) -> Option<u16> {
        if let Some(&id) = self.lookup.get(value) {
            return Some(id);
        }
        let id = u16::try_from(self.entries.len()).ok()?;
        let owned = value.to_owned();
        self.lookup.insert(owned.clone(), id);
        self.entries.push(owned);
        Some(id)
    }

    /// Resolves a previously interned `u16` token.
    #[must_use]
    pub fn get(&self, id: u16) -> &str {
        self.entries
            .get(usize::from(id))
            .map(String::as_str)
            .unwrap_or("")
    }

    /// Returns the number of unique interned strings.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

enum InternedName {
    Interned(u16),
    Raw(String),
}

impl InternedName {
    fn from_table(table: &mut StringInternTable, value: &str) -> Self {
        match table.intern(value) {
            Some(id) => Self::Interned(id),
            None => Self::Raw(value.to_owned()),
        }
    }

    fn resolve<'a>(&'a self, table: &'a StringInternTable) -> &'a str {
        match self {
            Self::Interned(id) => table.get(*id),
            Self::Raw(s) => s.as_str(),
        }
    }
}

enum BatchedDomOp {
    AppendChild {
        parent: Option<DomNodeId>,
        child: DomNodeId,
    },
    InsertBefore {
        parent: Option<DomNodeId>,
        child: DomNodeId,
        anchor: DomNodeId,
    },
    RemoveNode(DomNodeId),
    RemoveNodeDetached(DomNodeId),
    SetText {
        id: DomNodeId,
        text: String,
    },
    SetAttr {
        id: DomNodeId,
        name: InternedName,
        value: String,
    },
    RemoveAttr {
        id: DomNodeId,
        name: InternedName,
    },
    SetClasses {
        id: DomNodeId,
        classes: Vec<InternedName>,
    },
    ToggleClass {
        id: DomNodeId,
        class_name: InternedName,
        enabled: bool,
    },
    SetInlineStyle {
        id: DomNodeId,
        css_text: String,
    },
    SetStyleProperty {
        id: DomNodeId,
        prop: InternedName,
        value: String,
    },
    SetInputValue {
        id: DomNodeId,
        value: String,
    },
    SetChecked {
        id: DomNodeId,
        checked: bool,
    },
    SetDisabled {
        id: DomNodeId,
        disabled: bool,
    },
    SetSelectOptions {
        id: DomNodeId,
        options: Vec<(String, String, bool)>,
    },
    SetSvgTemplate {
        id: DomNodeId,
        template: SvgVectorTemplate,
    },
    SetSvgSrc {
        id: DomNodeId,
        src: String,
    },
    SetImageBytes {
        id: DomNodeId,
        mime: String,
        bytes: Vec<u8>,
    },
    AttachCanvasResizeObserver(DomNodeId, Rc<dyn Fn()>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FlushPhase {
    Idle,
    Active,
    ActiveAfterFallback,
}

/// Queues retained DOM mutations across a UI turn and replays them in one flush (`W6` / `I11`).
pub struct BatchedDomBackend<B: DomBackend> {
    inner: B,
    interner: StringInternTable,
    pending: VecDeque<BatchedDomOp>,
    flush_count: u64,
    flushed_ops: u64,
    insert_before_fallbacks: u64,
    phase: FlushPhase,
    wave_remaining: usize,
    reentrant_waves: u32,
    reconciled_order_ops: Vec<ReconciledDomOrderOp>,
    before_flush_hook: Option<Box<dyn FnMut()>>,
}

impl<B: DomBackend + 'static> BatchedDomBackend<B> {
    /// Wraps `inner` with an empty mutation batch queue.
    pub fn new(inner: B) -> Self {
        Self {
            inner,
            interner: StringInternTable::default(),
            pending: VecDeque::new(),
            flush_count: 0,
            flushed_ops: 0,
            insert_before_fallbacks: 0,
            phase: FlushPhase::Idle,
            wave_remaining: 0,
            reentrant_waves: 0,
            reconciled_order_ops: Vec::new(),
            before_flush_hook: None,
        }
    }

    /// Returns shared access to the wrapped [`DomBackend`].
    pub const fn inner(&self) -> &B {
        &self.inner
    }

    /// Returns mutable access to the wrapped [`DomBackend`].
    pub fn inner_mut(&mut self) -> &mut B {
        &mut self.inner
    }

    /// Returns the number of queued operations waiting for flush.
    #[must_use]
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// Returns the number of non-empty batch flushes executed so far.
    #[must_use]
    pub const fn flush_count(&self) -> u64 {
        self.flush_count
    }

    /// Returns the total number of queued operations flushed so far.
    #[must_use]
    pub const fn flushed_ops(&self) -> u64 {
        self.flushed_ops
    }

    /// Installs a one-shot hook executed outside `WebDomTree.inner` borrow right before replay (`I11`).
    pub fn set_before_flush_hook(&mut self, hook: impl FnMut() + 'static) {
        self.before_flush_hook = Some(Box::new(hook));
    }

    /// Returns the number of `insert_before` calls that fell back to `append_child`.
    #[must_use]
    pub const fn insert_before_fallbacks(&self) -> u64 {
        self.insert_before_fallbacks
    }

    /// Returns interned string table length.
    #[must_use]
    pub fn interned_count(&self) -> usize {
        self.interner.len()
    }

    /// Replays all queued DOM ops onto `inner` in FIFO order and returns the applied op count.
    pub fn flush_pending(&mut self) -> usize {
        struct StandaloneGuard<'a, T: DomBackend + 'static>(&'a mut BatchedDomBackend<T>);
        impl<T: DomBackend + 'static> Drop for StandaloneGuard<'_, T> {
            fn drop(&mut self) {
                self.0.end_batch_flush();
            }
        }
        if !self.begin_batch_flush() {
            return 0;
        }
        let guard = StandaloneGuard(self);
        let mut applied = 0_usize;
        while let BatchFlushStep::Applied(effects) = guard.0.step_batch_flush() {
            applied = applied.saturating_add(1);
            for effect in effects {
                effect();
            }
        }
        applied
    }
}

const MAX_REENTRANT_FLUSH_WAVES: u32 = 64;

struct DeferredModeGuard<'a, B: DomBackend>(&'a mut B);

impl<B: DomBackend> Drop for DeferredModeGuard<'_, B> {
    fn drop(&mut self) {
        drop(self.0.drain_deferred_effects());
        self.0
            .set_effect_dispatch_mode(EffectDispatchMode::Immediate);
    }
}

struct FlushScopeGuard<'a>(&'a WebDomTree);

impl Drop for FlushScopeGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.0.inner.try_borrow_mut() {
            guard.backend.end_batch_flush();
        }
    }
}

struct ReplayState<'a> {
    phase: &'a mut FlushPhase,
    insert_before_fallbacks: &'a mut u64,
    reconciled_order_ops: &'a mut Vec<ReconciledDomOrderOp>,
}

fn replay_op(
    inner: &mut dyn DomBackend,
    interner: &StringInternTable,
    op: BatchedDomOp,
    state: &mut ReplayState<'_>,
) {
    match op {
        BatchedDomOp::AppendChild { parent, child } => {
            inner.append_child(parent, child);
            if *state.phase == FlushPhase::ActiveAfterFallback {
                state
                    .reconciled_order_ops
                    .push(ReconciledDomOrderOp::Append { parent, child });
            }
        }
        BatchedDomOp::InsertBefore {
            parent,
            child,
            anchor,
        } => {
            if !inner.insert_before(parent, child, anchor) {
                inner.append_child(parent, child);
                *state.insert_before_fallbacks = state.insert_before_fallbacks.saturating_add(1);
                *state.phase = FlushPhase::ActiveAfterFallback;
                state
                    .reconciled_order_ops
                    .push(ReconciledDomOrderOp::Append { parent, child });
            } else if *state.phase == FlushPhase::ActiveAfterFallback {
                state
                    .reconciled_order_ops
                    .push(ReconciledDomOrderOp::InsertBefore {
                        parent,
                        child,
                        anchor,
                    });
            }
        }
        BatchedDomOp::RemoveNode(id) => inner.remove_node(id),
        BatchedDomOp::RemoveNodeDetached(id) => inner.remove_node_detached(id),
        BatchedDomOp::SetText { id, text } => inner.set_text(id, &text),
        BatchedDomOp::SetAttr { id, name, value } => {
            inner.set_attr(id, name.resolve(interner), &value);
        }
        BatchedDomOp::RemoveAttr { id, name } => inner.remove_attr(id, name.resolve(interner)),
        BatchedDomOp::SetClasses { id, classes } => {
            let refs: Vec<&str> = classes.iter().map(|c| c.resolve(interner)).collect();
            inner.set_classes(id, &refs);
        }
        BatchedDomOp::ToggleClass {
            id,
            class_name,
            enabled,
        } => inner.toggle_class(id, class_name.resolve(interner), enabled),
        BatchedDomOp::SetInlineStyle { id, css_text } => inner.set_inline_style(id, &css_text),
        BatchedDomOp::SetStyleProperty { id, prop, value } => {
            inner.set_style_property(id, prop.resolve(interner), &value);
        }
        BatchedDomOp::SetInputValue { id, value } => inner.set_input_value(id, &value),
        BatchedDomOp::SetChecked { id, checked } => inner.set_checked(id, checked),
        BatchedDomOp::SetDisabled { id, disabled } => inner.set_disabled(id, disabled),
        BatchedDomOp::SetSelectOptions { id, options } => inner.set_select_options(id, &options),
        BatchedDomOp::SetSvgTemplate { id, template } => inner.set_svg_template(id, &template),
        BatchedDomOp::SetSvgSrc { id, src } => inner.set_svg_src(id, &src),
        BatchedDomOp::SetImageBytes { id, mime, bytes } => inner.set_image_bytes(id, &mime, &bytes),
        BatchedDomOp::AttachCanvasResizeObserver(id, on_resize) => {
            inner.attach_canvas_resize_observer(id, on_resize);
        }
    }
}

impl<B: DomBackend + 'static> DomBackend for BatchedDomBackend<B> {
    fn create_element(&mut self, tag: &str) -> DomNodeId {
        self.inner.create_element(tag)
    }

    fn create_svg_element(&mut self, tag: &str) -> DomNodeId {
        self.inner.create_svg_element(tag)
    }

    fn create_text(&mut self, text: &str) -> DomNodeId {
        self.inner.create_text(text)
    }

    fn create_comment(&mut self, data: &str) -> DomNodeId {
        self.inner.create_comment(data)
    }

    fn append_child(&mut self, parent: Option<DomNodeId>, child: DomNodeId) {
        self.pending
            .push_back(BatchedDomOp::AppendChild { parent, child });
    }

    fn insert_before(
        &mut self,
        parent: Option<DomNodeId>,
        child: DomNodeId,
        anchor: DomNodeId,
    ) -> bool {
        self.pending.push_back(BatchedDomOp::InsertBefore {
            parent,
            child,
            anchor,
        });
        true
    }

    fn remove_node(&mut self, id: DomNodeId) {
        self.pending.push_back(BatchedDomOp::RemoveNode(id));
    }

    fn clear_node_listeners(&mut self, id: DomNodeId) {
        self.inner.clear_node_listeners(id);
    }

    fn remove_node_detached(&mut self, id: DomNodeId) {
        self.pending.push_back(BatchedDomOp::RemoveNodeDetached(id));
    }

    fn begin_batch_flush(&mut self) -> bool {
        if self.phase != FlushPhase::Idle || self.pending.is_empty() {
            return false;
        }
        self.phase = FlushPhase::Active;
        self.reconciled_order_ops.clear();
        self.wave_remaining = self.pending.len();
        self.reentrant_waves = 0;
        self.flush_count = self.flush_count.saturating_add(1);
        true
    }

    fn step_batch_flush(&mut self) -> BatchFlushStep {
        if self.phase == FlushPhase::Idle {
            return BatchFlushStep::Done;
        }
        if self.wave_remaining == 0 {
            if self.pending.is_empty() || self.reentrant_waves >= MAX_REENTRANT_FLUSH_WAVES {
                return BatchFlushStep::Done;
            }
            self.reentrant_waves = self.reentrant_waves.saturating_add(1);
            self.wave_remaining = self.pending.len();
        }
        let Some(op) = self.pending.pop_front() else {
            return BatchFlushStep::Done;
        };
        self.wave_remaining = self.wave_remaining.saturating_sub(1);
        self.flushed_ops = self.flushed_ops.saturating_add(1);
        self.inner
            .set_effect_dispatch_mode(EffectDispatchMode::Deferred);
        let guard = DeferredModeGuard(&mut self.inner);
        let mut replay_state = ReplayState {
            phase: &mut self.phase,
            insert_before_fallbacks: &mut self.insert_before_fallbacks,
            reconciled_order_ops: &mut self.reconciled_order_ops,
        };
        replay_op(guard.0, &self.interner, op, &mut replay_state);
        let effects = guard.0.drain_deferred_effects();
        drop(guard);
        BatchFlushStep::Applied(effects)
    }

    fn end_batch_flush(&mut self) {
        self.phase = FlushPhase::Idle;
        self.wave_remaining = 0;
        self.reconciled_order_ops.clear();
        drop(self.inner.drain_deferred_effects());
        self.inner
            .set_effect_dispatch_mode(EffectDispatchMode::Immediate);
    }

    fn has_pending_batch(&self) -> bool {
        !self.pending.is_empty()
    }

    fn set_effect_dispatch_mode(&mut self, mode: EffectDispatchMode) {
        self.inner.set_effect_dispatch_mode(mode);
    }

    fn drain_deferred_effects(&mut self) -> Vec<DeferredDomEffect> {
        self.inner.drain_deferred_effects()
    }

    fn drain_reconciled_order_ops(&mut self) -> Vec<ReconciledDomOrderOp> {
        std::mem::take(&mut self.reconciled_order_ops)
    }

    fn flush_batch(&mut self) -> usize {
        self.flush_pending()
    }

    fn take_before_flush_hook(&mut self) -> Option<Box<dyn FnMut()>> {
        self.before_flush_hook.take()
    }

    fn set_text(&mut self, id: DomNodeId, text: &str) {
        self.pending.push_back(BatchedDomOp::SetText {
            id,
            text: text.to_owned(),
        });
    }

    fn set_attr(&mut self, id: DomNodeId, name: &str, value: &str) {
        let name = InternedName::from_table(&mut self.interner, name);
        self.pending.push_back(BatchedDomOp::SetAttr {
            id,
            name,
            value: value.to_owned(),
        });
    }

    fn remove_attr(&mut self, id: DomNodeId, name: &str) {
        let name = InternedName::from_table(&mut self.interner, name);
        self.pending
            .push_back(BatchedDomOp::RemoveAttr { id, name });
    }

    fn set_classes(&mut self, id: DomNodeId, classes: &[&str]) {
        let interned = classes
            .iter()
            .map(|c| InternedName::from_table(&mut self.interner, c))
            .collect();
        self.pending.push_back(BatchedDomOp::SetClasses {
            id,
            classes: interned,
        });
    }

    fn toggle_class(&mut self, id: DomNodeId, class_name: &str, enabled: bool) {
        let class_name = InternedName::from_table(&mut self.interner, class_name);
        self.pending.push_back(BatchedDomOp::ToggleClass {
            id,
            class_name,
            enabled,
        });
    }

    fn set_inline_style(&mut self, id: DomNodeId, css_text: &str) {
        self.pending.push_back(BatchedDomOp::SetInlineStyle {
            id,
            css_text: css_text.to_owned(),
        });
    }

    fn set_style_property(&mut self, id: DomNodeId, prop: &str, value: &str) {
        let prop = InternedName::from_table(&mut self.interner, prop);
        self.pending.push_back(BatchedDomOp::SetStyleProperty {
            id,
            prop,
            value: value.to_owned(),
        });
    }

    fn set_input_value(&mut self, id: DomNodeId, value: &str) {
        self.pending.push_back(BatchedDomOp::SetInputValue {
            id,
            value: value.to_owned(),
        });
    }

    fn set_checked(&mut self, id: DomNodeId, checked: bool) {
        self.pending
            .push_back(BatchedDomOp::SetChecked { id, checked });
    }

    fn set_disabled(&mut self, id: DomNodeId, disabled: bool) {
        self.pending
            .push_back(BatchedDomOp::SetDisabled { id, disabled });
    }

    fn set_select_options(&mut self, id: DomNodeId, options: &[(String, String, bool)]) {
        self.pending.push_back(BatchedDomOp::SetSelectOptions {
            id,
            options: options.to_vec(),
        });
    }

    fn set_svg_template(&mut self, id: DomNodeId, template: &SvgVectorTemplate) {
        self.pending.push_back(BatchedDomOp::SetSvgTemplate {
            id,
            template: template.clone(),
        });
    }

    fn set_svg_src(&mut self, id: DomNodeId, src: &str) {
        self.pending.push_back(BatchedDomOp::SetSvgSrc {
            id,
            src: src.to_owned(),
        });
    }

    fn set_image_bytes(&mut self, id: DomNodeId, mime: &str, bytes: &[u8]) {
        self.pending.push_back(BatchedDomOp::SetImageBytes {
            id,
            mime: mime.to_owned(),
            bytes: bytes.to_vec(),
        });
    }

    fn register_embedded_font(&mut self, key: &str, bytes: &[u8]) {
        self.inner.register_embedded_font(key, bytes);
    }

    fn inject_stylesheet(&mut self, css: &str, is_ua: bool) {
        self.inner.inject_stylesheet(css, is_ua);
    }

    fn set_color_scheme_preference(&mut self, pref: ColorSchemePreference) {
        self.inner.set_color_scheme_preference(pref);
    }

    fn set_animations_paused(&mut self, paused: bool) {
        self.inner.set_animations_paused(paused);
    }

    fn add_event_listener(
        &mut self,
        id: DomNodeId,
        kind: DomEventKind,
        handler: DomEventCallback,
    ) -> ListenerId {
        self.inner.add_event_listener(id, kind, handler)
    }

    fn remove_event_listener(&mut self, id: DomNodeId, listener_id: ListenerId) {
        self.inner.remove_event_listener(id, listener_id);
    }

    fn canvas_logical_size(&mut self, id: DomNodeId) -> Size {
        self.inner.canvas_logical_size(id)
    }

    fn attach_canvas_resize_observer(&mut self, id: DomNodeId, on_resize: Rc<dyn Fn()>) {
        self.pending
            .push_back(BatchedDomOp::AttachCanvasResizeObserver(id, on_resize));
    }

    fn submit_canvas_commands(&mut self, id: DomNodeId, size: Size, commands: &[CanvasCommand]) {
        self.inner.submit_canvas_commands(id, size, commands);
    }

    fn drain_mutations(&mut self) -> Vec<DomMutation> {
        self.inner.drain_mutations()
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn inner_any(&self) -> Option<&dyn Any> {
        self.inner.inner_any()
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn Any> {
        Some(self)
    }
}

impl WebDomTree {
    /// Creates a `WebDomTree` wrapped in [`BatchedDomBackend`] for single-flush turns (`W6`).
    pub fn new_batched() -> Self {
        #[cfg(target_arch = "wasm32")]
        {
            if let Some(browser) = crate::browser_backend::BrowserDomBackend::try_from_document() {
                return Self::with_backend(Box::new(BatchedDomBackend::new(browser)));
            }
        }
        Self::with_backend(Box::new(BatchedDomBackend::new(
            crate::mock_backend::MockDomBackend::new(),
        )))
    }

    /// Registers a reusable static subtree template for [`Self::instantiate_static`].
    pub fn register_static_template(&mut self, id: &'static str, spec: StaticTemplateSpec) {
        self.inner.borrow_mut().static_templates.insert(id, spec);
    }

    /// Instantiates a pre-registered static template under `parent`, returning its root id.
    pub fn instantiate_static(
        &mut self,
        parent: Option<DomNodeId>,
        template_id: &'static str,
    ) -> Option<DomNodeId> {
        let spec = self
            .inner
            .borrow()
            .static_templates
            .get(template_id)
            .cloned()?;
        Some(instantiate_spec(self, parent, &spec))
    }

    /// Flushes queued DOM batch mutations, running every live DOM effect outside `inner`'s `RefCell` borrow (`I11`).
    pub fn flush_dom_batch(&self) -> usize {
        let hook = self.inner.borrow_mut().backend.take_before_flush_hook();
        if let Some(mut f) = hook {
            f();
        }
        if !self.inner.borrow_mut().backend.begin_batch_flush() {
            return 0;
        }
        let _scope = FlushScopeGuard(self);
        let mut total = 0_usize;
        loop {
            let step = {
                let mut guard = self.inner.borrow_mut();
                let step = guard.backend.step_batch_flush();
                let order_ops = guard.backend.drain_reconciled_order_ops();
                for op in order_ops {
                    crate::tree::reconcile_order_op_locked(&mut guard, op);
                }
                step
            };
            match step {
                BatchFlushStep::Applied(effects) => {
                    total = total.saturating_add(1);
                    for effect in effects {
                        effect();
                    }
                }
                BatchFlushStep::Done => break,
            }
        }
        total
    }

    /// Returns `true` when queued DOM batch ops remain unapplied after a flush hit the wave cap.
    pub fn has_pending_dom_batch(&self) -> bool {
        self.inner.borrow().backend.has_pending_batch()
    }
}

fn instantiate_spec(
    tree: &mut WebDomTree,
    parent: Option<DomNodeId>,
    spec: &StaticTemplateSpec,
) -> DomNodeId {
    let nid = tree.create_html_element(parent, spec.tag);
    if !spec.classes.is_empty() {
        tree.set_element_classes(nid, &spec.classes);
    }
    for &(name, val) in &spec.attrs {
        tree.set_node_attr(nid, name, val);
    }
    if let Some(text) = spec.text {
        tree.set_static_text(nid, text);
    }
    for child in &spec.children {
        let _ = instantiate_spec(tree, Some(nid), child);
    }
    nid
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MockDomBackend;

    #[test]
    fn batched_fifo_preserves_svg_insert_validation_and_anchor_unmount_siblings() {
        let mut tree = WebDomTree::new_batched();
        let root = tree.create_html_element(None, "div");
        let other = tree.create_html_element(None, "div");
        let svg = tree.create_html_element(Some(root), "svg");
        let anchor = tree.create_anchor_node(Some(root));
        let sibling = tree.create_html_element(Some(root), "span");
        tree.place_dom_nodes_before_anchor(Some(root), anchor, &[sibling]);

        // Mismatched anchor parent must reject without mutating logical tree state (#3).
        assert!(!tree.insert_node_in_tree(Some(other), sibling, Some(anchor)));
        assert_eq!(
            tree.inner
                .borrow()
                .nodes
                .get(&sibling)
                .and_then(|m| m.parent),
            Some(root)
        );

        // Queue set_text("") then set_svg_template on the same node in one turn (#3 FIFO).
        tree.set_static_text(svg, "");
        let tpl = krui_ui_types::parse_svg_markup_to_template(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'></svg>",
        )
        .expect("valid svg template");
        tree.set_node_svg_template(svg, tpl.clone());
        assert!(tree.flush_dom_batch() > 0);
        let has_svg = tree.with_backend_ref(|b| {
            b.as_any()
                .and_then(|a| a.downcast_ref::<BatchedDomBackend<MockDomBackend>>())
                .and_then(|batched| batched.inner().node(svg))
                .is_some_and(|n| n.svg_template.as_ref() == Some(&tpl))
        });
        assert!(has_svg, "FIFO flush must keep SVG template after set_text");

        // Unmounting anchor under surviving parent removes anchor-mounted sibling (#1).
        tree.unmount_dom_node(anchor);
        assert!(tree.flush_dom_batch() > 0);
        let sibling_alive = tree.with_backend_ref(|b| {
            b.as_any()
                .and_then(|a| a.downcast_ref::<BatchedDomBackend<MockDomBackend>>())
                .is_some_and(|batched| batched.inner().node(sibling).is_some())
        });
        assert!(!sibling_alive, "anchor-mounted sibling must be detached");
    }
}
