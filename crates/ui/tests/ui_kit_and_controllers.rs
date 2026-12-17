#![forbid(unsafe_code)]

use krui_compiler::{compile_krui_source, compile_krui_source_from_path};
use std::path::Path;

#[test]
fn starter_components_require_explicit_krui_kit_link() {
    let err = compile_krui_source("<Button>OK</Button>")
        .expect_err("Button must not exist as an implicit built-in without krui-kit");
    assert!(
        err.message.contains("pkg://krui-ui/kit.krui"),
        "expected helpful krui-kit hint, got: {}",
        err.message
    );
}

#[test]
fn krui_kit_dialog_loads_shared_buttons_css_once_without_selection_css() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let app_krui = manifest_dir.join("tests/virtual_app.krui");
    let src = r#"
<link rel="krui-preset" href="krui://preset/unstyled" />
<link rel="krui-kit" href="pkg://krui-ui/kit.krui" />
<link rel="stylesheet" href="pkg://krui-ui/themes/material.css" />
<Dialog open={true} title="Confirm">Body</Dialog>
"#;
    let doc = compile_krui_source_from_path(&app_krui, src).expect("compile Dialog with krui-ui");
    let joined = doc.stylesheets.join("\n");
    assert!(joined.contains(".krui-ui-dialog-card"));
    assert_eq!(joined.matches(".krui-ui-btn-filled {").count(), 1);
    assert!(!joined.contains(".krui-ui-check-row"));
}

fn click_button_with_text(tree: &mut krui::ViewTree, label: &str) {
    let limit = tree.node_count().max(1);
    let mut visited = Vec::new();
    for _ in 0..limit {
        let Some(nid) = tree.dispatch_key_tab(false) else {
            break;
        };
        if tree.node_text(nid).as_deref() == Some(label)
            || tree.node_aria_label(nid).as_deref() == Some(label)
        {
            let r = tree.node_layout(nid).expect("button layout");
            assert!(tree.dispatch_click(r.x + r.width * 0.5, r.y + r.height * 0.5));
            return;
        }
        if visited.contains(&nid) {
            break;
        }
        visited.push(nid);
    }
    panic!("missing focusable button `{label}`");
}

#[derive(Clone, Copy)]
struct GalleryControlSignals {
    date_val: krui::Signal<String>,
    time_val: krui::Signal<String>,
    date_confirmed: krui::Signal<String>,
    slide_idx: krui::Signal<i32>,
    snack_msg: krui::Signal<Option<String>>,
    kb_val: krui::Signal<String>,
    kb_changes: krui::Signal<i32>,
    car_changes: krui::Signal<i32>,
    snack_acts: krui::Signal<i32>,
}

fn assert_calendar_math_and_cell_dto() {
    assert!(krui_ui::is_leap_year(2024));
    assert_eq!(krui_ui::days_in_month(2026, 2), 28);
    let _cell = krui_ui::CalendarDayCell {
        index: 0,
        day: 1,
        month_offset: 0,
        label: "1".to_string(),
        in_month: true,
        is_selected: false,
        is_today: false,
    };
}

fn mount_control_gallery_tree(tree: &mut krui::ViewTree, s: GalleryControlSignals) {
    use krui_ui::{
        CarouselControl, DatePickerControl, SnackbarControl, TimePickerControl,
        VirtualKeyboardControl,
    };
    tree.mount_with(move || {
        let on_dp_confirm = krui::Callback::new(move |iso: String| s.date_confirmed.set(iso));
        let on_car = krui::Callback::new(move |idx: i32| {
            s.slide_idx.set(idx);
            s.car_changes.update(|n| *n += 1);
        });
        let on_snack = krui::Callback::new(move |()| {
            s.snack_acts.update(|n| *n += 1);
            s.snack_msg.set(None);
        });
        let on_kb = krui::Callback::new(move |txt: String| {
            s.kb_val.set(txt);
            s.kb_changes.update(|n| *n += 1);
        });
        let date_val = s.date_val;
        let time_val = s.time_val;
        let slide_idx = s.slide_idx;
        let snack_msg = s.snack_msg;
        let kb_val = s.kb_val;
        krui::krui! {
            <div style="display: flex; flex-direction: column; width: 640px; height: 1400px; gap: 8px;">
                <DatePickerControl value={date_val} on_confirm={on_dp_confirm} />
                <TimePickerControl value={time_val} is_24h={true} />
                <CarouselControl active_index={slide_idx} item_count={4} step_px={180.0} on_index_change={on_car} />
                <SnackbarControl message={snack_msg} action_label="Retry" on_action={on_snack} />
                <VirtualKeyboardControl value={kb_val} on_change={on_kb} />
            </div>
        }
    });
    let _ = tree.build_paint_scene(640, 1400);
}

