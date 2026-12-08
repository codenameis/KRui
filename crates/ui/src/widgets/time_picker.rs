//! 헤드리스 M3 시각 선택기 반응형 컨트롤러 (`TimePickerController`).

use krui_signals::{batch, Signal};

const HOURS_PER_DAY: i32 = 24;
const HOURS_PER_HALF_DAY: i32 = 12;
const MINUTES_PER_HOUR: i32 = 60;
const DEFAULT_TIME_HM: (i32, i32) = (9, 30);

fn parse_hm(raw: &str) -> Option<(i32, i32)> {
    let mut parts = raw.trim().split(':');
    let h: i32 = parts.next()?.parse().ok()?;
    let m: i32 = parts.next()?.parse().ok()?;
    if parts.next().is_some()
        || !(0..HOURS_PER_DAY).contains(&h)
        || !(0..MINUTES_PER_HOUR).contains(&m)
    {
        return None;
    }
    Some((h, m))
}

/// M3 `TimePicker`의 시·분·12h/24h 모드·직접 `HH:MM` 입력을 관리하는 내부 컨트롤러.
#[derive(Clone)]
pub(crate) struct TimePickerController {
    /// 현재 시 (`0..=23`).
    pub hour24: Signal<i32>,
    /// 현재 분 (`0..=59`).
    pub minute: Signal<i32>,
    /// `true`이면 24시간제, `false`이면 12시간제(AM/PM).
    pub is_24h: Signal<bool>,
    /// 오후(12..=23시) 여부.
    pub is_pm: Signal<bool>,
    /// 다이얼/스핀 박스에 표시되는 2자리 시 문자열.
    pub hour_text: Signal<String>,
    /// 다이얼/스핀 박스에 표시되는 2자리 분 문자열.
    pub minute_text: Signal<String>,
    /// `"AM"` 또는 `"PM"` 문자열.
    pub period_text: Signal<String>,
    /// `HH:MM` 직접 입력칸 바인딩 문자열 (24시간 기준).
    pub hm_value: Signal<String>,
    /// 현재 시각의 한국어 요약 레이블.
    pub formatted_label: Signal<String>,
}

impl TimePickerController {
    /// `HH:MM` 문자열과 24시간제 여부로 내부 컨트롤러를 생성합니다.
    pub fn from_hm(raw: &str, is_24h: bool) -> Self {
        let (h, m) = parse_hm(raw).unwrap_or(DEFAULT_TIME_HM);
        Self::new(h, m, is_24h)
    }

    /// 현재 선택된 시각을 `HH:MM` 문자열로 반환합니다.
    pub fn selected_hm(&self) -> String {
        format!(
            "{:02}:{:02}",
            self.hour24.get_untracked(),
            self.minute.get_untracked()
        )
    }

    /// 외부 바인딩 `HH:MM` 변경을 콜백 재발생 없이 조용히 동기화합니다.
    pub fn sync_external_hm(&self, raw: &str) {
        let Some((h, m)) = parse_hm(raw) else {
            return;
        };
        if self.hour24.get_untracked() != h || self.minute.get_untracked() != m {
            self.set_time(h, m, true);
        }
    }

    /// 초기 시(`0..=23`), 분(`0..=59`), 24시간제 여부로 새 `TimePickerController`를 생성합니다.
    pub fn new(hour24: i32, minute: i32, is_24h: bool) -> Self {
        let h = hour24.rem_euclid(HOURS_PER_DAY);
        let m = minute.rem_euclid(MINUTES_PER_HOUR);
        let ctrl = Self {
            hour24: Signal::new(h),
            minute: Signal::new(m),
            is_24h: Signal::new(is_24h),
            is_pm: Signal::new(h >= HOURS_PER_HALF_DAY),
            hour_text: Signal::new(String::new()),
            minute_text: Signal::new(String::new()),
            period_text: Signal::new(String::new()),
            hm_value: Signal::new(format!("{h:02}:{m:02}")),
            formatted_label: Signal::new(String::new()),
        };
        ctrl.sync_formatted();
        ctrl
    }

    /// 시간을 1시간 증가시킵니다 (`23` → `0`).
    pub fn inc_hour(&self) {
        self.step_hour(1);
    }

    /// 시간을 1시간 감소시킵니다 (`0` → `23`).
    pub fn dec_hour(&self) {
        self.step_hour(-1);
    }

