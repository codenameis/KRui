//! Wave 2 inspector metadata, live field mutation, nested ScopeRegistry,
//! and CompiledDocument node source/scope introspection tests for `krui-preview`.

#![forbid(unsafe_code)]

use krui_core::registry::{
    ActionMeta, CallError, DynCommand, DynSignal, FieldMeta, FieldRole, FieldValueKind, Registry,
    ScopeRegistry, Value,
};
use krui_core::ViewTree;
use krui_preview::{
    collect_document_node_metadata, compile_krui_source, compile_krui_source_with_options,
    inspect_registry_actions, inspect_registry_fields, invoke_registry_action,
    mount_compiled_document_with_registry, mutate_registry_field, CompileOptions,
    UnknownComponentPolicy,
};
use krui_signals::{reset_reactive_runtime, Computed, Signal};
use std::rc::Rc;

struct CardPreviewState {
    title: Signal<String>,
    is_locked: Signal<bool>,
    clicks: Signal<i32>,
    badge: Computed<String>,
    on_bump: DynCommand,
}

impl CardPreviewState {
    fn new() -> Self {
        let title = Signal::new("초기 카드".to_string());
        let is_locked = Signal::new(false);
        let clicks = Signal::new(0_i32);
        let badge = Computed::new(move || format!("clicks:{}", clicks.get()));
        let on_bump = DynCommand::new(
            Rc::new(move || {
                clicks.update(|c| *c += 1);
            }),
            None,
        );
        Self {
            title,
            is_locked,
            clicks,
            badge,
            on_bump,
        }
    }
}

impl Registry for CardPreviewState {
    fn get(&self, path: &str) -> Option<Value> {
        match path.trim() {
            "title" => Some(Value::Str(self.title.get())),
            "is_locked" => Some(Value::Bool(self.is_locked.get())),
            "clicks" => Some(Value::Int(i64::from(self.clicks.get()))),
            "badge" => Some(Value::Str(self.badge.get())),
            "on_bump" => Some(Value::Command(self.on_bump.clone())),
            _ => None,
        }
    }

    fn signal(&self, path: &str) -> Option<DynSignal> {
        match path.trim() {
            "title" => Some(DynSignal::from_signal(self.title)),
            "is_locked" => Some(DynSignal::from_signal(self.is_locked)),
            "clicks" => Some(DynSignal::from_signal(self.clicks)),
            "badge" => Some(DynSignal::from_computed(self.badge)),
            _ => None,
        }
    }

    fn call(&self, name: &str, args: &[Value]) -> Result<Value, CallError> {
        if name.trim() == "on_bump" || name.trim() == "bump" {
            if !args.is_empty() {
                return Err(CallError::ArityMismatch {
                    method: name.to_string(),
                    expected: 0,
                    actual: args.len(),
                });
            }
            self.on_bump.execute();
            return Ok(Value::Unit);
        }
        Err(CallError::UnknownMethod(name.to_string()))
    }

    fn list_fields(&self) -> Vec<FieldMeta> {
        vec![
            FieldMeta {
                name: "title".to_string(),
                role: FieldRole::Signal,
                value_kind: FieldValueKind::String,
                writable: true,
            },
            FieldMeta {
                name: "is_locked".to_string(),
                role: FieldRole::Signal,
                value_kind: FieldValueKind::Bool,
                writable: true,
            },
            FieldMeta {
                name: "clicks".to_string(),
                role: FieldRole::Signal,
                value_kind: FieldValueKind::Int,
                writable: true,
            },
            FieldMeta {
                name: "badge".to_string(),
                role: FieldRole::Computed,
                value_kind: FieldValueKind::String,
                writable: false,
            },
            FieldMeta {
                name: "on_bump".to_string(),
                role: FieldRole::Callback,
                value_kind: FieldValueKind::Command,
                writable: false,
            },
        ]
    }

    fn list_actions(&self) -> Vec<ActionMeta> {
        vec![
            ActionMeta {
                name: "bump".to_string(),
                arg_count: 0,
            },
            ActionMeta {
                name: "on_bump".to_string(),
                arg_count: 0,
            },
        ]
    }
}

