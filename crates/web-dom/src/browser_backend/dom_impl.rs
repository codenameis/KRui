//! [`DomBackend`] trait implementation for [`BrowserDomBackend`].

use super::BrowserDomBackend;
use crate::backend::{DomBackend, DomEventCallback, DomEventKind, DomNodeId, ListenerId};
use crate::browser_canvas2d::{canvas_logical_size, render_canvas_commands, CanvasBinding};
use crate::browser_events::attach_listener;
use crate::browser_svg::{populate_svg_children, SVG_NS};
use crate::browser_svg_fetch::load_svg_src;
use crate::ua_css::{replace_inline_asset_token, rewrite_inline_asset_urls};
use krui_style::ColorSchemePreference;
use krui_ui_types::{CanvasCommand, Size, SvgVectorTemplate};
use std::rc::Rc;
use wasm_bindgen::JsCast;

impl DomBackend for BrowserDomBackend {
    fn create_element(&mut self, tag: &str) -> DomNodeId {
        let safe_tag = if tag.is_empty() { "div" } else { tag };
        let node = self
            .document
            .create_element(safe_tag)
            .or_else(|_| self.document.create_element("div"))
            .map_or_else(|_| self.create_fallback_node(), JsCast::unchecked_into);
        self.alloc_entry(node)
    }

    fn create_svg_element(&mut self, tag: &str) -> DomNodeId {
        let node = self
            .document
            .create_element_ns(Some(SVG_NS), tag)
            .map_or_else(|_| self.create_fallback_node(), JsCast::unchecked_into);
        self.alloc_entry(node)
    }

    fn create_text(&mut self, text: &str) -> DomNodeId {
        let node = self.document.create_text_node(text).unchecked_into();
        self.alloc_entry(node)
    }

    fn create_comment(&mut self, data: &str) -> DomNodeId {
        let node = self.document.create_comment(data).unchecked_into();
        self.alloc_entry(node)
    }

    fn append_child(&mut self, parent: Option<DomNodeId>, child: DomNodeId) {
        let Some(child_node) = self.nodes.get(&child).map(|e| e.node.clone()) else {
            return;
        };
        let Some(parent_node) = self.parent_node(parent) else {
            return;
        };
        drop(parent_node.append_child(&child_node));
    }

    fn insert_before(
        &mut self,
        parent: Option<DomNodeId>,
        child: DomNodeId,
        anchor: DomNodeId,
    ) -> bool {
        let Some(child_node) = self.nodes.get(&child).map(|e| e.node.clone()) else {
            return false;
        };
        let Some(anchor_node) = self.nodes.get(&anchor).map(|e| e.node.clone()) else {
            return false;
        };
        let Some(parent_node) = self.parent_node(parent) else {
            return false;
        };
        if anchor_node.parent_node().as_ref() != Some(parent_node) {
            return false;
        }
        parent_node
            .insert_before(&child_node, Some(&anchor_node))
            .is_ok()
    }

    fn remove_node(&mut self, id: DomNodeId) {
        self.svg_fetch.borrow_mut().remove_node(id);
        let Some(mut entry) = self.nodes.remove(&id) else {
            return;
        };
        entry.listeners.clear();
        entry.canvas = None;
        if let Some(url) = entry.blob_url.take() {
            drop(web_sys::Url::revoke_object_url(&url));
        }
        if let Some(parent) = entry.node.parent_node() {
            drop(parent.remove_child(&entry.node));
        }
    }

    fn set_text(&mut self, id: DomNodeId, text: &str) {
        let Some(entry) = self.nodes.get(&id) else {
            return;
        };
        if entry.node.text_content().as_deref() != Some(text) {
            entry.node.set_text_content(Some(text));
        }
    }

    fn set_attr(&mut self, id: DomNodeId, name: &str, value: &str) {
        if let Some(el) = self.element_by_id(id) {
            drop(el.set_attribute(name, value));
        }
    }

    fn remove_attr(&mut self, id: DomNodeId, name: &str) {
        if let Some(el) = self.element_by_id(id) {
            drop(el.remove_attribute(name));
        }
    }

    fn set_classes(&mut self, id: DomNodeId, classes: &[&str]) {
        if let Some(el) = self.element_by_id(id) {
            if el.namespace_uri().as_deref() == Some(SVG_NS) {
                drop(el.set_attribute("class", &classes.join(" ")));
            } else {
                el.set_class_name(&classes.join(" "));
            }
        }
    }

