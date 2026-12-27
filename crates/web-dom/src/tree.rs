//! Retained reactive DOM tree (`WebDomTree`), view fragments (`WebViewFragment`), and lifecycle scopes.

use crate::backend::{DomBackend, DomNodeId};
use crate::mock_backend::MockDomBackend;
use crate::slots::{SharedSlotRegistry, SlotHostRegistry};
use krui_signals::{ReactiveSession, Scope};
use krui_style::ColorSchemePreference;
use krui_ui_types::CanvasDraw;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Reference-counted branch mounter closure used by `<if>` and `<for><empty>` constructs.
pub type WebBranchMountFn =
    std::rc::Rc<dyn Fn(&mut WebDomTree, Option<DomNodeId>) -> Vec<DomNodeId>>;

type WebOnceFragmentFn = Box<dyn FnOnce(&mut WebDomTree, Option<DomNodeId>) -> Vec<DomNodeId>>;

enum WebFragmentMountInner {
    Once(WebOnceFragmentFn),
    Repeatable(WebBranchMountFn),
}

/// Compiled UI fragment produced by `krui!` / `include_krui!` for `WebDomTree`.
pub struct WebViewFragment {
    builder: WebFragmentMountInner,
}

impl WebViewFragment {
    /// Creates a [`WebViewFragment`] wrapping a one-shot node builder closure.
    pub fn new(
        f: impl FnOnce(&mut WebDomTree, Option<DomNodeId>) -> Vec<DomNodeId> + 'static,
    ) -> Self {
        Self {
            builder: WebFragmentMountInner::Once(Box::new(f)),
        }
    }

    /// Creates a reusable [`WebViewFragment`] from an `Fn` mount closure (`RouterOutlet` parity).
    pub fn repeatable(
        f: impl Fn(&mut WebDomTree, Option<DomNodeId>) -> Vec<DomNodeId> + 'static,
    ) -> Self {
        Self {
            builder: WebFragmentMountInner::Repeatable(Rc::new(f)),
        }
    }

    /// Returns `true` when this fragment can be remounted repeatedly without re-running setup.
    #[must_use]
    pub fn is_repeatable(&self) -> bool {
        matches!(self.builder, WebFragmentMountInner::Repeatable(_))
    }

    /// Mounts this fragment into `tree` under `parent`, returning top-level DOM node ids.
    pub fn mount(self, tree: &mut WebDomTree, parent: Option<DomNodeId>) -> Vec<DomNodeId> {
        match self.builder {
            WebFragmentMountInner::Once(f) => f(tree, parent),
            WebFragmentMountInner::Repeatable(f) => f(tree, parent),
        }
    }

    /// Remounts a `Repeatable` fragment without consuming `self`; returns `None` for one-shot fragments.
    pub fn mount_retained(
        &self,
        tree: &mut WebDomTree,
        parent: Option<DomNodeId>,
    ) -> Option<Vec<DomNodeId>> {
        match &self.builder {
            WebFragmentMountInner::Once(_) => None,
            WebFragmentMountInner::Repeatable(f) => Some(f(tree, parent)),
        }
    }
}

/// Legacy prototype mount handle kept for backwards API compatibility.
pub struct WebMount {
    root_scope: Scope,
    mutations: Vec<crate::backend::DomMutation>,
}

impl Default for WebMount {
    fn default() -> Self {
        Self::new()
    }
}

impl WebMount {
    /// Creates an empty prototype mount handle.
    pub fn new() -> Self {
        Self {
            root_scope: Scope::new(),
            mutations: Vec::new(),
        }
    }

    /// Mounts `fragment` into a fresh mock-backed `WebDomTree` and records its mutations.
    pub fn mount(&mut self, fragment: WebViewFragment) -> Vec<DomNodeId> {
        let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
        let ids = self.root_scope.run(|| fragment.mount(&mut tree, None));
        self.mutations.extend(tree.drain_mutations());
        ids
    }

    /// Returns recorded mutations from legacy [`WebMount::mount`] calls.
    pub fn mutations(&self) -> &[crate::backend::DomMutation] {
        &self.mutations
    }

