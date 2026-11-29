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
<Dialog open="{true}" title="Confirm">Body</Dialog>
"#;
    let doc = compile_krui_source_from_path(&app_krui, src).expect("compile Dialog with krui-ui");
    let joined = doc.stylesheets.join("\n");
    assert!(joined.contains(".krui-ui-dialog-card"));
    assert_eq!(joined.matches(".krui-ui-btn-filled {").count(), 1);
    assert!(!joined.contains(".krui-ui-check-row"));
}

#[test]
fn krui_ui_exposes_headless_widget_and_editor_controllers() {
    let dp = krui_ui::DatePickerController::new(2026, 11, 29);
    assert!(dp.selected_label.get_untracked().contains("2026-11-29"));
    #[cfg(feature = "preview")]
    {
        use krui_ui_types::Registry as _;
        assert!(dp.get("selected_label").is_some());
    }

    let tp = krui_ui::TimePickerController::new(14, 30, true);
    assert_eq!(tp.formatted_label.get_untracked(), "14:30 (24H)");

    let cb = krui_ui::CarouselController::new(4, 220.0);
    cb.next();
    assert_eq!(cb.active_index.get_untracked(), 1);

    let sb = krui_ui::SnackbarController::new("Saved", "Undo", false);
    sb.show("Updated".to_string(), "Retry".to_string());
    assert!(sb.open.get_untracked());

    let vk = krui_ui::VirtualKeyboardController::new(krui_ui::KeyboardLayer::Hangul, "");
    vk.press_text("gks".to_string());
    assert_eq!(vk.live_text(), "한");

    let tree = krui_ui::TreeViewController::new();
    let _gizmo = krui_ui::GizmoController::new([0.0, 0.0, 0.0]);
    assert_eq!(tree.visible_count.get_untracked(), 0);
}
