//! End-to-end Wave 2 tests verifying:
//! 1. Track 1 (`#[state_holder(from = ...)]` + `#[component]` + `#[on_frame]`),
//! 2. Track 2 Setup-Once function components (`#[component] pub fn ... -> Element`, `setup_runs == 1`),
//! 3. Context / Service Locator (`provide_service`, `use_service`, `try_use_service`, `with_service`),
//! 4. Inline `krui! { ... }` closures (`onclick={move || ...}`) and Track 1 <-> Track 2 interop,
//! 5. Nested `SuperCardState` (`{state.title}`, `disabled={state.is_locked}`, `bind:value={state.title}`),
//! 6. Feature-gated (`preview`) live `Registry` introspection & mutation.

#![forbid(unsafe_code)]

use krui::*;
use std::cell::Cell;
use std::rc::Rc;

#[derive(Clone)]
pub struct DemoAppState {
    pub prefix: String,
}

impl DemoAppState {
    pub fn build(&self) -> SuperCardState {
        SuperCardState::new(self.clone())
    }
}

#[state_holder]
#[derive(Clone)]
pub struct SuperCardState {
    pub prefix: ReadSignal<String>,
    pub title: Signal<String>,
    pub is_locked: Signal<bool>,
    pub clicks: Signal<i32>,
    app: DemoAppState,
}

impl SuperCardState {
    pub fn new(app: DemoAppState) -> Self {
        let prefix = Signal::new(app.prefix.clone()).read_only();
        Self {
            prefix,
            title: Signal::new("초기 제목".to_string()),
            is_locked: Signal::new(false),
            clicks: Signal::new(0_i32),
            app,
        }
    }

    pub fn inc(&self) {
        let _ = &self.app.prefix;
        self.clicks.update(|c| *c += 1);
    }
}

#[derive(Clone)]
struct ThemeBannerSvc {
    tag: String,
}

#[component(template_inline = r#"
<div id="track1-card" style="display: flex; flex-direction: column; width: 380px; height: 220px; gap: 8px; padding: 12px;">
    <span id="card-title">{state.prefix}:{state.title}</span>
    <input id="card-input" style="width: 240px; height: 32px;" disabled={state.is_locked} bind:value={state.title} />
    <button id="card-btn" style="width: 140px; height: 32px;" onclick={move || state.inc()}>Tap {state.clicks} / {frame_ticks}</button>
</div>
"#)]
#[derive(Clone)]
pub struct SuperCard {
    #[prop]
    pub state: SuperCardState,
    pub frame_ticks: Signal<i32>,
}

#[component]
impl SuperCard {
    #[on_frame]
    fn tick(&self, _dt: f32) {
        self.frame_ticks.update(|t| *t += 1);
    }
}

#[component]
pub fn Track2Badge(#[prop] label: String, #[prop(default = 0)] initial: i32) -> Element {
    let count = signal(initial);
    let svc = use_service::<ThemeBannerSvc>().expect("ThemeBannerSvc should be provided");
    let prefix = svc.tag;
    krui! {
        <div id="t2-badge" style="display: flex; flex-direction: row; width: 320px; height: 40px; gap: 8px;">
            <span id="t2-badge-txt">{prefix} ":" {label} "=" {count}</span>
            <button id="t2-badge-btn" style="width: 80px; height: 32px;" onclick={move || count.update(|c| *c += 1)}>"+1"</button>
        </div>
    }
}

#[component(template_inline = r#"
<div id="t1-host" style="display: flex; flex-direction: column; width: 380px; height: 120px;">
    <Track2Badge label={heading} initial={5} />
</div>
"#)]
#[derive(Clone)]
pub struct Track1Host {
    #[prop]
    pub heading: String,
}