#[test]
fn krui_ui_exposes_headless_widget_and_editor_controllers() {
    krui::reset_reactive_runtime();
    assert_calendar_math_and_cell_dto();

    let sigs = GalleryControlSignals {
        date_val: krui::Signal::new("2026-11-29".to_string()),
        time_val: krui::Signal::new("14:30".to_string()),
        date_confirmed: krui::Signal::new(String::new()),
        slide_idx: krui::Signal::new(0_i32),
        snack_msg: krui::Signal::new(Some("Saved".to_string())),
        kb_val: krui::Signal::new(String::new()),
        kb_changes: krui::Signal::new(0_i32),
        car_changes: krui::Signal::new(0_i32),
        snack_acts: krui::Signal::new(0_i32),
    };

    let mut tree = krui::ViewTree::new();
    mount_control_gallery_tree(&mut tree, sigs);
    let GalleryControlSignals {
        date_confirmed,
        slide_idx,
        snack_msg,
        kb_val,
        kb_changes,
        car_changes,
        snack_acts,
        ..
    } = sigs;

    #[cfg(feature = "preview")]
    {
        let texts: Vec<String> = tree.inspect_nodes().into_iter().map(|n| n.text).collect();
        assert!(texts.iter().any(|t| t.contains("2026-11-29")));
        assert!(texts.iter().any(|t| t == "14:30 (24H)"));
        assert!(texts.iter().any(|t| t == "Saved"));
    }

    click_button_with_text(&mut tree, "적용");
    assert_eq!(date_confirmed.get_untracked(), "2026-11-29");
    click_button_with_text(&mut tree, "다음");
    assert_eq!(
        (slide_idx.get_untracked(), car_changes.get_untracked()),
        (1, 1)
    );
    click_button_with_text(&mut tree, "Retry");
    assert_eq!(
        (
            snack_acts.get_untracked(),
            snack_msg.get_untracked().is_none()
        ),
        (1, true)
    );
    for k in ["ㅎ", "ㅏ", "ㄴ"] {
        click_button_with_text(&mut tree, k);
    }
    assert_eq!(
        (kb_val.get_untracked().as_str(), kb_changes.get_untracked()),
        ("한", 3)
    );
    assert_eq!(
        krui_ui::TreeViewController::new()
            .visible_count
            .get_untracked(),
        0
    );
    let _gizmo = krui_ui::GizmoController::new([0.0, 0.0, 0.0]);
}

#[test]
fn drag_float_guards_non_finite_bounds_and_scrub() {
    let nan_bounds = krui_ui::DragFloatController::new(5.0, f32::NAN, f32::NAN, f32::INFINITY, 2);
    assert!(nan_bounds.value.get_untracked().abs() <= f32::EPSILON);
    assert_eq!(nan_bounds.formatted.get_untracked(), "0.00");

    let df = krui_ui::DragFloatController::new(f32::NAN, 2.0, 10.0, 0.5, 2);
    assert!((df.value.get_untracked() - 2.0).abs() <= f32::EPSILON);
    assert_eq!(df.formatted.get_untracked(), "2.00");

    df.begin_scrub(f32::NAN);
    assert!(!df.dragging.get_untracked());
    df.begin_scrub(f32::INFINITY);
    assert!(!df.dragging.get_untracked());

    let mods = krui_ui_types::Mods::default();
    df.begin_scrub(10.0);
    assert!(df.dragging.get_untracked());
    df.scrub_to(f32::NAN, mods);
    df.scrub_to(f32::INFINITY, mods);
    assert!((df.value.get_untracked() - 2.0).abs() <= f32::EPSILON);
    df.scrub_to(12.0, mods);
    assert!((df.value.get_untracked() - 3.0).abs() <= f32::EPSILON);
}

#[test]
fn color_picker_rejects_non_finite_hsva_and_preserves_color() {
    let cp = krui_ui::ColorPickerController::from_rgba_u8([0x20, 0x80, 0xC0, 0xFF]);
    let snap = (
        cp.hue.get_untracked(),
        cp.saturation.get_untracked(),
        cp.value.get_untracked(),
        cp.alpha.get_untracked(),
        cp.hex.get_untracked(),
        cp.rgba_u8(),
    );
    cp.set_hue(f32::NAN);
    cp.set_hue(f32::INFINITY);
    cp.set_sv(f32::NAN, 0.5);
    cp.set_sv(0.5, f32::NEG_INFINITY);
    cp.set_alpha(f32::NAN);
    cp.set_alpha(f32::INFINITY);

    assert!((cp.hue.get_untracked() - snap.0).abs() <= f32::EPSILON);
    assert!((cp.saturation.get_untracked() - snap.1).abs() <= f32::EPSILON);
    assert!((cp.value.get_untracked() - snap.2).abs() <= f32::EPSILON);
    assert!((cp.alpha.get_untracked() - snap.3).abs() <= f32::EPSILON);
    assert_eq!(cp.hex.get_untracked(), snap.4);
    assert_eq!(cp.rgba_u8(), snap.5);
}

