//! 드래그 스크러빙·정밀(`Shift`)·스냅(`Ctrl`) 및 텍스트 입력 파싱을 지원하는 실수 컨트롤러.

use krui_signals::{batch, Signal};
use krui_ui_types::Mods;
use std::cell::Cell;
use std::rc::Rc;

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
        let lo = min.min(max);
        let hi = max.max(lo);
        let v = initial.clamp(lo, hi);
        let dec = decimals.min(6);
        Self {
            value: Signal::new(v),
            formatted: Signal::new(format!("{v:.dec$}")),
            dragging: Signal::new(false),
            min: lo,
            max: hi,
            step: step.abs().max(0.0001),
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
        self.drag_start.set((pointer_x, self.value.get_untracked()));
        self.dragging.set(true);
    }

    /// `Shift`(0.1x 정밀)·`Ctrl`(스텝 스냅)을 반영해 드래그 값을 갱신합니다.
    pub fn scrub_to(&self, pointer_x: f32, mods: Mods) {
        if !self.dragging.get_untracked() {
            return;
        }
        let (start_x, start_val) = self.drag_start.get();
        let sens = if mods.shift { 0.1 } else { 1.0 };
        let mut raw = start_val + (pointer_x - start_x) * self.step * sens;
        if mods.ctrl {
            let snap_unit = (self.step * 10.0).max(0.1);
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
