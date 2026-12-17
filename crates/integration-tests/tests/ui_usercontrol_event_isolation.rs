//! UI component boundary & programmatic event-isolation verification suite.
//!
//! Verifies:
//! 1. Programmatic `Signal::set(...)` updates on starter controls & UserControls fire 0 user callbacks.
//! 2. Controlled one-way `checked={...}` / `value={...}` resynchronizes DOM state when handlers reject updates.
//! 3. Self-contained composite `UserControl`s isolate internal navigation state from Slim `#[state_holder]`
//!    and pass `preview` preflight validation.

#![forbid(unsafe_code)]

use krui::*;
use krui_ui::{
    CarouselControl, DatePickerControl, SnackbarControl, TimePickerControl, VirtualKeyboardControl,
};
use std::cell::Cell;
use std::rc::Rc;

#[state_holder]
#[derive(Clone)]
struct UiShowcasePilotState {
    pub date: Signal<String>,
    pub time: Signal<String>,
    pub slide_index: Signal<i32>,
    pub snack: Signal<Option<String>>,
    pub typed: Signal<String>,
    pub action_hits: Signal<i32>,
}

impl UiShowcasePilotState {
    fn new() -> Self {
        Self {
            date: Signal::new("2026-11-28".to_string()),
            time: Signal::new("14:30".to_string()),
            slide_index: Signal::new(0),
            snack: Signal::new(Some("초기 알림".to_string())),
            typed: Signal::new(String::new()),
            action_hits: Signal::new(0),
        }
    }

    pub fn on_date_change(&self, iso: String) {
        self.date.set(iso);
    }

    pub fn on_time_change(&self, hm: String) {
        self.time.set(hm);
    }

    pub fn on_slide_change(&self, idx: i32) {
        self.slide_index.set(idx);
    }

    pub fn on_snack_action(&self) {
        self.action_hits.update(|n| *n += 1);
        self.snack.set(None);
    }

    pub fn on_snack_dismiss(&self) {
        self.snack.set(None);
    }

    pub fn on_keyboard_change(&self, s: String) {
        self.typed.set(s);
    }

    pub fn on_keyboard_submit(&self, s: String) {
        self.typed.set(s);
        self.action_hits.update(|n| *n += 1);
    }
}

#[derive(Clone)]
struct KitEventCounters {
    sw: Rc<Cell<usize>>,
    chk: Rc<Cell<usize>>,
    slider: Rc<Cell<usize>>,
    text: Rc<Cell<usize>>,
    select: Rc<Cell<usize>>,
}

impl KitEventCounters {
    fn new() -> Self {
        Self {
            sw: Rc::new(Cell::new(0)),
            chk: Rc::new(Cell::new(0)),
            slider: Rc::new(Cell::new(0)),
            text: Rc::new(Cell::new(0)),
            select: Rc::new(Cell::new(0)),
        }
    }

    fn total(&self) -> usize {
        self.sw.get() + self.chk.get() + self.slider.get() + self.text.get() + self.select.get()
    }
}

#[derive(Clone)]
struct KitSignals {
    sw: Signal<bool>,
    chk: Signal<bool>,
    slider: Signal<String>,
    text: Signal<String>,
    select: Signal<String>,
    accept: Rc<Cell<bool>>,
}

impl KitSignals {
    fn new() -> Self {
        Self {
            sw: Signal::new(false),
            chk: Signal::new(false),
            slider: Signal::new("20".to_string()),
            text: Signal::new("초기".to_string()),
            select: Signal::new("a".to_string()),
            accept: Rc::new(Cell::new(false)),
        }
    }
}

fn find_tab_matching(tree: &mut ViewTree, match_str: &str) -> Option<NodeId> {
    let limit = tree.node_count().max(1);
    let mut seen = Vec::new();
    for _ in 0..limit {
        let nid = tree.dispatch_key_tab(false)?;
        if tree.node_text(nid).as_deref() == Some(match_str)
            || tree.node_aria_label(nid).as_deref() == Some(match_str)
        {
            return Some(nid);
        }
        if seen.contains(&nid) {
            break;
        }
        seen.push(nid);
    }
    None
}

fn find_checkbox_after_sw(tree: &mut ViewTree) -> NodeId {
    let sw = tree.find_by_id("sw").expect("sw");
    assert!(tree.set_focus_to_node(sw));
    tree.dispatch_key_tab(false).expect("checkbox after sw")
}

fn click_node_id(tree: &mut ViewTree, nid: NodeId) {
    let r = tree.node_layout(nid).expect("node layout");
    assert!(tree.dispatch_click(r.x + 4.0, r.y + 4.0));
}