    /// Disposes reactive effects attached to this mount.
    pub fn dispose(&mut self) {
        self.root_scope.dispose();
    }
}

#[derive(Default)]
pub(crate) struct CanvasMeta {
    pub(crate) draw: Option<CanvasDraw>,
    pub(crate) dirty: bool,
    pub(crate) watcher: Option<krui_signals::Effect>,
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
    pub(crate) anchor_cleanup: Option<Rc<dyn Fn()>>,
    pub(crate) canvas: CanvasMeta,
    pub(crate) effects: Vec<krui_signals::Effect>,
    pub(crate) kind: DomNodeKind,
    pub(crate) html_id: Option<String>,
    pub(crate) static_classes: Vec<String>,
    pub(crate) dynamic_classes: Vec<(u64, Vec<String>)>,
    pub(crate) next_dyn_class_id: u64,
    pub(crate) paint_translate: [f32; 3],
    pub(crate) paint_scale: [f32; 2],
    pub(crate) animate_flip: bool,
}

impl Default for NodeMeta {
    fn default() -> Self {
        Self {
            parent: None,
            children: Vec::new(),
            anchor_mounted: Vec::new(),
            anchor_cleanup: None,
            canvas: CanvasMeta::default(),
            effects: Vec::new(),
            kind: DomNodeKind::Html,
            html_id: None,
            static_classes: Vec::new(),
            dynamic_classes: Vec::new(),
            next_dyn_class_id: 0,
            paint_translate: [0.0, 0.0, 0.0],
            paint_scale: [1.0, 1.0],
            animate_flip: false,
        }
    }
}

pub(crate) struct WebDomInner {
    pub(crate) backend: Box<dyn DomBackend>,
    pub(crate) session: ReactiveSession,
    pub(crate) nodes: HashMap<DomNodeId, NodeMeta>,
    pub(crate) roots: Vec<DomNodeId>,
    pub(crate) root_scope: Scope,
    pub(crate) scale_factor: f32,
    pub(crate) embedded_fonts: HashMap<String, Arc<[u8]>>,
    pub(crate) slots: SharedSlotRegistry,
    pub(crate) registered_scopes: std::collections::HashSet<&'static str>,
}

