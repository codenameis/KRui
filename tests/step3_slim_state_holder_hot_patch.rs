#![cfg(feature = "preview")]
#![forbid(unsafe_code)]

#[path = "fixtures/hot_patch_slice/mod.rs"]
mod hot_patch_slice;

use hot_patch_slice::{
    mount_slice_with_state, DummyOrderService, OrderRow, OrderStatus, SliceState,
};
use krui::preview::{
    compile_krui_source, inspect_registry_fields, invoke_registry_action,
    mount_compiled_document_with_registry, mutate_registry_field,
    try_reload_compiled_document_with_registry, validate_compiled_document_against_registry,
};
use krui::{reset_reactive_runtime, FieldRole, RegistryRef, ScopeRegistry, Value, ViewTree};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

struct MockOrderService {
    last_approved_id: AtomicU64,
}

impl DummyOrderService for MockOrderService {
    fn seed_rows(&self) -> Vec<OrderRow> {
        vec![
            OrderRow {
                id: 10,
                label: "Alpha".to_string(),
                status: OrderStatus::Paid,
            },
            OrderRow {
                id: 20,
                label: "Beta".to_string(),
                status: OrderStatus::Pending,
            },
        ]
    }

    fn approve_on_server(&self, id: u64, _next: bool) {
        self.last_approved_id.store(id, Ordering::Relaxed);
    }
}

struct UninstantiatedBackend;
impl DummyOrderService for UninstantiatedBackend {
    fn seed_rows(&self) -> Vec<OrderRow> {
        panic!("service-free preview must not invoke backend seed_rows");
    }
    fn approve_on_server(&self, _id: u64, _next: bool) {
        panic!("service-free preview must not invoke backend approve_on_server");
    }
}

fn click_node(tree: &mut ViewTree, target: krui::NodeId) {
    let rect = tree.node_layout(target).expect("node layout rect");
    assert!(
        rect.width > 0.0 && rect.height > 0.0,
        "zero-sized click target"
    );
    tree.dispatch_click(rect.x + 4.0, rect.y + 4.0);
}

fn verify_four_event_patterns(tree: &mut ViewTree, state: &SliceState, svc: &MockOrderService) {
    let load_btn = tree.find_by_id("load-btn").expect("load-btn");
    click_node(tree, load_btn);
    assert_eq!(state.selected_id.get_untracked(), 1);

    let row_btns: Vec<krui::NodeId> = tree
        .inspect_nodes()
        .into_iter()
        .filter(|n| n.tag == "button" && n.text == "Sel")
        .map(|n| n.id)
        .collect();
    assert_eq!(row_btns.len(), 2);
    click_node(tree, row_btns[1]);
    assert_eq!(state.selected_id.get_untracked(), 20);

    let toggle_btns: Vec<krui::NodeId> = tree
        .inspect_nodes()
        .into_iter()
        .filter(|n| n.tag == "button" && n.text == "Toggle")
        .map(|n| n.id)
        .collect();
    assert_eq!(toggle_btns.len(), 3);
    click_node(tree, toggle_btns[0]);
    assert!(state.last_flag.get_untracked());
    state.last_flag.set(false);
    click_node(tree, toggle_btns[2]);
    assert_eq!(state.selected_id.get_untracked(), 20);
    assert!(state.last_flag.get_untracked());
    assert_eq!(svc.last_approved_id.load(Ordering::Relaxed), 20);
}

fn verify_hot_patch_to_unused_impl_method(
    tree: &mut ViewTree,
    state: &SliceState,
    svc: &MockOrderService,
) {
    let reg = tree
        .preview_registry()
        .expect("include_krui! must populate tree.preview_registry()");
    let actions = reg.list_actions();
    assert!(actions
        .iter()
        .any(|a| a.name == "state.action_b" && a.arg_count == 2));

    let hot_doc = compile_krui_source(
        r#"
        <style>.hot-btn { width: 120px; height: 28px; }</style>
        <div class="slice-root" style="width: 480px; height: 400px;">
            <span id="selected-val">{state.selected_id}</span>
            <button id="action-btn" class="hot-btn" onclick={state.action_b(42, true)}>RunB</button>
        </div>
        "#,
    )
    .expect("compile hot-patched view");
    try_reload_compiled_document_with_registry(tree, &hot_doc, reg)
        .expect("hot-patch rebinding to previously unreferenced action_b must pass preflight");
    let _ = tree.build_paint_scene(480, 400);

    state.last_flag.set(false);
    let patched_btn = tree
        .find_by_id("action-btn")
        .expect("action-btn after reload");
    click_node(tree, patched_btn);
    assert_eq!(state.selected_id.get_untracked(), 42);
    assert!(state.last_flag.get_untracked());
    assert_eq!(svc.last_approved_id.load(Ordering::Relaxed), 42);
}