fn click_tab_label(tree: &mut ViewTree, label: &str) {
    let nid = find_tab_matching(tree, label).unwrap_or_else(|| panic!("missing `{label}`"));
    click_node_id(tree, nid);
}

fn mount_controlled_kit_tree(sigs: &KitSignals, ev: &KitEventCounters) -> ViewTree {
    let mut tree = ViewTree::new();
    let (s, e) = (sigs.clone(), ev.clone());
    tree.mount_with(move || {
        let on_sw = make_bool_toggle_cb(s.sw, e.sw.clone(), s.accept.clone());
        let on_chk = make_chk_str_cb(s.chk, e.chk.clone(), s.accept.clone());
        let on_sl = make_str_set_cb(s.slider, e.slider.clone(), s.accept.clone());
        let on_txt = make_str_set_cb(s.text, e.text.clone(), s.accept.clone());
        let on_sel = make_str_set_cb(s.select, e.select.clone(), s.accept.clone());
        let (sw, chk, slider, text, select) = (s.sw, s.chk, s.slider, s.text, s.select);
        krui!(
            r#"
            <link rel="krui-kit" href="pkg://krui-ui/kit.krui" />
            <div style="display: flex; flex-direction: column; gap: 10px; padding: 12px; width: 420px;">
                <Switch id="sw" label="알림" checked={sw} onclick={on_sw} />
                <CheckboxField id="chk-row" label="동의" checked={chk} onchange={on_chk} />
                <SliderField id="sl-wrap" input_id="sl" label="볼륨" min="0" max="100" step="5" value={slider} oninput={on_sl} />
                <TextField id="tf" label="이름" value={text} oninput={on_txt} />
                <SelectField id="sel-wrap" select_id="sel" label="역할" value={select} onchange={on_sel}>
                    <option value="a">옵션A</option>
                    <option value="b">옵션B</option>
                </SelectField>
            </div>
            "#
        )
    });
    let _ = tree.build_paint_scene(480, 640);
    tree
}

fn make_bool_toggle_cb(
    sig: Signal<bool>,
    hits: Rc<Cell<usize>>,
    accept: Rc<Cell<bool>>,
) -> Callback<()> {
    Callback::new(move |()| {
        hits.set(hits.get() + 1);
        if accept.get() {
            sig.update(|v| *v = !*v);
        }
    })
}

fn make_chk_str_cb(
    sig: Signal<bool>,
    hits: Rc<Cell<usize>>,
    accept: Rc<Cell<bool>>,
) -> Callback<String> {
    Callback::new(move |raw: String| {
        hits.set(hits.get() + 1);
        if accept.get() {
            sig.set(raw == "true");
        }
    })
}

fn make_str_set_cb(
    sig: Signal<String>,
    hits: Rc<Cell<usize>>,
    accept: Rc<Cell<bool>>,
) -> Callback<String> {
    Callback::new(move |next: String| {
        hits.set(hits.get() + 1);
        if accept.get() {
            sig.set(next);
        }
    })
}

#[test]
fn programmatic_signal_updates_never_fire_user_events_and_controlled_reject_never_desyncs() {
    reset_reactive_runtime();
    let sigs = KitSignals::new();
    let ev = KitEventCounters::new();
    let mut tree = mount_controlled_kit_tree(&sigs, &ev);

    sigs.sw.set(true);
    sigs.chk.set(true);
    sigs.slider.set("60".to_string());
    sigs.text.set("프로그램".to_string());
    sigs.select.set("b".to_string());
    let _ = tree.build_paint_scene(480, 640);
    assert_eq!(ev.total(), 0, "programmatic Signal::set must fire 0 events");

    sigs.sw.set(false);
    sigs.chk.set(false);
    sigs.slider.set("20".to_string());
    sigs.text.set("초기".to_string());
    sigs.select.set("a".to_string());
    let _ = tree.build_paint_scene(480, 640);
    assert_eq!(ev.total(), 0);

    verify_rejected_user_interactions_keep_dom_synced(&mut tree, &sigs, &ev);
    verify_accepted_user_interactions_commit(&mut tree, &sigs, &ev);
}

fn verify_rejected_user_interactions_keep_dom_synced(
    tree: &mut ViewTree,
    sigs: &KitSignals,
    ev: &KitEventCounters,
) {
    sigs.accept.set(false);
    click_node_id(tree, tree.find_by_id("sw").expect("sw"));
    assert_eq!((ev.sw.get(), sigs.sw.get()), (1, false));

    let chk_id = find_checkbox_after_sw(tree);
    click_node_id(tree, chk_id);
    assert_eq!((ev.chk.get(), sigs.chk.get()), (1, false));
    assert!(!tree.is_checked(chk_id));

    let sl_id = tree.find_by_id("sl").expect("sl");
    let sl_r = tree.node_layout(sl_id).expect("sl rect");
    assert!(tree.dispatch_pointer_down(sl_r.x + sl_r.width - 8.0, sl_r.y + sl_r.height * 0.5));
    let _ = tree.dispatch_pointer_up();
    assert!(ev.slider.get() >= 1 && sigs.slider.get() == "20");
    assert_eq!(tree.node_range_value(sl_id), Some(20.0));

    assert_rejected_text_and_select_keep_dom_synced(tree, sigs, ev);
}

