//! 헤드리스 달력 날짜 선택기 반응형 컨트롤러 (`DatePickerController`).

use krui::untracked;
use krui_patterns::KruiValue;
use krui_signals::{batch, Signal};

const MIN_CALENDAR_YEAR: i32 = 1900;
const MAX_CALENDAR_YEAR: i32 = 2200;
const MONTHS_PER_YEAR: i64 = 12;
const CALENDAR_GRID_CELLS: i32 = 42;
const DAYS_PER_WEEK: i64 = 7;
const DEFAULT_ISO_YMD: (i32, i32, i32) = (2026, 5, 15);
const WEEKDAY_NAMES_KO: [&str; 7] = ["일", "월", "화", "수", "목", "금", "토"];

/// 달력의 6×7(42칸) 격자에 바인딩되는 단일 날짜 셀 뷰 모델.
#[expect(
    clippy::struct_excessive_bools,
    reason = "Public KruiValue calendar cell DTO binds independent in_month, is_selected, and is_today flags in .krui templates"
)]
#[derive(KruiValue, Clone, Debug, PartialEq, Eq)]
pub struct CalendarDayCell {
    /// 42칸 격자 내 고정 인덱스 (`0..42`, `<for key={cell.index}>`용).
    pub index: i32,
    /// 해당 월의 일(1..=31).
    pub day: i32,
    /// 현재 표시 월 기준 오프셋 (`-1`=이전 달, `0`=이번 달, `1`=다음 달).
    pub month_offset: i32,
    /// 버튼에 표시할 1~2자리 날짜 문자열.
    pub label: String,
    /// 현재 표시 중인 월에 속하면 `true`.
    pub in_month: bool,
    /// 사용자가 선택한 날짜이면 `true`.
    pub is_selected: bool,
    /// 컨트롤러 생성 시 지정한 기준 오늘 날짜이면 `true`.
    pub is_today: bool,
}

/// 그레고리력 기준 윤년 여부를 반환합니다.
pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

