//! Slim `#[state_holder]` for the `Components` page category selector.

use crate::services::{ComponentCategory, ShowcaseShellService};
use krui::{state_holder, AsyncWatch, Effect, Signal};
use std::sync::Arc;

#[state_holder]
pub struct ComponentsPageState {
    pub category: AsyncWatch<ComponentCategory>,
    pub category_title: Signal<String>,
    pub category_summary: Signal<String>,
    service: Arc<dyn ShowcaseShellService>,
}

impl ComponentsPageState {
    /// Creates [`ComponentsPageState`] subscribed to shell category changes.
    pub fn new(service: Arc<dyn ShowcaseShellService>) -> Self {
        let initial = service.category();
        let category = AsyncWatch::from_stream(initial, service.subscribe_category());
        let category_title = Signal::new(initial.title().to_string());
        let category_summary = Signal::new(initial.summary().to_string());

        Effect::new(move || {
            let cat = category.get();
            category_title.set(cat.title().to_string());
            category_summary.set(cat.summary().to_string());
        });

        Self {
            category,
            category_title,
            category_summary,
            service,
        }
    }

    /// Switches the active Material 3 component category tab.
    pub fn select_category(&self, cat: ComponentCategory) {
        self.service.select_category(cat);
        self.service
            .publish_status(format!("카테고리: {}", cat.title()));
    }
}
