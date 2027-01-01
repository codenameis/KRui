//! Browser-native `<svg src="...">` asynchronous `fetch()`, shared cache, and XML allowlist sanitizer.

use crate::backend::DomNodeId;
use crate::browser_svg::SVG_NS;
use crate::svg_attr_policy::{is_safe_svg_attr_value, rewrite_svg_url_refs};
use krui_ui_types::decode_svg_data_uri;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{JsFuture, spawn_local};

const MAX_REMOTE_SVG_CHARS: usize = 2 * 1024 * 1024;
const MAX_CACHED_SVGS: usize = 128;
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
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
];
const ALLOWED_ATTRS: [&str; 30] = [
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
    "clip-path",
];

type SvgWaiter = (DomNodeId, web_sys::Element, u64);
type InFlightSvgFetch = (u64, Vec<SvgWaiter>);

#[derive(Default)]
pub(super) struct SvgFetchState {
    cached: HashMap<String, String>,
    in_flight: HashMap<String, InFlightSvgFetch>,
    abort_controllers: HashMap<String, (u64, web_sys::AbortController)>,
    req_seq: HashMap<DomNodeId, u64>,
    next_fetch_id: u64,
    next_scope_id: u64,
}

impl SvgFetchState {
    pub(super) fn bump_seq(&mut self, id: DomNodeId) -> u64 {
        let next = self.req_seq.get(&id).copied().unwrap_or(0).wrapping_add(1);
        self.req_seq.insert(id, next);
        next
    }

    pub(super) fn next_scope_prefix(&mut self) -> String {
        self.next_scope_id = self.next_scope_id.wrapping_add(1);
        format!("krui-svg-{}-", self.next_scope_id)
    }

    pub(super) fn detach_waiters(&mut self, id: DomNodeId) {
        let mut emptied = Vec::new();
        self.in_flight.retain(|url, (_, waiters)| {
            waiters.retain(|(wid, _, _)| *wid != id);
            if waiters.is_empty() {
                emptied.push(url.clone());
                false
            } else {
                true
            }
        });
        for url in emptied {
            if let Some((_, ctrl)) = self.abort_controllers.remove(&url) {
                ctrl.abort();
            }
        }
    }

    pub(super) fn remove_node(&mut self, id: DomNodeId) {
        self.req_seq.remove(&id);
        self.detach_waiters(id);
    }

