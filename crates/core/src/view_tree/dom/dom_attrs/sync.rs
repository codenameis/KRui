//! Image, value, input `type`, and range-bound attribute synchronization.

use super::{stored_attr_f32, AttrDeferredCallbacks};
use crate::view_tree::controls::{
    format_range_value, parse_and_clamp_range_value, sanitize_range_bounds,
};
use crate::view_tree::grapheme::sync_node_text_context;
use crate::view_tree::{A11yId, ButtonKind, InputKind, NodeId, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_style::sanitize_untrusted_text;
use krui_ui_types::{decode_svg_data_uri, parse_svg_markup_to_template};

pub(super) fn sync_img_src_attr(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    value: Option<&str>,
) -> AttrDeferredCallbacks {
    if let Some(src) = value.map(str::trim).filter(|s| !s.is_empty()) {
        if krui_ui_types::is_data_uri(src) {
            let prev = crate::view_tree::media_nodes::cancel_img_load(inner, node_id);
            if let Some(markup) = decode_svg_data_uri(src) {
                match parse_svg_markup_to_template(&markup) {
                    Ok(tpl) => {
                        crate::view_tree::media_nodes::clear_media_visuals(inner, node_id);
                        inner.ensure_media(node_id).svg_template = Some(tpl);
                    }
                    Err(err) => {
                        crate::view_tree::media_nodes::clear_media_visuals(inner, node_id);
                        crate::view_tree::media_nodes::record_media_err(inner, node_id, err);
                    }
                }
            } else {
                crate::view_tree::media_nodes::clear_media_visuals(inner, node_id);
                crate::view_tree::media_nodes::record_media_err(
                    inner,
                    node_id,
                    "Unsupported data: URI for <img> source".to_string(),
                );
            }
            inner.mark_node_structure_dirty(node_id);
            return prev.map_or(
                AttrDeferredCallbacks::None,
                AttrDeferredCallbacks::DisposeScope,
            );
        }
        return AttrDeferredCallbacks::LoadImageSrc(node_id, src.to_string());
    }
    let prev = crate::view_tree::media_nodes::cancel_img_load(inner, node_id);
    crate::view_tree::media_nodes::clear_media_visuals(inner, node_id);
    inner.mark_node_structure_dirty(node_id);
    prev.map_or(
        AttrDeferredCallbacks::None,
        AttrDeferredCallbacks::DisposeScope,
    )
}

fn node_has_active_ime(inner: &ViewTreeInner, node_id: NodeId) -> bool {
    inner
        .dom
        .sparse()
        .text_edits
        .get(&node_id)
        .is_some_and(|e| {
            !e.ime_state.preedit.is_empty() || e.ime_state.pending_blur_commit.is_some()
        })
        || inner.interaction.ime_target() == Some(node_id)
}

pub(super) fn sync_value_attr(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    tag: &str,
    raw_value: &str,
) {
    if !matches!(tag, "input" | "textarea" | "select" | "option" | "progress") {
        return;
    }
    let role = inner.node(node_id).map(|n| n.role);
    let bounds = inner
        .control(node_id)
        .map(|c| c.range_bounds)
        .unwrap_or((0.0, 100.0, 1.0));
    let clean = if role == Some(SemanticRole::Slider) {
        format_range_value(parse_and_clamp_range_value(raw_value, bounds))
    } else if role.is_some_and(|r| r.is_single_line_input()) {
        crate::view_tree::grapheme::sanitize_single_line_text(raw_value)
    } else {
        sanitize_untrusted_text(raw_value)
    };
    let same_text = inner.node(node_id).is_some_and(|n| n.text == clean);
    let had_ime = node_has_active_ime(inner, node_id);
    if same_text && !had_ime {
        return;
    }
    if role.is_some_and(|r| r.is_text_editable())
        || inner.dom.sparse().text_edits.contains_key(&node_id)
    {
        let char_len = clean.chars().count();
        let ed = inner.ensure_text_edit(node_id);
        ed.committed_value_on_focus = clean.clone();
        let clamped = ed.cursor_char_idx.min(char_len);
        ed.cursor_char_idx =
            crate::view_tree::grapheme::snap_char_to_grapheme_boundary(&clean, clamped);
        ed.selection_anchor_char_idx = None;
        ed.ime_state.preedit.clear();
        ed.ime_state.preedit_cursor = None;
        ed.ime_state.pending_blur_commit = None;
    }
    if inner.interaction.ime_target() == Some(node_id) {
        inner.interaction.set_ime_target(None);
    }
    if let Some(node) = inner.node_mut(node_id) {
        node.text = clean;
        node.set_text_dirty(true);
    }
    if tag == "select" {
        crate::view_tree::form_submit::sync_select_selected_option(inner, node_id);
    }
    crate::view_tree::form_submit::refresh_control_validity_if_needed(inner, node_id);
    crate::view_tree::sync::notify_selector_state_change(inner, node_id);
    sync_node_text_context(inner, node_id);
    inner.mark_node_structure_dirty(node_id);
}

pub(super) fn sync_type_attr(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    tag: &str,
    value: Option<&str>,
) {
    let kind_str = value.unwrap_or("text").trim().to_ascii_lowercase();
    if tag == "button" {
        inner.ensure_control(node_id).button_kind = match kind_str.as_str() {
            "submit" => ButtonKind::Submit,
            "reset" => ButtonKind::Reset,
            "button" => ButtonKind::Button,
            _ => ButtonKind::Auto,
        };
        return;
    }
    if tag != "input" {
        return;
    }
    match kind_str.as_str() {
        "password" => {
            apply_input_kind_transition(inner, node_id, InputKind::Password);
            inner
                .a11y_engine
                .register_focusable(A11yId::from(node_id).0);
        }
        "checkbox" => {
            clear_ime_on_input_switch(inner, node_id);
            inner.dom.remove_text_edit(node_id);
            if let Some(node) = inner.node_mut(node_id) {
                node.set_secret(false);
            }
            crate::view_tree::controls::forms::apply_checkable_default_layout(
                inner,
                node_id,
                SemanticRole::Checkbox,
                3.0,
            );
            inner
                .a11y_engine
                .register_focusable(A11yId::from(node_id).0);
        }
        "radio" => {
            clear_ime_on_input_switch(inner, node_id);
            inner.dom.remove_text_edit(node_id);
            if let Some(node) = inner.node_mut(node_id) {
                node.set_secret(false);
            }
            crate::view_tree::controls::forms::apply_checkable_default_layout(
                inner,
                node_id,
                SemanticRole::RadioButton,
                4.0,
            );
            inner
                .a11y_engine
                .register_focusable(A11yId::from(node_id).0);
        }
        "range" => {
            clear_ime_on_input_switch(inner, node_id);
            inner.dom.remove_text_edit(node_id);
            if let Some(node) = inner.node_mut(node_id) {
                node.set_secret(false);
            }
            crate::view_tree::controls::forms::apply_slider_default_layout(inner, node_id);
            sync_range_bounds_from_attrs(inner, node_id);
            inner
                .a11y_engine
                .register_focusable(A11yId::from(node_id).0);
        }
        other => {
            let kind = match other {
                "number" => InputKind::Number,
                "email" => InputKind::Email,
                "search" => InputKind::Search,
                _ => InputKind::Text,
            };
            apply_input_kind_transition(inner, node_id, kind);
            inner
                .a11y_engine
                .register_focusable(A11yId::from(node_id).0);
        }
    }
    sync_node_text_context(inner, node_id);
    inner.mark_node_structure_dirty(node_id);
}

pub(crate) fn clear_ime_on_input_switch(inner: &mut ViewTreeInner, node_id: NodeId) {
    if let Some(ed) = inner.dom.text_edit_mut(node_id) {
        ed.ime_state.preedit.clear();
        ed.ime_state.preedit_cursor = None;
        ed.ime_state.pending_blur_commit = None;
    }
    if inner.interaction.ime_target() == Some(node_id) {
        inner.interaction.set_ime_target(None);
    }
}

pub(crate) fn apply_input_kind_transition(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    kind: InputKind,
) {
    inner.ensure_control(node_id).input_kind = kind;
    let is_pwd = kind == InputKind::Password;
    clear_ime_on_input_switch(inner, node_id);
    if let Some(ed) = inner.dom.text_edit_mut(node_id) {
        ed.ime_state.enabled = !is_pwd;
    }
    if let Some(node) = inner.node_mut(node_id) {
        node.set_secret(is_pwd);
        node.role = if is_pwd {
            SemanticRole::PasswordInput
        } else {
            SemanticRole::TextInput
        };
        node.set_text_dirty(true);
    }
    sync_node_text_context(inner, node_id);
    inner.mark_node_structure_dirty(node_id);
}

pub(super) fn sync_range_bounds_from_attrs(inner: &mut ViewTreeInner, node_id: NodeId) {
    if inner.node(node_id).map(|n| n.role) != Some(SemanticRole::Slider) {
        return;
    }
    let min = stored_attr_f32(inner, node_id, "min").unwrap_or(0.0);
    let max = stored_attr_f32(inner, node_id, "max").unwrap_or(100.0);
    let step = stored_attr_f32(inner, node_id, "step").unwrap_or(1.0);
    let bounds = sanitize_range_bounds((min, max, step));
    inner.ensure_control(node_id).range_bounds = bounds;
    if let Some(node) = inner.node_mut(node_id) {
        node.text = format_range_value(parse_and_clamp_range_value(&node.text, bounds));
        node.set_text_dirty(true);
    }
    sync_node_text_context(inner, node_id);
    inner.mark_node_structure_dirty(node_id);
}
