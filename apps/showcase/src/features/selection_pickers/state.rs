//! Slim `#[state_holder]` wrapping `DatePickerControl` & `TimePickerControl` UserControls.

use crate::services::ShowcaseShellService;
use krui::{state_holder, Signal};
use std::sync::Arc;

#[state_holder]
pub struct SelectionPickersState {
    pub date_iso: Signal<String>,
    pub time_hm: Signal<String>,
    pub picker_summary: Signal<String>,
    service: Arc<dyn ShowcaseShellService>,
}

impl SelectionPickersState {
    /// Creates [`SelectionPickersState`] wired to [`ShowcaseShellService`].
    pub fn new(service: Arc<dyn ShowcaseShellService>) -> Self {
        Self {
            date_iso: Signal::new("2026-05-15".to_string()),
            time_hm: Signal::new("14:30".to_string()),
            picker_summary: Signal::new("선택 대기: 2026-05-15".to_string()),
            service,
        }
    }

    /// Updates draft ISO date string emitted by [`DatePickerControl::on_change`].
    pub fn on_date_changed(&self, iso: String) {
        self.date_iso.set(iso.clone());
        self.picker_summary.set(format!("선택 대기: {iso}"));
    }

    /// Confirms selected date emitted by [`DatePickerControl::on_confirm`].
    pub fn on_date_confirmed(&self, iso: String) {
        self.date_iso.set(iso.clone());
        self.picker_summary.set(format!("적용 완료: {iso}"));
        self.service.publish_status(format!("날짜 확정: {iso}"));
    }

    /// Cancels date selection changes.
    pub fn cancel_date_picker(&self) {
        self.picker_summary
            .set("날짜 변경이 취소되었습니다.".to_string());
    }

    /// Updates time string emitted by [`TimePickerControl::on_change`].
    pub fn on_time_changed(&self, hm: String) {
        self.time_hm.set(hm);
    }

    /// Applies morning `09:00` time preset.
    pub fn preset_time_morning(&self) {
        self.time_hm.set("09:00".to_string());
    }

    /// Applies afternoon `14:30` time preset.
    pub fn preset_time_afternoon(&self) {
        self.time_hm.set("14:30".to_string());
    }

    /// Applies evening `18:45` time preset.
    pub fn preset_time_evening(&self) {
        self.time_hm.set("18:45".to_string());
    }
}
