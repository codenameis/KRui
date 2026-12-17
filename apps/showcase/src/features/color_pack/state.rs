//! Slim `#[state_holder]` for the 9 CSS Color Pack swatches in the TOC.

use crate::services::{
    build_color_pack_options, clamp_color_pack_index, color_pack_slug_for_index, ColorPackOption,
    ColorPackSyncEvent, ShowcaseShellService,
};
use krui::{state_holder, AsyncWatch, Effect, Signal};
use std::sync::Arc;

#[state_holder]
pub struct ColorPackState {
    pub color_pack_index: Signal<i32>,
    pub color_packs: Signal<Vec<ColorPackOption>>,
    service: Arc<dyn ShowcaseShellService>,
}

impl ColorPackState {
    /// Constructs [`ColorPackState`] subscribed to shell color-pack updates.
    pub fn new(service: Arc<dyn ShowcaseShellService>) -> Self {
        let initial = ColorPackSyncEvent {
            pack_index: service.color_pack_index(),
            custom_hue: service.custom_seed_hue(),
            dark_mode: false,
        };
        let sync = AsyncWatch::from_stream(initial, service.subscribe_color_pack_sync());
        let color_pack_index = Signal::new(initial.pack_index);

        Effect::new(move || {
            color_pack_index.set(sync.get().pack_index);
        });

        Self {
            color_pack_index,
            color_packs: Signal::new(build_color_pack_options()),
            service,
        }
    }

    /// Selects one of the 9 CSS color packs (`0..=8`).
    pub fn select_color_pack(&self, idx: i32) {
        let clamped = clamp_color_pack_index(idx);
        self.service.select_color_pack(clamped);
        let slug = color_pack_slug_for_index(clamped);
        self.service
            .publish_status(format!("색상 팩 전환: {slug} (순수 CSS 0-relayout)"));
    }
}
