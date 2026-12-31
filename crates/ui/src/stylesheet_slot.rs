//! Declarative runtime-managed stylesheet slot for `#[derive(View)]` components.

use krui_ui_types::RetainedTreeBridge;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;

/// Supplies an optional initial `(slot_key, css)` stylesheet installed when a `View` mounts.
pub trait DefaultStylesheet {
    /// Returns the default managed stylesheet pair for this slot, or `None` for an empty slot.
    fn initial() -> Option<(&'static str, &'static str)> {
        None
    }
}

/// Marker type representing a [`StylesheetSlot`] with no default stylesheet.
pub struct NoDefaultStylesheet;

impl DefaultStylesheet for NoDefaultStylesheet {}

/// Write-only handle managing a swappable stylesheet slot tied to the owning `View` lifecycle.
///
/// The slot flushes changes during the turn commit phase (`flush_node_commands`) and removes its
/// active stylesheet automatically when the owning `View` unmounts.
pub struct StylesheetSlot<D: DefaultStylesheet = NoDefaultStylesheet> {
    desired: Option<(&'static str, &'static str)>,
    mounted: Option<(&'static str, u64)>,
    _default: PhantomData<fn() -> D>,
}

impl<D: DefaultStylesheet> Default for StylesheetSlot<D> {
    fn default() -> Self {
        Self {
            desired: D::initial(),
            mounted: None,
            _default: PhantomData,
        }
    }
}

impl<D: DefaultStylesheet> std::fmt::Debug for StylesheetSlot<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StylesheetSlot")
            .field("desired_slot", &self.desired.map(|(k, _)| k))
            .field("mounted_slot", &self.mounted.map(|(k, _)| k))
            .finish()
    }
}

impl<D: DefaultStylesheet> StylesheetSlot<D> {
    /// Requests installing or replacing `css` under `slot_key` at the next turn flush.
    pub fn set(&mut self, slot_key: &'static str, css: &'static str) {
        self.desired = Some((slot_key, css));
    }

    /// Requests removing any active stylesheet owned by this slot at the next turn flush.
    pub fn clear(&mut self) {
        self.desired = None;
    }

    /// Returns the currently desired managed slot key, if any.
    #[must_use]
    pub const fn desired_slot(&self) -> Option<&'static str> {
        match self.desired {
            Some((key, _)) => Some(key),
            None => None,
        }
    }

    /// Synchronizes desired state with the retained tree bridge (`ui-macros` generated glue).
    #[doc(hidden)]
    pub fn __flush(&mut self, tree: &mut dyn RetainedTreeBridge) {
        match (self.desired, self.mounted) {
            (Some((slot_key, css)), prev) => {
                let next_hash = hash_css(css);
                if prev == Some((slot_key, next_hash)) {
                    return;
                }
                if let Some((old_slot, _)) = prev
                    && old_slot != slot_key
                {
                    tree.remove_managed_stylesheet(old_slot);
                }
                tree.set_managed_stylesheet(slot_key, css);
                self.mounted = Some((slot_key, next_hash));
            }
            (None, Some((old_slot, _))) => {
                tree.remove_managed_stylesheet(old_slot);
                self.mounted = None;
            }
            (None, None) => {}
        }
    }

    /// Removes the mounted managed stylesheet on owner `View` unmount (`ui-macros` generated glue).
    #[doc(hidden)]
    pub fn __unmount(&mut self, tree: &mut dyn RetainedTreeBridge) {
        if let Some((old_slot, _)) = self.mounted.take() {
            tree.remove_managed_stylesheet(old_slot);
        }
        self.desired = None;
    }
}

fn hash_css(css: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    css.len().hash(&mut hasher);
    css.hash(&mut hasher);
    hasher.finish()
}
