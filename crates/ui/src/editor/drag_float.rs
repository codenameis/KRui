//! 드래그 스크러빙·정밀(`Shift`)·스냅(`Ctrl`) 및 텍스트 입력 파싱을 지원하는 실수 컨트롤러.

use krui_signals::{batch, Signal};
use krui_ui_types::Mods;
use std::cell::Cell;
use std::rc::Rc;

const MAX_DECIMALS: usize = 6;
const MIN_STEP: f32 = 0.0001;
const DEFAULT_STEP: f32 = 1.0;
const SHIFT_PRECISION_SCALE: f32 = 0.1;
const CTRL_SNAP_MULTIPLIER: f32 = 10.0;
const MIN_CTRL_SNAP_UNIT: f32 = 0.1;

/// 드래그 스크러빙·정밀(`Shift`)·스냅(`Ctrl`) 및 텍스트 입력 파싱을 지원하는 실수 컨트롤러.
#[derive(Clone)]
pub struct DragFloatController {
    /// 현재 수치.
    pub value: Signal<f32>,
    /// UI 표시용 서식 문자열.
    pub formatted: Signal<String>,
    /// 현재 드래그 중인지 여부.
    pub dragging: Signal<bool>,
    min: f32,
    max: f32,
    step: f32,
    decimals: usize,
    drag_start: Rc<Cell<(f32, f32)>>,
}

impl DragFloatController {
    /// 초기값과 최소/최대/기본 스텝·소수점 자릿수로 생성합니다.
    pub fn new(initial: f32, min: f32, max: f32, step: f32, decimals: usize) -> Self {
        let (lo, hi) = match (min.is_finite(), max.is_finite()) {
            (true, true) => (min.min(max), min.max(max)),
            (true, false) => (min, min),
            (false, true) => (max, max),
            (false, false) => (0.0, 0.0),
        };
        let v = if initial.is_finite() {
            initial.clamp(lo, hi)
        } else {
            lo
        };
        let safe_step = if step.is_finite() {
            step.abs().max(MIN_STEP)
        } else {
            DEFAULT_STEP
        };
        let dec = decimals.min(MAX_DECIMALS);
        Self {
            value: Signal::new(v),
            formatted: Signal::new(format!("{v:.dec$}")),
            dragging: Signal::new(false),
            min: lo,
            max: hi,
            step: safe_step,
            decimals: dec,
            drag_start: Rc::new(Cell::new((0.0, v))),
        }
    }

    /// 값을 범위 내로 클램프하여 설정합니다.
    pub fn set_value(&self, next: f32) {
        if !next.is_finite() {
            return;
        }
        let clamped = next.clamp(self.min, self.max);
        let dec = self.decimals;
        let val_sig = self.value;
        let fmt_sig = self.formatted;
        batch(move || {
            val_sig.set(clamped);
            fmt_sig.set(format!("{clamped:.dec$}"));
        });
    }

    /// 마우스 스크러빙 드래그를 시작합니다.
    pub fn begin_scrub(&self, pointer_x: f32) {
        if !pointer_x.is_finite() {
            return;
        }
        let start_val = self.value.get_untracked();
        if !start_val.is_finite() {
            return;
        }
        self.drag_start.set((pointer_x, start_val));
        self.dragging.set(true);
    }

    /// `Shift`(0.1x 정밀)·`Ctrl`(스텝 스냅)을 반영해 드래그 값을 갱신합니다.
    pub fn scrub_to(&self, pointer_x: f32, mods: Mods) {
        if !pointer_x.is_finite() || !self.dragging.get_untracked() {
            return;
        }
        let (start_x, start_val) = self.drag_start.get();
        let sens = if mods.shift {
            SHIFT_PRECISION_SCALE
        } else {
            1.0
        };
        let mut raw = start_val + (pointer_x - start_x) * self.step * sens;
        if !raw.is_finite() {
            return;
        }
        if mods.ctrl {
            let snap_unit = (self.step * CTRL_SNAP_MULTIPLIER).max(MIN_CTRL_SNAP_UNIT);
            raw = (raw / snap_unit).round() * snap_unit;
        }
        self.set_value(raw);
    }

    /// 스크러빙 드래그를 종료합니다.
    pub fn end_scrub(&self) {
        self.dragging.set(false);
    }

    /// 직접 입력된 문자열을 파싱해 반영합니다. 잘못된 입력이면 무시하고 `false`를 반환합니다.
    pub fn parse_input(&self, text: &str) -> bool {
        let Ok(parsed) = text.trim().parse::<f32>() else {
            return false;
        };
        if !parsed.is_finite() {
            return false;
        }
        self.set_value(parsed);
        true
    }
}
