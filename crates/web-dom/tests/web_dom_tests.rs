#![cfg(test)]
//! Host-free unit and integration tests for `krui_web::WebDomTree` and `MockDomBackend`.

use krui_web::{DomNodeId, MockDomBackend, WebDomTree};

fn with_mock<R>(tree: &WebDomTree, f: impl FnOnce(&MockDomBackend) -> R) -> R {
    tree.with_backend_ref(|b| {
        let mock = b
            .as_any()
            .and_then(|a| a.downcast_ref::<MockDomBackend>())
            .expect("expected MockDomBackend");
        f(mock)
    })
}

#[test]
fn retained_ops_dedup_stylesheets_place_anchor_nodes_and_cleanup_subtrees() {
    let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    assert!(tree.register_scoped_stylesheet("card-scope", ".card { opacity: 1; }"));
    assert!(!tree.register_scoped_stylesheet("card-scope", ".card { opacity: 1; }"));
    with_mock(&tree, |mock| {
        assert_eq!(mock.stylesheets().len(), 1);
    });

    let root = tree.create_html_element(None, "div");
    let anchor = tree.create_anchor_node(Some(root));
    let item_a = tree.create_html_element(Some(root), "span");
    let item_b = tree.create_html_element(Some(root), "span");
    tree.place_dom_nodes_before_anchor(Some(root), anchor, &[item_b, item_a]);
    with_mock(&tree, |mock| {
        assert_eq!(mock.children_of(root), &[item_b, item_a, anchor]);
    });

    tree.set_node_attr(item_a, "data-state", "open");
    tree.set_css_var(item_a, "--accent", "#38bdf8");
    tree.set_css_var(item_a, "--calc", "calc(10px + 2px)");
    tree.set_css_var(item_a, "ignored-prop", "12px");
    tree.set_css_var(item_a, "--", "12px");
    tree.set_css_var(item_a, "--bad-bs", "foo\\");
    tree.set_css_var(item_a, "--bad-cmt", "/*x");
    tree.set_css_var(item_a, "--bad-dq", "\"");
    tree.set_css_var(item_a, "--bad-sq", "'");
    tree.set_css_var(item_a, "--bad-open-b", "{");
    tree.set_css_var(item_a, "--bad-close-b", "}");
    tree.set_css_var(item_a, "--bad-nl", "1\n2");
    tree.set_css_var(item_a, "--bad-cr", "1\r2");
    tree.set_css_var(item_a, "--bad-semi", "1;color:red");
    tree.set_css_var(item_a, "--bad-ff", "1\u{000C}px");
    tree.set_css_var(item_a, "--bad-shy", "1\u{00AD}px");
    tree.set_css_var(item_a, "--bad-alm", "1\u{061C}px");
    tree.set_css_var(item_a, "--bad-ls", "1\u{2028}px");
    tree.set_css_var(item_a, "--bad-rlo", "1\u{202E}px");
    tree.set_css_var(item_a, "--bad-bom", "1\u{FEFF}px");
    tree.set_css_var(item_a, "--bad-open-fn", "var(--x");
    tree.set_css_var(item_a, "--bad-open-brk", "[");
    tree.set_css_var(item_a, "--bad-misnest", "([)]");
    tree.set_css_var(item_a, "--bad-url", "url(https://evil.example/x)");
    tree.set_css_var(item_a, "--bad\u{200B}zw", "1px");
    tree.set_css_var(item_a, "--bad\u{2060}wj", "1px");
    with_mock(&tree, |mock| {
        let node = mock.node(item_a).expect("item_a node");
        assert_eq!(
            node.attrs.get("data-state").map(String::as_str),
            Some("open")
        );
        assert_eq!(
            node.style_props.get("--accent").map(String::as_str),
            Some("#38bdf8")
        );
        assert_eq!(
            node.style_props.get("--calc").map(String::as_str),
            Some("calc(10px + 2px)")
        );
        assert_eq!(node.style_props.len(), 2);
        assert!(!node.style_props.contains_key("ignored-prop"));
    });

    tree.remove_node_attr(item_a, "data-state");
    with_mock(&tree, |mock| {
        assert!(
            !mock
                .node(item_a)
                .expect("item_a node")
                .attrs
                .contains_key("data-state")
        );
    });

    tree.set_on_click(item_a, || {});
    with_mock(&tree, |mock| {
        assert_eq!(mock.active_listener_count(), 1);
    });
    tree.unmount_dom_node(root);
    with_mock(&tree, |mock| {
        assert_eq!(mock.active_listener_count(), 0);
        assert!(mock.node(root).is_none());
        assert!(mock.node(item_a).is_none());
        assert!(mock.node(item_b).is_none());
        assert!(mock.node(anchor).is_none());
    });
}