#[component]
pub fn Track2CounterHost(
    #[prop] state: SuperCardState,
    #[prop] setup_runs: Rc<Cell<usize>>,
    #[prop] dt_ticks: Signal<i32>,
) -> Element {
    setup_runs.set(setup_runs.get() + 1);
    let local_step = signal(1_i32);
    on_frame(move |_dt| {
        dt_ticks.update(|n| *n += 1);
    });
    krui! {
        <div id="t2-host" style="display: flex; flex-direction: column; width: 420px; height: 320px; gap: 8px;">
            <span id="setup-readout">{state.title} ":" {local_step}</span>
            <button id="setup-btn" style="width: 120px; height: 32px;" onclick={move || local_step.update(|v| *v += 1)}>"Step"</button>
            <Track1Host heading="Cross" />
            <SuperCard state={state} />
        </div>
    }
}

#[test]
fn track1_state_holder_component_nested_binding_and_on_frame() {
    reset_reactive_runtime();
    let app = DemoAppState {
        prefix: "KRui".to_string(),
    };
    let card_state: SuperCardState = app.build();
    let comp = SuperCard {
        state: card_state.clone(),
        frame_ticks: Signal::new(0),
    };

    let comp_for_frame = comp.clone();
    let mut tree = ViewTree::new();
    let mut clock = FrameClock::new();
    tree.mount_with(move || {
        let cf = comp_for_frame.clone();
        on_frame(move |dt| cf.tick(dt));
        comp.render()
    });

    let _ = tree.build_paint_scene(480, 300);
    let title_id = tree.find_by_id("card-title").expect("card-title");
    assert_eq!(tree.node_text(title_id).as_deref(), Some("KRui:초기 제목"));

    // Interactive click on inline closure `move || state.inc()`
    let btn_rect = tree
        .node_layout(tree.find_by_id("card-btn").expect("card-btn"))
        .expect("btn layout");
    assert!(tree.dispatch_click(btn_rect.x + 10.0, btn_rect.y + 10.0));
    assert_eq!(card_state.clicks.get(), 1);

    // Two-way `bind:value={state.title}` and reactive `disabled={state.is_locked}`
    let inp_id = tree.find_by_id("card-input").expect("card-input");
    let inp_rect = tree.node_layout(inp_id).expect("inp layout");
    assert!(tree.dispatch_click(inp_rect.x + 10.0, inp_rect.y + 10.0));
    assert_eq!(tree.focused_node_id(), Some(inp_id));
    assert!(tree.dispatch_cursor_end());
    assert!(tree.dispatch_text_input("!"));
    assert_eq!(card_state.title.get(), "초기 제목!");
    assert_eq!(tree.node_text(title_id).as_deref(), Some("KRui:초기 제목!"));

    card_state.is_locked.set(true);
    assert_eq!(tree.focused_node_id(), None);
    assert_ne!(tree.dispatch_key_tab(false), Some(inp_id));

    // FrameClock drives `#[on_frame]`
    clock.tick(1.0 / 60.0);
    clock.tick(1.0 / 60.0);
    let btn_id = tree.find_by_id("card-btn").expect("card-btn");
    assert_eq!(tree.node_text(btn_id).as_deref(), Some("Tap 1 / 2"));
}

