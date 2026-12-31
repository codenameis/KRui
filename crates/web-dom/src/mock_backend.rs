//! Deterministic in-memory [`DomBackend`] used for native tests and headless verification.

mod mock_node;
pub use self::mock_node::{MockDomNode, MockImeState};

use crate::backend::{
    DeferredDomEffect, DomBackend, DomEventCallback, DomEventKind, DomMutation, DomNodeId,
    EffectDispatchMode, ListenerId,
};
use krui_style::ColorSchemePreference;
use krui_ui_types::{CanvasCommand, Size, SvgVectorTemplate};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

type MutationHook = Box<dyn FnMut(&DomMutation)>;

/// Deterministic host-free DOM backend for `cargo test -p krui-web` and headless WASM unit tests.
pub struct MockDomBackend {
    next_id: u32,
    next_listener_id: u64,
    pub(super) roots: Vec<DomNodeId>,
    pub(super) nodes: HashMap<DomNodeId, MockDomNode>,
    pub(super) listeners: HashMap<(DomNodeId, ListenerId), (DomEventKind, DomEventCallback)>,
    mutations: Vec<DomMutation>,
    on_mutation_hook: Option<Rc<RefCell<MutationHook>>>,
    effect_mode: EffectDispatchMode,
    deferred_effects: Vec<DeferredDomEffect>,
    pub(super) stylesheets: Vec<(bool, String)>,
    pub(super) managed_stylesheets: BTreeMap<&'static str, String>,
    pub(super) fonts: HashMap<String, Vec<u8>>,
    /// Currently configured CSS color scheme preference on `:root`.
    pub color_scheme: ColorSchemePreference,
    /// Whether `:root[data-krui-anim-paused="true"]` is currently active.
    pub animations_paused: bool,
    /// Number of real DOM `insert_before` moves performed (used by W2 LIS verification).
    pub insert_before_calls: u64,
    /// Last node focused via [`DomBackend::execute_node_command`].
    pub focused_node: Option<DomNodeId>,
    /// Last node passed to `NodeCommand::ScrollIntoView`.
    pub last_scrolled_into_view: Option<DomNodeId>,
    /// Last node passed to `NodeCommand::SelectAll`.
    pub last_selected_all: Option<DomNodeId>,
    /// FIFO log of imperative node commands executed on live nodes.
    pub executed_commands: Vec<(DomNodeId, krui_ui_types::NodeCommand)>,
}

impl Default for MockDomBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MockDomBackend {
    /// Creates an empty [`MockDomBackend`].
    pub fn new() -> Self {
        Self {
            next_id: 1,
            next_listener_id: 1,
            roots: Vec::new(),
            nodes: HashMap::new(),
            listeners: HashMap::new(),
            mutations: Vec::new(),
            on_mutation_hook: None,
            effect_mode: EffectDispatchMode::Immediate,
            deferred_effects: Vec::new(),
            stylesheets: Vec::new(),
            managed_stylesheets: BTreeMap::new(),
            fonts: HashMap::new(),
            color_scheme: ColorSchemePreference::System,
            animations_paused: false,
            insert_before_calls: 0,
            focused_node: None,
            last_scrolled_into_view: None,
            last_selected_all: None,
            executed_commands: Vec::new(),
        }
    }

    /// Installs a panic-safe callback invoked on every recorded [`DomMutation`].
    pub fn set_on_mutation_hook(&mut self, hook: impl FnMut(&DomMutation) + 'static) {
        self.on_mutation_hook = Some(Rc::new(RefCell::new(Box::new(hook))));
    }

    fn record_mutation(&mut self, mutation: DomMutation) {
        self.mutations.push(mutation.clone());
        let Some(hook) = self.on_mutation_hook.as_ref().map(Rc::clone) else {
            return;
        };
        match self.effect_mode {
            EffectDispatchMode::Immediate => {
                if let Ok(mut f) = hook.try_borrow_mut() {
                    f(&mutation);
                }
            }
            EffectDispatchMode::Deferred => {
                self.deferred_effects.push(Box::new(move || {
                    if let Ok(mut f) = hook.try_borrow_mut() {
                        f(&mutation);
                    }
                }));
            }
        }
    }