#[test]
fn context_menu_clamps_non_finite_position_and_sizes() {
    use krui_ui_types::Size;

    let menu = krui_ui::ContextMenuController::new();
    let item = krui_ui::ContextMenuItem {
        id: "copy".to_string(),
        label: "Copy".to_string(),
        shortcut: "Ctrl+C".to_string(),
        disabled: false,
    };
    menu.open_at(
        (f32::NAN, f32::INFINITY),
        Size::new(f32::INFINITY, f32::NAN),
        Size::new(-10.0, f32::NAN),
        vec![item.clone()],
    );
    assert!(menu.open.get_untracked());
    assert!(menu.x.get_untracked().is_finite() && menu.x.get_untracked().abs() <= f32::EPSILON);
    assert!(menu.y.get_untracked().is_finite() && menu.y.get_untracked().abs() <= f32::EPSILON);

    menu.open_at(
        (900.0, 700.0),
        Size::new(800.0, 600.0),
        Size::new(200.0, 150.0),
        vec![item],
    );
    assert!((menu.x.get_untracked() - 600.0).abs() <= f32::EPSILON);
    assert!((menu.y.get_untracked() - 450.0).abs() <= f32::EPSILON);
}

#[test]
fn vec3_set_is_atomic_on_partial_nan_and_batches_effect_once() {
    use std::cell::Cell;
    use std::rc::Rc;

    let v = krui_ui::Vec3Controller::new([1.0, 2.0, 3.0], 0.1, 2);
    let runs = Rc::new(Cell::new(0usize));
    let runs_c = Rc::clone(&runs);
    let vx = v.x.value;
    let vy = v.y.value;
    let vz = v.z.value;
    let eff = krui_signals::Effect::new(move || {
        let _ = vx.get() + vy.get() + vz.get();
        runs_c.set(runs_c.get() + 1);
    });
    assert_eq!(runs.get(), 1);

    v.set([10.0, f32::NAN, 30.0]);
    assert_eq!(v.get(), [1.0, 2.0, 3.0]);
    assert_eq!(runs.get(), 1);

    v.set([4.0, 5.0, 6.0]);
    assert_eq!(v.get(), [4.0, 5.0, 6.0]);
    assert_eq!(runs.get(), 2);
    eff.dispose();
}

#[test]
fn colors_css_pack_and_custom_hue_directive_compile_cleanly() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let app_krui = manifest_dir.join("tests/virtual_app.krui");
    let src = r#"
<link rel="krui-preset" href="krui://preset/unstyled" />
<link rel="krui-kit" href="pkg://krui-ui/kit.krui" />
<link rel="stylesheet" href="pkg://krui-ui/themes/material.css" />
<link rel="stylesheet" href="pkg://krui-ui/themes/colors.css" />
<div data-theme={state.theme} data-color={state.color} style:--krui-seed-hue={state.hue}>
    <Button variant="filled">Apply</Button>
</div>
"#;
    let doc =
        compile_krui_source_from_path(&app_krui, src).expect("compile colors.css + data-color");
    assert!(
        doc.warnings.is_empty(),
        "colors.css + style:--krui-seed-hue must compile without warnings, got: {:?}",
        doc.warnings
    );
    let joined = doc.stylesheets.join("\n");
    assert!(joined.contains(r#"[data-color="ocean"]"#));
    assert!(joined.contains(r#"[data-color="custom"]"#));
}

#[test]
fn krui_kit_uses_data_and_aria_state_selectors_without_boolean_class_concats() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let components_dir = manifest_dir.join("components");
    for entry in std::fs::read_dir(&components_dir).expect("read components dir") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|s| s.to_str()) != Some("krui") {
            continue;
        }
        let raw = std::fs::read_to_string(&path).expect("read component krui");
        for banned in [
            "krui-ui-selected-",
            "krui-ui-open-",
            "krui-ui-switch-track-",
            "krui-ui-switch-thumb-",
            "krui-ui-div-v-",
            "krui-ui-div-inset-",
            "krui-chart-legend-pill-false",
        ] {
            assert!(
                !raw.contains(banned),
                "{} must not contain legacy boolean class concat `{banned}`",
                path.display()
            );
        }
    }

    let app_krui = manifest_dir.join("tests/virtual_app.krui");
    let src = r#"
<link rel="krui-preset" href="krui://preset/unstyled" />
<link rel="krui-kit" href="pkg://krui-ui/kit.krui" />
<link rel="stylesheet" href="pkg://krui-ui/themes/material.css" />
<div>
    <IconButton variant="filled" selected={state.sel} label="Fav">★</IconButton>
    <Switch label="Mode" checked={state.sw} />
    <Chip variant="filter" label="IME" selected={state.chip} />
    <Dialog open={state.open} title="Dlg">Body</Dialog>
    <NavigationBar><NavigationBarItem label="Home" selected={state.nav} /></NavigationBar>
</div>
"#;
    let doc = compile_krui_source_from_path(&app_krui, src)
        .expect("compile modernized data-*/aria-* kit components");
    let joined = doc.stylesheets.join("\n");
    assert!(joined.contains(r#"[data-selected="true"]"#));
    assert!(joined.contains(r#"[data-checked="true"]"#));
    assert!(joined.contains(r#"[data-open="true"]"#));
}
