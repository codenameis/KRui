#![cfg(feature = "preview")]
#![forbid(unsafe_code)]

use krui_signals::{
    reset_reactive_runtime, AsyncCommand, AsyncQuery, AsyncWatch, ReadSignal, Signal,
};
use krui_ui_types::{
    ActionMeta, CallError, FieldRole, MethodOverlayRegistry, PreviewFieldProbe,
    PreviewHolderRegistry, PreviewMethodSpec, Registry, RegistryFieldExt, ScopeRegistry, Value,
};
use std::cell::Cell;
use std::marker::PhantomData;
use std::rc::Rc;

#[test]
fn read_signal_and_async_query_expose_expected_roles_and_readonly_bounds() {
    reset_reactive_runtime();
    let src = Signal::new("hello".to_string());
    let ro: ReadSignal<String> = src.read_only();
    let ro_meta = ro.registry_field_meta("greeting", false);
    assert_eq!(ro_meta.role, FieldRole::ReadSignal);
    assert!(!ro_meta.writable);
    assert!(matches!(
        ro.registry_field_signal()
            .expect("dyn signal")
            .set(Value::Str("x".into())),
        Err(CallError::ReadOnlySignal(_))
    ));

    let query: AsyncQuery<Vec<i32>, String> = AsyncQuery::new();
    let q_meta = query.registry_field_meta("orders", false);
    assert_eq!(q_meta.role, FieldRole::AsyncQuery);
    let Value::Record(q_rec) = query.registry_field_get().expect("query record") else {
        panic!("expected Record for AsyncQuery");
    };
    assert_eq!(q_rec.get("is_loading"), Some(Value::Bool(false)));
    assert_eq!(q_rec.get("status"), Some(Value::Str("Idle".into())));
    assert_eq!(q_rec.get("error"), Some(Value::Unit));
    assert!(matches!(
        q_rec.set_field_value("is_loading", Value::Bool(true)),
        Err(CallError::ReadOnlySignal(_))
    ));
}

#[test]
fn async_command_and_watch_records_expose_expected_roles_and_fields() {
    reset_reactive_runtime();
    let cmd: AsyncCommand<i32, String> = AsyncCommand::drop_while_pending();
    assert_eq!(
        cmd.registry_field_meta("submit", false).role,
        FieldRole::AsyncCommand
    );
    let Value::Record(c_rec) = cmd.registry_field_get().expect("command record") else {
        panic!("expected Record for AsyncCommand");
    };
    assert_eq!(c_rec.get("is_pending"), Some(Value::Bool(false)));

    let watch: AsyncWatch<i32> = AsyncWatch::constant(7);
    assert_eq!(
        watch.registry_field_meta("feed", false).role,
        FieldRole::AsyncWatch
    );
    let Value::Record(w_rec) = watch.registry_field_get().expect("watch record") else {
        panic!("expected Record for AsyncWatch");
    };
    assert_eq!(w_rec.get("value"), Some(Value::Int(7)));
    assert_eq!(w_rec.get("status"), Some(Value::Str("Ready".into())));
}