    fn alloc_node(&mut self, tag: &str) -> DomNodeId {
        let id = DomNodeId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        self.nodes.insert(
            id,
            MockDomNode {
                id,
                tag: tag.to_string(),
                parent: None,
                children: Vec::new(),
                text: String::new(),
                attrs: HashMap::new(),
                classes: Vec::new(),
                inline_style: String::new(),
                style_props: HashMap::new(),
                value: String::new(),
                initial_value: None,
                checked: false,
                initial_checked: None,
                pending_value: None,
                comp_start_value: None,
                disabled: false,
                ime_state: MockImeState::Idle,
                select_options: Vec::new(),
                svg_template: None,
                svg_src: None,
                canvas_commands: Vec::new(),
            },
        );
        id
    }

    fn detach_from_parent(&mut self, child: DomNodeId) {
        let prev_parent = self.nodes.get(&child).and_then(|n| n.parent);
        match prev_parent {
            Some(pid) => {
                if let Some(p) = self.nodes.get_mut(&pid) {
                    p.children.retain(|&c| c != child);
                }
            }
            None => self.roots.retain(|&r| r != child),
        }
    }

    fn creates_cycle(&self, mut cur: Option<DomNodeId>, child: DomNodeId) -> bool {
        while let Some(cid) = cur {
            if cid == child {
                return true;
            }
            cur = self.nodes.get(&cid).and_then(|n| n.parent);
        }
        false
    }

    fn collect_subtree(&self, id: DomNodeId, out: &mut Vec<DomNodeId>) {
        out.push(id);
        if let Some(node) = self.nodes.get(&id) {
            for &child in &node.children {
                self.collect_subtree(child, out);
            }
        }
    }
}

impl DomBackend for MockDomBackend {
    fn set_effect_dispatch_mode(&mut self, mode: EffectDispatchMode) {
        self.effect_mode = mode;
    }

    fn drain_deferred_effects(&mut self) -> Vec<DeferredDomEffect> {
        std::mem::take(&mut self.deferred_effects)
    }

    fn create_element(&mut self, tag: &str) -> DomNodeId {
        let id = self.alloc_node(tag);
        self.record_mutation(DomMutation::CreateElement {
            id,
            tag: tag.to_string(),
        });
        id
    }

    fn create_svg_element(&mut self, tag: &str) -> DomNodeId {
        let id = self.alloc_node(tag);
        self.record_mutation(DomMutation::CreateElement {
            id,
            tag: tag.to_string(),
        });
        id
    }

    fn create_text(&mut self, text: &str) -> DomNodeId {
        let id = self.alloc_node("#text");
        if let Some(node) = self.nodes.get_mut(&id) {
            node.text = text.to_string();
        }
        self.record_mutation(DomMutation::SetText {
            id,
            text: text.to_string(),
        });
        id
    }

    fn create_comment(&mut self, data: &str) -> DomNodeId {
        let id = self.alloc_node("#comment");
        if let Some(node) = self.nodes.get_mut(&id) {
            node.text = data.to_string();
        }
        self.record_mutation(DomMutation::CreateComment {
            id,
            data: data.to_string(),
        });
        id
    }

    fn append_child(&mut self, parent: Option<DomNodeId>, child: DomNodeId) {
        if self.creates_cycle(parent, child) {
            return;
        }
        self.detach_from_parent(child);
        if let Some(node) = self.nodes.get_mut(&child) {
            node.parent = parent;
        }
        match parent {
            Some(pid) => {
                if let Some(p) = self.nodes.get_mut(&pid) {
                    p.children.push(child);
                }
            }
            None => self.roots.push(child),
        }
        self.record_mutation(DomMutation::AppendChild { parent, child });
    }

