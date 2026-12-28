//! Live browser `web-sys` [`DomBackend`] targeting `#krui-root`.

use crate::backend::DomNodeId;
use crate::browser_canvas2d::CanvasBinding;
use crate::browser_events::{
    INITIAL_TAP_STATE, RegisteredListener, TapState, attach_delegated_ripple_listener,
};
use crate::browser_svg_fetch::SvgFetchState;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::JsCast;

struct LiveNodeEntry {
    node: web_sys::Node,
    is_composing: Rc<Cell<bool>>,
    pointer_positions: Rc<RefCell<HashMap<i32, (f32, f32)>>>,
    last_tap: Rc<Cell<TapState>>,
    listeners: Vec<RegisteredListener>,
    canvas: Option<CanvasBinding>,
    blob_url: Option<String>,
}

impl Drop for LiveNodeEntry {
    fn drop(&mut self) {
        if let Some(url) = self.blob_url.take() {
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
    style_elements: Vec<web_sys::Element>,
    font_blob_urls: HashMap<String, String>,
    svg_fetch: Rc<RefCell<SvgFetchState>>,
    _ripple_listener: Option<RegisteredListener>,
}

impl Drop for BrowserDomBackend {
    fn drop(&mut self) {
        self.nodes.clear();
        for style_el in self.style_elements.drain(..) {
            if let Some(parent) = style_el.parent_node() {
                drop(parent.remove_child(&style_el));
            }
        }
        for url in self.font_blob_urls.values() {
            drop(web_sys::Url::revoke_object_url(url));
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
        let _ripple_listener = attach_delegated_ripple_listener(&root);
        Some(Self {
            document,
            root,
            next_id: 1,
            next_listener_id: 1,
            nodes: HashMap::new(),
            style_elements: Vec::new(),
            font_blob_urls: HashMap::new(),
            svg_fetch: Rc::new(RefCell::new(SvgFetchState::default())),
            _ripple_listener,
        })
    }

    /// Returns the underlying `web_sys::Element` for a live [`DomNodeId`].
    pub fn element_by_id(&self, id: DomNodeId) -> Option<web_sys::Element> {
        self.nodes
            .get(&id)
            .and_then(|e| e.node.clone().dyn_into::<web_sys::Element>().ok())
    }

    fn alloc_entry(&mut self, node: web_sys::Node) -> DomNodeId {
        let id = DomNodeId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        self.nodes.insert(
            id,
            LiveNodeEntry {
                node,
                is_composing: Rc::new(Cell::new(false)),
                pointer_positions: Rc::new(RefCell::new(HashMap::new())),
                last_tap: Rc::new(Cell::new(INITIAL_TAP_STATE)),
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

    fn create_blob_url(&self, mime: &str, bytes: &[u8]) -> Option<String> {
        let arr = js_sys::Uint8Array::from(bytes);
        let parts = js_sys::Array::of1(&arr);
        let bag = web_sys::BlobPropertyBag::new();
        bag.set_type(mime);
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &bag).ok()?;
        web_sys::Url::create_object_url_with_blob(&blob).ok()
    }
    #[must_use]
    fn create_fallback_node(&self) -> web_sys::Node {
        self.document.create_text_node("").unchecked_into()
    }
}

mod dom_impl;
