//! Retained DOM tree (`WebDomTree`) backing `WebDomTreeBridge`.

use crate::backend::{DomBackend, DomNodeId};
use crate::mock_backend::MockDomBackend;
use krui_style::ColorSchemePreference;
use krui_ui_types::{CanvasDraw, CanvasRedrawMode};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct CanvasMeta {
    pub(crate) draw: Option<CanvasDraw>,
    pub(crate) mode: CanvasRedrawMode,
    pub(crate) dirty: bool,
    pub(crate) last_token_gen: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DomNodeKind {
    #[default]
    Html,
    ValueControl,
    Svg,
}

pub(crate) struct NodeMeta {
    pub(crate) parent: Option<DomNodeId>,
    pub(crate) children: Vec<DomNodeId>,
    pub(crate) anchor_mounted: Vec<DomNodeId>,
    pub(crate) anchor_owner: Option<DomNodeId>,
    pub(crate) canvas: CanvasMeta,
    pub(crate) kind: DomNodeKind,
    pub(crate) html_id: Option<String>,
    pub(crate) static_classes: Vec<String>,
    pub(crate) dynamic_classes: Vec<(u64, Vec<String>)>,
    pub(crate) alive: Rc<std::cell::Cell<bool>>,
    pub(crate) listeners: HashMap<crate::backend::DomEventKind, crate::backend::ListenerId>,
}

impl Default for NodeMeta {
    fn default() -> Self {
        Self {
            parent: None,
            children: Vec::new(),
            anchor_mounted: Vec::new(),
            anchor_owner: None,
            canvas: CanvasMeta::default(),
            kind: DomNodeKind::Html,
            html_id: None,
            static_classes: Vec::new(),
            dynamic_classes: Vec::new(),
            alive: Rc::new(std::cell::Cell::new(true)),
            listeners: HashMap::new(),
        }
    }
}

/// Static DOM blueprint cloned by [`WebDomTree::instantiate_static`] (`I5` / `W6`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StaticTemplateSpec {
    /// HTML or SVG element tag (`"div"`, `"table"`, `"svg"`, `"input"`, ...).
    pub tag: &'static str,
    /// Static `(name, value)` attributes applied on clone.
    pub attrs: Vec<(&'static str, &'static str)>,
    /// Static class tokens applied on clone.
    pub classes: Vec<&'static str>,
    /// Optional literal text content.
    pub text: Option<&'static str>,
    /// Nested child blueprints cloned in order.
    pub children: Vec<StaticTemplateSpec>,
}

pub(crate) struct WebDomInner {
    pub(crate) backend: Box<dyn DomBackend>,
    pub(crate) nodes: HashMap<DomNodeId, NodeMeta>,
    pub(crate) roots: Vec<DomNodeId>,
    pub(crate) scale_factor: f32,
    pub(crate) embedded_fonts: HashMap<String, Arc<[u8]>>,
    pub(crate) registered_scopes: std::collections::HashSet<&'static str>,
    pub(crate) static_templates: HashMap<&'static str, StaticTemplateSpec>,
}

/// Retained DOM tree backing `krui_web::WebDomTreeBridge`.
#[derive(Clone)]
pub struct WebDomTree {
    pub(crate) inner: Rc<RefCell<WebDomInner>>,
}

impl Default for WebDomTree {
    fn default() -> Self {
        Self::new()
    }
}

impl WebDomTree {
    /// Creates a `WebDomTree` using `BrowserDomBackend` on `wasm32` DOM targets or [`MockDomBackend`].
    pub fn new() -> Self {
        #[cfg(target_arch = "wasm32")]
        {
            if let Some(browser) = crate::browser_backend::BrowserDomBackend::try_from_document() {
                return Self::with_backend(Box::new(browser));
            }
        }
        Self::with_backend(Box::new(MockDomBackend::new()))
    }

    /// Creates a `WebDomTree` backed by an explicit [`DomBackend`].
    pub fn with_backend(backend: Box<dyn DomBackend>) -> Self {
        Self {
            inner: Rc::new(RefCell::new(WebDomInner {
                backend,
                nodes: HashMap::new(),
                roots: Vec::new(),
                scale_factor: 1.0,
                embedded_fonts: HashMap::new(),
                registered_scopes: std::collections::HashSet::new(),
                static_templates: HashMap::new(),
            })),
        }
    }

    /// Runs `f` with shared read access to the underlying [`DomBackend`].
    pub fn with_backend_ref<R>(&self, f: impl FnOnce(&dyn DomBackend) -> R) -> R {
        let guard = self.inner.borrow();
        f(guard.backend.as_ref())
    }

