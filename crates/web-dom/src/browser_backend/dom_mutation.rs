//! [`DomBackend`] trait implementation for [`BrowserDomBackend`].

use super::BrowserDomBackend;
use crate::backend::{
    DeferredDomEffect, DomBackend, DomEventCallback, DomEventKind, DomNodeId, EffectDispatchMode,
    ListenerId,
};
use crate::browser_canvas2d::{CanvasBinding, canvas_logical_size, render_canvas_commands};
use crate::browser_events::{
    attach_base_ime_tracker, attach_listener, set_input_value_preserving_caret,
};
use crate::browser_svg::{SVG_NS, populate_svg_children};
use crate::browser_svg_fetch::load_svg_src;
use crate::ua_css::{replace_inline_asset_token, rewrite_inline_asset_urls};
use krui_style::ColorSchemePreference;
use krui_ui_types::{CanvasCommand, Size, SvgVectorTemplate};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;

impl DomBackend for BrowserDomBackend {
    fn create_element(&mut self, tag: &str) -> DomNodeId {
        let safe_tag = if tag.is_empty() { "div" } else { tag };
        let node: web_sys::Node = self
            .document
            .create_element(safe_tag)
            .or_else(|_| self.document.create_element("div"))
            .map_or_else(|_| self.create_fallback_node(), JsCast::unchecked_into);
        let id = self.alloc_entry(node, false);
        if (safe_tag.eq_ignore_ascii_case("input") || safe_tag.eq_ignore_ascii_case("textarea"))
            && let Some(entry) = self.nodes.get_mut(&id)
        {
            let ime = entry.ensure_ime();
            if let Some(reg) = attach_base_ime_tracker(&entry.node, ime) {
                entry.listeners.push(reg);
                entry.has_base_ime_tracker = true;
            }
        }
        id
    }

    fn create_svg_element(&mut self, tag: &str) -> DomNodeId {
        let node = self
            .document
            .create_element_ns(Some(SVG_NS), tag)
            .map_or_else(|_| self.create_fallback_node(), JsCast::unchecked_into);
        self.alloc_entry(node, true)
    }

    fn create_text(&mut self, text: &str) -> DomNodeId {
        let node = self.document.create_text_node(text).unchecked_into();
        let id = self.alloc_entry(node, false);
        if let Some(entry) = self.nodes.get_mut(&id) {
            entry.last_text = Some(text.to_owned());
        }
        id
    }

    fn create_comment(&mut self, data: &str) -> DomNodeId {
        let node = self.document.create_comment(data).unchecked_into();
        self.alloc_entry(node, false)
    }

    fn set_effect_dispatch_mode(&mut self, mode: EffectDispatchMode) {
        self.effect_mode = mode;
    }

    fn drain_deferred_effects(&mut self) -> Vec<DeferredDomEffect> {
        std::mem::take(&mut self.deferred_effects)
    }

    fn append_child(&mut self, parent: Option<DomNodeId>, child: DomNodeId) {
        let Some(child_node) = self.nodes.get(&child).map(|e| e.node.clone()) else {
            return;
        };
        let Some(parent_node) = self.parent_node(parent).cloned() else {
            return;
        };
        let old_parent = self.nodes.get(&child).and_then(|e| e.parent);
        if let Some(op) = old_parent
            && old_parent != parent
            && let Some(old_entry) = self.nodes.get_mut(&op)
        {
            old_entry.children.retain(|&c| c != child);
        }
        if let Some(c_entry) = self.nodes.get_mut(&child) {
            c_entry.parent = parent;
        }
        if let Some(pid) = parent
            && let Some(p_entry) = self.nodes.get_mut(&pid)
        {
            p_entry.children.retain(|&c| c != child);
            p_entry.children.push(child);
        }
        self.run_or_defer(move || {
            drop(parent_node.append_child(&child_node));
        });
    }

    fn insert_before(
        &mut self,
        parent: Option<DomNodeId>,
        child: DomNodeId,
        anchor: DomNodeId,
    ) -> bool {
        if child == anchor {
            return false;
        }
        let Some(child_node) = self.nodes.get(&child).map(|e| e.node.clone()) else {
            return false;
        };
        let Some(anchor_node) = self.nodes.get(&anchor).map(|e| e.node.clone()) else {
            return false;
        };
        let Some(parent_node) = self.parent_node(parent).cloned() else {
            return false;
        };
        if anchor_node.parent_node().as_ref() != Some(&parent_node) {
            return false;
        }
        let mut cursor = Some(parent_node.clone());
        while let Some(cur) = cursor {
            if cur == child_node {
                return false;
            }
            cursor = cur.parent_node();
        }
        let old_parent = self.nodes.get(&child).and_then(|e| e.parent);
        if let Some(op) = old_parent
            && let Some(old_entry) = self.nodes.get_mut(&op)
        {
            old_entry.children.retain(|&c| c != child);
        }
        if let Some(c_entry) = self.nodes.get_mut(&child) {
            c_entry.parent = parent;
        }
        if let Some(pid) = parent
            && let Some(p_entry) = self.nodes.get_mut(&pid)
        {
            p_entry.children.retain(|&c| c != child);
            p_entry.children.push(child);
        }
        self.run_or_defer(move || {
            drop(parent_node.insert_before(&child_node, Some(&anchor_node)));
        });
        true
    }

