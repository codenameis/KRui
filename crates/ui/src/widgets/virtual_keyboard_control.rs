//! 자족적 가상 키보드 `UserControl` (`VirtualKeyboardControl`).
//!
//! 2벌식 한글 오토마타·레이어 전환(한글/영문/기호)·Shift 토글 상태를 내부 `Scope`에 캡슐화하고,
//! 외부에는 `ReadSignal<String>`과 `on_change`/`on_submit` 사용자 입력 이벤트만 노출합니다.

use super::virtual_keyboard::{KeyboardLayer, VirtualKeyboardController};
use krui::{component, krui, Callback, Computed, Effect, Element, ReadSignal};
use krui_patterns::KruiValue;

#[derive(KruiValue, Clone, Debug, PartialEq, Eq)]
struct VkbKeyCap {
    pub slot: i32,
    pub code: String,
    pub label: String,
}

const KEY_DEFS: [(&str, &str, &str, &str); 26] = [
    ("q", "ㅂ", "ㅃ", "1"),
    ("w", "ㅈ", "ㅉ", "2"),
    ("e", "ㄷ", "ㄸ", "3"),
    ("r", "ㄱ", "ㄲ", "4"),
    ("t", "ㅅ", "ㅆ", "5"),
    ("y", "ㅛ", "ㅛ", "6"),
    ("u", "ㅕ", "ㅕ", "7"),
    ("i", "ㅑ", "ㅑ", "8"),
    ("o", "ㅐ", "ㅒ", "9"),
    ("p", "ㅔ", "ㅖ", "0"),
    ("a", "ㅁ", "ㅁ", "-"),
    ("s", "ㄴ", "ㄴ", "/"),
    ("d", "ㅇ", "ㅇ", ":"),
    ("f", "ㄹ", "ㄹ", ";"),
    ("g", "ㅎ", "ㅎ", "("),
    ("h", "ㅗ", "ㅗ", ")"),
    ("j", "ㅓ", "ㅓ", "$"),
    ("k", "ㅏ", "ㅏ", "&"),
    ("l", "ㅣ", "ㅣ", "@"),
    ("z", "ㅋ", "ㅋ", "."),
    ("x", "ㅌ", "ㅌ", ","),
    ("c", "ㅊ", "ㅊ", "?"),
    ("v", "ㅍ", "ㅍ", "!"),
    ("b", "ㅠ", "ㅠ", "_"),
    ("n", "ㅜ", "ㅜ", "+"),
    ("m", "ㅡ", "ㅡ", "="),
];

fn build_key_caps(layer: KeyboardLayer, shift: bool) -> Vec<VkbKeyCap> {
    KEY_DEFS
        .iter()
        .enumerate()
        .map(|(idx, &(ascii, hangul, hangul_shift, sym))| {
            let (code, label) = match layer {
                KeyboardLayer::English => {
                    let s = if shift {
                        ascii.to_ascii_uppercase()
                    } else {
                        ascii.to_string()
                    };
                    (s.clone(), s)
                }
                KeyboardLayer::Symbols => (sym.to_string(), sym.to_string()),
                KeyboardLayer::Hangul => {
                    let lbl = if shift { hangul_shift } else { hangul };
                    (ascii.to_string(), lbl.to_string())
                }
            };
            VkbKeyCap {
                slot: idx as i32,
                code,
                label,
            }
        })
        .collect()
}

