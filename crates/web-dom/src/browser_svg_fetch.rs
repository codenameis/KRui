//! Browser-native `<svg src="...">` asynchronous `fetch()`, shared cache, and XML allowlist sanitizer.

use crate::backend::DomNodeId;
use crate::browser_svg::SVG_NS;
use krui_ui_types::decode_svg_data_uri;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{spawn_local, JsFuture};

const MAX_REMOTE_SVG_CHARS: usize = 2 * 1024 * 1024;
const ROOT_SVG_ATTRS: [&str; 7] = [
    "viewBox",
    "fill",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "fill-rule",
];
const ALLOWED_TAGS: [&str; 13] = [
    "g",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polygon",
    "polyline",
    "defs",
    "lineargradient",
    "radialgradient",
    "stop",
    "clippath",
];
const ALLOWED_ATTRS: [&str; 29] = [
    "d",
    "x",
    "y",
    "width",
    "height",
    "rx",
    "ry",
    "cx",
    "cy",
    "r",
    "x1",
    "y1",
    "x2",
    "y2",
    "points",
    "fill",
    "fill-rule",
    "fill-opacity",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-opacity",
    "opacity",
    "transform",
    "offset",
    "stop-color",
];

#[derive(Default)]
pub(super) struct SvgFetchState {
    cached: HashMap<String, String>,
    in_flight: HashMap<String, Vec<(DomNodeId, web_sys::Element, u64)>>,
    req_seq: HashMap<DomNodeId, u64>,
}

impl SvgFetchState {
    pub(super) fn bump_seq(&mut self, id: DomNodeId) -> u64 {
        let next = self.req_seq.get(&id).copied().unwrap_or(0).wrapping_add(1);
        self.req_seq.insert(id, next);
        next
    }

    pub(super) fn remove_node(&mut self, id: DomNodeId) {
        self.req_seq.remove(&id);
    }
}

pub(super) fn load_svg_src(
    doc: &web_sys::Document,
    state: &Rc<RefCell<SvgFetchState>>,
    id: DomNodeId,
    target: &web_sys::Element,
    src: &str,
) {
    let trimmed = src.trim();
    let seq = state.borrow_mut().bump_seq(id);
    if trimmed.is_empty() {
        clear_svg_element(target);
        return;
    }
    if let Some(inline_xml) = decode_svg_data_uri(trimmed) {
        apply_sanitized_svg_xml(doc, target, &inline_xml);
        return;
    }
    let cached = state.borrow().cached.get(trimmed).cloned();
    if let Some(xml) = cached {
        apply_sanitized_svg_xml(doc, target, &xml);
        return;
    }
    let url = trimmed.to_string();
    let should_fetch = {
        let mut st = state.borrow_mut();
        let waiters = st.in_flight.entry(url.clone()).or_default();
        let first = waiters.is_empty();
        waiters.push((id, target.clone(), seq));
        first
    };
    if !should_fetch {
        return;
    }
    let doc_clone = doc.clone();
    let state_clone = Rc::clone(state);
    spawn_local(async move {
        let fetched = fetch_svg_text(&url).await;
        let waiters = state_clone
            .borrow_mut()
            .in_flight
            .remove(&url)
            .unwrap_or_default();
        if let Some(xml) = fetched {
            state_clone.borrow_mut().cached.insert(url, xml.clone());
            for (nid, el, expected_seq) in waiters {
                if state_clone.borrow().req_seq.get(&nid).copied() == Some(expected_seq) {
                    apply_sanitized_svg_xml(&doc_clone, &el, &xml);
                }
            }
        }
    });
}

async fn fetch_svg_text(url: &str) -> Option<String> {
    let window = web_sys::window()?;
    let resp_val = JsFuture::from(window.fetch_with_str(url)).await.ok()?;
    let resp: web_sys::Response = resp_val.dyn_into().ok()?;
    if !resp.ok() {
        return None;
    }
    let text_promise = resp.text().ok()?;
    let text_val = JsFuture::from(text_promise).await.ok()?;
    let text = text_val.as_string()?;
    if text.len() > MAX_REMOTE_SVG_CHARS {
        return None;
    }
    Some(text)
}