#[test]
fn static_events_reparenting_bool_attrs_and_canvas_dirty_redraw() {
    let mut tree = WebDomTree::with_backend(Box::new(MockDomBackend::new()));
    let clicks = std::rc::Rc::new(std::cell::Cell::new(0u32));

    let root = tree.create_html_element(None, "div");
    let p1 = tree.create_html_element(Some(root), "div");
    let p2 = tree.create_html_element(Some(root), "div");
    let child = tree.create_html_element(Some(p1), "span");
    tree.set_static_text(child, "초기");
    tree.set_node_attr(child, "disabled", "true");
    tree.set_node_attr(child, "disabled", "false");
    with_mock(&tree, |mock| {
        let n = mock.node(child).expect("child exists");
        assert_eq!(n.text, "초기");
        assert!(!n.attrs.contains_key("disabled"));
    });

    let clicks_cb = std::rc::Rc::clone(&clicks);
    tree.set_on_click(child, move || {
        clicks_cb.set(clicks_cb.get() + 1);
    });
    let node_id: DomNodeId = child;
    let handlers = with_mock(&tree, |mock| mock.click_handlers(node_id));
    for handler in handlers {
        handler();
    }
    assert_eq!(clicks.get(), 1);

    let anchor = tree.create_anchor_node(Some(p2));
    tree.place_dom_nodes_before_anchor(Some(p2), anchor, &[child]);
    tree.unmount_dom_node(p1);
    with_mock(&tree, |mock| {
        assert!(mock.node(p1).is_none());
        assert!(mock.node(child).is_some());
        assert_eq!(mock.children_of(p2), &[child, anchor]);
    });

    let canvas = tree.create_html_element(Some(root), "canvas");
    let ticks = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let t = std::rc::Rc::clone(&ticks);
    tree.set_canvas_draw(
        canvas,
        krui_ui_types::CanvasDraw::new(move |_ctx, _sz| {
            t.set(t.get() + 1);
        }),
    );
    let before = ticks.get();
    tree.mark_canvas_dirty(canvas);
    assert_eq!(ticks.get() - before, 1);

    tree.unmount_dom_node(root);
    with_mock(&tree, |mock| {
        assert_eq!(mock.active_listener_count(), 0);
    });
}

#[test]
fn unstyled_ua_stylesheet_applies_font_family_token_on_root() {
    let css = krui_web::ua_css::build_ua_stylesheet(true);
    let root_start = css.find(":root {").expect(":root rule in unstyled UA CSS");
    let root_end = css[root_start..]
        .find('}')
        .map(|off| root_start + off)
        .expect("closing brace for :root rule");
    let root_block = &css[root_start..root_end];
    assert!(root_block.contains("--krui-font-family: sans-serif;"));
    assert!(root_block.contains("font-family: var(--krui-font-family);"));
}

type ProbeOnEffect = std::rc::Rc<dyn Fn()>;