#[test]
fn track2_setup_once_service_locator_and_cross_calling() {
    reset_reactive_runtime();
    let app = DemoAppState {
        prefix: "W2".to_string(),
    };
    let card_state: SuperCardState = app.build();
    let setup_runs = Rc::new(Cell::new(0_usize));
    let dt_ticks = Signal::new(0_i32);

    let mut tree = ViewTree::new();
    let mut clock = FrameClock::new();
    let setup_c = setup_runs.clone();
    let state_c = card_state.clone();

    tree.mount_with(move || {
        provide_service(ThemeBannerSvc {
            tag: "RootSvc".to_string(),
        });
        assert!(try_use_service::<ThemeBannerSvc>().is_some());
        let child_override = with_service(
            ThemeBannerSvc {
                tag: "InnerSvc".to_string(),
            },
            || {
                use_service::<ThemeBannerSvc>()
                    .expect("ThemeBannerSvc should be overridden")
                    .tag
            },
        );
        assert_eq!(child_override, "InnerSvc");

        krui! {
            <Track2CounterHost state={state_c} setup_runs={setup_c} dt_ticks={dt_ticks} />
        }
    });

    let _ = tree.build_paint_scene(600, 420);
    assert_eq!(setup_runs.get(), 1);

    let readout_id = tree.find_by_id("setup-readout").expect("setup-readout");
    assert_eq!(tree.node_text(readout_id).as_deref(), Some("초기 제목:1"));

    // Updating signal must NOT re-run the Setup-Once function component body!
    card_state.title.set("갱신됨A".to_string());
    card_state.title.set("갱신됨B".to_string());
    assert_eq!(setup_runs.get(), 1);
    assert_eq!(tree.node_text(readout_id).as_deref(), Some("갱신됨B:1"));

    // Verify Track 2 -> Track 1 -> Track 2 child service inheritance and inline closure button
    let t2_txt = tree.find_by_id("t2-badge-txt").expect("t2-badge-txt");
    assert_eq!(tree.node_text(t2_txt).as_deref(), Some("RootSvc:Cross=5"));
    let t2_btn_rect = tree
        .node_layout(tree.find_by_id("t2-badge-btn").expect("t2-badge-btn"))
        .expect("t2-badge-btn layout");
    assert!(tree.dispatch_click(t2_btn_rect.x + 8.0, t2_btn_rect.y + 8.0));
    assert_eq!(tree.node_text(t2_txt).as_deref(), Some("RootSvc:Cross=6"));
    assert_eq!(setup_runs.get(), 1);

    clock.tick(1.0 / 60.0);
    assert_eq!(dt_ticks.get(), 1);

    // Unmounting prunes child `on_frame` registration cleanly
    tree.replace_root_with(|| krui!(<div><span>"Empty"</span></div>));
    clock.tick(1.0 / 60.0);
    assert_eq!(dt_ticks.get(), 1);
}

#[cfg(feature = "preview")]
#[test]
fn wave2_macros_expose_preview_registry_fields_and_actions() {
    reset_reactive_runtime();
    let app = DemoAppState {
        prefix: "Prev".to_string(),
    };
    let card_state: SuperCardState = app.build();
    let comp = SuperCard {
        state: card_state.clone(),
        frame_ticks: Signal::new(0),
    };

    let fields = krui_preview::inspect_registry_fields(&comp);
    assert!(fields.iter().any(|f| f.name == "state.title" && f.writable));
    assert!(fields.iter().any(|f| f.name == "frame_ticks" && f.writable));

    let mut state_scope = ScopeRegistry::new();
    let card_for_inc = card_state.clone();
    state_scope.insert_registry(
        "state",
        krui_ui_types::MethodOverlayRegistry::new(
            Rc::new(card_state.clone()),
            vec![ActionMeta {
                name: "inc".to_string(),
                arg_count: 0,
            }],
            move |name, args| {
                if name != "inc" {
                    return None;
                }
                if !args.is_empty() {
                    return Some(Err(CallError::ArityMismatch {
                        method: name.to_string(),
                        expected: 0,
                        actual: args.len(),
                    }));
                }
                card_for_inc.inc();
                Some(Ok(Value::Unit))
            },
            |name, args| {
                if name != "inc" {
                    return None;
                }
                if !args.is_empty() {
                    return Some(Err(CallError::ArityMismatch {
                        method: name.to_string(),
                        expected: 0,
                        actual: args.len(),
                    }));
                }
                Some(Ok(Value::Unit))
            },
        ),
    );
    let actions = krui_preview::inspect_registry_actions(&state_scope);
    assert!(actions.iter().any(|a| a.name == "state.inc"));

    krui_preview::mutate_registry_field(
        &comp,
        "state.title",
        krui::Value::Str("인스펙터 변경".to_string()),
    )
    .expect("live inspector field update");
    assert_eq!(card_state.title.get(), "인스펙터 변경");

    krui_preview::invoke_registry_action(&state_scope, "state.inc", &[])
        .expect("invoke nested state_holder action");
    assert_eq!(card_state.clicks.get(), 1);
}
