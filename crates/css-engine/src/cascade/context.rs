//! Read-only cascade ancestor/container context lookups and HTML tag display defaults.

use crate::computed_style::ComputedNodeStyle;
use crate::dom::DomArena;
use crate::media_query::ContainerQuery;
use krui_style::DisplayMode;
use std::rc::Rc;

pub(crate) fn ancestor_is_flex_or_grid(
    dom: &DomArena,
    computed: &[Option<Rc<ComputedNodeStyle>>],
    node_idx: u32,
    parent_style: Option<&ComputedNodeStyle>,
) -> bool {
    let Some(first_parent) = parent_style else {
        return false;
    };
    if !matches!(first_parent.layout.display, DisplayMode::Contents) {
        return first_parent.layout.is_flex_or_grid_container();
    }
    let mut cursor = dom.slots[node_idx as usize]
        .parent()
        .and_then(|p| dom.slots[p as usize].parent());
    while let Some(anc_idx) = cursor {
        if let Some(anc_style) = computed.get(anc_idx as usize).and_then(|o| o.as_deref()) {
            if !matches!(anc_style.layout.display, DisplayMode::Contents) {
                return anc_style.layout.is_flex_or_grid_container();
            }
        }
        cursor = dom.slots[anc_idx as usize].parent();
    }
    false
}

pub(super) fn matches_container_stack(
    dom: &DomArena,
    node_idx: u32,
    containers: &[ContainerQuery],
    computed: &[Option<Rc<ComputedNodeStyle>>],
) -> bool {
    for cq in containers {
        let mut cur = dom.slots[node_idx as usize].parent();
        let mut matched = false;
        while let Some(anc_idx) = cur {
            let slot = &dom.slots[anc_idx as usize];
            if !slot.is_alive() || !slot.is_element() {
                break;
            }
            let anc_style = computed.get(anc_idx as usize).and_then(|o| o.as_ref());
            let name_ok = cq
                .name
                .is_none_or(|req| anc_style.is_some_and(|st| st.container.names.contains(&req)));
            let (w, h) = dom.slot_container_size(anc_idx);
            let is_container = (w.is_some() || h.is_some())
                || anc_style.is_some_and(|st| st.container.inline_size || st.container.block_size);
            if name_ok && is_container && cq.matches(w, h) {
                matched = true;
                break;
            }
            cur = slot.parent();
        }
        if !matched {
            return false;
        }
    }
    true
}

pub(crate) fn find_ancestor_container_dims(
    dom: &DomArena,
    node_idx: u32,
) -> (Option<f32>, Option<f32>) {
    if dom.active_container_count == 0 {
        return (None, None);
    }
    let mut cur = dom.slots[node_idx as usize].parent();
    while let Some(anc_idx) = cur {
        let slot = &dom.slots[anc_idx as usize];
        if !slot.is_alive() {
            break;
        }
        let dims = dom.slot_container_size(anc_idx);
        if dims.0.is_some() || dims.1.is_some() {
            return dims;
        }
        cur = slot.parent();
    }
    (None, None)
}

pub(super) fn contains_var_call(s: &str) -> bool {
    s.as_bytes().windows(4).any(|w| {
        w[0].eq_ignore_ascii_case(&b'v')
            && w[1].eq_ignore_ascii_case(&b'a')
            && w[2].eq_ignore_ascii_case(&b'r')
            && w[3] == b'('
    })
}

/// HTML default display fallback matching browser / KRui semantics when no rule sets `display`.
pub(crate) fn default_display_for_tag(tag_lower: &str) -> DisplayMode {
    match tag_lower {
        "head" | "meta" | "link" | "base" | "script" | "noscript" | "style" | "title"
        | "template" => DisplayMode::None,
        "span" | "b" | "strong" | "em" | "i" | "small" | "mark" | "sub" | "sup" | "kbd"
        | "samp" | "var" | "u" | "s" | "q" | "cite" | "dfn" | "abbr" | "time" | "data"
        | "output" | "code" | "a" | "wbr" | "label" => DisplayMode::Inline,
        "button" => DisplayMode::InlineFlex,
        "input" | "select" | "textarea" | "img" | "canvas" | "video" | "svg" | "progress"
        | "meter" => DisplayMode::InlineBlock,
        "html" | "body" | "div" | "section" | "header" | "footer" | "main" | "nav" | "aside"
        | "article" | "hgroup" | "address" | "search" | "dialog" | "details" | "summary"
        | "menu" | "form" | "fieldset" | "legend" | "p" | "h1" | "h2" | "h3" | "h4" | "h5"
        | "h6" | "ul" | "ol" | "li" | "dl" | "dt" | "dd" | "figure" | "figcaption"
        | "blockquote" | "pre" | "table" | "thead" | "tbody" | "tfoot" | "tr" | "th" | "td"
        | "hr" => DisplayMode::Block,
        _ => DisplayMode::Inline,
    }
}