    fn remove_node(&mut self, id: DomNodeId) {
        let old_parent = self.nodes.get(&id).and_then(|e| e.parent);
        if let Some(op) = old_parent
            && let Some(p_entry) = self.nodes.get_mut(&op)
        {
            p_entry.children.retain(|&c| c != id);
        }
        let mut stack = vec![id];
        let mut removed = Vec::new();
        {
            let mut fetch = self.svg_fetch.borrow_mut();
            while let Some(cur) = stack.pop() {
                fetch.remove_node(cur);
                if let Some(mut entry) = self.nodes.remove(&cur) {
                    stack.append(&mut entry.children);
                    removed.push((cur == id, entry));
                }
            }
        }
        if removed.is_empty() {
            return;
        }
        self.run_or_defer(move || {
            for (is_root, mut entry) in removed {
                entry.listeners.clear();
                entry.canvas = None;
                if is_root && let Some(parent) = entry.node.parent_node() {
                    drop(parent.remove_child(&entry.node));
                }
                if let Some(slot) = entry.blob_url.take()
                    && let Some(u) = slot.borrow_mut().take()
                {
                    drop(web_sys::Url::revoke_object_url(&u));
                }
            }
        });
    }

    fn clear_node_listeners(&mut self, id: DomNodeId) {
        self.svg_fetch.borrow_mut().remove_node(id);
        let Some(entry) = self.nodes.get_mut(&id) else {
            return;
        };
        let listeners = std::mem::take(&mut entry.listeners);
        entry.has_base_ime_tracker = false;
        entry.ime = None;
        let canvas = entry.canvas.take();
        if listeners.is_empty() && canvas.is_none() {
            return;
        }
        self.run_or_defer(move || {
            drop(listeners);
            drop(canvas);
        });
    }

    fn remove_node_detached(&mut self, id: DomNodeId) {
        self.svg_fetch.borrow_mut().remove_node(id);
        let Some(mut entry) = self.nodes.remove(&id) else {
            return;
        };
        self.run_or_defer(move || {
            entry.listeners.clear();
            entry.canvas = None;
            if let Some(slot) = entry.blob_url.take()
                && let Some(u) = slot.borrow_mut().take()
            {
                drop(web_sys::Url::revoke_object_url(&u));
            }
        });
    }

    fn set_text(&mut self, id: DomNodeId, text: &str) {
        let Some(entry) = self.nodes.get_mut(&id) else {
            return;
        };
        if entry.last_text.as_deref() != Some(text) {
            let owned = text.to_owned();
            entry.last_text = Some(owned.clone());
            let node = entry.node.clone();
            self.run_or_defer(move || {
                node.set_text_content(Some(&owned));
            });
        }
    }

    fn set_attr(&mut self, id: DomNodeId, name: &str, value: &str) {
        if let Some(el) = self.element_by_id(id) {
            let (name, value) = (name.to_owned(), value.to_owned());
            self.run_or_defer(move || {
                drop(el.set_attribute(&name, &value));
            });
        }
    }

    fn remove_attr(&mut self, id: DomNodeId, name: &str) {
        if let Some(el) = self.element_by_id(id) {
            let name = name.to_owned();
            self.run_or_defer(move || {
                drop(el.remove_attribute(&name));
            });
        }
    }

    fn set_classes(&mut self, id: DomNodeId, classes: &[&str]) {
        if let Some((el, is_svg)) = self
            .nodes
            .get(&id)
            .and_then(|e| Some((e.node.dyn_ref::<web_sys::Element>()?.clone(), e.is_svg)))
        {
            let joined = classes.join(" ");
            self.run_or_defer(move || {
                if is_svg {
                    drop(el.set_attribute("class", &joined));
                } else {
                    el.set_class_name(&joined);
                }
            });
        }
    }

