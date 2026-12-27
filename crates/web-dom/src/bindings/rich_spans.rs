//! Rich inline styled `<span>` binding helpers for [`super::WebDomTree`].

use crate::backend::DomNodeId;
use crate::tree::WebDomTree;
use krui_signals::Effect;
use krui_style::{Color, FontFamilyStack, StyledTextSpan};

impl WebDomTree {
    /// Replaces children of `id` with inline styled `<span>` runs matching `spans`.
    pub fn set_rich_spans(&mut self, id: DomNodeId, spans: Vec<StyledTextSpan>) {
        let Some(old_children) = self
            .inner
            .borrow()
            .nodes
            .get(&id)
            .map(|m| m.children.clone())
        else {
            return;
        };
        for child_id in old_children {
            self.remove_subtree(child_id);
        }
        if !self.has_node(id) {
            return;
        }
        for span_spec in spans {
            let span_id = self.inner.borrow_mut().backend.create_element("span");
            self.record_created_node(span_id, Some(id), false, None);
            let css = format_rich_span_css(&span_spec);
            let mut guard = self.inner.borrow_mut();
            guard.backend.set_inline_style(span_id, &css);
            guard.backend.set_text(span_id, &span_spec.text);
            guard.backend.append_child(Some(id), span_id);
        }
    }

    /// Reactively binds inline styled rich-text spans to `id`.
    pub fn bind_dynamic_rich_spans(
        &mut self,
        id: DomNodeId,
        spans_fn: impl Fn() -> Vec<StyledTextSpan> + 'static,
    ) {
        let tree = self.clone();
        let eff = Effect::new(move || {
            let next = spans_fn();
            if !tree.has_node(id) {
                return;
            }
            let mut tree_mut = tree.clone();
            tree_mut.set_rich_spans(id, next);
        });
        self.track_node_effect(id, eff);
    }
}

fn format_rich_span_css(span: &StyledTextSpan) -> String {
    let family = match span.font_family {
        FontFamilyStack::CosmicMono => "monospace",
        FontFamilyStack::Serif => "serif",
        FontFamilyStack::Custom(_) => {
            if let Some(names) = span.font_family.custom_families() {
                return format_span_with_family(span, &names.join(", "));
            }
            "sans-serif"
        }
        _ => "Roboto, sans-serif",
    };
    format_span_with_family(span, family)
}

fn format_span_with_family(span: &StyledTextSpan, family: &str) -> String {
    let style = if span.italic { "italic" } else { "normal" };
    let color_part = match span.color {
        Some(Color { r, g, b, a }) => {
            format!("color: rgba({r}, {g}, {b}, {:.4}); ", a as f32 / 255.0)
        }
        None => String::new(),
    };
    format!(
        "font-weight: {}; font-style: {style}; font-family: {family}; {color_part}",
        span.font_weight
    )
}