    pub(super) fn abort_all(&mut self) {
        for (_, (_, ctrl)) in self.abort_controllers.drain() {
            ctrl.abort();
        }
        self.in_flight.clear();
        self.req_seq.clear();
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
    let seq = {
        let mut st = state.borrow_mut();
        st.detach_waiters(id);
        st.bump_seq(id)
    };
    if trimmed.is_empty() {
        clear_svg_element(target);
        return;
    }
    if trimmed.len() <= MAX_REMOTE_SVG_CHARS {
        if let Some(inline_xml) = decode_svg_data_uri(trimmed) {
            if inline_xml.len() <= MAX_REMOTE_SVG_CHARS {
                let prefix = state.borrow_mut().next_scope_prefix();
                apply_sanitized_svg_xml(doc, target, &inline_xml, &prefix);
            }
            return;
        }
    } else if trimmed.starts_with("data:") {
        clear_svg_element(target);
        return;
    }
    let cached = state.borrow().cached.get(trimmed).cloned();
    if let Some(xml) = cached {
        let prefix = state.borrow_mut().next_scope_prefix();
        apply_sanitized_svg_xml(doc, target, &xml, &prefix);
        return;
    }
    let url = trimmed.to_string();
    let (fetch_id, controller_opt) = {
        let mut st = state.borrow_mut();
        if let Some((_, waiters)) = st.in_flight.get_mut(&url) {
            waiters.push((id, target.clone(), seq));
            return;
        }
        let fetch_id = st.next_fetch_id.wrapping_add(1);
        st.next_fetch_id = fetch_id;
        st.in_flight
            .insert(url.clone(), (fetch_id, vec![(id, target.clone(), seq)]));
        let ctrl = web_sys::AbortController::new().ok();
        if let Some(c) = &ctrl {
            st.abort_controllers
                .insert(url.clone(), (fetch_id, c.clone()));
        }
        (fetch_id, ctrl)
    };
    let doc_clone = doc.clone();
    let state_clone = Rc::clone(state);
    spawn_local(async move {
        let fetched = fetch_svg_text(&url, controller_opt.as_ref()).await;
        let waiters = {
            let mut st = state_clone.borrow_mut();
            if st
                .abort_controllers
                .get(&url)
                .is_some_and(|(fid, _)| *fid == fetch_id)
            {
                st.abort_controllers.remove(&url);
            }
            if st
                .in_flight
                .get(&url)
                .is_some_and(|(fid, _)| *fid == fetch_id)
            {
                st.in_flight
                    .remove(&url)
                    .map(|(_, w)| w)
                    .unwrap_or_default()
            } else {
                Vec::new()
            }
        };
        if let Some(xml) = fetched {
            {
                let mut st = state_clone.borrow_mut();
                if st.cached.len() >= MAX_CACHED_SVGS
                    && let Some(evict) = st.cached.keys().next().cloned()
                {
                    st.cached.remove(&evict);
                }
                st.cached.insert(url, xml.clone());
            }
            for (nid, el, expected_seq) in waiters {
                let matches = state_clone.borrow().req_seq.get(&nid).copied() == Some(expected_seq);
                if matches {
                    let prefix = state_clone.borrow_mut().next_scope_prefix();
                    apply_sanitized_svg_xml(&doc_clone, &el, &xml, &prefix);
                }
            }
        }
    });
}

async fn fetch_svg_text(
    url: &str,
    controller: Option<&web_sys::AbortController>,
) -> Option<String> {
    let window = web_sys::window()?;
    let init = web_sys::RequestInit::new();
    if let Some(ctrl) = controller {
        init.set_signal(Some(&ctrl.signal()));
    }
    let resp_val = JsFuture::from(window.fetch_with_str_and_init(url, &init))
        .await
        .ok()?;
    let resp: web_sys::Response = resp_val.dyn_into().ok()?;
    if !resp.ok() {
        return None;
    }
    if let Ok(Some(len_str)) = resp.headers().get("content-length")
        && let Ok(len) = len_str.trim().parse::<u64>()
        && len > MAX_REMOTE_SVG_CHARS as u64
    {
        if let Some(ctrl) = controller {
            ctrl.abort();
        }
        return None;
    }
    let body = resp.body()?;
    let reader: web_sys::ReadableStreamDefaultReader = body.get_reader().dyn_into().ok()?;
    let mut bytes = Vec::new();
    loop {
        let chunk_val = JsFuture::from(reader.read()).await.ok()?;
        let done = js_sys::Reflect::get(&chunk_val, &wasm_bindgen::JsValue::from_str("done"))
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        if done {
            break;
        }
        let val =
            js_sys::Reflect::get(&chunk_val, &wasm_bindgen::JsValue::from_str("value")).ok()?;
        let chunk = js_sys::Uint8Array::new(&val);
        let chunk_len = chunk.length() as usize;
        if bytes.len().saturating_add(chunk_len) > MAX_REMOTE_SVG_CHARS {
            drop(reader.cancel());
            if let Some(ctrl) = controller {
                ctrl.abort();
            }
            return None;
        }
        let prev_len = bytes.len();
        bytes.resize(prev_len + chunk_len, 0);
        chunk.copy_to(&mut bytes[prev_len..]);
    }
    String::from_utf8(bytes).ok()
}

fn clear_svg_element(svg: &web_sys::Element) {
    svg.set_inner_html("");
    for attr in ROOT_SVG_ATTRS {
        drop(svg.remove_attribute(attr));
    }
}

fn apply_sanitized_svg_xml(
    doc: &web_sys::Document,
    target: &web_sys::Element,
    xml: &str,
    scope_prefix: &str,
) {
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
    apply_root_presentation_attrs(target, &parsed_root, scope_prefix);
    let mut cur = parsed_root.first_element_child();
    while let Some(child) = cur {
        cur = child.next_element_sibling();
        if let Some(sanitized) = sanitize_svg_subtree(doc, &child, 0, scope_prefix) {
            drop(target.append_child(&sanitized));
        }
    }
}

fn apply_root_presentation_attrs(
    target: &web_sys::Element,
    parsed_root: &web_sys::Element,
    scope_prefix: &str,
) {
    if let Some(vb) = parsed_root
        .get_attribute("viewBox")
        .or_else(|| parsed_root.get_attribute("viewbox"))
    {
        drop(target.set_attribute("viewBox", &vb));
    } else if let (Some(w), Some(h)) = (
        parsed_root
            .get_attribute("width")
            .and_then(|s| parse_px(&s)),
        parsed_root
            .get_attribute("height")
            .and_then(|s| parse_px(&s)),
    ) {
        drop(target.set_attribute("viewBox", &format!("0 0 {w} {h}")));
    }
    for attr in &ROOT_SVG_ATTRS[1..] {
        if let Some(val) = parsed_root.get_attribute(attr)
            && is_safe_svg_attr_value(&val)
        {
            let scoped = rewrite_svg_url_refs(&val, scope_prefix);
            drop(target.set_attribute(attr, &scoped));
        }
    }
    if parsed_root.get_attribute("fill").is_none() && parsed_root.get_attribute("stroke").is_none()
    {
        drop(target.set_attribute("fill", "currentColor"));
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
    scope_prefix: &str,
) -> Option<web_sys::Element> {
    if depth > 32 {
        return None;
    }
    let tag_lower = src.tag_name().to_ascii_lowercase();
    let canonical = ALLOWED_TAGS
        .iter()
        .copied()
        .find(|allowed| allowed.eq_ignore_ascii_case(&tag_lower))?;
    let out = doc.create_element_ns(Some(SVG_NS), canonical).ok()?;
    let attrs = src.attributes();
    for i in 0..attrs.length() {
        let Some(attr) = attrs.item(i) else {
            continue;
        };
        let name = attr.name();
        let val = attr.value();
        if is_safe_svg_attr(&name) && is_safe_svg_attr_value(&val) {
            let scoped = if name.eq_ignore_ascii_case("id") {
                format!("{scope_prefix}{}", val.trim())
            } else {
                rewrite_svg_url_refs(&val, scope_prefix)
            };
            drop(out.set_attribute(&name, &scoped));
        }
    }
    let mut cur = src.first_element_child();
    while let Some(kid) = cur {
        cur = kid.next_element_sibling();
        if let Some(clean_kid) = sanitize_svg_subtree(doc, &kid, depth + 1, scope_prefix) {
            drop(out.append_child(&clean_kid));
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
