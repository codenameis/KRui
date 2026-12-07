//! 헤드리스 M3 캐러셀 수평 슬라이드 반응형 컨트롤러 (`CarouselController`).

use krui::{component, krui, Callback, Effect, Element, ReadSignal};
use krui_patterns::KruiValue;
use krui_signals::{batch, Signal};

#[derive(KruiValue, Clone, Debug, PartialEq, Eq)]
struct CarouselSlideItem {
    pub index: i32,
    pub label: String,
}

/// 외부 인덱스 시그널과 사용자 슬라이드 전환 이벤트를 분리한 자족적 `CarouselControl` 부품.
#[expect(
    clippy::too_many_arguments,
    reason = "Declarative #[prop] UserControl mirrors Carousel kit attributes and optional DOM IDs"
)]
#[component]
pub fn CarouselControl(
    #[prop] active_index: ReadSignal<i32>,
    #[prop] item_count: i32,
    #[prop(default = 220.0)] step_px: f32,
    #[prop(default)] title: String,
    #[prop(default = "이전".to_string())] prev_label: String,
    #[prop(default = "다음".to_string())] next_label: String,
    #[prop(default)] drag_offset_px: Option<ReadSignal<Option<f32>>>,
    #[prop(default)] test_id: String,
    #[prop(default = Callback::noop())] on_index_change: Callback<i32>,
) -> Element {
    let count = item_count.max(1);
    let ctrl = CarouselController::new(count, step_px);
    ctrl.sync_external_index(active_index.get_untracked());
    let ctrl_sync = ctrl.clone();
    let _ = Effect::new(move || {
        ctrl_sync.sync_external_index(active_index.get());
    });

    let display_offset = Signal::new(ctrl.offset_px.get_untracked());
    let ctrl_off = ctrl.offset_px;
    let _ = Effect::new(move || {
        let ctrl_val = ctrl_off.get();
        let next = drag_offset_px.and_then(|s| s.get()).unwrap_or(ctrl_val);
        display_offset.set(next);
    });
    let offset_px = display_offset;
    let indicator = ctrl.indicator_label;
    let slides: Vec<CarouselSlideItem> = (0..count)
        .map(|i| CarouselSlideItem {
            index: i,
            label: format!("Slide {}", i + 1),
        })
        .collect();
    let on_prev = Callback::new({
        let c = ctrl.clone();
        move |()| on_index_change.emit(c.prev())
    });
    let on_next = Callback::new(move |()| on_index_change.emit(ctrl.next()));

    krui! {
        <section class="krui-ui-carousel" data-testid={test_id} style="display: flex; flex-direction: column; width: 320px; gap: 8px;">
            <div class="krui-ui-carousel-bar" style="display: flex; flex-direction: row; align-items: center; justify-content: space-between; gap: 8px;">
                <span class="krui-ui-carousel-title">{title} {indicator}</span>
                <div class="krui-ui-carousel-nav" style="display: flex; flex-direction: row; gap: 6px;">
                    <button type="button" class="krui-ui-btn krui-ui-btn-outlined" data-part="carousel-prev" style="min-width: 52px; min-height: 28px; padding: 4px 10px;" onclick={on_prev}>{prev_label}</button>
                    <button type="button" class="krui-ui-btn krui-ui-btn-outlined" data-part="carousel-next" style="min-width: 52px; min-height: 28px; padding: 4px 10px;" onclick={on_next}>{next_label}</button>
                </div>
            </div>
            <div class="krui-ui-carousel-viewport" style="display: flex; flex-direction: row; width: 100%; overflow: hidden;">
                <div class="krui-ui-carousel-track" style="display: flex; flex-direction: row; gap: 10px; transform: translateX({offset_px}px);">
                    <for each={slide in slides} key={slide.index}>
                        <div class="krui-ui-carousel-item" style="width: 210px; height: 56px; padding: 10px; flex-shrink: 0;">
                            <span>{slide.label}</span>
                        </div>
                    </for>
                </div>
            </div>
        </section>
    }
}

/// M3 `Carousel`의 0-relayout `translateX` 오프셋과 페이지 인덱스를 관리하는 내부 컨트롤러.
#[derive(Clone)]
pub(crate) struct CarouselController {
    /// 현재 활성 슬라이드 인덱스 (`0..item_count`).
    pub active_index: Signal<i32>,
    /// 전체 슬라이드 개수 (최소 1).
    pub item_count: Signal<i32>,
    /// 카드 1칸 이동 폭 (논리 px).
    pub step_px: Signal<f32>,
    /// Fast-Path `transform: translateX({offset_px}px)` 바인딩 값 (`-active_index * step_px`).
    pub offset_px: Signal<f32>,
    /// 현재 페이지 표시 문자열 (예: `"(1 / 4)"`).
    pub indicator_label: Signal<String>,
}

impl CarouselController {
    /// 전체 항목 수 `item_count`와 슬라이드 이동 폭 `step_px`로 새 `CarouselController`를 생성합니다.
    pub fn new(item_count: i32, step_px: f32) -> Self {
        let count = item_count.max(1);
        let step = step_px.max(1.0);
        Self {
            active_index: Signal::new(0),
            item_count: Signal::new(count),
            step_px: Signal::new(step),
            offset_px: Signal::new(0.0),
            indicator_label: Signal::new(format!("(1 / {count})")),
        }
    }

    /// 이전 슬라이드로 이동하고 새 인덱스를 반환합니다 (첫 페이지에서 마지막으로 순환).
    pub fn prev(&self) -> i32 {
        let count = self.item_count.get_untracked().max(1);
        let next = (self.active_index.get_untracked() - 1).rem_euclid(count);
        self.select(next);
        next
    }

    /// 다음 슬라이드로 이동하고 새 인덱스를 반환합니다 (마지막 페이지에서 처음으로 순환).
    pub fn next(&self) -> i32 {
        let count = self.item_count.get_untracked().max(1);
        let next = (self.active_index.get_untracked() + 1).rem_euclid(count);
        self.select(next);
        next
    }

    /// 외부 인덱스 변경을 콜백 재발생 없이 조용히 동기화합니다.
    pub fn sync_external_index(&self, index: i32) {
        let count = self.item_count.get_untracked().max(1);
        let clamped = index.clamp(0, count - 1);
        if clamped != self.active_index.get_untracked() {
            self.select(clamped);
        }
    }

    /// 지정한 인덱스 `index`로 슬라이드를 이동합니다 (Taffy relayout 0회).
    pub fn select(&self, index: i32) {
        let count = self.item_count.get_untracked().max(1);
        let clamped = index.clamp(0, count - 1);
        let offset = -(clamped as f32) * self.step_px.get_untracked();
        let this = self.clone();
        batch(move || {
            this.active_index.set(clamped);
            this.offset_px.set(offset);
            this.indicator_label
                .set(format!("({} / {count})", clamped + 1));
        });
    }
}