/// Retained fine-grained reactive DOM tree matching `krui-core::ViewTree`'s public surface.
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

    /// Creates a `WebDomTree` backed by an explicit [`DomBackend`] (useful for unit tests).
    pub fn with_backend(backend: Box<dyn DomBackend>) -> Self {
        #[cfg(target_arch = "wasm32")]
        crate::init_wasm_resource_spawner();
        Self {
            inner: Rc::new(RefCell::new(WebDomInner {
                backend,
                session: ReactiveSession::current(),
                nodes: HashMap::new(),
                roots: Vec::new(),
                root_scope: Scope::new(),
                scale_factor: 1.0,
                embedded_fonts: HashMap::new(),
                slots: Rc::new(RefCell::new(SlotHostRegistry::default())),
                registered_scopes: std::collections::HashSet::new(),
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

    /// Marks `id` as participating in keyed `<for>` FLIP reorder animations.
    pub fn set_node_animate_flip(&mut self, id: DomNodeId, enabled: bool) {
        let mut guard = self.inner.borrow_mut();
        if let Some(meta) = guard.nodes.get_mut(&id) {
            meta.animate_flip = enabled;
        }
    }

    /// Returns the live browser `web_sys::Element` for `id`, if mounted under [`crate::BrowserDomBackend`].
    #[cfg(target_arch = "wasm32")]
    pub fn browser_element(&self, id: DomNodeId) -> Option<web_sys::Element> {
        self.with_backend_ref(|b| {
            b.as_any()
                .and_then(|a| a.downcast_ref::<crate::browser_backend::BrowserDomBackend>())
                .and_then(|br| br.element_by_id(id))
        })
    }

    /// Returns the first top-level root node id, if mounted.
    pub fn root(&self) -> Option<DomNodeId> {
        self.inner.borrow().roots.first().copied()
    }

    /// Mounts `fragment` under the tree's root scope.
    pub fn mount(&mut self, fragment: WebViewFragment) -> Vec<DomNodeId> {
        let scope = self.inner.borrow().root_scope;
        let mut tree = self.clone();
        scope.run(|| fragment.mount(&mut tree, None))
    }

    /// Evaluates `build` and mounts the resulting `WebViewFragment` inside `root_scope`.
    pub fn mount_with(&mut self, build: impl FnOnce() -> WebViewFragment) -> Vec<DomNodeId> {
        let scope = self.inner.borrow().root_scope;
        let fragment = scope.run(build);
        let mut tree = self.clone();
        scope.run(|| fragment.mount(&mut tree, None))
    }

    /// Clears mounted nodes, resets `root_scope`, and mounts `fragment`.
    pub fn replace_root(&mut self, fragment: WebViewFragment) -> Vec<DomNodeId> {
        self.replace_root_with(|| fragment)
    }

    /// Clears mounted nodes, resets `root_scope`, and mounts the fragment produced by `build`.
    pub fn replace_root_with(&mut self, build: impl FnOnce() -> WebViewFragment) -> Vec<DomNodeId> {
        let (old_scope, old_roots) = {
            let mut guard = self.inner.borrow_mut();
            let old_scope = std::mem::replace(&mut guard.root_scope, Scope::new());
            let old_roots = std::mem::take(&mut guard.roots);
            (old_scope, old_roots)
        };
        old_scope.dispose();
        for root_id in old_roots {
            self.remove_subtree(root_id);
        }
        self.mount_with(build)
    }

    /// Updates root `:root[data-krui-scheme]` preference (`System`, `Light`, `Dark`).
    pub fn set_color_scheme_preference(&mut self, pref: ColorSchemePreference) {
        self.inner
            .borrow_mut()
            .backend
            .set_color_scheme_preference(pref);
    }

    /// Pauses or resumes all CSS animations and transitions cleanly.
    pub fn set_animations_paused(&mut self, paused: bool) {
        self.inner
            .borrow_mut()
            .backend
            .set_animations_paused(paused);
    }

    /// Records the viewport HiDPI scale factor and triggers any bound `<canvas>` redraws.
    pub fn set_scale_factor(&mut self, scale_factor: f32) {
        if scale_factor.is_finite() && scale_factor > 0.0 {
            self.inner.borrow_mut().scale_factor = scale_factor;
        }
    }

    /// Registers an imperative slot host (`on_mount`, `on_unmount`) for elements with `id == html_id`.
    pub fn register_slot_host(
        &mut self,
        html_id: &str,
        on_mount: impl Fn(DomNodeId) + 'static,
        on_unmount: impl Fn(DomNodeId) + 'static,
    ) {
        let slots = Rc::clone(&self.inner.borrow().slots);
        slots.borrow_mut().register(html_id, on_mount, on_unmount);
        let existing: Vec<DomNodeId> = self
            .inner
            .borrow()
            .nodes
            .iter()
            .filter_map(|(&nid, meta)| (meta.html_id.as_deref() == Some(html_id)).then_some(nid))
            .collect();
        for nid in existing {
            crate::slots::notify_slot_mounted(&slots, nid, html_id);
        }
    }

    /// Begins a mount batch (no-op in native DOM since browsers coalesce layout frames automatically).
    pub fn begin_mount_batch(&mut self) {}

    /// Ends a mount batch.
    pub fn end_mount_batch(&mut self) {}

    /// Registers embedded font bytes under `krui://inline/<key>` for `@font-face` Blob resolution.
    pub fn register_embedded_font(&mut self, key: &str, bytes: Arc<[u8]>) {
        let mut guard = self.inner.borrow_mut();
        guard.backend.register_embedded_font(key, &bytes);
        guard.embedded_fonts.insert(key.to_string(), bytes);
    }

    /// Requests immediate redraw of `<canvas>` node `id` without holding any `RefCell` borrow across user `draw`.
    pub fn request_canvas_redraw(&self, id: DomNodeId) {
        self.redraw_canvas_tracked(id);
    }

    /// Drains recorded mutations when backed by [`MockDomBackend`].
    pub fn drain_mutations(&mut self) -> Vec<crate::backend::DomMutation> {
        self.inner.borrow_mut().backend.drain_mutations()
    }
}

mod dom_ops;