    fn insert_before(
        &mut self,
        parent: Option<DomNodeId>,
        child: DomNodeId,
        anchor: DomNodeId,
    ) -> bool {
        if child == anchor || !self.nodes.contains_key(&child) {
            return false;
        }
        if let Some(pid) = parent
            && (!self.nodes.contains_key(&pid) || self.creates_cycle(Some(pid), child))
        {
            return false;
        }
        let anchor_present = match parent {
            Some(pid) => self
                .nodes
                .get(&pid)
                .is_some_and(|p| p.children.contains(&anchor)),
            None => self.roots.contains(&anchor),
        };
        if !anchor_present {
            return false;
        }
        self.detach_from_parent(child);
        if let Some(node) = self.nodes.get_mut(&child) {
            node.parent = parent;
        }
        let target_list = match parent {
            Some(pid) => match self.nodes.get_mut(&pid) {
                Some(p) => &mut p.children,
                None => return false,
            },
            None => &mut self.roots,
        };
        let Some(pos) = target_list.iter().position(|&id| id == anchor) else {
            return false;
        };
        target_list.insert(pos, child);
        self.insert_before_calls = self.insert_before_calls.saturating_add(1);
        self.record_mutation(DomMutation::AppendChild { parent, child });
        true
    }

    fn remove_node(&mut self, id: DomNodeId) {
        self.detach_from_parent(id);
        let mut to_remove = Vec::new();
        self.collect_subtree(id, &mut to_remove);
        for rem in to_remove {
            if self.focused_node == Some(rem) {
                self.focused_node = None;
            }
            self.nodes.remove(&rem);
            self.listeners.retain(|&(nid, _), _| nid != rem);
        }
        self.record_mutation(DomMutation::RemoveNode { id });
    }

    fn clear_node_listeners(&mut self, id: DomNodeId) {
        self.listeners.retain(|&(nid, _), _| nid != id);
    }

    fn remove_node_detached(&mut self, id: DomNodeId) {
        if self.focused_node == Some(id) {
            self.focused_node = None;
        }
        self.nodes.remove(&id);
        self.listeners.retain(|&(nid, _), _| nid != id);
    }

