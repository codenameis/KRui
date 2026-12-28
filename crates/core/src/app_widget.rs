//! Platform-neutral mobile home-screen widget snapshot & hotspot collector.

use crate::view_tree::ViewTree;
pub use krui_ui_types::{
    WidgetActionBinding, WidgetHotspot, WidgetRenderConfig, WidgetSizeClass, WidgetSnapshot,
    MAX_WIDGET_EDGE_PX, MAX_WIDGET_SCALE, MIN_WIDGET_SCALE,
};

/// Collects valid, visible, enabled, unclipped [`WidgetHotspot`] rectangles from current `ViewTree` layouts.
pub fn collect_widget_hotspots(
    tree: &ViewTree,
    bindings: &[WidgetActionBinding],
) -> Vec<WidgetHotspot> {
    let mut hotspots = Vec::with_capacity(bindings.len());
    for binding in bindings {
        if let Some(rect) = tree.visible_hotspot_rect(binding.node_id) {
            hotspots.push(WidgetHotspot {
                action_id: binding.action_id,
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
            });
        }
    }
    hotspots
}