#[test]
fn preview_holder_registry_allows_inspector_edits_and_records_noop_calls() {
    reset_reactive_runtime();
    use krui_ui_types::PreviewFieldSlotFallback as _;
    struct _DummyFallback;
    let _ = PreviewFieldProbe::<_DummyFallback>(PhantomData).build_preview_slot("_dummy");
    let slots = vec![
        PreviewFieldProbe::<ReadSignal<String>>(PhantomData).build_preview_slot("title"),
        PreviewFieldProbe::<AsyncQuery<Vec<i32>, String>>(PhantomData).build_preview_slot("orders"),
        PreviewFieldProbe::<AsyncCommand<(), String>>(PhantomData).build_preview_slot("submit"),
        PreviewFieldProbe::<AsyncWatch<i32>>(PhantomData).build_preview_slot("feed"),
    ];
    let reg = PreviewHolderRegistry::new(
        slots,
        vec![PreviewMethodSpec {
            name: "approve".to_string(),
            arg_count: 2,
        }],
    );

    let title_meta = reg
        .list_fields()
        .into_iter()
        .find(|f| f.name == "title")
        .expect("title meta");
    assert_eq!(title_meta.role, FieldRole::ReadSignal);
    assert!(title_meta.writable);

    reg.set_field_value("title", Value::Str("Updated Title".into()))
        .expect("standalone preview edits ReadSignal");
    reg.set_field_value("orders.is_loading", Value::Bool(true))
        .expect("standalone preview edits AsyncQuery sub-field");
    reg.set_field_value("submit.is_pending", Value::Bool(true))
        .expect("standalone preview edits AsyncCommand sub-field");
    reg.set_field_value("feed.value", Value::Int(99))
        .expect("standalone preview edits AsyncWatch.value");

    assert_eq!(reg.get("title"), Some(Value::Str("Updated Title".into())));
    assert_eq!(reg.get("orders.is_loading"), Some(Value::Bool(true)));
    assert_eq!(reg.get("submit.is_pending"), Some(Value::Bool(true)));
    assert_eq!(reg.get("feed.value"), Some(Value::Int(99)));

    assert!(matches!(
        reg.call("approve", &[Value::Int(1)]),
        Err(CallError::ArityMismatch {
            expected: 2,
            actual: 1,
            ..
        })
    ));
    assert_eq!(
        reg.call("approve", &[Value::Int(42), Value::Bool(true)]),
        Ok(Value::Unit)
    );
    let logs = reg.recorded_calls();
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].name, "approve");
    assert_eq!(logs[0].args, vec!["42", "true"]);
}

#[test]
fn method_overlay_registry_merges_actions_and_dispatches_overlay() {
    reset_reactive_runtime();
    let mut base = ScopeRegistry::new();
    let sig = Signal::new(1_i32);
    base.insert_field("count", &sig);
    let base_ref: krui_ui_types::RegistryRef = Rc::new(base);
    let hits = Rc::new(Cell::new(0_i32));
    let hits_c = Rc::clone(&hits);

    let overlay = MethodOverlayRegistry::new(
        base_ref,
        vec![ActionMeta {
            name: "action_b".to_string(),
            arg_count: 1,
        }],
        move |name, args| {
            if name == "action_b" {
                if let [Value::Int(n)] = args {
                    hits_c.set(hits_c.get() + *n as i32);
                    return Some(Ok(Value::Unit));
                }
            }
            None
        },
        |name, args| {
            if name == "action_b" && args.len() == 1 {
                return Some(Ok(Value::Unit));
            }
            None
        },
    );

    assert_eq!(overlay.get("count"), Some(Value::Int(1)));
    assert!(overlay
        .list_actions()
        .iter()
        .any(|a| a.name == "action_b" && a.arg_count == 1));
    assert_eq!(
        overlay.validate_call("action_b", &[Value::Int(5)]),
        Ok(Value::Unit)
    );
    assert_eq!(hits.get(), 0);
    assert_eq!(overlay.call("action_b", &[Value::Int(5)]), Ok(Value::Unit));
    assert_eq!(hits.get(), 5);
}

#[test]
fn scope_registry_routes_async_watch_dotted_paths_and_disposal() {
    reset_reactive_runtime();
    let scope = krui_signals::Scope::new();
    let watch = scope.run(|| AsyncWatch::constant(42_i32));
    let mut reg = ScopeRegistry::new();
    reg.insert_field("feed", &watch);

    assert!(matches!(reg.get("feed"), Some(Value::Record(_))));
    assert_eq!(
        reg.signal("feed").expect("watch signal").get(),
        Value::Int(42)
    );
    assert_eq!(reg.get("feed.value"), Some(Value::Int(42)));
    assert_eq!(reg.get("feed.status"), Some(Value::Str("Ready".into())));

    scope.dispose();
    let _ = reg.get("feed.value");
    let _ = reg.list_fields();
}