#[test]
fn compiled_view_supports_all_four_event_patterns_krui_value_for_and_hot_patch_bridge() {
    reset_reactive_runtime();
    let svc = Arc::new(MockOrderService {
        last_approved_id: AtomicU64::new(0),
    });
    let state = SliceState::new(svc.clone());
    let mut tree = ViewTree::new();
    let st_mount = state.clone();
    tree.mount_with(move || mount_slice_with_state(st_mount.clone()));
    let _ = tree.build_paint_scene(480, 400);

    assert_eq!(
        tree.node_text(tree.find_by_id("banner-text").expect("banner"))
            .as_deref(),
        Some("Ready Banner")
    );
    assert_eq!(
        tree.node_text(tree.find_by_id("feed-val").expect("feed"))
            .as_deref(),
        Some("55")
    );
    verify_four_event_patterns(&mut tree, &state, svc.as_ref());
    verify_hot_patch_to_unused_impl_method(&mut tree, &state, svc.as_ref());
}

#[test]
fn service_free_preview_mounts_and_inspects_without_constructing_backend() {
    reset_reactive_runtime();
    let _marker: fn() -> Arc<dyn DummyOrderService> = || Arc::new(UninstantiatedBackend);
    let holder_reg = SliceState::preview_registry();
    let mut scope = ScopeRegistry::new();
    scope.insert_registry("state", holder_reg.clone());
    let reg_ref: RegistryRef = Rc::new(scope);

    let inspected = inspect_registry_fields(reg_ref.as_ref());
    assert!(inspected.iter().all(|f| !f.name.contains("service")));
    assert!(inspected
        .iter()
        .any(|f| f.name == "state.banner" && f.role == FieldRole::ReadSignal && f.writable));
    assert!(inspected
        .iter()
        .any(|f| f.name == "state.orders" && f.role == FieldRole::AsyncQuery));

    let preview_src = format!(
        "<component name=\"HotPatchToggle\" class=\"\" on_user_toggle=\"\">\n\
            <button class=\"toggle-btn {{class}}\" onclick={{on_user_toggle}}>Toggle</button>\n\
        </component>\n{}",
        include_str!("fixtures/hot_patch_slice/view.krui")
    );
    let doc = compile_krui_source(&preview_src).expect("compile preview view.krui");
    validate_compiled_document_against_registry(&doc, reg_ref.as_ref())
        .expect("service-free preview passes preflight across 2-level paths and 4 event patterns");

    let mut tree = ViewTree::new();
    mount_compiled_document_with_registry(&mut tree, &doc, reg_ref.clone());

    mutate_registry_field(
        reg_ref.as_ref(),
        "state.banner",
        Value::Str("Edited In Studio".into()),
    )
    .expect("mutate ReadSignal in service-free preview");
    mutate_registry_field(
        reg_ref.as_ref(),
        "state.orders.is_loading",
        Value::Bool(true),
    )
    .expect("mutate AsyncQuery.is_loading in service-free preview");
    mutate_registry_field(
        reg_ref.as_ref(),
        "state.submit.is_pending",
        Value::Bool(true),
    )
    .expect("mutate AsyncCommand.is_pending in service-free preview");
    mutate_registry_field(reg_ref.as_ref(), "state.feed.value", Value::Int(88))
        .expect("mutate AsyncWatch.value in service-free preview");

    assert_eq!(
        tree.node_text(tree.find_by_id("banner-text").expect("banner"))
            .as_deref(),
        Some("Edited In Studio")
    );
    assert_eq!(
        tree.node_text(tree.find_by_id("loading-flag").expect("loading"))
            .as_deref(),
        Some("true")
    );
    assert_eq!(
        tree.node_text(tree.find_by_id("pending-flag").expect("pending"))
            .as_deref(),
        Some("true")
    );
    assert_eq!(
        tree.node_text(tree.find_by_id("feed-val").expect("feed"))
            .as_deref(),
        Some("88")
    );

    invoke_registry_action(
        reg_ref.as_ref(),
        "state.action_b",
        &[Value::Int(42), Value::Bool(true)],
    )
    .expect("invoke No-op action in service-free preview");
    assert_eq!(holder_reg.recorded_calls().len(), 1);
    assert_eq!(holder_reg.recorded_calls()[0].name, "action_b");
}