/// 외부 텍스트 시그널과 사용자 키보드 입력 이벤트를 분리한 순수 `VirtualKeyboardControl` 부품.
#[component]
pub fn VirtualKeyboardControl(
    #[prop] value: ReadSignal<String>,
    #[prop(default = KeyboardLayer::Hangul)] initial_layer: KeyboardLayer,
    #[prop(default)] test_id: String,
    #[prop(default = Callback::noop())] on_change: Callback<String>,
    #[prop(default = Callback::noop())] on_submit: Callback<String>,
) -> Element {
    let ctrl = VirtualKeyboardController::new(initial_layer, value.get_untracked());
    let ctrl_sync = ctrl.clone();
    let _ = Effect::new(move || {
        let next = value.get();
        ctrl_sync.sync_external_text(&next);
    });

    let layer = ctrl.layer;
    let is_hangul = Computed::new(move || layer.get() == KeyboardLayer::Hangul);
    let is_english = Computed::new(move || layer.get() == KeyboardLayer::English);
    let is_symbols = Computed::new(move || layer.get() == KeyboardLayer::Symbols);
    let shift_sig = ctrl.shift;
    let live_text = Computed::new({
        let c = ctrl.clone();
        move || c.live_text()
    });
    let key_caps = Computed::new(move || build_key_caps(layer.get(), shift_sig.get()));

    let on_hangul = make_layer_cb(ctrl.clone(), KeyboardLayer::Hangul);
    let on_english = make_layer_cb(ctrl.clone(), KeyboardLayer::English);
    let on_symbols = make_layer_cb(ctrl.clone(), KeyboardLayer::Symbols);
    let on_shift = Callback::new({
        let c = ctrl.clone();
        move |()| c.toggle_shift()
    });
    let on_press_char = Callback::new({
        let c = ctrl.clone();
        move |ch: String| {
            c.press_text(ch);
            on_change.emit(c.live_text_untracked());
        }
    });
    let on_backspace = make_vkb_action_cb(ctrl.clone(), VkbAction::Backspace, on_change, on_submit);
    let on_space = make_vkb_action_cb(ctrl.clone(), VkbAction::Space, on_change, on_submit);
    let on_enter = make_vkb_action_cb(ctrl, VkbAction::Enter, on_change, on_submit);

    krui! {
        <section class="krui-ui-picker-card" data-testid={test_id} style="display: flex; flex-direction: column; width: 420px; gap: 8px; padding: 12px;">
            <span class="krui-ui-field-lbl" data-part="live-text">{live_text}</span>
            <div style="display: flex; flex-direction: row; gap: 6px;">
                <button type="button" class="krui-ui-seg-item" data-selected={is_hangul} style="min-width: 52px; min-height: 28px; padding: 4px 8px;" onclick={on_hangul}>"한글"</button>
                <button type="button" class="krui-ui-seg-item" data-selected={is_english} style="min-width: 52px; min-height: 28px; padding: 4px 8px;" onclick={on_english}>"ABC"</button>
                <button type="button" class="krui-ui-seg-item" data-selected={is_symbols} style="min-width: 52px; min-height: 28px; padding: 4px 8px;" onclick={on_symbols}>"123"</button>
                <button type="button" class="krui-ui-seg-item" data-selected={shift_sig} style="min-width: 56px; min-height: 28px; padding: 4px 8px;" onclick={on_shift}>"Shift"</button>
            </div>
            <div style="display: flex; flex-direction: row; flex-wrap: wrap; gap: 4px; width: 390px;">
                <for each={cap in key_caps} key={cap.slot}>
                    <button type="button" class="krui-ui-btn" data-key={cap.code} style="width: 34px; height: 28px; padding: 2px;" onclick={move || on_press_char.emit(cap.with_untracked(|k| k.code.clone()))}>{cap.label}</button>
                </for>
            </div>
            <div style="display: flex; flex-direction: row; gap: 6px;">
                <button type="button" class="krui-ui-btn" style="min-width: 72px; min-height: 28px; padding: 4px 8px;" onclick={on_backspace}>"지우기"</button>
                <button type="button" class="krui-ui-btn" style="min-width: 96px; min-height: 28px; padding: 4px 8px;" onclick={on_space}>"Space"</button>
                <button type="button" class="krui-ui-btn krui-ui-btn-filled" style="min-width: 72px; min-height: 28px; padding: 4px 8px;" onclick={on_enter}>"입력"</button>
            </div>
        </section>
    }
}

fn make_layer_cb(ctrl: VirtualKeyboardController, layer: KeyboardLayer) -> Callback<()> {
    Callback::new(move |()| ctrl.set_layer(layer))
}

#[derive(Clone, Copy)]
enum VkbAction {
    Backspace,
    Space,
    Enter,
}

fn make_vkb_action_cb(
    ctrl: VirtualKeyboardController,
    action: VkbAction,
    on_change: Callback<String>,
    on_submit: Callback<String>,
) -> Callback<()> {
    Callback::new(move |()| match action {
        VkbAction::Backspace => {
            ctrl.press_backspace();
            on_change.emit(ctrl.live_text_untracked());
        }
        VkbAction::Space => {
            ctrl.press_space();
            on_change.emit(ctrl.live_text_untracked());
        }
        VkbAction::Enter => {
            ctrl.press_enter();
            on_submit.emit(ctrl.live_text_untracked());
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_caps_update_hangul_shifted_labels_and_preserve_slot_keys() {
        let unshifted = build_key_caps(KeyboardLayer::Hangul, false);
        let shifted_ko = build_key_caps(KeyboardLayer::Hangul, true);
        let shifted_en = build_key_caps(KeyboardLayer::English, true);
        let symbols = build_key_caps(KeyboardLayer::Symbols, false);

        assert_eq!(unshifted[0].label, "ㅂ");
        assert_eq!(shifted_ko[0].label, "ㅃ");
        assert_eq!(shifted_ko[1].label, "ㅉ");
        assert_eq!(shifted_ko[2].label, "ㄸ");
        assert_eq!(shifted_ko[3].label, "ㄲ");
        assert_eq!(shifted_ko[4].label, "ㅆ");
        assert_eq!(shifted_ko[8].label, "ㅒ");
        assert_eq!(shifted_ko[9].label, "ㅖ");

        let expected_slots: Vec<i32> = (0..26).collect();
        for caps in [&unshifted, &shifted_ko, &shifted_en, &symbols] {
            let slots: Vec<i32> = caps.iter().map(|c| c.slot).collect();
            assert_eq!(slots, expected_slots);
        }
    }
}
