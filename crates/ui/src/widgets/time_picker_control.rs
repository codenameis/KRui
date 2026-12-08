//! 자족적 시각 선택 `UserControl` (`TimePickerControl`).
//!
//! 12h/24h 표시 모드 전환과 `HH:MM` 파싱 상태는 내부 `Scope`에 캡슐화되며,
//! 외부에서는 `ReadSignal<String>`(`HH:MM`)과 `on_change: Callback<String>`만 연결합니다.

use super::time_picker::TimePickerController;
use krui::{component, krui, Callback, Effect, Element, ReadSignal};

/// 외부 `HH:MM` 시그널과 사용자 시각 조작 이벤트를 분리한 순수 `TimePickerControl` 부품.
#[component]
pub fn TimePickerControl(
    #[prop] value: ReadSignal<String>,
    #[prop(default = "시각 선택".to_string())] title: String,
    #[prop(default = false)] is_24h: bool,
    #[prop(default)] class: String,
    #[prop(default)] test_id: String,
    #[prop(default = Callback::noop())] on_change: Callback<String>,
) -> Element {
    let ctrl = TimePickerController::from_hm(&value.get_untracked(), is_24h);
    let ctrl_sync = ctrl.clone();
    let _ = Effect::new(move || {
        let next = value.get();
        ctrl_sync.sync_external_hm(&next);
    });

    let hour_text = ctrl.hour_text;
    let minute_text = ctrl.minute_text;
    let period_text = ctrl.period_text;
    let formatted_label = ctrl.formatted_label;
    let is_24_sig = ctrl.is_24h;
    let is_pm = ctrl.is_pm;
    let hm_value = ctrl.hm_value;

    let on_toggle_mode = Callback::new({
        let c = ctrl.clone();
        move |()| c.toggle_24h()
    });
    let on_h_inc = make_step_cb(ctrl.clone(), on_change, TimeStep::IncHour);
    let on_h_dec = make_step_cb(ctrl.clone(), on_change, TimeStep::DecHour);
    let on_m_inc = make_step_cb(ctrl.clone(), on_change, TimeStep::IncMin);
    let on_m_dec = make_step_cb(ctrl.clone(), on_change, TimeStep::DecMin);
    let on_am = make_step_cb(ctrl.clone(), on_change, TimeStep::SetAm);
    let on_pm = make_step_cb(ctrl.clone(), on_change, TimeStep::SetPm);
    let on_hm_input = make_hm_input_cb(ctrl, on_change);

    let _ = &period_text;
    krui! {
        <section class="krui-ui-picker-card {class}" data-testid={test_id} style="display: flex; flex-direction: column; width: 260px; gap: 8px; padding: 12px;">
            <div class="krui-ui-picker-head" style="display: flex; flex-direction: row; justify-content: space-between; align-items: center; gap: 8px;">
                <span class="krui-ui-picker-title">{title}</span>
                <button type="button" class="krui-ui-btn krui-ui-btn-tonal" style="min-width: 72px; min-height: 28px; padding: 4px 8px;" onclick={on_toggle_mode}>"24H/12H"</button>
            </div>
            <div class="krui-ui-time-readout" style="display: flex; flex-direction: row; align-items: center; gap: 8px;">
                <div class="krui-ui-time-box" style="display: flex; flex-direction: column; align-items: center; gap: 4px;">
                    <button type="button" class="krui-ui-btn krui-ui-btn-text krui-ui-picker-step" aria-label="시 증가" style="min-width: 40px; min-height: 26px; padding: 2px 6px;" onclick={on_h_inc}>"+시"</button>
                    <span class="krui-ui-time-digits" data-part="hour">{hour_text}</span>
                    <button type="button" class="krui-ui-btn krui-ui-btn-text krui-ui-picker-step" aria-label="시 감소" style="min-width: 40px; min-height: 26px; padding: 2px 6px;" onclick={on_h_dec}>"-시"</button>
                </div>
                <span class="krui-ui-time-digits">":"</span>
                <div class="krui-ui-time-box" style="display: flex; flex-direction: column; align-items: center; gap: 4px;">
                    <button type="button" class="krui-ui-btn krui-ui-btn-text krui-ui-picker-step" aria-label="분 증가" style="min-width: 40px; min-height: 26px; padding: 2px 6px;" onclick={on_m_inc}>"+분"</button>
                    <span class="krui-ui-time-digits" data-part="minute">{minute_text}</span>
                    <button type="button" class="krui-ui-btn krui-ui-btn-text krui-ui-picker-step" aria-label="분 감소" style="min-width: 40px; min-height: 26px; padding: 2px 6px;" onclick={on_m_dec}>"-분"</button>
                </div>
                <if test={!is_24_sig}>
                    <div class="krui-ui-check-labels" style="display: flex; flex-direction: column; gap: 4px;">
                        <button type="button" class="krui-ui-seg-item" data-selected={!is_pm} style="min-width: 42px; min-height: 26px; padding: 2px 6px;" onclick={on_am}>"AM"</button>
                        <button type="button" class="krui-ui-seg-item" data-selected={is_pm} style="min-width: 42px; min-height: 26px; padding: 2px 6px;" onclick={on_pm}>"PM"</button>
                    </div>
                </if>
            </div>
            <input value={hm_value} oninput={on_hm_input} placeholder="HH:MM" aria-label="시각 직접 입력" style="width: 100%; height: 32px; padding: 4px 8px;" />
            <span class="krui-ui-field-sub" data-part="time-summary">{formatted_label}</span>
        </section>
    }
}

#[derive(Clone, Copy)]
enum TimeStep {
    IncHour,
    DecHour,
    IncMin,
    DecMin,
    SetAm,
    SetPm,
}

fn make_step_cb(
    ctrl: TimePickerController,
    on_change: Callback<String>,
    step: TimeStep,
) -> Callback<()> {
    Callback::new(move |()| {
        let changed = match step {
            TimeStep::IncHour => {
                ctrl.inc_hour();
                true
            }
            TimeStep::DecHour => {
                ctrl.dec_hour();
                true
            }
            TimeStep::IncMin => {
                ctrl.inc_minute();
                true
            }
            TimeStep::DecMin => {
                ctrl.dec_minute();
                true
            }
            TimeStep::SetAm => ctrl.set_am(),
            TimeStep::SetPm => ctrl.set_pm(),
        };
        if changed {
            on_change.emit(ctrl.selected_hm());
        }
    })
}

fn make_hm_input_cb(ctrl: TimePickerController, on_change: Callback<String>) -> Callback<String> {
    Callback::new(move |raw: String| {
        if ctrl.apply_hm_input(&raw) {
            on_change.emit(ctrl.selected_hm());
        }
    })
}