/// 지정한 연·월의 일수를 반환합니다 (`month`는 `1..=12` 범위로 보정).
pub fn days_in_month(year: i32, month: i32) -> i32 {
    match month.clamp(1, 12) {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// 그레고리력 날짜의 요일을 일요일=0 .. 토요일=6 정수로 계산합니다 (사카모토 알고리즘).
pub fn weekday_sun0(year: i32, month: i32, day: i32) -> i32 {
    const TABLE: [i64; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let m = month.clamp(1, 12);
    let y = i64::from(year) - i64::from(m < 3);
    (y + y.div_euclid(4) - y.div_euclid(100)
        + y.div_euclid(400)
        + TABLE[(m - 1) as usize]
        + i64::from(day))
    .rem_euclid(DAYS_PER_WEEK) as i32
}

fn shift_year_month(year: i32, month: i32, delta: i32) -> (i32, i32) {
    let m = i64::from(month.clamp(1, MONTHS_PER_YEAR as i32));
    let zero_based = i64::from(year) * MONTHS_PER_YEAR + (m - 1) + i64::from(delta);
    let min_zero = i64::from(MIN_CALENDAR_YEAR) * MONTHS_PER_YEAR;
    let max_zero = i64::from(MAX_CALENDAR_YEAR) * MONTHS_PER_YEAR + (MONTHS_PER_YEAR - 1);
    let clamped = zero_based.clamp(min_zero, max_zero);
    let ny = clamped.div_euclid(MONTHS_PER_YEAR) as i32;
    let nm = (clamped.rem_euclid(MONTHS_PER_YEAR) + 1) as i32;
    (ny, nm)
}

fn parse_iso_ymd(raw: &str) -> Option<(i32, i32, i32)> {
    let mut parts = raw.trim().split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: i32 = parts.next()?.parse().ok()?;
    let d: i32 = parts.next()?.parse().ok()?;
    if parts.next().is_some()
        || !(MIN_CALENDAR_YEAR..=MAX_CALENDAR_YEAR).contains(&y)
        || !(1..=12).contains(&m)
    {
        return None;
    }
    let max_d = days_in_month(y, m);
    if !(1..=max_d).contains(&d) {
        return None;
    }
    Some((y, m, d))
}

/// M3 `DatePicker`의 달력 격자·윤년·월 이동·ISO 직접 입력 상태를 관리하는 내부 컨트롤러.
#[derive(Clone)]
pub(crate) struct DatePickerController {
    /// 현재 달력 뷰의 연도.
    pub view_year: Signal<i32>,
    /// 현재 달력 뷰의 월 (`1..=12`).
    pub view_month: Signal<i32>,
    /// 선택된 연도.
    pub selected_year: Signal<i32>,
    /// 선택된 월 (`1..=12`).
    pub selected_month: Signal<i32>,
    /// 선택된 일 (`1..=31`).
    pub selected_day: Signal<i32>,
    /// 초기 기준 오늘 연도.
    pub today_year: i32,
    /// 초기 기준 오늘 월.
    pub today_month: i32,
    /// 초기 기준 오늘 일.
    pub today_day: i32,
    /// `YYYY-MM-DD` 입력칸 바인딩 값.
    pub iso_input: Signal<String>,
    /// 상단 월 표시 문자열 (예: `"2026년 5월"`).
    pub month_label: Signal<String>,
    /// 하단 선택 요약 문자열 (예: `"선택됨: 2026-05-15 (금)"`).
    pub selected_label: Signal<String>,
    /// 헤더 강조 날짜 문자열 (예: `"5월 15일 (금)"`).
    pub headline: Signal<String>,
    /// 42칸 달력 셀 목록.
    pub cells: Signal<Vec<CalendarDayCell>>,
}

impl DatePickerController {
    /// `YYYY-MM-DD` 문자열로 초기화된 내부 컨트롤러를 생성합니다.
    pub fn from_iso(raw: &str) -> Self {
        let (y, m, d) = parse_iso_ymd(raw).unwrap_or(DEFAULT_ISO_YMD);
        Self::new(y, m, d)
    }

    /// 현재 선택된 날짜를 `YYYY-MM-DD` 문자열로 반환합니다.
    pub fn selected_iso(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}",
            self.selected_year.get_untracked(),
            self.selected_month.get_untracked(),
            self.selected_day.get_untracked()
        )
    }

    /// 외부 바인딩 `YYYY-MM-DD` 변경을 콜백 재발생 없이 조용히 동기화합니다.
    pub fn sync_external_iso(&self, raw: &str) {
        let Some((y, m, d)) = parse_iso_ymd(raw) else {
            return;
        };
        let already_matches = untracked(|| {
            self.selected_year.get_untracked() == y
                && self.selected_month.get_untracked() == m
                && self.selected_day.get_untracked() == d
        });
        if !already_matches {
            self.commit_selection(y, m, d);
        }
    }

    /// 42칸 격자 셀을 선택하고 유효한 경우 새 `YYYY-MM-DD` 문자열을 반환합니다.
    pub fn select_cell_iso(&self, index: i32) -> Option<String> {
        let ok = self.select_cell(index);
        ok.then(|| self.selected_iso())
    }

    /// 초기 날짜 `(year, month, day)`로 새 `DatePickerController`를 생성합니다.
    pub fn new(year: i32, month: i32, day: i32) -> Self {
        let year = year.clamp(MIN_CALENDAR_YEAR, MAX_CALENDAR_YEAR);
        let m = month.clamp(1, 12);
        let d = day.clamp(1, days_in_month(year, m));
        let ctrl = Self {
            view_year: Signal::new(year),
            view_month: Signal::new(m),
            selected_year: Signal::new(year),
            selected_month: Signal::new(m),
            selected_day: Signal::new(d),
            today_year: year,
            today_month: m,
            today_day: d,
            iso_input: Signal::new(format!("{year:04}-{m:02}-{d:02}")),
            month_label: Signal::new(String::new()),
            selected_label: Signal::new(String::new()),
            headline: Signal::new(String::new()),
            cells: Signal::new(Vec::new()),
        };
        ctrl.rebuild_grid();
        ctrl
    }

    /// 이전 달로 이동합니다.
    pub fn prev_month(&self) {
        self.step_month(-1);
    }

    /// 다음 달로 이동합니다.
    pub fn next_month(&self) {
        self.step_month(1);
    }

    fn step_month(&self, delta: i32) {
        let (ny, nm) = untracked(|| {
            shift_year_month(
                self.view_year.get_untracked(),
                self.view_month.get_untracked(),
                delta,
            )
        });
        let this = self.clone();
        batch(move || {
            this.view_year.set(ny);
            this.view_month.set(nm);
            this.rebuild_grid();
        });
    }

    /// 42칸 격자 인덱스 `index`에 해당하는 날짜 셀을 선택합니다.
    pub fn select_cell(&self, index: i32) -> bool {
        let grid = self.cells.get_untracked();
        let Ok(idx) = usize::try_from(index) else {
            return false;
        };
        let Some(cell) = grid.get(idx).cloned() else {
            return false;
        };
        let (ty, tm) = shift_year_month(
            self.view_year.get_untracked(),
            self.view_month.get_untracked(),
            cell.month_offset,
        );
        self.commit_selection(ty, tm, cell.day);
        true
    }

    /// ISO `YYYY-MM-DD` 입력을 파싱·검증해 달력을 동기화하고 유효하면 `true`를 반환합니다.
    pub fn apply_iso_input(&self, raw: &str) -> bool {
        self.iso_input.set(raw.to_string());
        let Some((y, m, d)) = parse_iso_ymd(raw) else {
            return false;
        };
        let this = self.clone();
        batch(move || {
            this.view_year.set(y);
            this.view_month.set(m);
            this.selected_year.set(y);
            this.selected_month.set(m);
            this.selected_day.set(d);
            this.rebuild_grid();
        });
        true
    }

    fn commit_selection(&self, year: i32, month: i32, day: i32) {
        let clamped_day = day.clamp(1, days_in_month(year, month));
        let this = self.clone();
        batch(move || {
            this.view_year.set(year);
            this.view_month.set(month);
            this.selected_year.set(year);
            this.selected_month.set(month);
            this.selected_day.set(clamped_day);
            this.iso_input
                .set(format!("{year:04}-{month:02}-{clamped_day:02}"));
            this.rebuild_grid();
        });
    }

    fn rebuild_grid(&self) {
        let (vy, vm, sy, sm, sd) = untracked(|| {
            (
                self.view_year.get_untracked(),
                self.view_month.get_untracked(),
                self.selected_year.get_untracked(),
                self.selected_month.get_untracked(),
                self.selected_day.get_untracked(),
            )
        });

        let (py, pm) = shift_year_month(vy, vm, -1);
        let (ny, nm) = shift_year_month(vy, vm, 1);
        let prev_days = days_in_month(py, pm);
        let cur_days = days_in_month(vy, vm);
        let start_wd = weekday_sun0(vy, vm, 1);

        let mut grid = Vec::with_capacity(CALENDAR_GRID_CELLS as usize);
        for idx in 0..CALENDAR_GRID_CELLS {
            let rel = idx - start_wd;
            let (cy, cm, cd, offset, in_month) = if rel < 0 {
                (py, pm, prev_days + rel + 1, -1, false)
            } else if rel < cur_days {
                (vy, vm, rel + 1, 0, true)
            } else {
                (ny, nm, rel - cur_days + 1, 1, false)
            };
            grid.push(CalendarDayCell {
                index: idx,
                day: cd,
                month_offset: offset,
                label: cd.to_string(),
                in_month,
                is_selected: cy == sy && cm == sm && cd == sd,
                is_today: cy == self.today_year && cm == self.today_month && cd == self.today_day,
            });
        }
        let wd_name = WEEKDAY_NAMES_KO[weekday_sun0(sy, sm, sd) as usize];
        let this = self.clone();
        batch(move || {
            this.month_label.set(format!("{vy}년 {vm}월"));
            this.selected_label
                .set(format!("선택됨: {sy:04}-{sm:02}-{sd:02} ({wd_name})"));
            this.headline.set(format!("{sm}월 {sd}일 ({wd_name})"));
            this.cells.set(grid);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_picker_handles_extreme_years_without_overflow_and_batches_month_step() {
        let w_max = weekday_sun0(i32::MAX, 12, 31);
        let w_min = weekday_sun0(i32::MIN, 1, 1);
        assert!((0..7).contains(&w_max));
        assert!((0..7).contains(&w_min));

        let hi = DatePickerController::new(i32::MAX, 12, 31);
        assert_eq!(hi.selected_year.get_untracked(), MAX_CALENDAR_YEAR);
        hi.next_month();
        assert_eq!(hi.view_year.get_untracked(), MAX_CALENDAR_YEAR);
        assert_eq!(hi.view_month.get_untracked(), 12);

        let lo = DatePickerController::new(i32::MIN, 1, 1);
        assert_eq!(lo.selected_year.get_untracked(), MIN_CALENDAR_YEAR);
        lo.prev_month();
        assert_eq!(lo.view_year.get_untracked(), MIN_CALENDAR_YEAR);
        assert_eq!(lo.view_month.get_untracked(), 1);
    }
}
