//! 자족적 가상 키보드 `UserControl` (`VirtualKeyboardControl`).
//!
//! 2벌식 한글 오토마타·레이어 전환(한글/영문/기호)·Shift 토글 상태를 내부 `Scope`에 캡슐화하고,
//! 외부에는 `ReadSignal<String>`과 `on_change`/`on_submit` 사용자 입력 이벤트만 노출합니다.

use super::virtual_keyboard::{KeyboardLayer, VirtualKeyboardController};
use krui::{component, krui, Callback, Computed, Effect, Element, ReadSignal};
use krui_patterns::KruiValue;

#[derive(KruiValue, Clone, Debug, PartialEq, Eq)]
struct VkbKeyCap {
    pub code: String,
    pub label: String,
}

const KEY_DEFS: [(&str, &str, &str); 26] = [
    ("q", "ㅂ", "1"),
    ("w", "ㅈ", "2"),
    ("e", "ㄷ", "3"),
    ("r", "ㄱ", "4"),
    ("t", "ㅅ", "5"),
    ("y", "ㅛ", "6"),
    ("u", "ㅕ", "7"),
    ("i", "ㅑ", "8"),
    ("o", "ㅐ", "9"),
    ("p", "ㅔ", "0"),
    ("a", "ㅁ", "-"),
    ("s", "ㄴ", "/"),
    ("d", "ㅇ", ":"),
    ("f", "ㄹ", ";"),
    ("g", "ㅎ", "("),
    ("h", "ㅗ", ")"),
    ("j", "ㅓ", "$"),
    ("k", "ㅏ", "&"),
    ("l", "ㅣ", "@"),
    ("z", "ㅋ", "."),
    ("x", "ㅌ", ","),
    ("c", "ㅊ", "?"),
    ("v", "ㅍ", "!"),
    ("b", "ㅠ", "_"),
    ("n", "ㅜ", "+"),
    ("m", "ㅡ", "="),
];

fn build_key_caps(layer: i32, shift: bool) -> Vec<VkbKeyCap> {
    KEY_DEFS
        .iter()
        .map(|&(ascii, hangul, sym)| {
            let (code, label) = match layer {
                1 => {
                    let s = if shift {
                        ascii.to_ascii_uppercase()
                    } else {
                        ascii.to_string()
                    };
                    (s.clone(), s)
                }
                2 => (sym.to_string(), sym.to_string()),
                _ => (ascii.to_string(), hangul.to_string()),
            };
            VkbKeyCap { code, label }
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

    let layer_idx = ctrl.layer_index;
    let shift_sig = ctrl.shift;
    let live_text = Computed::new({
        let c = ctrl.clone();
        move || c.live_text()
    });
    let key_caps = Computed::new(move || build_key_caps(layer_idx.get(), shift_sig.get()));

    let on_hangul = make_layer_cb(ctrl.clone(), 0);
    let on_english = make_layer_cb(ctrl.clone(), 1);
    let on_symbols = make_layer_cb(ctrl.clone(), 2);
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
                <button type="button" class="krui-ui-seg-item" data-selected={layer_idx == 0} style="min-width: 52px; min-height: 28px; padding: 4px 8px;" onclick={on_hangul}>"한글"</button>
                <button type="button" class="krui-ui-seg-item" data-selected={layer_idx == 1} style="min-width: 52px; min-height: 28px; padding: 4px 8px;" onclick={on_english}>"ABC"</button>
                <button type="button" class="krui-ui-seg-item" data-selected={layer_idx == 2} style="min-width: 52px; min-height: 28px; padding: 4px 8px;" onclick={on_symbols}>"123"</button>
                <button type="button" class="krui-ui-seg-item" data-selected={shift_sig} style="min-width: 56px; min-height: 28px; padding: 4px 8px;" onclick={on_shift}>"Shift"</button>
            </div>
            <div style="display: flex; flex-direction: row; flex-wrap: wrap; gap: 4px; width: 390px;">
                <for each={cap in key_caps} key={cap.code}>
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

fn make_layer_cb(ctrl: VirtualKeyboardController, idx: i32) -> Callback<()> {
    Callback::new(move |()| ctrl.set_layer_index(idx))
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