fn assert_rejected_text_and_select_keep_dom_synced(
    tree: &mut ViewTree,
    sigs: &KitSignals,
    ev: &KitEventCounters,
) {
    let tf_inp = find_tab_matching(tree, "초기").expect("textfield input");
    assert!(tree.set_focus_to_node(tf_inp));
    assert!(tree.dispatch_text_input("X"));
    assert_eq!((ev.text.get(), sigs.text.get().as_str()), (1, "초기"));
    assert_eq!(tree.node_text(tf_inp).as_deref(), Some("초기"));

    let sel_id = tree.find_by_id("sel").expect("sel");
    assert!(tree.set_focus_to_node(sel_id));
    assert!(tree.dispatch_cursor_down());
    assert_eq!((ev.select.get(), sigs.select.get().as_str()), (1, "a"));
    assert_eq!(tree.node_text(sel_id).as_deref(), Some("a"));
    assert_eq!(tree.node_selected_label(sel_id).as_deref(), Some("옵션A"));
}

fn verify_accepted_user_interactions_commit(
    tree: &mut ViewTree,
    sigs: &KitSignals,
    ev: &KitEventCounters,
) {
    sigs.accept.set(true);
    let sw_before = ev.sw.get();
    click_node_id(tree, tree.find_by_id("sw").expect("sw"));
    assert!(ev.sw.get() == sw_before + 1 && sigs.sw.get());

    let chk_id = find_checkbox_after_sw(tree);
    let chk_before = ev.chk.get();
    click_node_id(tree, chk_id);
    assert!(ev.chk.get() == chk_before + 1 && sigs.chk.get());
    assert!(tree.is_checked(chk_id));

    let tf_inp = find_tab_matching(tree, "초기").expect("textfield input");
    assert!(tree.set_focus_to_node(tf_inp));
    assert!(tree.dispatch_text_input("Y"));
    assert_eq!(sigs.text.get(), "초기Y");

    let sel_id = tree.find_by_id("sel").expect("sel");
    assert!(tree.set_focus_to_node(sel_id));
    assert!(tree.dispatch_cursor_down());
    assert_eq!(sigs.select.get(), "b");
}

#[derive(Clone)]
struct PilotCallbackCounts {
    date: Rc<Cell<usize>>,
    time: Rc<Cell<usize>>,
    slide: Rc<Cell<usize>>,
    snack: Rc<Cell<usize>>,
    kb: Rc<Cell<usize>>,
}

impl PilotCallbackCounts {
    fn new() -> Self {
        Self {
            date: Rc::new(Cell::new(0)),
            time: Rc::new(Cell::new(0)),
            slide: Rc::new(Cell::new(0)),
            snack: Rc::new(Cell::new(0)),
            kb: Rc::new(Cell::new(0)),
        }
    }

    fn total(&self) -> usize {
        self.date.get() + self.time.get() + self.slide.get() + self.snack.get() + self.kb.get()
    }
}

struct PilotCallbacks {
    on_date: Callback<String>,
    on_time: Callback<String>,
    on_slide: Callback<i32>,
    on_snack_act: Callback<()>,
    on_snack_dis: Callback<()>,
    on_kb_chg: Callback<String>,
    on_kb_sub: Callback<String>,
}

fn counted_str_cb(hits: Rc<Cell<usize>>, f: impl Fn(String) + 'static) -> Callback<String> {
    Callback::new(move |v: String| {
        hits.set(hits.get() + 1);
        f(v);
    })
}

fn build_pilot_callbacks(st: &UiShowcasePilotState, c: &PilotCallbackCounts) -> PilotCallbacks {
    let (s1, s2, s3) = (st.clone(), st.clone(), st.clone());
    let (s4, s5, s6, s7) = (st.clone(), st.clone(), st.clone(), st.clone());
    let (h4, h5, h3) = (c.snack.clone(), c.snack.clone(), c.slide.clone());
    PilotCallbacks {
        on_date: counted_str_cb(c.date.clone(), move |v| s1.on_date_change(v)),
        on_time: counted_str_cb(c.time.clone(), move |v| s2.on_time_change(v)),
        on_slide: Callback::new(move |idx: i32| {
            h3.set(h3.get() + 1);
            s3.on_slide_change(idx);
        }),
        on_snack_act: Callback::new(move |()| {
            h4.set(h4.get() + 1);
            s4.on_snack_action();
        }),
        on_snack_dis: Callback::new(move |()| {
            h5.set(h5.get() + 1);
            s5.on_snack_dismiss();
        }),
        on_kb_chg: counted_str_cb(c.kb.clone(), move |v| s6.on_keyboard_change(v)),
        on_kb_sub: counted_str_cb(c.kb.clone(), move |v| s7.on_keyboard_submit(v)),
    }
}