    fn toggle_class(&mut self, id: DomNodeId, class_name: &str, enabled: bool) {
        if let Some(el) = self.element_by_id(id) {
            let class_name = class_name.to_owned();
            self.run_or_defer(move || {
                let list = el.class_list();
                if enabled {
                    drop(list.add_1(&class_name));
                } else {
                    drop(list.remove_1(&class_name));
                }
            });
        }
    }

    fn set_inline_style(&mut self, id: DomNodeId, css_text: &str) {
        if let Some(el) = self.element_by_id(id) {
            let css_text = css_text.to_owned();
            self.run_or_defer(move || {
                drop(el.set_attribute("style", &css_text));
            });
        }
    }

    fn set_style_property(&mut self, id: DomNodeId, prop: &str, value: &str) {
        let Some(node) = self.nodes.get(&id).map(|e| e.node.clone()) else {
            return;
        };
        let (prop, value) = (prop.to_owned(), value.to_owned());
        self.run_or_defer(move || {
            if let Some(html) = node.dyn_ref::<web_sys::HtmlElement>() {
                drop(html.style().set_property(&prop, &value));
            } else if let Some(svg) = node.dyn_ref::<web_sys::SvgElement>() {
                drop(svg.style().set_property(&prop, &value));
            }
        });
    }

    fn set_input_value(&mut self, id: DomNodeId, value: &str) {
        let Some(entry) = self.nodes.get(&id) else {
            return;
        };
        if let Some(ime) = entry.ime.as_ref()
            && ime.is_composing.get()
        {
            *ime.pending_value.borrow_mut() = Some(value.to_owned());
            return;
        }
        let (doc, node, owned) = (self.document.clone(), entry.node.clone(), value.to_owned());
        self.run_or_defer(move || {
            set_input_value_preserving_caret(&doc, &node, &owned);
        });
    }

    fn set_checked(&mut self, id: DomNodeId, checked: bool) {
        if let Some(inp) = self
            .nodes
            .get(&id)
            .and_then(|e| e.node.dyn_ref::<web_sys::HtmlInputElement>().cloned())
        {
            self.run_or_defer(move || {
                if inp.checked() != checked {
                    inp.set_checked(checked);
                }
            });
        }
    }

    fn set_disabled(&mut self, id: DomNodeId, disabled: bool) {
        let Some(node) = self.nodes.get(&id).map(|e| e.node.clone()) else {
            return;
        };
        self.run_or_defer(move || {
            if let Some(el) = node.dyn_ref::<web_sys::HtmlButtonElement>() {
                el.set_disabled(disabled);
            } else if let Some(el) = node.dyn_ref::<web_sys::HtmlInputElement>() {
                el.set_disabled(disabled);
            } else if let Some(el) = node.dyn_ref::<web_sys::HtmlSelectElement>() {
                el.set_disabled(disabled);
            } else if let Some(el) = node.dyn_ref::<web_sys::HtmlTextAreaElement>() {
                el.set_disabled(disabled);
            } else if let Some(el) = node.dyn_ref::<web_sys::Element>() {
                if disabled {
                    drop(el.set_attribute("disabled", "true"));
                } else {
                    drop(el.remove_attribute("disabled"));
                }
            }
        });
    }

    fn set_select_options(&mut self, id: DomNodeId, options: &[(String, String, bool)]) {
        let Some(sel) = self
            .nodes
            .get(&id)
            .and_then(|e| e.node.dyn_ref::<web_sys::HtmlSelectElement>().cloned())
        else {
            return;
        };
        let (doc, opts) = (self.document.clone(), options.to_vec());
        self.run_or_defer(move || {
            sel.set_inner_html("");
            for (val, label, selected) in opts {
                if let Some(opt) = doc
                    .create_element("option")
                    .ok()
                    .and_then(|e| e.dyn_into::<web_sys::HtmlOptionElement>().ok())
                {
                    opt.set_value(&val);
                    opt.set_text_content(Some(&label));
                    opt.set_selected(selected);
                    drop(sel.append_child(&opt));
                }
            }
        });
    }

    fn set_svg_template(&mut self, id: DomNodeId, template: &SvgVectorTemplate) {
        let _ = self.svg_fetch.borrow_mut().bump_seq(id);
        if let Some(entry) = self.nodes.get_mut(&id) {
            entry.last_text = None;
        }
        if let Some(el) = self.element_by_id(id) {
            let (doc, tpl) = (self.document.clone(), template.clone());
            self.run_or_defer(move || {
                populate_svg_children(&doc, &el, &tpl);
            });
        }
    }