struct ProbeState {
    mode: krui_web::backend::EffectDispatchMode,
    deferred: Vec<krui_web::backend::DeferredDomEffect>,
    panic_on_text: bool,
    fail_next_insert_before: bool,
    stale_effect_ran: std::rc::Rc<std::cell::Cell<bool>>,
    teardown_log: std::rc::Rc<std::cell::RefCell<Vec<(&'static str, DomNodeId)>>>,
    on_effect: Option<ProbeOnEffect>,
}

struct ProbeBackend {
    inner: MockDomBackend,
    state: std::rc::Rc<std::cell::RefCell<ProbeState>>,
}

impl ProbeBackend {
    fn push_probe_effect(&mut self) {
        let state = self.state.borrow();
        let cb = state.on_effect.clone();
        let is_deferred = state.mode == krui_web::backend::EffectDispatchMode::Deferred;
        drop(state);
        let Some(cb) = cb else {
            return;
        };
        if is_deferred {
            self.state
                .borrow_mut()
                .deferred
                .push(Box::new(move || cb()));
        } else {
            cb();
        }
    }
}

impl krui_web::DomBackend for ProbeBackend {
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
        self.inner.append_child(parent, child);
        self.push_probe_effect();
    }
    fn insert_before(
        &mut self,
        parent: Option<DomNodeId>,
        child: DomNodeId,
        anchor: DomNodeId,
    ) -> bool {
        let force_fail = {
            let mut st = self.state.borrow_mut();
            let fail = st.fail_next_insert_before;
            st.fail_next_insert_before = false;
            fail
        };
        if force_fail {
            return false;
        }
        let ok = self.inner.insert_before(parent, child, anchor);
        if ok {
            self.push_probe_effect();
        }
        ok
    }
    fn remove_node(&mut self, id: DomNodeId) {
        self.state
            .borrow_mut()
            .teardown_log
            .borrow_mut()
            .push(("remove_node", id));
        self.inner.remove_node(id);
        self.push_probe_effect();
    }
    fn clear_node_listeners(&mut self, id: DomNodeId) {
        self.state
            .borrow_mut()
            .teardown_log
            .borrow_mut()
            .push(("clear_listeners", id));
        self.inner.clear_node_listeners(id);
    }
    fn remove_node_detached(&mut self, id: DomNodeId) {
        self.state
            .borrow_mut()
            .teardown_log
            .borrow_mut()
            .push(("remove_node_detached", id));
        self.inner.remove_node_detached(id);
    }
    fn set_effect_dispatch_mode(&mut self, mode: krui_web::backend::EffectDispatchMode) {
        self.state.borrow_mut().mode = mode;
    }
    fn drain_deferred_effects(&mut self) -> Vec<krui_web::backend::DeferredDomEffect> {
        std::mem::take(&mut self.state.borrow_mut().deferred)
    }
    fn set_text(&mut self, id: DomNodeId, text: &str) {
        let should_panic = {
            let mut st = self.state.borrow_mut();
            if st.panic_on_text {
                let flag = std::rc::Rc::clone(&st.stale_effect_ran);
                st.deferred.push(Box::new(move || flag.set(true)));
                true
            } else {
                false
            }
        };
        if should_panic {
            panic!("synthetic replay_op panic");
        }
        self.inner.set_text(id, text);
        self.push_probe_effect();
    }
    fn set_attr(&mut self, id: DomNodeId, name: &str, value: &str) {
        self.inner.set_attr(id, name, value);
        self.push_probe_effect();
    }
    fn remove_attr(&mut self, id: DomNodeId, name: &str) {
        self.inner.remove_attr(id, name);
        self.push_probe_effect();
    }
    fn set_classes(&mut self, id: DomNodeId, classes: &[&str]) {
        self.inner.set_classes(id, classes);
    }
    fn toggle_class(&mut self, id: DomNodeId, class_name: &str, enabled: bool) {
        self.inner.toggle_class(id, class_name, enabled);
    }
    fn set_inline_style(&mut self, id: DomNodeId, css_text: &str) {
        self.inner.set_inline_style(id, css_text);
    }
    fn set_style_property(&mut self, id: DomNodeId, prop: &str, value: &str) {
        self.inner.set_style_property(id, prop, value);
    }
    fn set_input_value(&mut self, id: DomNodeId, value: &str) {
        self.inner.set_input_value(id, value);
    }
    fn set_checked(&mut self, id: DomNodeId, checked: bool) {
        self.inner.set_checked(id, checked);
    }
    fn set_disabled(&mut self, id: DomNodeId, disabled: bool) {
        self.inner.set_disabled(id, disabled);
    }
    fn set_select_options(&mut self, id: DomNodeId, options: &[(String, String, bool)]) {
        self.inner.set_select_options(id, options);
    }
    fn set_svg_template(&mut self, id: DomNodeId, template: &krui_ui_types::SvgVectorTemplate) {
        self.inner.set_svg_template(id, template);
    }
    fn set_svg_src(&mut self, id: DomNodeId, src: &str) {
        self.inner.set_svg_src(id, src);
    }
    fn set_image_bytes(&mut self, id: DomNodeId, mime: &str, bytes: &[u8]) {
        self.inner.set_image_bytes(id, mime, bytes);
    }
    fn register_embedded_font(&mut self, key: &str, bytes: &[u8]) {
        assert_eq!(
            self.state.borrow().mode,
            krui_web::backend::EffectDispatchMode::Deferred
        );
        self.inner.register_embedded_font(key, bytes);
        self.push_probe_effect();
    }
    fn inject_stylesheet(&mut self, css: &str, is_ua: bool) {
        assert_eq!(
            self.state.borrow().mode,
            krui_web::backend::EffectDispatchMode::Deferred
        );
        self.inner.inject_stylesheet(css, is_ua);
        self.push_probe_effect();
    }
    fn set_managed_stylesheet(&mut self, slot_key: &'static str, css: &str) {
        self.inner.set_managed_stylesheet(slot_key, css);
    }
    fn remove_managed_stylesheet(&mut self, slot_key: &'static str) {
        self.inner.remove_managed_stylesheet(slot_key);
    }
    fn set_color_scheme_preference(&mut self, pref: krui_style::ColorSchemePreference) {
        assert_eq!(
            self.state.borrow().mode,
            krui_web::backend::EffectDispatchMode::Deferred
        );
        self.inner.set_color_scheme_preference(pref);
        self.push_probe_effect();
    }
    fn set_animations_paused(&mut self, paused: bool) {
        assert_eq!(
            self.state.borrow().mode,
            krui_web::backend::EffectDispatchMode::Deferred
        );
        self.inner.set_animations_paused(paused);
        self.push_probe_effect();
    }
    fn add_event_listener(
        &mut self,
        id: DomNodeId,
        kind: krui_web::DomEventKind,
        handler: krui_web::DomEventCallback,
    ) -> krui_web::ListenerId {
        self.inner.add_event_listener(id, kind, handler)
    }
    fn remove_event_listener(&mut self, id: DomNodeId, listener_id: krui_web::ListenerId) {
        self.inner.remove_event_listener(id, listener_id);
    }
    fn canvas_logical_size(&mut self, id: DomNodeId) -> krui_ui_types::Size {
        self.inner.canvas_logical_size(id)
    }
    fn attach_canvas_resize_observer(&mut self, id: DomNodeId, on_resize: std::rc::Rc<dyn Fn()>) {
        self.inner.attach_canvas_resize_observer(id, on_resize);
    }
    fn submit_canvas_commands(
        &mut self,
        id: DomNodeId,
        size: krui_ui_types::Size,
        commands: &[krui_ui_types::CanvasCommand],
    ) {
        assert_eq!(
            self.state.borrow().mode,
            krui_web::backend::EffectDispatchMode::Deferred
        );
        self.inner.submit_canvas_commands(id, size, commands);
        self.push_probe_effect();
    }
}

