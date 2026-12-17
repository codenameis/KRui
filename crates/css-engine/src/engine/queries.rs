//! Canvas background and pseudo-element query helpers for [`CssEngine`].

use super::CssEngine;
use crate::computed_style::pseudo_idx;
use crate::{BoxMeta, CssNodeId, PseudoElementKind};
use krui_style::{Color, InheritedTextProps, LayoutStyle, PaintStyle, TextStyle};

impl CssEngine {
    /// Returns `true` when `node` currently has any resolved pseudo-element style slot.
    #[must_use]
    pub fn node_has_any_pseudo(&self, node: CssNodeId) -> bool {
        let Some(idx) = self.dom.resolve_live(node) else {
            return false;
        };
        self.restyle
            .pseudos
            .get(&idx)
            .is_some_and(|slots| slots.iter().any(Option::is_some))
    }

    #[must_use]
    pub fn pseudo_paint_style(
        &self,
        node: CssNodeId,
        pseudo: PseudoElementKind,
    ) -> Option<PaintStyle> {
        let idx = self.dom.resolve_live(node)?;
        self.restyle.pseudos.get(&idx)?[pseudo_idx(pseudo)]
            .as_ref()
            .map(|c| c.paint_style())
    }

    #[must_use]
    pub fn pseudo_layout_style(
        &self,
        node: CssNodeId,
        pseudo: PseudoElementKind,
    ) -> Option<LayoutStyle> {
        let idx = self.dom.resolve_live(node)?;
        self.restyle.pseudos.get(&idx)?[pseudo_idx(pseudo)]
            .as_ref()
            .map(|c| c.layout_style())
    }

    #[must_use]
    pub fn pseudo_box_meta(&self, node: CssNodeId, pseudo: PseudoElementKind) -> Option<BoxMeta> {
        let idx = self.dom.resolve_live(node)?;
        self.restyle.pseudos.get(&idx)?[pseudo_idx(pseudo)]
            .as_ref()
            .map(|c| c.box_meta())
    }

    #[must_use]
    pub fn pseudo_text_style(
        &self,
        node: CssNodeId,
        pseudo: PseudoElementKind,
    ) -> Option<(TextStyle, InheritedTextProps)> {
        let idx = self.dom.resolve_live(node)?;
        self.restyle.pseudos.get(&idx)?[pseudo_idx(pseudo)]
            .as_ref()
            .map(|c| c.text_style())
    }

    #[must_use]
    pub fn pseudo_content(&self, node: CssNodeId, pseudo: PseudoElementKind) -> Option<String> {
        let idx = self.dom.resolve_live(node)?;
        self.restyle.pseudos.get(&idx)?[pseudo_idx(pseudo)]
            .as_ref()
            .and_then(|c| c.content.clone())
    }

    #[must_use]
    pub fn canvas_background(&self, root_node: CssNodeId) -> Color {
        if let Some(bg) = self.paint_style(root_node).map(|p| p.background_color) {
            if bg.a > 0 {
                return bg;
            }
        }
        let Some(root_idx) = self.dom.resolve_live(root_node) else {
            return Color::TRANSPARENT;
        };
        let mut child = self.dom.slots[root_idx as usize].first_child();
        while let Some(c_idx) = child {
            if self.dom.slots[c_idx as usize].tag == self.atoms.wk.body {
                if let Some(bg) = self.slot_opaque_bg(c_idx).map(|(c, _)| c) {
                    return bg;
                }
            }
            child = self.dom.slots[c_idx as usize].next_sibling();
        }
        Color::TRANSPARENT
    }

    fn slot_opaque_bg(&self, idx: u32) -> Option<(Color, CssNodeId)> {
        let id = self.dom.node_id_at(idx)?;
        let bg = self.paint_style(id).map(|p| p.background_color)?;
        (bg.a > 0).then_some((bg, id))
    }

    fn find_body_child_bg(&self, parent_idx: u32) -> Option<(Color, CssNodeId)> {
        let mut inner = self.dom.slots[parent_idx as usize].first_child();
        while let Some(ic) = inner {
            let islot = &self.dom.slots[ic as usize];
            if islot.is_alive() && islot.is_element() && islot.tag == self.atoms.wk.body {
                if let Some(hit) = self.slot_opaque_bg(ic) {
                    return Some(hit);
                }
            }
            inner = islot.next_sibling();
        }
        None
    }

    fn find_author_canvas_bg(&self, container_idx: u32) -> Option<(Color, CssNodeId)> {
        let mut child = self.dom.slots[container_idx as usize].first_child();
        while let Some(c_idx) = child {
            let slot = &self.dom.slots[c_idx as usize];
            if slot.is_alive() && slot.is_element() {
                if slot.tag == self.atoms.wk.html {
                    return self
                        .slot_opaque_bg(c_idx)
                        .or_else(|| self.find_body_child_bg(c_idx));
                }
                if slot.tag == self.atoms.wk.body {
                    return self.slot_opaque_bg(c_idx);
                }
            }
            child = slot.next_sibling();
        }
        None
    }

    /// Resolves CSS root canvas background across author `<html>`/`<body>` and fallback `doc_html`/`doc_body`.
    #[must_use]
    pub fn resolve_canvas_background(
        &self,
        doc_html: CssNodeId,
        doc_body: CssNodeId,
    ) -> (Color, Option<CssNodeId>) {
        if let Some(body_idx) = self.dom.resolve_live(doc_body) {
            if let Some((bg, id)) = self.find_author_canvas_bg(body_idx) {
                return (bg, Some(id));
            }
        }
        for candidate in [doc_html, doc_body] {
            if let Some(bg) = self.paint_style(candidate).map(|p| p.background_color) {
                if bg.a > 0 {
                    return (bg, Some(candidate));
                }
            }
        }
        (Color::WHITE, None)
    }
}
