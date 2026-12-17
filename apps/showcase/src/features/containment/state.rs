//! Slim `#[state_holder]` for `Containment` (Cards, CarouselControl, Lists, MICL Disclosure/Dialog).

use crate::services::{
    build_containment_list_items, ActiveOverlay, ContainmentListRow, DemoActionKind,
    ShowcaseCardKind, ShowcaseShellService,
};
use krui::{state_holder, ReadSignal, Signal};
use std::sync::Arc;

#[state_holder]
pub struct ContainmentState {
    pub selected_card: Signal<ShowcaseCardKind>,
    pub list_items: Signal<Vec<ContainmentListRow>>,
    pub carousel_index: Signal<i32>,
    pub carousel_drag_px: Signal<Option<f32>>,
    pub micl_dialog_open: Signal<bool>,
    pub micl_card_checked: Signal<bool>,
    service: Arc<dyn ShowcaseShellService>,
}

impl ContainmentState {
    /// Creates [`ContainmentState`] wired to [`ShowcaseShellService`].
    pub fn new(service: Arc<dyn ShowcaseShellService>) -> Self {
        Self {
            selected_card: Signal::new(ShowcaseCardKind::Elevated),
            list_items: Signal::new(build_containment_list_items()),
            carousel_index: Signal::new(0),
            carousel_drag_px: Signal::new(None),
            micl_dialog_open: Signal::new(false),
            micl_card_checked: Signal::new(false),
            service,
        }
    }

    /// Selects a card or list variant ([`ShowcaseCardKind`]).
    pub fn select_card(&self, kind: ShowcaseCardKind) {
        self.selected_card.set(kind);
    }

    /// Updates active carousel slide index emitted by [`CarouselControl`].
    pub fn on_carousel_changed(&self, idx: i32) {
        self.carousel_index.set(idx);
    }

    /// Returns `Some(ReadSignal)` bound to [`CarouselControl::drag_offset_px`].
    #[must_use]
    pub fn drag_offset_arg(&self) -> Option<ReadSignal<Option<f32>>> {
        Some(self.carousel_drag_px.read_only())
    }

    /// Toggles the native MICL `<dialog>` sample.
    pub fn toggle_micl_dialog(&self) {
        self.micl_dialog_open.update(|v| *v = !*v);
    }

    /// Requests opening a Top-Layer shell overlay (`SyncDialog`, `BottomSheet`, `SideSheet`).
    pub fn open_overlay(&self, target: ActiveOverlay) {
        self.service.open_overlay(target);
    }

    /// Publishes an Elevated card overflow action to the status banner.
    pub fn record_card_more(&self) {
        self.service
            .publish_status(format!("{} 실행됨", DemoActionKind::Elevated.label()));
    }
}
