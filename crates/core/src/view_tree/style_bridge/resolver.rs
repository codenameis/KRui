//! `StyleResolver` boundary trait and W3C `@container` size feedback synchronization.

use super::restyle_sync::flush_pending_restyle;
use crate::view_tree::ViewTreeInner;
use krui_css_engine::{
    CssDomMutation, CssEngine, CssNodeId, PointerKind, RestyleReport, StyleSheetHandle,
    StyleSheetOrigin,
};
use krui_style::{ColorScheme, CompiledStyle, LayoutStyle, PaintStyle, TextStyle};

/// Internal style engine abstraction isolating `ViewTree` from direct `CssEngine` calls.
#[expect(
    dead_code,
    reason = "Shared module or feature-gated item unused in this target"
)]
pub(crate) trait StyleResolver {
    fn add_stylesheet(&mut self, origin: StyleSheetOrigin, css: &str) -> StyleSheetHandle;
    fn remove_stylesheet(&mut self, handle: StyleSheetHandle) -> bool;
    fn apply_mutation(&mut self, mutation: CssDomMutation);
    fn set_viewport(&mut self, width: f32, height: f32, dpr: f32);
    fn set_color_scheme(&mut self, color_scheme: ColorScheme);
    fn set_pointer(&mut self, pointer: PointerKind);
    fn has_container_queries(&self) -> bool;
    fn set_container_size(
        &mut self,
        node: CssNodeId,
        width: Option<f32>,
        height: Option<f32>,
    ) -> bool;
    fn container_type_axes(&self, node: CssNodeId) -> (bool, bool);
    fn restyle(&mut self) -> RestyleReport;
    fn layout_style(&self, node: CssNodeId) -> Option<LayoutStyle>;
    fn paint_style(&self, node: CssNodeId) -> Option<PaintStyle>;
    fn text_style(&self, node: CssNodeId) -> Option<(TextStyle, krui_style::InheritedTextProps)>;
    fn compiled_style(&self, node: CssNodeId) -> Option<CompiledStyle>;
}

/// Default runtime Stylo resolver backing desktop, kiosk, and Wear OS hosts.
#[expect(
    dead_code,
    reason = "Shared module or feature-gated item unused in this target"
)]
pub(crate) struct StyloRuntimeResolver<'a>(pub(crate) &'a mut CssEngine);

impl StyleResolver for StyloRuntimeResolver<'_> {
    fn add_stylesheet(&mut self, origin: StyleSheetOrigin, css: &str) -> StyleSheetHandle {
        self.0.add_stylesheet(origin, css)
    }

    fn remove_stylesheet(&mut self, handle: StyleSheetHandle) -> bool {
        self.0.remove_stylesheet(handle)
    }

    fn apply_mutation(&mut self, mutation: CssDomMutation) {
        self.0.apply_mutation(mutation);
    }

    fn set_viewport(&mut self, width: f32, height: f32, dpr: f32) {
        self.0.set_viewport(width, height, dpr);
    }

    fn set_color_scheme(&mut self, color_scheme: ColorScheme) {
        self.0.set_color_scheme(color_scheme);
    }

    fn set_pointer(&mut self, pointer: PointerKind) {
        self.0.set_pointer(pointer);
    }

    fn has_container_queries(&self) -> bool {
        self.0.has_container_queries()
    }

    fn set_container_size(
        &mut self,
        node: CssNodeId,
        width: Option<f32>,
        height: Option<f32>,
    ) -> bool {
        self.0.set_container_size(node, width, height)
    }

    fn container_type_axes(&self, node: CssNodeId) -> (bool, bool) {
        self.0.container_type_axes(node)
    }

    fn restyle(&mut self) -> RestyleReport {
        self.0.restyle()
    }

    fn layout_style(&self, node: CssNodeId) -> Option<LayoutStyle> {
        self.0.layout_style(node)
    }

    fn paint_style(&self, node: CssNodeId) -> Option<PaintStyle> {
        self.0.paint_style(node)
    }

    fn text_style(&self, node: CssNodeId) -> Option<(TextStyle, krui_style::InheritedTextProps)> {
        self.0.text_style(node)
    }

    fn compiled_style(&self, node: CssNodeId) -> Option<CompiledStyle> {
        let layout = self.0.layout_style(node)?;
        let (text, _) = self.0.text_style(node)?;
        let paint = self.0.paint_style(node)?;
        Some(CompiledStyle {
            layout,
            text,
            paint,
        })
    }
}

type ContainerUpdate = (CssNodeId, Option<f32>, Option<f32>);

fn collect_container_updates(inner: &ViewTreeInner, force_all: bool) -> Vec<ContainerUpdate> {
    inner
        .style
        .size_container_nodes()
        .iter()
        .copied()
        .filter_map(|nid| {
            let n = inner.node(nid)?;
            if !n.alive() || n.is_anchor() {
                return None;
            }
            let sid = n.stylo_node?;
            let tn = n.taffy_node?;
            let (track_inline, track_block) = inner.style.stylo().container_type_axes(sid);
            let had_size = inner.style.stylo().has_container_size(sid);
            if !track_inline && !track_block && !had_size {
                return None;
            }
            let recomputed =
                force_all || !had_size || inner.layout_engine.was_recomputed_in_last_pass(tn);
            if !recomputed {
                return None;
            }
            let rect = inner.layout_engine.local_rect(tn);
            let pad = inner.layout_engine.resolved_padding(tn);
            let brd = inner.layout_engine.resolved_border(tn);
            let cw = (rect.width - pad[1] - pad[3] - brd[1] - brd[3]).max(0.0);
            let ch = (rect.height - pad[0] - pad[2] - brd[0] - brd[2]).max(0.0);
            Some((sid, track_inline.then_some(cw), track_block.then_some(ch)))
        })
        .collect()
}

/// Feeds laid-out content-box dimensions of CSS `container-type` elements back into
/// `CssEngine::set_container_size` and flushes descendant restyles only when needed.
pub(crate) fn sync_container_sizes_and_restyle(inner: &mut ViewTreeInner, force_all: bool) -> bool {
    if !inner.style.stylo().has_container_queries()
        && !inner.style.stylo().has_size_containers()
        && !inner.style.has_tracked_size_containers()
    {
        return false;
    }
    let updates = collect_container_updates(inner, force_all);
    if updates.is_empty() {
        return false;
    }
    let mut any_changed = false;
    for (sid, w_opt, h_opt) in updates {
        if inner
            .style
            .stylo_mut()
            .set_container_size(sid, w_opt, h_opt)
        {
            any_changed = true;
        }
    }
    if any_changed {
        inner.style.mark_stylo_dirty();
        flush_pending_restyle(inner);
    }
    any_changed
}