    fn toggle_class(&mut self, id: DomNodeId, class_name: &str, enabled: bool) {
        if let Some(el) = self.element_by_id(id) {
            let list = el.class_list();
            if enabled {
                drop(list.add_1(class_name));
            } else {
                drop(list.remove_1(class_name));
            }
        }
    }

    fn set_inline_style(&mut self, id: DomNodeId, css_text: &str) {
        if let Some(el) = self.element_by_id(id) {
            drop(el.set_attribute("style", css_text));
        }
    }

    fn set_style_property(&mut self, id: DomNodeId, prop: &str, value: &str) {
        let Some(entry) = self.nodes.get(&id) else {
            return;
        };
        if let Some(html) = entry.node.dyn_ref::<web_sys::HtmlElement>() {
            drop(html.style().set_property(prop, value));
        } else if let Some(svg) = entry.node.dyn_ref::<web_sys::SvgElement>() {
            drop(svg.style().set_property(prop, value));
        }
    }

    fn set_input_value(&mut self, id: DomNodeId, value: &str) {
        let Some(entry) = self.nodes.get(&id) else {
            return;
        };
        if entry.is_composing.get() {
            return;
        }
        if let Some(inp) = entry.node.dyn_ref::<web_sys::HtmlInputElement>() {
            if inp.value() != value {
                inp.set_value(value);
            }
        } else if let Some(ta) = entry.node.dyn_ref::<web_sys::HtmlTextAreaElement>() {
            if ta.value() != value {
                ta.set_value(value);
            }
        } else if let Some(sel) = entry.node.dyn_ref::<web_sys::HtmlSelectElement>() {
            if sel.value() != value {
                sel.set_value(value);
            }
        }
    }

    fn set_checked(&mut self, id: DomNodeId, checked: bool) {
        if let Some(inp) = self
            .nodes
            .get(&id)
            .and_then(|e| e.node.dyn_ref::<web_sys::HtmlInputElement>())
        {
            if inp.checked() != checked {
                inp.set_checked(checked);
            }
        }
    }

    fn set_disabled(&mut self, id: DomNodeId, disabled: bool) {
        let Some(entry) = self.nodes.get(&id) else {
            return;
        };
        if let Some(el) = entry.node.dyn_ref::<web_sys::HtmlButtonElement>() {
            el.set_disabled(disabled);
        } else if let Some(el) = entry.node.dyn_ref::<web_sys::HtmlInputElement>() {
            el.set_disabled(disabled);
        } else if let Some(el) = entry.node.dyn_ref::<web_sys::HtmlSelectElement>() {
            el.set_disabled(disabled);
        } else if let Some(el) = entry.node.dyn_ref::<web_sys::HtmlTextAreaElement>() {
            el.set_disabled(disabled);
        } else if let Some(el) = entry.node.dyn_ref::<web_sys::Element>() {
            if disabled {
                drop(el.set_attribute("disabled", "true"));
            } else {
                drop(el.remove_attribute("disabled"));
            }
        }
    }

    fn set_select_options(&mut self, id: DomNodeId, options: &[(String, String, bool)]) {
        let Some(sel) = self
            .nodes
            .get(&id)
            .and_then(|e| e.node.dyn_ref::<web_sys::HtmlSelectElement>())
        else {
            return;
        };
        sel.set_inner_html("");
        for (val, label, selected) in options {
            if let Some(opt) = self
                .document
                .create_element("option")
                .ok()
                .and_then(|e| e.dyn_into::<web_sys::HtmlOptionElement>().ok())
            {
                opt.set_value(val);
                opt.set_text_content(Some(label));
                opt.set_selected(*selected);
                drop(sel.append_child(&opt));
            }
        }
    }

    fn set_svg_template(&mut self, id: DomNodeId, template: &SvgVectorTemplate) {
        let _ = self.svg_fetch.borrow_mut().bump_seq(id);
        if let Some(el) = self.element_by_id(id) {
            populate_svg_children(&self.document, &el, template);
        }
    }

    fn set_svg_src(&mut self, id: DomNodeId, src: &str) {
        if let Some(el) = self.element_by_id(id) {
            load_svg_src(&self.document, &self.svg_fetch, id, &el, src);
        }
    }

    fn set_image_bytes(&mut self, id: DomNodeId, mime: &str, bytes: &[u8]) {
        let Some(url) = self.create_blob_url(mime, bytes) else {
            return;
        };
        let Some(entry) = self.nodes.get_mut(&id) else {
            drop(web_sys::Url::revoke_object_url(&url));
            return;
        };
        if let Some(old) = entry.blob_url.replace(url.clone()) {
            drop(web_sys::Url::revoke_object_url(&old));
        }
        if let Some(img) = entry.node.dyn_ref::<web_sys::HtmlImageElement>() {
            img.set_src(&url);
        }
    }