fn new_probe_state(panic_on_text: bool) -> std::rc::Rc<std::cell::RefCell<ProbeState>> {
    std::rc::Rc::new(std::cell::RefCell::new(ProbeState {
        mode: krui_web::backend::EffectDispatchMode::Immediate,
        deferred: Vec::new(),
        panic_on_text,
        fail_next_insert_before: false,
        stale_effect_ran: std::rc::Rc::new(std::cell::Cell::new(false)),
        teardown_log: std::rc::Rc::new(std::cell::RefCell::new(Vec::new())),
        on_effect: None,
    }))
}

#[test]
fn reentrant_wave_cap_leaves_pending_batch_for_next_flush() {
    let mut tree = WebDomTree::new_batched();
    let root = tree.create_html_element(None, "div");
    assert_eq!(tree.flush_dom_batch(), 1);
    let count = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let (hook_count, mut hook_tree) = (std::rc::Rc::clone(&count), tree.clone());
    tree.with_backend_mut(|b| {
        let batched = b
            .as_any_mut()
            .and_then(|a| a.downcast_mut::<krui_web::BatchedDomBackend<MockDomBackend>>())
            .expect("BatchedDomBackend");
        batched.inner_mut().set_on_mutation_hook(move |m| {
            if matches!(m, krui_web::DomMutation::SetText { .. }) {
                let n = hook_count.get();
                if n < 70 {
                    hook_count.set(n + 1);
                    hook_tree.set_static_text(root, "wave");
                }
            }
        });
    });
    tree.set_static_text(root, "start");
    assert_eq!(tree.flush_dom_batch(), 65);
    assert!(tree.has_pending_dom_batch());
    assert_eq!(tree.flush_dom_batch(), 6);
    assert!(!tree.has_pending_dom_batch());
    assert_eq!(count.get(), 70);
}

