//! Slim `#[state_holder]` for `SnackbarControl` notifications and rich `Tooltip` state.

use crate::services::ShowcaseShellService;
use krui::{state_holder, AsyncWatch, Effect, Signal};
use std::sync::Arc;

#[state_holder]
pub struct CommunicationAlertsState {
    pub rich_tooltip_open: Signal<bool>,
    pub snackbar_message: Signal<Option<String>>,
    pub action_count: Signal<i32>,
    service: Arc<dyn ShowcaseShellService>,
}

impl CommunicationAlertsState {
    /// Creates [`CommunicationAlertsState`] subscribed to shell snackbar notices.
    pub fn new(service: Arc<dyn ShowcaseShellService>) -> Self {
        let initial = service.snackbar_notice();
        let snackbar_notice =
            AsyncWatch::from_stream(initial.clone(), service.subscribe_snackbar());
        let snackbar_message = Signal::new(initial.message);

        Effect::new(move || {
            snackbar_message.set(snackbar_notice.get().message);
        });

        Self {
            rich_tooltip_open: Signal::new(false),
            snackbar_message,
            action_count: Signal::new(0),
            service,
        }
    }

    /// Displays the interactive snackbar notification.
    pub fn reopen_snackbar(&self) {
        let msg = "변경 사항이 테마 토큰에 저장되었습니다.".to_string();
        self.snackbar_message.set(Some(msg.clone()));
        self.service.show_snackbar(msg, "확인".to_string());
    }

    /// Handles the primary action inside [`SnackbarControl`].
    pub fn on_snackbar_action(&self) {
        self.action_count.update(|n| *n += 1);
        self.snackbar_message.set(None);
        self.service.dismiss_snackbar();
        let count = self.action_count.get_untracked();
        self.service
            .publish_status(format!("스낵바 액션 확인 ({count}회)"));
    }

    /// Handles snackbar dismiss inside [`SnackbarControl`].
    pub fn on_snackbar_dismiss(&self) {
        self.snackbar_message.set(None);
        self.service.dismiss_snackbar();
    }

    /// Toggles rich tooltip visibility.
    pub fn toggle_rich_tooltip(&self) {
        self.rich_tooltip_open.update(|v| *v = !*v);
    }
}
