//! Lazy cached Taffy style slot stored on [`crate::computed_style::ComputedNodeStyle`].

use super::{style_cache_invariance_override, NeutralIdent};
use crate::layout_to_taffy::layout_style_to_taffy;
use krui_style::DisplayMode;
use std::cell::OnceCell;
use taffy::Style;

#[derive(Debug)]
pub(crate) struct CachedTaffyStyle {
    pub(crate) style: Style<NeutralIdent>,
    pub(crate) no_shrink: Option<Style<NeutralIdent>>,
    pub(crate) cache_invariance: (bool, bool),
    pub(crate) is_inline: bool,
}

impl CachedTaffyStyle {
    pub(crate) fn from_taffy(style: Style<NeutralIdent>, display: DisplayMode) -> Self {
        let no_shrink = (style.flex_shrink != 0.0).then(|| {
            let mut ns = style.clone();
            ns.flex_shrink = 0.0;
            ns
        });
        let cache_invariance = style_cache_invariance_override(&style);
        Self {
            style,
            no_shrink,
            cache_invariance,
            is_inline: is_inline_display(display),
        }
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