fn mount_usercontrol_pilot(state: &UiShowcasePilotState, counts: &PilotCallbackCounts) -> ViewTree {
    let mut tree = ViewTree::new();
    let (st, c) = (state.clone(), counts.clone());
    tree.mount_with(move || {
        let cb = build_pilot_callbacks(&st, &c);
        let (on_date, on_time, on_slide) = (cb.on_date, cb.on_time, cb.on_slide);
        let (on_snack_act, on_snack_dis) = (cb.on_snack_act, cb.on_snack_dis);
        let (on_kb_chg, on_kb_sub) = (cb.on_kb_chg, cb.on_kb_sub);
        let (date, time, slide, snack, typed) =
            (st.date, st.time, st.slide_index, st.snack, st.typed);
        krui!(
            r#"
            <div style="display: flex; flex-direction: column; gap: 10px; padding: 12px; width: 640px;">
                <DatePickerControl value={date} on_change={on_date} />
                <TimePickerControl value={time} on_change={on_time} />
                <CarouselControl active_index={slide} item_count={4} title="Slides" on_index_change={on_slide} />
                <SnackbarControl message={snack} action_label="실행" on_action={on_snack_act} on_dismiss={on_snack_dis} />
                <VirtualKeyboardControl value={typed} on_change={on_kb_chg} on_submit={on_kb_sub} />
            </div>
            "#
        )
    });
    let _ = tree.build_paint_scene(680, 1600);
    tree
}

#[test]
fn composite_user_controls_bind_to_slim_state_holder_isolate_internal_events_and_pass_preflight() {
    reset_reactive_runtime();
    let state = UiShowcasePilotState::new();
    let counts = PilotCallbackCounts::new();
    let mut tree = mount_usercontrol_pilot(&state, &counts);

    state.date.set("2026-11-29".to_string());
    state.time.set("15:45".to_string());
    state.slide_index.set(2);
    state.snack.set(Some("외부 갱신".to_string()));
    state.typed.set("abc".to_string());
    let _ = tree.build_paint_scene(680, 1600);
    assert_eq!(
        counts.total(),
        0,
        "programmatic state updates fire 0 events"
    );

    click_tab_label(&mut tree, "다음 달");
    click_tab_label(&mut tree, "24H/12H");
    click_tab_label(&mut tree, "ABC");
    click_tab_label(&mut tree, "Shift");
    let _ = tree.build_paint_scene(680, 1600);
    assert_eq!(
        counts.total(),
        0,
        "internal-only control UI fires 0 external callbacks"
    );

    click_tab_label(&mut tree, "15");
    assert_eq!(
        (counts.date.get(), state.date.get().as_str()),
        (1, "2026-12-15")
    );

    click_tab_label(&mut tree, "시 증가");
    assert_eq!((counts.time.get(), state.time.get().as_str()), (1, "16:45"));

    click_tab_label(&mut tree, "다음");
    assert_eq!((counts.slide.get(), state.slide_index.get()), (1, 3));

    click_tab_label(&mut tree, "실행");
    assert_eq!(counts.snack.get(), 1);
    assert_eq!(state.snack.get(), None);

    click_tab_label(&mut tree, "A");
    click_tab_label(&mut tree, "입력");
    assert_eq!((counts.kb.get(), state.typed.get().as_str()), (2, "abcA"));
    assert_eq!(state.action_hits.get(), 2);

    #[cfg(feature = "preview")]
    verify_pilot_preview_preflight();
}

#[cfg(feature = "preview")]
fn verify_pilot_preview_preflight() {
    let src = r#"
    <div style="display: flex; flex-direction: column; width: 420px; gap: 8px;">
        <span>{state.date} | {state.time} | {state.slide_index} | {state.typed} | {state.action_hits}</span>
        <button onclick={state.on_snack_action}>Act</button>
    </div>
    "#;
    let doc = krui_preview::compile_krui_source(src).expect("compile pilot preview");
    let mut scope = krui_ui_types::ScopeRegistry::new();
    scope.insert_registry("state", UiShowcasePilotState::preview_registry());
    assert_eq!(
        krui_preview::validate_compiled_document_against_registry(&doc, &scope),
        Ok(()),
        "Slim state_holder service-free preview must pass preflight"
    );
}
