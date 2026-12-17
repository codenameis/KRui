//! Slim `#[state_holder]` for real-time M3 component catalog search backed by `AsyncQuery`.

use crate::services::{CatalogRow, ComponentCategory, ShowcaseCatalogService};
use krui::{batch, state_holder, AsyncQuery, Effect, Signal};
use std::sync::Arc;

#[state_holder]
pub struct CatalogSearchState {
    pub search_query: Signal<String>,
    pub in_modal: Signal<bool>,
    pub results_query: AsyncQuery<Vec<CatalogRow>, String>,
    pub search_results: Signal<Vec<CatalogRow>>,
    service: Arc<dyn ShowcaseCatalogService>,
}

impl CatalogSearchState {
    /// Constructs [`CatalogSearchState`] wired to [`ShowcaseCatalogService::search_async`].
    pub fn new(service: Arc<dyn ShowcaseCatalogService>, modal: bool) -> Self {
        let initial_rows = service.search_sync("");
        let search_query = Signal::new(String::new());
        let in_modal = Signal::new(modal);
        let results_query = AsyncQuery::with_initial(initial_rows.clone());
        let search_results = Signal::new(initial_rows);

        let rq_data = results_query.data;
        Effect::new(move || {
            search_results.set(rq_data.get());
        });

        Self {
            search_query,
            in_modal,
            results_query,
            search_results,
            service,
        }
    }

    /// Handles `<SearchBar oninput={state.on_search_input}>` query updates.
    pub fn on_search_input(&self, query: String) {
        apply_query(
            &self.service,
            self.search_query,
            self.search_results,
            self.results_query,
            query,
        );
    }

    /// Clears the current search query and restores all catalog rows.
    pub fn clear_search(&self) {
        apply_query(
            &self.service,
            self.search_query,
            self.search_results,
            self.results_query,
            String::new(),
        );
    }

    /// Closes the modal search overlay through the catalog service boundary.
    pub fn dismiss_modal(&self) {
        self.service.dismiss_search_overlay();
    }

    /// Navigates to the selected category and dismisses any active search modal.
    pub fn pick_category(&self, category: ComponentCategory) {
        self.service.pick_category(category);
    }
}

fn apply_query(
    service: &Arc<dyn ShowcaseCatalogService>,
    query_sig: Signal<String>,
    results_sig: Signal<Vec<CatalogRow>>,
    query: AsyncQuery<Vec<CatalogRow>, String>,
    raw: String,
) {
    let immediate = service.search_sync(&raw);
    let fut = service.search_async(raw.clone());
    batch(move || {
        query_sig.set(raw);
        results_sig.set(immediate);
    });
    query.fetch(fut);
}
