//! Custom `TextBox` + `ActionButton` widgets wired into `FormDemoPage`.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

mod action_button;
mod form_demo_page;
mod text_box;

use form_demo_page::FormDemoPage;

fn main() {
    krui::launch_with_title::<FormDemoPage, ()>("KRui Form Demo", ());
}

#[cfg(test)]
mod tests {
    use super::FormDemoPage;
    use krui::{
        FrameCommit, HostInputEvent, HostedApp, Mods, NativeApp, NodeId, PointerButton, Size,
        Timestamp,
    };

    fn click_button(native: &mut NativeApp<FormDemoPage, (), ()>, label: &str, ts_ms: u64) {
        let sem = native.semantics();
        let node = sem
            .nodes
            .iter()
            .find(|n| n.label.as_deref().is_some_and(|l| l.trim() == label))
            .unwrap_or_else(|| panic!("button `{label}` not found"));
        let cx = node.bounds.x + node.bounds.width * 0.5;
        let cy = node.bounds.y + node.bounds.height * 0.5;
        drop(native.input(HostInputEvent::PointerButton {
            x: cx,
            y: cy,
            button: PointerButton::Primary,
            pressed: true,
            mods: Mods::NONE,
            now: Timestamp::from_millis(ts_ms),
        }));
        drop(native.input(HostInputEvent::PointerButton {
            x: cx,
            y: cy,
            button: PointerButton::Primary,
            pressed: false,
            mods: Mods::NONE,
            now: Timestamp::from_millis(ts_ms + 10),
        }));
    }

    fn type_into_input(native: &mut NativeApp<FormDemoPage, (), ()>, index: usize, text: &str) {
        let sem = native.semantics();
        let input = sem
            .nodes
            .iter()
            .filter(|n| format!("{:?}", n.role) == "TextInput")
            .nth(index)
            .unwrap_or_else(|| panic!("text input #{index} not found"));
        let node_id = NodeId::try_from(input.id).expect("valid NodeId");
        drop(native.input(HostInputEvent::FocusNode(node_id)));
        drop(native.input(HostInputEvent::TextInput(text.to_string())));
    }

    #[test]
    fn custom_textbox_and_button_submit_and_reset_entries() {
        let mut native = NativeApp::<FormDemoPage, (), ()>::builder(()).build();
        native.resize(Size::new(800.0, 600.0), 1.0);
        let mut commit = FrameCommit::default();
        native.commit(Timestamp::from_millis(0), &mut commit);

        click_button(&mut native, "등록", 16);
        native.commit(Timestamp::from_millis(32), &mut commit);
        assert!(
            native
                .semantics()
                .nodes
                .iter()
                .any(|n| n.label.as_deref() == Some("이름은 필수 입력 항목입니다."))
        );

        type_into_input(&mut native, 0, "김보현");
        native.commit(Timestamp::from_millis(48), &mut commit);
        type_into_input(&mut native, 1, "단일 중괄호 바인딩 확인");
        native.commit(Timestamp::from_millis(64), &mut commit);
        click_button(&mut native, "등록", 80);
        native.commit(Timestamp::from_millis(96), &mut commit);

        let labels: Vec<String> = native
            .semantics()
            .nodes
            .iter()
            .filter_map(|n| n.label.clone())
            .collect();
        assert!(
            labels
                .iter()
                .any(|l| l.contains("김보현님의 항목 #1을 등록했습니다.")),
            "expected status update, got: {labels:?}"
        );
        assert!(
            labels.iter().any(|l| l.contains("단일 중괄호 바인딩 확인")),
            "expected submitted note in list, got: {labels:?}"
        );

        type_into_input(&mut native, 0, "임시");
        native.commit(Timestamp::from_millis(112), &mut commit);
        click_button(&mut native, "초기화", 128);
        native.commit(Timestamp::from_millis(144), &mut commit);
        assert!(
            native
                .semantics()
                .nodes
                .iter()
                .any(|n| n.label.as_deref() == Some("입력 양식을 초기화했습니다."))
        );
        let first_val = native
            .semantics()
            .nodes
            .iter()
            .filter(|n| format!("{:?}", n.role) == "TextInput")
            .find_map(|n| n.value.clone());
        assert_eq!(first_val.as_deref(), Some(""));
    }
}