    fn register_embedded_font(&mut self, key: &str, bytes: &[u8]) {
        if self.font_blob_urls.contains_key(key) {
            return;
        }
        let mime = if key.ends_with(".woff2") {
            "font/woff2"
        } else if key.ends_with(".otf") {
            "font/otf"
        } else {
            "font/ttf"
        };
        if let Some(url) = self.create_blob_url(mime, bytes) {
            for style_el in &self.style_elements {
                if let Some(css) = style_el.text_content() {
                    let updated = replace_inline_asset_token(&css, key, &url);
                    if updated != css {
                        style_el.set_text_content(Some(&updated));
                    }
                }
            }
            self.font_blob_urls.insert(key.to_string(), url);
        }
    }

    fn inject_stylesheet(&mut self, css: &str, _is_ua: bool) {
        let resolved = rewrite_inline_asset_urls(css, &self.font_blob_urls);
        let Ok(style_el) = self.document.create_element("style") else {
            return;
        };
        style_el.set_text_content(Some(&resolved));
        if let Some(head) = self.document.head() {
            drop(head.append_child(&style_el));
        } else if let Some(doc_el) = self.document.document_element() {
            drop(doc_el.append_child(&style_el));
        }
        self.style_elements.push(style_el);
    }

    fn set_color_scheme_preference(&mut self, pref: ColorSchemePreference) {
        let Some(root) = self.document.document_element() else {
            return;
        };
        let val = match pref {
            ColorSchemePreference::System => "system",
            ColorSchemePreference::Light => "light",
            ColorSchemePreference::Dark => "dark",
        };
        drop(root.set_attribute("data-krui-scheme", val));
    }

    fn set_animations_paused(&mut self, paused: bool) {
        let Some(root) = self.document.document_element() else {
            return;
        };
        if paused {
            drop(root.set_attribute("data-krui-anim-paused", "true"));
        } else {
            drop(root.remove_attribute("data-krui-anim-paused"));
        }
    }

    fn add_event_listener(
        &mut self,
        id: DomNodeId,
        kind: DomEventKind,
        handler: DomEventCallback,
    ) -> ListenerId {
        let lid = ListenerId(self.next_listener_id);
        self.next_listener_id = self.next_listener_id.saturating_add(1);
        let Some(entry) = self.nodes.get_mut(&id) else {
            return lid;
        };
        if let Some(reg) = attach_listener(
            lid,
            &entry.node,
            Rc::clone(&entry.is_composing),
            Rc::clone(&entry.pointer_positions),
            Rc::clone(&entry.last_tap),
            kind,
            handler,
        ) {
            entry.listeners.push(reg);
        }
        lid
    }

    fn remove_event_listener(&mut self, id: DomNodeId, listener_id: ListenerId) {
        if let Some(entry) = self.nodes.get_mut(&id) {
            entry.listeners.retain(|l| l.id != listener_id);
        }
    }

    fn canvas_logical_size(&self, id: DomNodeId) -> Size {
        self.nodes
            .get(&id)
            .and_then(|e| {
                let canvas = e.node.dyn_ref::<web_sys::HtmlCanvasElement>()?;
                Some(match e.canvas.as_ref() {
                    Some(b) => b.logical_size(canvas),
                    None => canvas_logical_size(canvas),
                })
            })
            .unwrap_or_else(|| Size::new(1.0, 1.0))
    }

    fn attach_canvas_resize_observer(&mut self, id: DomNodeId, on_resize: Rc<dyn Fn()>) {
        let Some(entry) = self.nodes.get_mut(&id) else {
            return;
        };
        if entry.canvas.is_some() {
            return;
        }
        if let Some(canvas) = entry.node.dyn_ref::<web_sys::HtmlCanvasElement>().cloned() {
            entry.canvas = CanvasBinding::new(canvas, on_resize);
        }
    }

    fn submit_canvas_commands(&mut self, id: DomNodeId, size: Size, commands: &[CanvasCommand]) {
        if let Some(entry) = self.nodes.get(&id) {
            if let Some(canvas) = entry.node.dyn_ref::<web_sys::HtmlCanvasElement>() {
                render_canvas_commands(canvas, entry.canvas.as_ref(), size, commands);
            }
        }
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}