#[test]
fn inspector_lists_fields_actions_and_mutates_mounted_view_tree_live() {
    reset_reactive_runtime();
    let card_state = Rc::new(CardPreviewState::new());
    let card_signal = Signal::new(Value::Record(card_state.clone()));

    let mut nested = ScopeRegistry::new();
    nested.insert_registry_ref("state", card_state.clone());
    nested.insert_field("reactive_state", &card_signal);

    let mut root_scope = ScopeRegistry::new();
    root_scope.insert_registry("card", nested);

    let fields = inspect_registry_fields(&root_scope);
    assert!(fields
        .iter()
        .any(|f| f.name == "card.state.title" && f.writable && f.role == FieldRole::Signal));
    assert!(fields
        .iter()
        .any(|f| f.name == "card.state.badge" && !f.writable && f.role == FieldRole::Computed));
    assert!(fields
        .iter()
        .any(|f| f.name == "card.reactive_state.is_locked" && f.writable));

    let actions = inspect_registry_actions(&root_scope);
    assert!(actions
        .iter()
        .any(|a| a.name == "card.state.bump" && a.arg_count == 0));

    let doc = compile_krui_source(
        r#"
        <div id="root" style="display: flex; flex-direction: column; width: 420px; height: 220px;">
            <span id="live-title">{card.state.title}</span>
            <span id="live-badge">{card.state.badge}</span>
            <input id="live-inp" disabled={card.state.is_locked} bind:value={card.state.title} />
            <button id="live-btn" onclick={card.state.on_bump}>Bump</button>
        </div>
        "#,
    )
    .expect("compile inspector test document");

    let mut tree = ViewTree::new();
    let reg_ref: krui_core::RegistryRef = Rc::new(root_scope);
    mount_compiled_document_with_registry(&mut tree, &doc, reg_ref.clone());

    let _ = tree.build_paint_scene(480, 300);
    let title_id = tree.find_by_id("live-title").expect("live-title");
    let badge_id = tree.find_by_id("live-badge").expect("live-badge");
    let inp_id = tree.find_by_id("live-inp").expect("live-inp");
    assert_eq!(tree.node_text(title_id).as_deref(), Some("초기 카드"));
    assert_eq!(tree.dispatch_key_tab(false), Some(inp_id));
    assert_eq!(tree.focused_node_id(), Some(inp_id));

    mutate_registry_field(
        reg_ref.as_ref(),
        "card.state.title",
        Value::Str("라이브 수정".to_string()),
    )
    .expect("mutate title via inspector");
    mutate_registry_field(reg_ref.as_ref(), "card.state.is_locked", Value::Bool(true))
        .expect("mutate is_locked via inspector");
    invoke_registry_action(reg_ref.as_ref(), "card.state.bump", &[]).expect("invoke bump action");

    assert_eq!(tree.node_text(title_id).as_deref(), Some("라이브 수정"));
    assert_eq!(tree.focused_node_id(), None);
    assert_ne!(tree.dispatch_key_tab(false), Some(inp_id));
    assert_eq!(tree.node_text(badge_id).as_deref(), Some("clicks:1"));

    assert!(matches!(
        mutate_registry_field(
            reg_ref.as_ref(),
            "card.state.badge",
            Value::Str("nope".into())
        ),
        Err(CallError::ReadOnlySignal(_))
    ));
}

#[test]
fn collect_document_node_metadata_extracts_lines_scopes_and_binding_paths() {
    let src = r#"<component name="InfoCard" label="">
    <section id="info-sec">
        <span id="info-lbl">{label}</span>
    </section>
</component>
<div id="page">
    <InfoCard label={vm.greeting} />
    <RustCounter count={vm.total} />
</div>"#;

    let doc = compile_krui_source_with_options(
        src,
        CompileOptions {
            unknown_components: UnknownComponentPolicy::LowerToRustComponentCall,
            ..CompileOptions::default()
        },
    )
    .expect("compile document with template component and Rust component call");

    let meta = collect_document_node_metadata(&doc);
    assert_eq!(meta.len(), 1);
    let page = &meta[0];
    assert_eq!(page.element_id.as_deref(), Some("page"));
    assert!(page.source_line >= 6 && page.source_column >= 1);
    assert_eq!(page.children.len(), 2);

    let info_sec = &page.children[0];
    assert_eq!(info_sec.element_id.as_deref(), Some("info-sec"));
    assert_eq!(info_sec.component_scope.as_deref(), Some("InfoCard"));
    let info_lbl = &info_sec.children[0];
    assert_eq!(info_lbl.component_scope.as_deref(), Some("InfoCard"));
    assert!(info_lbl.binding_paths.iter().any(|p| p == "vm.greeting"));

    let rust_call = &page.children[1];
    assert_eq!(rust_call.tag, "RustCounter");
    assert_eq!(rust_call.component_scope.as_deref(), Some("RustCounter"));
    assert!(rust_call.source_line == 8 && rust_call.source_column >= 1);
    assert!(rust_call.binding_paths.iter().any(|p| p == "vm.total"));
}
