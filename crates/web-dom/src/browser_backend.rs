//! Live browser `web-sys` [`DomBackend`] targeting `#krui-root`.

use crate::backend::{DeferredDomEffect, DomNodeId, EffectDispatchMode};
use crate::browser_canvas2d::CanvasBinding;
use crate::browser_events::{
    INITIAL_TAP_STATE, ImeNodeState, PointerListenerState, RegisteredListener,
    attach_delegated_ripple_listener,
};
use crate::browser_svg_fetch::SvgFetchState;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::JsCast;

struct LiveNodeEntry {
    node: web_sys::Node,
    parent: Option<DomNodeId>,
    children: Vec<DomNodeId>,
    is_svg: bool,
    last_text: Option<String>,
    ime: Option<ImeNodeState>,
    has_base_ime_tracker: bool,
    pointer_state: Option<PointerListenerState>,
    listeners: Vec<RegisteredListener>,
    canvas: Option<CanvasBinding>,
    blob_url: Option<Rc<RefCell<Option<String>>>>,
}

impl LiveNodeEntry {
    fn ensure_ime(&mut self) -> ImeNodeState {
        self.ime.get_or_insert_with(ImeNodeState::default).clone()
    }

    fn ensure_pointer_state(&mut self) -> PointerListenerState {
        self.pointer_state
            .get_or_insert_with(|| {
                (
                    Rc::new(RefCell::new(HashMap::new())),
                    Rc::new(Cell::new(INITIAL_TAP_STATE)),
                )
            })
            .clone()
    }
}

impl Drop for LiveNodeEntry {
    fn drop(&mut self) {
        if let Some(slot) = self.blob_url.take()
            && let Ok(mut g) = slot.try_borrow_mut()
            && let Some(url) = g.take()
        {
            drop(web_sys::Url::revoke_object_url(&url));
        }
    }
}

/// Real browser DOM backend backed by `web-sys` inside `#krui-root`.
pub struct BrowserDomBackend {
    document: web_sys::Document,
    root: web_sys::Element,
    next_id: u32,
    next_listener_id: u64,
    nodes: HashMap<DomNodeId, LiveNodeEntry>,
    style_elements: Rc<RefCell<Vec<web_sys::Element>>>,
    managed_style_elements: Rc<RefCell<HashMap<&'static str, web_sys::Element>>>,
    anim_pause_style: Rc<RefCell<Option<web_sys::Element>>>,
    has_ripple_css: Rc<Cell<bool>>,
    font_blob_urls: Rc<RefCell<HashMap<String, String>>>,
    svg_fetch: Rc<RefCell<SvgFetchState>>,
    effect_mode: EffectDispatchMode,
    deferred_effects: Vec<DeferredDomEffect>,
    _ripple_listener: Option<RegisteredListener>,
}

impl Drop for BrowserDomBackend {
    fn drop(&mut self) {
        self.svg_fetch.borrow_mut().abort_all();
        self.nodes.clear();
        if let Ok(mut pause_slot) = self.anim_pause_style.try_borrow_mut()
            && let Some(pause_el) = pause_slot.take()
            && let Some(parent) = pause_el.parent_node()
        {
            drop(parent.remove_child(&pause_el));
        }
        if let Ok(mut styles) = self.style_elements.try_borrow_mut() {
            for style_el in styles.drain(..) {
                if let Some(parent) = style_el.parent_node() {
                    drop(parent.remove_child(&style_el));
                }
            }
        }
        if let Ok(mut managed) = self.managed_style_elements.try_borrow_mut() {
            for (_, style_el) in managed.drain() {
                if let Some(parent) = style_el.parent_node() {
                    drop(parent.remove_child(&style_el));
                }
            }
        }
        if let Ok(urls) = self.font_blob_urls.try_borrow_mut() {
            for url in urls.values() {
                drop(web_sys::Url::revoke_object_url(url));
            }
        }
    }
}

impl BrowserDomBackend {
    /// Creates a [`BrowserDomBackend`] mounted into `#krui-root` (or `None` outside DOM hosts).
    pub fn try_from_document() -> Option<Self> {
        let document = web_sys::window()?.document()?;
        let root = document
            .get_element_by_id("krui-root")
            .or_else(|| document.body().map(|b| b.unchecked_into()))?;
        root.set_inner_html("");
        let has_ripple_css = Rc::new(Cell::new(false));
        let _ripple_listener = attach_delegated_ripple_listener(&root, Rc::clone(&has_ripple_css));
        Some(Self {
            document,
            root,
            next_id: 1,
            next_listener_id: 1,
            nodes: HashMap::new(),
            style_elements: Rc::new(RefCell::new(Vec::new())),
            managed_style_elements: Rc::new(RefCell::new(HashMap::new())),
            anim_pause_style: Rc::new(RefCell::new(None)),
            has_ripple_css,
            font_blob_urls: Rc::new(RefCell::new(HashMap::new())),
            svg_fetch: Rc::new(RefCell::new(SvgFetchState::default())),
            effect_mode: EffectDispatchMode::Immediate,
            deferred_effects: Vec::new(),
            _ripple_listener,
        })
    }

    fn run_or_defer(&mut self, effect: impl FnOnce() + 'static) {
        match self.effect_mode {
            EffectDispatchMode::Immediate => effect(),
            EffectDispatchMode::Deferred => self.deferred_effects.push(Box::new(effect)),
        }
    }

    /// Returns the underlying `web_sys::Element` for a live [`DomNodeId`].
    pub fn element_by_id(&self, id: DomNodeId) -> Option<web_sys::Element> {
        self.nodes
            .get(&id)
            .and_then(|e| e.node.clone().dyn_into::<web_sys::Element>().ok())
    }

    fn alloc_entry(&mut self, node: web_sys::Node, is_svg: bool) -> DomNodeId {
        let id = DomNodeId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        self.nodes.insert(
            id,
            LiveNodeEntry {
                node,
                parent: None,
                children: Vec::new(),
                is_svg,
                last_text: None,
                ime: None,
                has_base_ime_tracker: false,
                pointer_state: None,
                listeners: Vec::new(),
                canvas: None,
                blob_url: None,
            },
        );
        id
    }

    fn parent_node(&self, parent: Option<DomNodeId>) -> Option<&web_sys::Node> {
        match parent {
            None => Some(self.root.as_ref()),
            Some(pid) => self.nodes.get(&pid).map(|e| &e.node),
        }
    }

    #[must_use]
    fn create_fallback_node(&self) -> web_sys::Node {
        self.document.create_text_node("").unchecked_into()
    }
}

pub(super) fn create_blob_url(mime: &str, bytes: &[u8]) -> Option<String> {
    let arr = js_sys::Uint8Array::from(bytes);
    let parts = js_sys::Array::of1(&arr);
    let bag = web_sys::BlobPropertyBag::new();
    bag.set_type(mime);
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &bag).ok()?;
    web_sys::Url::create_object_url_with_blob(&blob).ok()
}

mod dom_mutation;