    /// Runs `f` with exclusive access to the underlying [`DomBackend`].
    pub fn with_backend_mut<R>(&mut self, f: impl FnOnce(&mut dyn DomBackend) -> R) -> R {
        let mut guard = self.inner.borrow_mut();
        f(guard.backend.as_mut())
    }

    pub(crate) fn with_inner_unborrowed<R>(&self, f: impl FnOnce(&mut WebDomInner) -> R) -> R {
        struct ResetGuard<'a>(&'a mut WebDomInner);
        impl Drop for ResetGuard<'_> {
            fn drop(&mut self) {
                drop(self.0.backend.drain_deferred_effects());
                self.0
                    .backend
                    .set_effect_dispatch_mode(crate::backend::EffectDispatchMode::Immediate);
            }
        }
        let (result, effects) = {
            let mut guard = self.inner.borrow_mut();
            guard
                .backend
                .set_effect_dispatch_mode(crate::backend::EffectDispatchMode::Deferred);
            let reset = ResetGuard(&mut guard);
            let result = f(reset.0);
            let effects = reset.0.backend.drain_deferred_effects();
            drop(reset);
            (result, effects)
        };
        for effect in effects {
            effect();
        }
        result
    }

    pub(crate) fn run_backend_unborrowed<R>(&self, f: impl FnOnce(&mut dyn DomBackend) -> R) -> R {
        self.with_inner_unborrowed(|inner| f(inner.backend.as_mut()))
    }

    /// Installs or replaces a runtime-managed stylesheet identified by `slot_key`.
    pub fn set_managed_stylesheet(&mut self, slot_key: &'static str, css: &str) {
        self.run_backend_unborrowed(|backend| backend.set_managed_stylesheet(slot_key, css));
    }

    /// Removes a runtime-managed stylesheet previously installed under `slot_key`.
    pub fn remove_managed_stylesheet(&mut self, slot_key: &'static str) {
        self.run_backend_unborrowed(|backend| backend.remove_managed_stylesheet(slot_key));
    }

    /// Returns the live browser `web_sys::Element` for `id`, if mounted under [`crate::BrowserDomBackend`].
    #[cfg(target_arch = "wasm32")]
    pub fn browser_element(&self, id: DomNodeId) -> Option<web_sys::Element> {
        self.with_backend_ref(|b| {
            b.inner_any()
                .and_then(|a| a.downcast_ref::<crate::browser_backend::BrowserDomBackend>())
                .and_then(|br| br.element_by_id(id))
        })
    }

    /// Returns the first top-level root node id, if mounted.
    pub fn root(&self) -> Option<DomNodeId> {
        self.inner.borrow().roots.first().copied()
    }

    /// Updates root `:root[data-krui-scheme]` preference (`System`, `Light`, `Dark`).
    pub fn set_color_scheme_preference(&mut self, pref: ColorSchemePreference) {
        self.run_backend_unborrowed(|backend| backend.set_color_scheme_preference(pref));
    }

    /// Pauses or resumes all CSS animations and transitions cleanly.
    pub fn set_animations_paused(&mut self, paused: bool) {
        self.run_backend_unborrowed(|backend| backend.set_animations_paused(paused));
    }

    /// Records the viewport HiDPI scale factor.
    pub fn set_scale_factor(&mut self, scale_factor: f32) {
        if scale_factor.is_finite() && scale_factor > 0.0 {
            self.inner.borrow_mut().scale_factor = scale_factor;
        }
    }

    /// Registers embedded font bytes under `krui://inline/<key>` for `@font-face` Blob resolution.
    pub fn register_embedded_font(&mut self, key: &str, bytes: Arc<[u8]>) {
        self.inner
            .borrow_mut()
            .embedded_fonts
            .insert(key.to_string(), Arc::clone(&bytes));
        self.run_backend_unborrowed(|backend| backend.register_embedded_font(key, &bytes));
    }

    /// Requests redraw of `<canvas>` node `id` without holding any `RefCell` borrow across `draw`.
    pub fn request_canvas_redraw(&self, id: DomNodeId) {
        self.redraw_canvas_tracked(id);
    }

    /// Drains recorded mutations when backed by [`MockDomBackend`].
    pub fn drain_mutations(&mut self) -> Vec<crate::backend::DomMutation> {
        self.inner.borrow_mut().backend.drain_mutations()
    }
}

mod mutations;
pub(crate) use mutations::{reconcile_order_op_locked, record_created_node_locked};
