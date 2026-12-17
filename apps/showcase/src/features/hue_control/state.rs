//! Slim `#[state_holder]` for the Custom OKLCH Hue control panel.

use crate::services::{
    wrap_seed_hue_deg, ColorPackSyncEvent, SeedHuePreset, ShowcaseShellService,
    CUSTOM_COLOR_PACK_INDEX, SEED_HUE_STEP_DEG,
};
use krui::{state_holder, AsyncWatch, Effect, Signal};
use std::sync::Arc;

#[state_holder]
pub struct HueControlState {
    pub is_custom_color: Signal<bool>,
    pub custom_seed_hue: Signal<i32>,
    pub active_hue_preset: Signal<SeedHuePreset>,
    service: Arc<dyn ShowcaseShellService>,
}

impl HueControlState {
    /// Constructs [`HueControlState`] subscribed to shell color-pack updates.
    pub fn new(service: Arc<dyn ShowcaseShellService>) -> Self {
        let initial = ColorPackSyncEvent {
            pack_index: service.color_pack_index(),
            custom_hue: service.custom_seed_hue(),
            dark_mode: false,
        };
        let sync = AsyncWatch::from_stream(initial, service.subscribe_color_pack_sync());
        let is_custom_color = Signal::new(initial.pack_index == CUSTOM_COLOR_PACK_INDEX);
        let custom_seed_hue = Signal::new(initial.custom_hue);
        let active_hue_preset = Signal::new(SeedHuePreset::from_degrees(initial.custom_hue));

        Effect::new(move || {
            let ev = sync.get();
            is_custom_color.set(ev.pack_index == CUSTOM_COLOR_PACK_INDEX);
            custom_seed_hue.set(ev.custom_hue);
            active_hue_preset.set(SeedHuePreset::from_degrees(ev.custom_hue));
        });

        Self {
            is_custom_color,
            custom_seed_hue,
            active_hue_preset,
            service,
        }
    }

    /// Handles slider `<input oninput={state.on_seed_hue_input}>` events.
    pub fn on_seed_hue_input(&self, raw: String) {
        if let Ok(parsed) = raw.trim().parse::<f32>() {
            if parsed.is_finite() {
                apply_hue(&self.service, parsed.round() as i32);
            }
        }
    }

    /// Steps OKLCH seed hue backward by `SEED_HUE_STEP_DEG`.
    pub fn prev_custom_seed_hue(&self) {
        let next = self.service.custom_seed_hue() - SEED_HUE_STEP_DEG;
        apply_hue(&self.service, next);
    }

    /// Steps OKLCH seed hue forward by `SEED_HUE_STEP_DEG`.
    pub fn next_custom_seed_hue(&self) {
        let next = self.service.custom_seed_hue() + SEED_HUE_STEP_DEG;
        apply_hue(&self.service, next);
    }

    /// Applies one of the preset OKLCH hue chips.
    pub fn apply_hue_preset(&self, preset: SeedHuePreset) {
        apply_hue(&self.service, preset.degrees());
    }
}

fn apply_hue(service: &Arc<dyn ShowcaseShellService>, hue: i32) {
    let wrapped = wrap_seed_hue_deg(hue);
    service.set_custom_seed_hue(wrapped);
    service.publish_status(format!("OKLCH 시드 색상 변경: {wrapped}°"));
}
