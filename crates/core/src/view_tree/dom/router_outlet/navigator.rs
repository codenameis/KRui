//! Typed navigation history stack metadata and `Copy` [`Navigator<R>`] handle.

use krui_signals::{try_use_service, Signal};

/// One route instance in a Keep-Alive navigation stack paired with a unique monotonic `entry_id`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteEntryMeta<R> {
    /// Monotonically increasing identity distinguishing distinct visits to the same `R` variant.
    pub entry_id: u64,
    /// Strongly typed application route value (`R: Clone + PartialEq + 'static`).
    pub route: R,
}

/// Retrieves the nearest typed [`Navigator<R>`] provided by an enclosing [`super::Router<R>`].
pub fn use_navigator<R: Clone + PartialEq + 'static>() -> Option<Navigator<R>> {
    try_use_service::<Navigator<R>>()
}

/// Lightweight `Copy`, `!Send + !Sync` navigation handle backed by reactive `Signal`s.
///
/// Works across reactive component trees via [`use_navigator`].
///
/// ```compile_fail
/// use krui_core::Navigator;
/// fn assert_send<T: Send>() {}
/// assert_send::<Navigator<u32>>();
/// ```
pub struct Navigator<R: Clone + PartialEq + 'static> {
    stack: Signal<Vec<RouteEntryMeta<R>>>,
    next_id: Signal<u64>,
}

impl<R: Clone + PartialEq + 'static> Clone for Navigator<R> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<R: Clone + PartialEq + 'static> Copy for Navigator<R> {}

impl<R: Clone + PartialEq + 'static> Navigator<R> {
    /// Creates a new [`Navigator<R>`] initialized with `[initial]` on the history stack.
    pub fn new(initial: R) -> Self {
        Self {
            stack: Signal::new(vec![RouteEntryMeta {
                entry_id: 1,
                route: initial,
            }]),
            next_id: Signal::new(2),
        }
    }

    /// Pushes `route` onto the navigation stack, preserving previous entries for Keep-Alive `back()`.
    pub fn push(self, route: R) {
        let entry_id = self.next_id.get_untracked();
        self.next_id.set(entry_id.wrapping_add(1));
        self.stack
            .update(|entries| entries.push(RouteEntryMeta { entry_id, route }));
    }

    /// Replaces the current top route with `route` (its `RouteEntryMeta::entry_id` increments so
    /// outgoing state is completely replaced rather than kept alive).
    pub fn replace(self, route: R) {
        let entry_id = self.next_id.get_untracked();
        self.next_id.set(entry_id.wrapping_add(1));
        self.stack.update(|entries| {
            if let Some(last) = entries.last_mut() {
                *last = RouteEntryMeta { entry_id, route };
            } else {
                entries.push(RouteEntryMeta { entry_id, route });
            }
        });
    }

    /// Pops the top route when `depth() > 1`, returning `true` if a route was popped.
    pub fn back(self) -> bool {
        let mut popped = false;
        self.stack.update(|entries| {
            if entries.len() > 1 {
                entries.pop();
                popped = true;
            }
        });
        popped
    }

    /// Returns `true` when at least one previous route exists in history (`depth() > 1`).
    pub fn can_go_back(self) -> bool {
        self.stack.with(|entries| entries.len() > 1)
    }

    /// Returns a cloned copy of the currently active top route (tracks reactively).
    pub fn current(self) -> Option<R> {
        self.stack
            .with(|entries| entries.last().map(|entry| entry.route.clone()))
    }

    /// Returns the number of entries currently on the navigation stack (tracks reactively).
    pub fn depth(self) -> usize {
        self.stack.with(Vec::len)
    }

    /// Returns a snapshot of the full navigation stack including monotonic `entry_id`s (tracks reactively).
    pub fn entries_snapshot(self) -> Vec<RouteEntryMeta<R>> {
        self.stack.get()
    }
}