    fn set_svg_src(&mut self, id: DomNodeId, src: &str) {
        if let Some(entry) = self.nodes.get_mut(&id) {
            entry.last_text = None;
        }
        if let Some(el) = self.element_by_id(id) {
            let (doc, fetch, owned) = (
                self.document.clone(),
                Rc::clone(&self.svg_fetch),
                src.to_owned(),
            );
            self.run_or_defer(move || {
                load_svg_src(&doc, &fetch, id, &el, &owned);
            });
        }
    }

    fn set_image_bytes(&mut self, id: DomNodeId, mime: &str, bytes: &[u8]) {
        let Some(entry) = self.nodes.get_mut(&id) else {
            return;
        };
        let Some(img) = entry.node.dyn_ref::<web_sys::HtmlImageElement>().cloned() else {
            return;
        };
        let blob_slot = Rc::clone(
            entry
                .blob_url
                .get_or_insert_with(|| Rc::new(RefCell::new(None))),
        );
        let (mime, bytes) = (mime.to_owned(), bytes.to_vec());
        self.run_or_defer(move || {
            let Some(url) = super::create_blob_url(&mime, &bytes) else {
                return;
            };
            let old = blob_slot.borrow_mut().replace(url.clone());
            img.set_src(&url);
            if let Some(prev) = old {
                drop(web_sys::Url::revoke_object_url(&prev));
            }
        });
    }

    fn register_embedded_font(&mut self, key: &str, bytes: &[u8]) {
        if self.font_blob_urls.borrow().contains_key(key) {
            return;
        }
        let mime = if key.ends_with(".woff2") {
            "font/woff2"
        } else if key.ends_with(".otf") {
            "font/otf"
        } else {
            "font/ttf"
        };
        let key = key.to_string();
        let bytes = bytes.to_vec();
        let style_elements = Rc::clone(&self.style_elements);
        let managed_style_elements = Rc::clone(&self.managed_style_elements);
        let font_blob_urls = Rc::clone(&self.font_blob_urls);
        self.run_or_defer(move || {
            if font_blob_urls.borrow().contains_key(&key) {
                return;
            }
            if let Some(url) = super::create_blob_url(mime, &bytes) {
                for style_el in style_elements.borrow().iter() {
                    if let Some(css) = style_el.text_content() {
                        let updated = replace_inline_asset_token(&css, &key, &url);
                        if updated != css {
                            style_el.set_text_content(Some(&updated));
                        }
                    }
                }
                for style_el in managed_style_elements.borrow().values() {
                    if let Some(css) = style_el.text_content() {
                        let updated = replace_inline_asset_token(&css, &key, &url);
                        if updated != css {
                            style_el.set_text_content(Some(&updated));
                        }
                    }
                }
                font_blob_urls.borrow_mut().insert(key, url);
            }
        });
    }

    fn inject_stylesheet(&mut self, css: &str, _is_ua: bool) {
        if css.contains("--krui-pointer-x") {
            self.has_ripple_css.set(true);
        }
        let css = css.to_owned();
        let doc = self.document.clone();
        let style_elements = Rc::clone(&self.style_elements);
        let font_blob_urls = Rc::clone(&self.font_blob_urls);
        self.run_or_defer(move || {
            let resolved = rewrite_inline_asset_urls(&css, &font_blob_urls.borrow());
            let Ok(style_el) = doc.create_element("style") else {
                return;
            };
            style_el.set_text_content(Some(&resolved));
            if let Some(head) = doc.head() {
                drop(head.append_child(&style_el));
            } else if let Some(doc_el) = doc.document_element() {
                drop(doc_el.append_child(&style_el));
            }
            style_elements.borrow_mut().push(style_el);
        });
    }

    fn set_managed_stylesheet(&mut self, slot_key: &'static str, css: &str) {
        if css.contains("--krui-pointer-x") {
            self.has_ripple_css.set(true);
        }
        let css = css.to_owned();
        let doc = self.document.clone();
        let managed = Rc::clone(&self.managed_style_elements);
        let font_blob_urls = Rc::clone(&self.font_blob_urls);
        self.run_or_defer(move || {
            let resolved = rewrite_inline_asset_urls(&css, &font_blob_urls.borrow());
            let mut map = managed.borrow_mut();
            if let Some(existing) = map.get(slot_key) {
                existing.set_text_content(Some(&resolved));
                return;
            }
            let Ok(style_el) = doc.create_element("style") else {
                return;
            };
            drop(style_el.set_attribute("data-krui-slot", slot_key));
            style_el.set_text_content(Some(&resolved));
            if let Some(head) = doc.head() {
                drop(head.append_child(&style_el));
            } else if let Some(doc_el) = doc.document_element() {
                drop(doc_el.append_child(&style_el));
            }
            map.insert(slot_key, style_el);
        });
    }