    fn set_text(&mut self, id: DomNodeId, text: &str) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.text = text.to_string();
        }
        self.record_mutation(DomMutation::SetText {
            id,
            text: text.to_string(),
        });
    }

    fn set_attr(&mut self, id: DomNodeId, name: &str, value: &str) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.attrs.insert(name.to_string(), value.to_string());
        }
        self.record_mutation(DomMutation::SetAttribute {
            id,
            name: name.to_string(),
            value: value.to_string(),
        });
    }

    fn remove_attr(&mut self, id: DomNodeId, name: &str) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.attrs.remove(name);
            if name == "class" {
                node.classes.clear();
            }
        }
    }

    fn set_classes(&mut self, id: DomNodeId, classes: &[&str]) {
        let owned: Vec<String> = classes.iter().map(|s| (*s).to_string()).collect();
        if let Some(node) = self.nodes.get_mut(&id) {
            node.classes = owned.clone();
        }
        self.record_mutation(DomMutation::SetClasses { id, classes: owned });
    }

    fn toggle_class(&mut self, id: DomNodeId, class_name: &str, enabled: bool) {
        if let Some(node) = self.nodes.get_mut(&id) {
            if enabled {
                if !node.classes.iter().any(|c| c == class_name) {
                    node.classes.push(class_name.to_string());
                }
            } else {
                node.classes.retain(|c| c != class_name);
            }
        }
    }

    fn set_inline_style(&mut self, id: DomNodeId, css_text: &str) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.inline_style = css_text.to_string();
        }
        self.record_mutation(DomMutation::SetInlineStyle {
            id,
            style: css_text.to_string(),
        });
    }

    fn set_style_property(&mut self, id: DomNodeId, prop: &str, value: &str) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.style_props.insert(prop.to_string(), value.to_string());
        }
    }

    fn set_input_value(&mut self, id: DomNodeId, value: &str) {
        if let Some(node) = self.nodes.get_mut(&id) {
            if node.initial_value.is_none() {
                node.initial_value = Some(value.to_string());
            }
            if node.ime_state == crate::mock_backend::MockImeState::Composing {
                node.pending_value = Some(value.to_string());
            } else if node.value != value {
                node.value = value.to_string();
            }
        }
        self.record_mutation(DomMutation::SetInputValue {
            id,
            value: value.to_string(),
        });
    }

    fn set_checked(&mut self, id: DomNodeId, checked: bool) {
        if let Some(node) = self.nodes.get_mut(&id) {
            if node.initial_checked.is_none() {
                node.initial_checked = Some(checked);
            }
            node.checked = checked;
        }
    }

    fn set_disabled(&mut self, id: DomNodeId, disabled: bool) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.disabled = disabled;
        }
    }

    fn set_select_options(&mut self, id: DomNodeId, options: &[(String, String, bool)]) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.select_options = options.to_vec();
            node.value = options
                .iter()
                .find(|(_, _, sel)| *sel)
                .or_else(|| options.first())
                .map(|(v, _, _)| v.clone())
                .unwrap_or_default();
        }
    }

    fn set_svg_template(&mut self, id: DomNodeId, template: &SvgVectorTemplate) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.svg_template = Some(template.clone());
        }
        self.record_mutation(DomMutation::MountSvgTemplate { id });
    }

    fn set_svg_src(&mut self, id: DomNodeId, src: &str) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.svg_src = Some(src.to_string());
        }
        self.record_mutation(DomMutation::SetSvgSrc {
            id,
            src: src.to_string(),
        });
    }

    fn set_image_bytes(&mut self, id: DomNodeId, mime: &str, bytes: &[u8]) {
        self.set_attr(id, "data-inline-mime", mime);
        self.set_attr(id, "data-inline-bytes", &bytes.len().to_string());
    }

    fn register_embedded_font(&mut self, key: &str, bytes: &[u8]) {
        self.fonts.insert(key.to_string(), bytes.to_vec());
    }

    fn inject_stylesheet(&mut self, css: &str, is_ua: bool) {
        self.stylesheets.push((is_ua, css.to_string()));
    }

    fn set_managed_stylesheet(&mut self, slot_key: &'static str, css: &str) {
        self.managed_stylesheets.insert(slot_key, css.to_string());
    }

    fn remove_managed_stylesheet(&mut self, slot_key: &'static str) {
        self.managed_stylesheets.remove(slot_key);
    }

    fn set_color_scheme_preference(&mut self, pref: ColorSchemePreference) {
        self.color_scheme = pref;
    }

    fn set_animations_paused(&mut self, paused: bool) {
        self.animations_paused = paused;
    }

    fn add_event_listener(
        &mut self,
        id: DomNodeId,
        kind: DomEventKind,
        handler: DomEventCallback,
    ) -> ListenerId {
        let lid = ListenerId(self.next_listener_id);
        self.next_listener_id = self.next_listener_id.saturating_add(1);
        self.listeners.insert((id, lid), (kind, handler));
        lid
    }

    fn remove_event_listener(&mut self, id: DomNodeId, listener_id: ListenerId) {
        self.listeners.remove(&(id, listener_id));
    }

    fn canvas_logical_size(&mut self, _id: DomNodeId) -> Size {
        Size::new(428.0, 260.0)
    }

    fn attach_canvas_resize_observer(&mut self, _id: DomNodeId, _on_resize: Rc<dyn Fn()>) {}

    fn submit_canvas_commands(&mut self, id: DomNodeId, _size: Size, commands: &[CanvasCommand]) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.canvas_commands = commands.to_vec();
        }
    }

    fn execute_node_command(&mut self, id: DomNodeId, cmd: krui_ui_types::NodeCommand) {
        if !self.nodes.contains_key(&id) {
            return;
        }
        match cmd {
            krui_ui_types::NodeCommand::Focus => self.focused_node = Some(id),
            krui_ui_types::NodeCommand::ScrollIntoView => self.last_scrolled_into_view = Some(id),
            krui_ui_types::NodeCommand::SelectAll => self.last_selected_all = Some(id),
        }
        self.executed_commands.push((id, cmd));
    }

    fn drain_mutations(&mut self) -> Vec<DomMutation> {
        std::mem::take(&mut self.mutations)
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}
