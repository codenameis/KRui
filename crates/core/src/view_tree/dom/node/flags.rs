//! Compact 4-byte boolean flag bitset stored on every [`super::ElementNode`].

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NodeFlags(u32);

impl NodeFlags {
    pub(crate) const ALIVE: u32 = 1 << 0;
    pub(crate) const IS_ANCHOR: u32 = 1 << 1;
    pub(crate) const IS_SECRET: u32 = 1 << 2;
    pub(crate) const IS_DISABLED: u32 = 1 << 3;
    pub(crate) const IS_CHECKED: u32 = 1 << 4;
    pub(crate) const IS_INVALID: u32 = 1 << 5;
    pub(crate) const TEXT_DIRTY: u32 = 1 << 6;
    pub(crate) const HAS_DYNAMIC_TEXT_BINDING: u32 = 1 << 7;
    pub(crate) const IS_SYNTHETIC_TEXT_RUN: u32 = 1 << 8;
    pub(crate) const VISIBILITY_HIDDEN: u32 = 1 << 9;
    pub(crate) const POINTER_EVENTS_NONE: u32 = 1 << 10;
    pub(crate) const IS_PROGRESS: u32 = 1 << 11;
    pub(crate) const HAS_FIXED_OR_TOP_LAYER_DESCENDANT: u32 = 1 << 12;
    pub(crate) const HAS_UNBOUNDED_VISUAL: u32 = 1 << 13;
    pub(crate) const SUBTREE_PAINT_DIRTY: u32 = 1 << 14;
    pub(crate) const COUNTED_NEG_Z: u32 = 1 << 15;
    pub(crate) const COUNTED_DIALOG: u32 = 1 << 16;
    pub(crate) const IS_DIALOG: u32 = 1 << 17;
    pub(crate) const ANIMATE_FLIP: u32 = 1 << 18;
    pub(crate) const STYLE_INITIALIZED: u32 = 1 << 19;
    pub(crate) const IS_QUARANTINED: u32 = 1 << 20;
    pub(crate) const TEXT_CACHE_RECENT: u32 = 1 << 21;

    #[inline]
    pub(crate) const fn contains(self, mask: u32) -> bool {
        (self.0 & mask) != 0
    }

    #[inline]
    pub(crate) fn set(&mut self, mask: u32, enabled: bool) {
        if enabled {
            self.0 |= mask;
        } else {
            self.0 &= !mask;
        }
    }
}