    fn remove_managed_stylesheet(&mut self, slot_key: &'static str) {
        let managed = Rc::clone(&self.managed_style_elements);
        self.run_or_defer(move || {
            if let Some(style_el) = managed.borrow_mut().remove(slot_key)
                && let Some(parent) = style_el.parent_node()
            {
                drop(parent.remove_child(&style_el));
            }
        });
    }

    fn set_color_scheme_preference(&mut self, pref: ColorSchemePreference) {
        let val = match pref {
            ColorSchemePreference::System => "system",
            ColorSchemePreference::Light => "light",
            ColorSchemePreference::Dark => "dark",
        };
        let doc = self.document.clone();
        self.run_or_defer(move || {
            if let Some(root) = doc.document_element() {
                drop(root.set_attribute("data-krui-scheme", val));
            }
        });
    }

    fn set_animations_paused(&mut self, paused: bool) {
        let doc = self.document.clone();
        let anim_pause_style = Rc::clone(&self.anim_pause_style);
        self.run_or_defer(move || {
            let Some(root) = doc.document_element() else {
                return;
            };
            if paused {
                drop(root.set_attribute("data-krui-anim-paused", "true"));
                let mut slot = anim_pause_style.borrow_mut();
                if slot.is_none()
                    && let Ok(style_el) = doc.create_element("style")
                {
                    style_el.set_text_content(Some(crate::ua_css::ANIM_PAUSED_CSS));
                    if let Some(head) = doc.head() {
                        drop(head.append_child(&style_el));
                    } else {
                        drop(root.append_child(&style_el));
                    }
                    *slot = Some(style_el);
                }
            } else {
                drop(root.remove_attribute("data-krui-anim-paused"));
                if let Some(style_el) = anim_pause_style.borrow_mut().take()
                    && let Some(parent) = style_el.parent_node()
                {
                    drop(parent.remove_child(&style_el));
                }
            }
        });
    }

    fn add_event_listener(
        &mut self,
        id: DomNodeId,
        kind: DomEventKind,
        handler: DomEventCallback,
    ) -> ListenerId {
        let lid = ListenerId(self.next_listener_id);
        self.next_listener_id = self.next_listener_id.saturating_add(1);
        let root_ref = self.root.clone();
        let doc_ref = self.document.clone();
        let Some(entry) = self.nodes.get_mut(&id) else {
            return lid;
        };
        if kind == DomEventKind::Input && !entry.has_base_ime_tracker {
            let base_ime = entry.ensure_ime();
            if let Some(base_reg) = attach_base_ime_tracker(&entry.node, base_ime) {
                entry.listeners.push(base_reg);
                entry.has_base_ime_tracker = true;
            }
        }
        let ime = entry.ensure_ime();
        let pointer_state = entry.ensure_pointer_state();
        if let Some(reg) = attach_listener(
            lid,
            &entry.node,
            ime,
            pointer_state,
            kind,
            (handler, (root_ref, doc_ref)),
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

    fn canvas_logical_size(&mut self, id: DomNodeId) -> Size {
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
        let Some(entry) = self.nodes.get(&id) else {
            return;
        };
        let Some(canvas) = entry.node.dyn_ref::<web_sys::HtmlCanvasElement>().cloned() else {
            return;
        };
        let cached_dpr = entry.canvas.as_ref().map(CanvasBinding::cached_dpr);
        let cached_ctx2d = entry.canvas.as_ref().and_then(CanvasBinding::ctx2d);
        let owned_cmds = commands.to_vec();
        self.run_or_defer(move || {
            render_canvas_commands(&canvas, cached_dpr, cached_ctx2d, size, &owned_cmds);
        });
    }

    fn execute_node_command(&mut self, id: DomNodeId, cmd: krui_ui_types::NodeCommand) {
        let Some(node) = self.nodes.get(&id).map(|e| e.node.clone()) else {
            return;
        };
        self.run_or_defer(move || match cmd {
            krui_ui_types::NodeCommand::Focus => {
                if let Some(el) = node.dyn_ref::<web_sys::HtmlElement>() {
                    drop(el.focus());
                }
            }
            krui_ui_types::NodeCommand::ScrollIntoView => {
                if let Some(el) = node.dyn_ref::<web_sys::Element>() {
                    el.scroll_into_view();
                }
            }
            krui_ui_types::NodeCommand::SelectAll => {
                if let Some(inp) = node.dyn_ref::<web_sys::HtmlInputElement>() {
                    inp.select();
                } else if let Some(ta) = node.dyn_ref::<web_sys::HtmlTextAreaElement>() {
                    ta.select();
                }
            }
        });
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}