#[test]
fn deferred_mode_guard_discards_stale_effects_on_panic() {
    let state = new_probe_state(true);
    let backend = ProbeBackend {
        inner: MockDomBackend::new(),
        state: std::rc::Rc::clone(&state),
    };
    let mut tree = WebDomTree::with_backend(Box::new(krui_web::BatchedDomBackend::new(backend)));
    let root = tree.create_html_element(None, "div");
    tree.set_static_text(root, "boom");
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tree.flush_dom_batch()));
    assert!(res.is_err());
    let st = state.borrow();
    assert!(!st.stale_effect_ran.get());
    assert!(st.deferred.is_empty());
    assert_eq!(st.mode, krui_web::backend::EffectDispatchMode::Immediate);
}

#[test]
fn run_backend_unborrowed_executes_deferred_effects_outside_tree_borrow() {
    let state = new_probe_state(false);
    let backend = ProbeBackend {
        inner: MockDomBackend::new(),
        state: std::rc::Rc::clone(&state),
    };
    let mut tree = WebDomTree::with_backend(Box::new(backend));
    let root = tree.create_html_element(None, "div");
    let canvas = tree.create_html_element(Some(root), "canvas");
    tree.set_canvas_draw(canvas, krui_ui_types::CanvasDraw::new(|_, _| {}));
    let ran = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let (ran_cb, tree_cb) = (std::rc::Rc::clone(&ran), tree.clone());
    state.borrow_mut().on_effect = Some(std::rc::Rc::new(move || {
        assert_eq!(tree_cb.root(), Some(root));
        ran_cb.set(ran_cb.get() + 1);
    }));
    tree.set_color_scheme_preference(krui_style::ColorSchemePreference::Dark);
    tree.set_animations_paused(true);
    tree.register_embedded_font("probe.ttf", std::sync::Arc::from(&b"font"[..]));
    assert!(tree.register_scoped_stylesheet("probe-scope", "div { color: inherit; }"));
    tree.request_canvas_redraw(canvas);
    assert_eq!(ran.get(), 5);
    assert_eq!(
        state.borrow().mode,
        krui_web::backend::EffectDispatchMode::Immediate
    );
}

