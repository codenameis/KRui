//! Reusable declarative `.htmlx` wrapper for an external 3D GPU viewport slot (`I5`).

use krui_ui_types::ExternalTextureId;
use ui::{Prop, Widget};

/// Thin `.htmlx` widget binding an [`ExternalTextureId`] and `(width, height)` to `<viewport>`.
#[derive(Widget)]
pub struct BevyViewportWidget {
    texture: Prop<ExternalTextureId>,
    viewport_size: Prop<(u32, u32)>,
}