fn clear_svg_element(svg: &web_sys::Element) {
    svg.set_inner_html("");
    for attr in ROOT_SVG_ATTRS {
        let _ = svg.remove_attribute(attr);
    }
}

fn apply_sanitized_svg_xml(doc: &web_sys::Document, target: &web_sys::Element, xml: &str) {
    let Ok(parser) = web_sys::DomParser::new() else {
        return;
    };
    let Ok(parsed_doc) = parser.parse_from_string(xml, web_sys::SupportedType::ImageSvgXml) else {
        return;
    };
    let Some(parsed_root) = parsed_doc.document_element() else {
        return;
    };
    if !parsed_root.tag_name().eq_ignore_ascii_case("svg") {
        return;
    }
    clear_svg_element(target);
    apply_root_presentation_attrs(target, &parsed_root);
    let mut cur = parsed_root.first_element_child();
    while let Some(child) = cur {
        cur = child.next_element_sibling();
        if let Some(sanitized) = sanitize_svg_subtree(doc, &child, 0) {
            let _ = target.append_child(&sanitized);
        }
    }
}

fn apply_root_presentation_attrs(target: &web_sys::Element, parsed_root: &web_sys::Element) {
    if let Some(vb) = parsed_root
        .get_attribute("viewBox")
        .or_else(|| parsed_root.get_attribute("viewbox"))
    {
        let _ = target.set_attribute("viewBox", &vb);
    } else if let (Some(w), Some(h)) = (
        parsed_root
            .get_attribute("width")
            .and_then(|s| parse_px(&s)),
        parsed_root
            .get_attribute("height")
            .and_then(|s| parse_px(&s)),
    ) {
        let _ = target.set_attribute("viewBox", &format!("0 0 {w} {h}"));
    }
    for attr in &ROOT_SVG_ATTRS[1..] {
        if let Some(val) = parsed_root.get_attribute(attr) {
            let _ = target.set_attribute(attr, &val);
        }
    }
    if parsed_root.get_attribute("fill").is_none() && parsed_root.get_attribute("stroke").is_none()
    {
        let _ = target.set_attribute("fill", "currentColor");
    }
}

fn parse_px(raw: &str) -> Option<f32> {
    raw.trim()
        .strip_suffix("px")
        .unwrap_or(raw.trim())
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
}

fn sanitize_svg_subtree(
    doc: &web_sys::Document,
    src: &web_sys::Element,
    depth: usize,
) -> Option<web_sys::Element> {
    if depth > 32 {
        return None;
    }
    let tag_lower = src.tag_name().to_ascii_lowercase();
    let canonical = ALLOWED_TAGS
        .iter()
        .copied()
        .find(|allowed| *allowed == tag_lower)?;
    let out = doc.create_element_ns(Some(SVG_NS), canonical).ok()?;
    let attrs = src.attributes();
    for i in 0..attrs.length() {
        let Some(attr) = attrs.item(i) else {
            continue;
        };
        let name = attr.name();
        if is_safe_svg_attr(&name) {
            let _ = out.set_attribute(&name, &attr.value());
        }
    }
    let mut cur = src.first_element_child();
    while let Some(kid) = cur {
        cur = kid.next_element_sibling();
        if let Some(clean_kid) = sanitize_svg_subtree(doc, &kid, depth + 1) {
            let _ = out.append_child(&clean_kid);
        }
    }
    Some(out)
}

fn is_safe_svg_attr(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ALLOWED_ATTRS.contains(&lower.as_str())
        || matches!(
            lower.as_str(),
            "stop-opacity"
                | "id"
                | "gradientunits"
                | "gradienttransform"
                | "stroke-miterlimit"
                | "vector-effect"
        )
}