    fn step_hour(&self, delta: i32) {
        let next = (i64::from(self.hour24.get_untracked()) + i64::from(delta))
            .rem_euclid(i64::from(HOURS_PER_DAY)) as i32;
        self.set_time(next, self.minute.get_untracked(), true);
    }

    /// 분을 1분 증가시킵니다 (`59` → `0`).
    pub fn inc_minute(&self) {
        self.step_minute(1);
    }

    /// 분을 1분 감소시킵니다 (`0` → `59`).
    pub fn dec_minute(&self) {
        self.step_minute(-1);
    }

    /// 분을 `delta`만큼 증감합니다 (`0..60` 순환).
    pub fn step_minute(&self, delta: i32) {
        let next = (i64::from(self.minute.get_untracked()) + i64::from(delta))
            .rem_euclid(i64::from(MINUTES_PER_HOUR)) as i32;
        self.set_time(self.hour24.get_untracked(), next, true);
    }

    /// 오전(AM, `0..=11`)으로 전환하고 시각이 바뀌었는지 반환합니다.
    pub fn set_am(&self) -> bool {
        let h = self.hour24.get_untracked();
        if h >= HOURS_PER_HALF_DAY {
            self.set_time(h - HOURS_PER_HALF_DAY, self.minute.get_untracked(), true);
            true
        } else {
            false
        }
    }

    /// 오후(PM, `12..=23`)로 전환하고 시각이 바뀌었는지 반환합니다.
    pub fn set_pm(&self) -> bool {
        let h = self.hour24.get_untracked();
        if h < HOURS_PER_HALF_DAY {
            self.set_time(h + HOURS_PER_HALF_DAY, self.minute.get_untracked(), true);
            true
        } else {
            false
        }
    }

    /// 12시간제와 24시간제 표시 모드를 토글합니다.
    pub fn toggle_24h(&self) {
        self.is_24h.update(|flag| *flag = !*flag);
        self.sync_formatted();
    }

    /// `HH:MM` 입력을 파싱·검증해 시각을 동기화하고 유효하면 `true`를 반환합니다.
    pub fn apply_hm_input(&self, raw: &str) -> bool {
        self.hm_value.set(raw.to_string());
        let Some((h, m)) = parse_hm(raw) else {
            return false;
        };
        self.set_time(h, m, false);
        true
    }

    fn set_time(&self, h: i32, m: i32, sync_hm_input: bool) {
        let this = self.clone();
        batch(move || {
            this.hour24.set(h);
            this.minute.set(m);
            if sync_hm_input {
                this.hm_value.set(format!("{h:02}:{m:02}"));
            }
            this.write_formatted_signals();
        });
    }

    fn sync_formatted(&self) {
        let this = self.clone();
        batch(move || {
            this.write_formatted_signals();
        });
    }

    fn write_formatted_signals(&self) {
        let h24 = self.hour24.get_untracked();
        let m = self.minute.get_untracked();
        let is_24 = self.is_24h.get_untracked();
        let pm = h24 >= HOURS_PER_HALF_DAY;
        let display_h = if is_24 {
            h24
        } else {
            match h24 % HOURS_PER_HALF_DAY {
                0 => HOURS_PER_HALF_DAY,
                v => v,
            }
        };
        let period = if pm { "PM" } else { "AM" };
        let label = if is_24 {
            format!("{h24:02}:{m:02} (24H)")
        } else {
            let ko_period = if pm { "오후" } else { "오전" };
            format!("{ko_period} {display_h:02}:{m:02}")
        };
        self.is_pm.set(pm);
        self.hour_text.set(format!("{display_h:02}"));
        self.minute_text.set(format!("{m:02}"));
        self.period_text.set(period.to_string());
        self.formatted_label.set(label);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_picker_wraps_hours_minutes_and_reports_period_changes() {
        let tp = TimePickerController::new(23, 59, false);
        tp.inc_hour();
        assert_eq!(tp.selected_hm(), "00:59");
        assert!(!tp.set_am());
        assert!(tp.set_pm());
        assert_eq!(tp.selected_hm(), "12:59");
        assert!(!tp.set_pm());

        tp.inc_minute();
        assert_eq!(tp.selected_hm(), "12:00");
        tp.dec_minute();
        assert_eq!(tp.selected_hm(), "12:59");
        tp.dec_hour();
        assert_eq!(tp.selected_hm(), "11:59");
        tp.step_minute(i32::MAX);
        assert!((0..MINUTES_PER_HOUR).contains(&tp.minute.get_untracked()));
    }
}