#[test]
fn remove_subtrees_batch_detaches_root_before_descendant_cleanup() {
    let state = new_probe_state(false);
    let log = std::rc::Rc::clone(&state.borrow().teardown_log);
    let backend = ProbeBackend {
        inner: MockDomBackend::new(),
        state: std::rc::Rc::clone(&state),
    };
    let mut tree = WebDomTree::with_backend(Box::new(backend));
    let root = tree.create_html_element(None, "div");
    let child = tree.create_html_element(Some(root), "img");
    let grandchild = tree.create_html_element(Some(child), "span");
    let ran = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let (ran_cb, tree_cb) = (std::rc::Rc::clone(&ran), tree.clone());
    state.borrow_mut().on_effect = Some(std::rc::Rc::new(move || {
        assert_eq!(tree_cb.root(), None);
        ran_cb.set(ran_cb.get() + 1);
    }));
    tree.unmount_dom_node(root);
    let entries = log.borrow();
    let pos = |tag: &str, id: DomNodeId| {
        entries
            .iter()
            .position(|&e| e == (tag, id))
            .expect("missing teardown event")
    };
    let root_detach = pos("remove_node", root);
    assert!(pos("clear_listeners", child) < root_detach);
    assert!(pos("clear_listeners", grandchild) < root_detach);
    assert!(root_detach < pos("remove_node_detached", child));
    assert!(root_detach < pos("remove_node_detached", grandchild));
    assert_eq!(ran.get(), 1);
}

#[test]
fn unbatched_mutations_execute_deferred_effects_outside_tree_borrow() {
    let state = new_probe_state(false);
    let backend = ProbeBackend {
        inner: MockDomBackend::new(),
        state: std::rc::Rc::clone(&state),
    };
    let mut tree = WebDomTree::with_backend(Box::new(backend));
    let ran = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let (ran_cb, tree_cb) = (std::rc::Rc::clone(&ran), tree.clone());
    state.borrow_mut().on_effect = Some(std::rc::Rc::new(move || {
        let _ = tree_cb.root();
        ran_cb.set(ran_cb.get() + 1);
    }));
    let root = tree.create_html_element(None, "div");
    let a = tree.create_html_element(Some(root), "span");
    let b = tree.create_html_element(Some(root), "span");
    tree.place_dom_nodes_before_anchor(Some(root), a, &[b]);
    tree.set_node_attr(a, "data-k", "v");
    tree.remove_node_attr(a, "data-k");
    tree.set_static_text(a, "hello");
    assert_eq!(ran.get(), 7);
    assert_eq!(
        state.borrow().mode,
        krui_web::backend::EffectDispatchMode::Immediate
    );
}

#[test]
fn batched_insert_before_fallback_reconciles_logical_order() {
    let state = new_probe_state(false);
    let backend = ProbeBackend {
        inner: MockDomBackend::new(),
        state: std::rc::Rc::clone(&state),
    };
    let mut tree = WebDomTree::with_backend(Box::new(krui_web::BatchedDomBackend::new(backend)));
    let root = tree.create_html_element(None, "div");
    let a = tree.create_html_element(Some(root), "span");
    let b = tree.create_html_element(Some(root), "span");
    assert_eq!(tree.flush_dom_batch(), 3);
    state.borrow_mut().fail_next_insert_before = true;
    tree.place_dom_nodes_before_anchor(Some(root), a, &[b]);
    assert!(tree.flush_dom_batch() > 0);
    let live_after_fallback = tree.with_backend_ref(|bk| {
        bk.as_any()
            .and_then(|x| x.downcast_ref::<krui_web::BatchedDomBackend<ProbeBackend>>())
            .and_then(|batched| batched.inner().inner.node(root))
            .map(|n| n.children.clone())
    });
    assert_eq!(live_after_fallback, Some(vec![a, b]));
    // Subsequent move before `a` must not be fast-skipped and must restore `[b, a]`.
    tree.place_dom_nodes_before_anchor(Some(root), a, &[b]);
    assert!(tree.flush_dom_batch() > 0);
    let live_after_retry = tree.with_backend_ref(|bk| {
        bk.as_any()
            .and_then(|x| x.downcast_ref::<krui_web::BatchedDomBackend<ProbeBackend>>())
            .and_then(|batched| batched.inner().inner.node(root))
            .map(|n| n.children.clone())
    });
    assert_eq!(live_after_retry, Some(vec![b, a]));
}

