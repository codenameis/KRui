//! Lazy cached Taffy style slot stored on [`crate::computed_style::ComputedNodeStyle`].

use super::{CacheInvariance, NeutralIdent, style_cache_invariance_override};
use crate::layout_to_taffy::layout_style_to_taffy;
use krui_style::DisplayMode;
use std::cell::OnceCell;
use taffy::Style;

#[derive(Debug)]
pub(crate) struct CachedTaffyStyle {
    pub(crate) style: Style<NeutralIdent>,
    no_shrink: OnceCell<Box<Style<NeutralIdent>>>,
    pub(crate) cache_invariance: CacheInvariance,
    pub(crate) is_inline: bool,
}

impl CachedTaffyStyle {
    pub(crate) fn from_taffy(style: Style<NeutralIdent>, display: DisplayMode) -> Self {
        let cache_invariance = style_cache_invariance_override(&style);
        Self {
            style,
            no_shrink: OnceCell::new(),
            cache_invariance,
            is_inline: is_inline_display(display),
        }
    }

    #[inline]
    pub(crate) fn no_shrink_or_style(&self) -> &Style<NeutralIdent> {
        if self.style.flex_shrink == 0.0 {
            return &self.style;
        }
        self.no_shrink
            .get_or_init(|| {
                let mut ns = self.style.clone();
                ns.flex_shrink = 0.0;
                Box::new(ns)
            })
            .as_ref()
    }

    pub(crate) fn from_layout(layout: &krui_style::LayoutStyle) -> Box<Self> {
        Box::new(Self::from_taffy(
            layout_style_to_taffy(layout),
            layout.display,
        ))
    }
}

#[inline]
pub(crate) fn is_inline_display(dm: DisplayMode) -> bool {
    matches!(
        dm,
        DisplayMode::Inline
            | DisplayMode::InlineBlock
            | DisplayMode::InlineFlex
            | DisplayMode::InlineGrid
    )
}

#[derive(Default)]
pub(crate) struct TaffyStyleSlot(OnceCell<Box<CachedTaffyStyle>>);

impl Clone for TaffyStyleSlot {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl PartialEq for TaffyStyleSlot {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for TaffyStyleSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TaffyStyleSlot(..)")
    }
}

impl TaffyStyleSlot {
    #[inline]
    pub(crate) fn get_or_init(&self, layout: &krui_style::LayoutStyle) -> &CachedTaffyStyle {
        self.0
            .get_or_init(|| CachedTaffyStyle::from_layout(layout))
            .as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::CachedTaffyStyle;
    use crate::taffy_host::NeutralIdent;
    use krui_style::LayoutStyle;
    use taffy::Style;

    #[test]
    fn no_shrink_style_is_lazy_and_compact() {
        let default_layout = LayoutStyle::default();
        let cached = CachedTaffyStyle::from_layout(&default_layout);
        assert!(cached.no_shrink.get().is_none());
        assert_eq!(cached.style.flex_shrink, 1.0);
        let ns = cached.no_shrink_or_style();
        assert_eq!(ns.flex_shrink, 0.0);
        assert_eq!(cached.style.flex_shrink, 1.0);
        assert!(cached.no_shrink.get().is_some());

        let zero_layout = LayoutStyle {
            flex_shrink: 0.0,
            ..LayoutStyle::default()
        };
        let zero_cached = CachedTaffyStyle::from_layout(&zero_layout);
        let returned = zero_cached.no_shrink_or_style();
        assert!(std::ptr::eq(returned, &zero_cached.style));
        assert!(zero_cached.no_shrink.get().is_none());

        assert!(
            std::mem::size_of::<CachedTaffyStyle>()
                < std::mem::size_of::<Style<NeutralIdent>>() + 64,
            "CachedTaffyStyle must not store a duplicate Style inline"
        );
    }
}
