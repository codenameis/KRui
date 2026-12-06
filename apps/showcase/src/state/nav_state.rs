//! Top-level 3-page navigation (`Components` · `3D` · `Chart`), 6-category switcher, and global search.

use super::app_state::{ComponentCategory, ShowcaseAppState, ShowcasePage};
use super::catalog::{filter_catalog_rows, CatalogRow};
use krui::*;

/// Reactive navigation and global component catalog search state holder.
#[state_holder]
#[derive(Clone)]
pub struct ShowcaseNavState {
    /// Active top-level page (`Components` | `Viewport3d` | `Charts`).
    pub page: Signal<ShowcasePage>,
    /// Current page display title.
    pub page_title: Computed<String>,
    /// Active component category on the `Components` page.
    pub category: Signal<ComponentCategory>,
    /// Active category display title.
    pub category_title: Computed<String>,
    /// Active category summary subtitle.
    pub category_summary: Computed<String>,
    /// Active search query string shared with catalog and modal `SearchBar`s.
    pub search_query: Signal<String>,
    /// Whether `search_query` has non-whitespace text.
    pub search_has_query: Computed<bool>,
    /// Live-filtered catalog rows.
    pub search_results: Signal<Vec<CatalogRow>>,
    /// Input callback bound to inline and modal `SearchBar`s.
    pub on_search_input: Callback<String>,
}

impl FromAppState<ShowcaseAppState> for ShowcaseNavState {
    fn from_app_state(app: &ShowcaseAppState) -> Self {
        let page = Signal::new(app.initial_page);
        let category = Signal::new(app.initial_category);
        let search_query = Signal::new(String::new());
        let search_results = Signal::new(filter_catalog_rows(""));

        let page_title = Computed::new(move || page.get().title().to_string());
        let category_title = Computed::new(move || category.get().title().to_string());
        let category_summary = Computed::new(move || category.get().summary().to_string());
        let search_has_query = Computed::new(move || !search_query.get().trim().is_empty());

        let mut nav = Self {
            page,
            page_title,
            category,
            category_title,
            category_summary,
            search_query,
            search_has_query,
            search_results,
            on_search_input: Callback::noop(),
        };
        let nav_for_cb = nav.clone();
        nav.on_search_input = Callback::new(move |raw: String| nav_for_cb.apply_search(&raw));
        nav
    }
}

#[state_holder]
impl ShowcaseNavState {
    /// Switches the active top-level [`ShowcasePage`].
    pub fn select_page(&self, page: ShowcasePage) {
        self.page.set(page);
    }

    /// Ensures the `Components` page is active and switches to `category`.
    pub fn select_category(&self, category: ComponentCategory) {
        let this = self.clone();
        batch(move || {
            this.page.set(ShowcasePage::Components);
            this.category.set(category);
        });
    }

    /// Clears the global search query and resets all catalog results.
    pub fn clear_search(&self) {
        self.apply_search("");
    }
}

impl ShowcaseNavState {
    /// Updates global search query and filtered catalog rows.
    pub fn apply_search(&self, raw: &str) {
        let filtered = filter_catalog_rows(raw);
        let q = raw.to_string();
        let this = self.clone();
        batch(move || {
            this.search_query.set(q);
            this.search_results.set(filtered);
        });
    }
}