#[test]
fn batched_clear_and_rebind_listeners_preserves_new_listener() {
    use krui_web::backend::{DomBackend, DomEventCallback, DomEventKind};
    let mut batched = krui_web::BatchedDomBackend::new(MockDomBackend::new());
    let btn = batched.create_element("button");
    let old_hits = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let new_hits = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let old_cb = std::rc::Rc::clone(&old_hits);
    let new_cb = std::rc::Rc::clone(&new_hits);
    let _ = batched.add_event_listener(
        btn,
        DomEventKind::Click,
        DomEventCallback::Notify(std::rc::Rc::new(move || {
            old_cb.set(old_cb.get() + 1);
        })),
    );
    batched.clear_node_listeners(btn);
    let _ = batched.add_event_listener(
        btn,
        DomEventKind::Click,
        DomEventCallback::Notify(std::rc::Rc::new(move || {
            new_cb.set(new_cb.get() + 1);
        })),
    );
    if batched.begin_batch_flush() {
        while matches!(
            batched.step_batch_flush(),
            krui_web::backend::BatchFlushStep::Applied(_)
        ) {}
    }
    for handler in batched.inner().click_handlers(btn) {
        handler();
    }
    assert_eq!(old_hits.get(), 0);
    assert_eq!(new_hits.get(), 1);
}

#[test]
fn batched_backend_queues_observer_and_tree_flushes_outside_borrow() {
    use krui_web::backend::DomBackend;
    let mut batched = krui_web::BatchedDomBackend::new(MockDomBackend::new());
    let canvas = batched.create_element("canvas");
    batched.append_child(None, canvas);
    batched.set_inline_style(canvas, "width: 120px; height: 50px;");
    batched.attach_canvas_resize_observer(canvas, std::rc::Rc::new(|| {}));
    assert_eq!(batched.pending_len(), 3);
    assert_eq!(batched.flush_pending(), 3);
    assert_eq!(batched.pending_len(), 0);

    let state = new_probe_state(false);
    let backend = ProbeBackend {
        inner: MockDomBackend::new(),
        state: std::rc::Rc::clone(&state),
    };
    let mut tree = WebDomTree::with_backend(Box::new(krui_web::BatchedDomBackend::new(backend)));
    let ran = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let (ran_cb, tree_cb) = (std::rc::Rc::clone(&ran), tree.clone());
    state.borrow_mut().on_effect = Some(std::rc::Rc::new(move || {
        assert!(tree_cb.root().is_some());
        ran_cb.set(ran_cb.get() + 1);
    }));
    let root = tree.create_html_element(None, "div");
    let cv = tree.create_html_element(Some(root), "canvas");
    let a = tree.create_html_element(Some(root), "span");
    let b = tree.create_html_element(Some(root), "span");
    let tree_draw = std::cell::RefCell::new(tree.clone());
    tree.set_canvas_draw(
        cv,
        krui_ui_types::CanvasDraw::new(move |_, _| {
            tree_draw
                .borrow_mut()
                .set_node_attr(root, "data-drawn", "1");
        }),
    );
    state.borrow_mut().fail_next_insert_before = true;
    tree.place_dom_nodes_before_anchor(Some(root), a, &[b]);
    tree.request_canvas_redraw(cv);
    let _ = tree.flush_dirty_canvases();
    assert!(!tree.has_pending_dom_batch());
    assert!(ran.get() > 0);
    let live = tree.with_backend_ref(|bk| {
        bk.as_any()
            .and_then(|x| x.downcast_ref::<krui_web::BatchedDomBackend<ProbeBackend>>())
            .and_then(|batched| batched.inner().inner.node(root))
            .map(|n| n.children.clone())
    });
    assert_eq!(live, Some(vec![cv, a, b]));
}
