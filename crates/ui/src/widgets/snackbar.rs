//! 헤드리스 M3 스낵바 알림 상태 반응형 컨트롤러 (`SnackbarController`).

use krui::{component, krui, Callback, Effect, Element, ReadSignal};
use krui_signals::{batch, Signal};

/// 외부 메시지 시그널(`Option<String>`)과 액션/닫기 이벤트를 분리한 자족적 `SnackbarControl` 부품.
#[component]
pub fn SnackbarControl(
    #[prop] message: ReadSignal<Option<String>>,
    #[prop(default)] action_label: String,
    #[prop(default = "닫기".to_string())] dismiss_label: String,
    #[prop(default)] test_id: String,
    #[prop(default = Callback::noop())] on_action: Callback<()>,
    #[prop(default = Callback::noop())] on_dismiss: Callback<()>,
) -> Element {
    let init_msg = message.get_untracked();
    let ctrl = SnackbarController::new(
        init_msg.as_deref().unwrap_or(""),
        &action_label,
        init_msg.is_some(),
    );
    let ctrl_sync = ctrl.clone();
    let action_copy = action_label.clone();
    let _ = Effect::new(move || {
        let next = message.get();
        ctrl_sync.sync_external_message(next.as_deref(), &action_copy);
    });

    let open = ctrl.open;
    let body_msg = ctrl.message;
    let act_lbl = ctrl.action_label;
    let on_act = Callback::new(move |()| on_action.call());
    let on_dis = Callback::new(move |()| on_dismiss.call());

    krui! {
        <if test={open}>
            <div class="krui-ui-snackbar" data-testid={test_id} style="display: flex; flex-direction: row; align-items: center; justify-content: space-between; width: 320px; gap: 12px; padding: 10px 14px;">
                <span class="krui-ui-snackbar-msg" data-part="snackbar-msg">{body_msg}</span>
                <div class="krui-ui-snackbar-actions" style="display: flex; flex-direction: row; gap: 6px;">
                    <if test={act_lbl != ""}>
                        <button type="button" class="krui-ui-snackbar-btn" data-part="snackbar-action" style="min-width: 56px; min-height: 28px; padding: 4px 10px;" onclick={on_act}>{act_lbl}</button>
                    </if>
                    <if test={dismiss_label != ""}>
                        <button type="button" class="krui-ui-snackbar-dismiss" data-part="snackbar-dismiss" style="min-width: 52px; min-height: 28px; padding: 4px 8px;" onclick={on_dis}>{dismiss_label}</button>
                    </if>
                </div>
            </div>
        </if>
    }
}

/// M3 `Snackbar`의 표시·메시지 상태를 관리하는 내부 컨트롤러.
#[derive(Clone)]
pub(crate) struct SnackbarController {
    /// 스낵바 표시 여부.
    pub open: Signal<bool>,
    /// 본문 알림 메시지.
    pub message: Signal<String>,
    /// 우측 액션 버튼 레이블 (빈 문자열이면 숨김).
    pub action_label: Signal<String>,
}

impl Default for SnackbarController {
    fn default() -> Self {
        Self::new("", "", false)
    }
}

impl SnackbarController {
    /// 초기 메시지, 액션 레이블, 초기 열림 상태로 새 `SnackbarController`를 생성합니다.
    pub fn new(
        initial_message: impl Into<String>,
        initial_action: impl Into<String>,
        initially_open: bool,
    ) -> Self {
        Self {
            open: Signal::new(initially_open),
            message: Signal::new(initial_message.into()),
            action_label: Signal::new(initial_action.into()),
        }
    }

    /// 외부 메시지 변경을 콜백 재발생 없이 조용히 동기화합니다.
    pub fn sync_external_message(&self, msg: Option<&str>, action_label: &str) {
        let should_open = msg.is_some();
        let next_msg = msg.unwrap_or("").to_string();
        let next_action = action_label.to_string();
        let this = self.clone();
        batch(move || {
            this.message.set(next_msg);
            this.action_label.set(next_action);
            this.open.set(should_open);
        });
    }
}
