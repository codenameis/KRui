//! 자족적 달력 날짜 선택 `UserControl` (`DatePickerControl`).
//!
//! 달력 월 이동·42칸 격자 계산·ISO 직입 파싱 상태는 내부 `Scope`에 캡슐화되며,
//! 외부에서는 `ReadSignal<String>`(`YYYY-MM-DD`)과 사용자 조작 이벤트(`on_change`/`on_confirm`/`on_cancel`)만 연결합니다.

use super::date_picker::DatePickerController;
use krui::{component, krui, untracked, Callback, Computed, Effect, Element, ReadSignal};

/// 외부 `YYYY-MM-DD` 시그널과 사용자 날짜 선택 이벤트를 분리한 순수 `DatePickerControl` 부품.
#[expect(
    clippy::too_many_arguments,
    reason = "KRui UserControl declarative #[prop] surface matches DatePicker kit API"
)]
#[component]
pub fn DatePickerControl(
    #[prop] value: ReadSignal<String>,
    #[prop(default = "날짜 선택".to_string())] title: String,
    #[prop(default = "적용".to_string())] confirm_label: String,
    #[prop(default = "취소".to_string())] cancel_label: String,
    #[prop(default)] class: String,
    #[prop(default)] test_id: String,
    #[prop(default = Callback::noop())] on_change: Callback<String>,
    #[prop(default = Callback::noop())] on_confirm: Callback<String>,
    #[prop(default = Callback::noop())] on_cancel: Callback<()>,
) -> Element {
    let ctrl = DatePickerController::from_iso(&value.get_untracked());
    let ctrl_sync = ctrl.clone();
    let _ = Effect::new(move || {
        let next = value.get();
        ctrl_sync.sync_external_iso(&next);
    });

    let headline = ctrl.headline;
    let month_label = ctrl.month_label;
    let selected_label = ctrl.selected_label;
    let iso_input = ctrl.iso_input;
    let cells = ctrl.cells;
    let prev_disabled = Computed::new(|| false);

    let on_prev = make_prev_month_cb(ctrl.clone());
    let on_next = make_next_month_cb(ctrl.clone());
    let on_pick_cell = make_pick_cell_cb(ctrl.clone(), on_change);
    let on_iso_input = make_iso_input_cb(ctrl.clone(), on_change);
    let on_ok = make_confirm_cb(ctrl.clone(), on_confirm);
    let on_dismiss = make_cancel_cb(ctrl, value, on_cancel);

    let _ = &prev_disabled;
    krui! {
        <section class="krui-ui-picker-card {class}" data-testid={test_id} style="display: flex; flex-direction: column; width: 280px; gap: 6px; padding: 12px;">
            <span class="krui-ui-field-sub">{title}</span>
            <span class="krui-ui-picker-title" data-part="headline">{headline}</span>
            <div class="krui-ui-picker-head" style="display: flex; flex-direction: row; justify-content: space-between; align-items: center; gap: 8px;">
                <button type="button" class="krui-ui-btn krui-ui-btn-text krui-ui-picker-step" aria-label="이전 달" style="min-width: 36px; min-height: 28px; padding: 4px 8px;" onclick={on_prev}>"이전 달"</button>
                <span class="krui-ui-field-lbl" data-part="month-label">{month_label}</span>
                <button type="button" class="krui-ui-btn krui-ui-btn-text krui-ui-picker-step" aria-label="다음 달" style="min-width: 36px; min-height: 28px; padding: 4px 8px;" onclick={on_next}>"다음 달"</button>
            </div>
            <div class="krui-ui-cal-grid" style="display: grid; grid-template-columns: repeat(7, 34px); gap: 3px;">
                <for each={cell in cells} key={cell.index}>
                    <button type="button" class="krui-ui-btn" data-selected={cell.is_selected} style="width: 34px; height: 28px; padding: 2px;" onclick={move || on_pick_cell.emit(cell.with_untracked(|c| c.index))}>{cell.label}</button>
                </for>
            </div>
            <input value={iso_input} oninput={on_iso_input} placeholder="YYYY-MM-DD" aria-label="ISO 날짜" style="width: 100%; height: 32px; padding: 4px 8px;" />
            <span class="krui-ui-field-sub" data-part="selected-label">{selected_label}</span>
            <div class="krui-ui-picker-head" style="display: flex; flex-direction: row; justify-content: flex-end; gap: 8px;">
                <button type="button" class="krui-ui-btn krui-ui-btn-text" style="min-width: 56px; min-height: 30px; padding: 4px 10px;" onclick={on_dismiss}>{cancel_label}</button>
                <button type="button" class="krui-ui-btn krui-ui-btn-filled" style="min-width: 56px; min-height: 30px; padding: 4px 10px;" onclick={on_ok}>{confirm_label}</button>
            </div>
        </section>
    }
}

fn make_prev_month_cb(ctrl: DatePickerController) -> Callback<()> {
    Callback::new(move |()| ctrl.prev_month())
}

fn make_next_month_cb(ctrl: DatePickerController) -> Callback<()> {
    Callback::new(move |()| ctrl.next_month())
}

fn make_pick_cell_cb(ctrl: DatePickerController, on_change: Callback<String>) -> Callback<i32> {
    Callback::new(move |idx: i32| {
        if let Some(iso) = ctrl.select_cell_iso(idx) {
            on_change.emit(iso);
        }
    })
}

fn make_iso_input_cb(ctrl: DatePickerController, on_change: Callback<String>) -> Callback<String> {
    Callback::new(move |raw: String| {
        if ctrl.apply_iso_input(&raw) {
            on_change.emit(ctrl.selected_iso());
        }
    })
}

fn make_confirm_cb(ctrl: DatePickerController, on_confirm: Callback<String>) -> Callback<()> {
    Callback::new(move |()| on_confirm.emit(ctrl.selected_iso()))
}

fn make_cancel_cb(
    ctrl: DatePickerController,
    value: ReadSignal<String>,
    on_cancel: Callback<()>,
) -> Callback<()> {
    Callback::new(move |()| {
        let external = untracked(|| value.get_untracked());
        ctrl.sync_external_iso(&external);
        on_cancel.call();
    })
}
