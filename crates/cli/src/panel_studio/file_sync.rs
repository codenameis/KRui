//! Virtual-buffer synchronization, tracked-path metadata, color-scheme parsing, and key actions
//! for `StandalonePanelStudioHost`.

use crate::{normalize_virtual_key, tracked_doc_paths};
use krui_compiler::VirtualBufferMap;
use krui_core::{KeyAction, ViewTree};
use krui_preview::StudioSession;
use krui_style::ColorSchemePreference;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_VIRTUAL_BUFFERS: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StudioEmitState {
    Idle,
    EmitPending,
    ForceKrfr,
}

impl StudioEmitState {
    pub(super) fn mark_emit_pending(&mut self) {
        if *self == Self::Idle {
            *self = Self::EmitPending;
        }
    }
}

pub(super) fn collect_studio_tracked_paths(
    watched_krui: &Path,
    studio: &StudioSession,
) -> Vec<PathBuf> {
    let (css, comps) = studio.last_document().map_or((&[][..], &[][..]), |d| {
        (
            d.external_css_paths.as_slice(),
            d.external_component_paths.as_slice(),
        )
    });
    tracked_doc_paths(watched_krui, css, comps)
}

#[derive(Default)]
pub(super) struct CoalescedBatch {
    pub(super) pending_switch: Option<PathBuf>,
    pub(super) pending_resize: Option<(u16, u16)>,
    pub(super) pending_pointer_move: Option<(f32, f32)>,
    pub(super) needs_reload: bool,
    pub(super) needs_meta_refresh: bool,
}

pub(super) fn collect_disk_meta(
    paths: &[PathBuf],
    vbufs: &VirtualBufferMap,
) -> HashMap<PathBuf, (Option<SystemTime>, u64)> {
    paths
        .iter()
        .filter(|p| lookup_virtual(vbufs, p).is_none())
        .map(|p| {
            let meta = std::fs::metadata(p).ok();
            let modified = meta.as_ref().and_then(|m| m.modified().ok());
            let len = meta.map_or(0, |m| m.len());
            (p.clone(), (modified, len))
        })
        .collect()
}

pub(super) fn remove_normalized_meta(
    map: &mut HashMap<PathBuf, (Option<SystemTime>, u64)>,
    path: &Path,
) {
    let needle = normalize_virtual_key(path);
    map.retain(|k, _| normalize_virtual_key(k) != needle);
}

pub(super) fn set_normalized_virtual(map: &mut VirtualBufferMap, path: &Path, content: String) {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let needle = normalize_virtual_key(&canonical);
    map.retain(|k, _| normalize_virtual_key(k) != needle);
    if map.len() >= MAX_VIRTUAL_BUFFERS {
        if let Some(evict_key) = map.keys().next().cloned() {
            map.remove(&evict_key);
        }
    }
    map.insert(canonical, content);
}

pub(super) fn remove_normalized_virtual(map: &mut VirtualBufferMap, path: &Path) {
    let needle = normalize_virtual_key(path);
    map.retain(|k, _| normalize_virtual_key(k) != needle);
}

pub(super) fn lookup_virtual<'a>(map: &'a VirtualBufferMap, path: &Path) -> Option<&'a str> {
    let needle = normalize_virtual_key(path);
    map.iter()
        .find(|(k, _)| normalize_virtual_key(k) == needle)
        .map(|(_, v)| v.as_str())
}

pub(super) fn parse_scheme(slug: &str) -> ColorSchemePreference {
    match slug.trim().to_ascii_lowercase().as_str() {
        "light" => ColorSchemePreference::Light,
        "dark" => ColorSchemePreference::Dark,
        _ => ColorSchemePreference::System,
    }
}

pub(super) fn apply_studio_key_action(tree: &mut ViewTree, action: KeyAction) -> bool {
    match action {
        KeyAction::None | KeyAction::Copy | KeyAction::Paste => false,
        KeyAction::ClearFocus => tree.clear_focus(),
        KeyAction::FocusTab { shift } => tree.dispatch_key_tab(shift).is_some(),
        KeyAction::Backspace => tree.dispatch_backspace(),
        KeyAction::Delete => tree.dispatch_delete(),
        KeyAction::DeleteWordBackward => tree.dispatch_delete_word_backward(),
        KeyAction::DeleteWordForward => tree.dispatch_delete_word_forward(),
        KeyAction::CursorLeft => tree.dispatch_cursor_left(),
        KeyAction::CursorRight => tree.dispatch_cursor_right(),
        KeyAction::CursorUp => tree.dispatch_cursor_up(),
        KeyAction::CursorDown => tree.dispatch_cursor_down(),
        KeyAction::CursorHome => tree.dispatch_cursor_home(),
        KeyAction::CursorEnd => tree.dispatch_cursor_end(),
        KeyAction::SelectLeft => tree.dispatch_select_left(),
        KeyAction::SelectRight => tree.dispatch_select_right(),
        KeyAction::SelectUp => tree.dispatch_select_up(),
        KeyAction::SelectDown => tree.dispatch_select_down(),
        KeyAction::SelectHome => tree.dispatch_select_home(),
        KeyAction::SelectEnd => tree.dispatch_select_end(),
        KeyAction::WordLeft => tree.dispatch_word_left(),
        KeyAction::WordRight => tree.dispatch_word_right(),
        KeyAction::SelectWordLeft => tree.dispatch_select_word_left(),
        KeyAction::SelectWordRight => tree.dispatch_select_word_right(),
        KeyAction::Enter => tree.dispatch_key_enter(),
        KeyAction::Space => tree.dispatch_key_space(),
        KeyAction::InsertText(txt) => tree.dispatch_text_input(&txt),
        KeyAction::SelectAll => tree.select_all(),
        KeyAction::Cut => tree.cut_selected_text().is_some(),
        KeyAction::Undo => tree.dispatch_undo(),
        KeyAction::Redo => tree.dispatch_redo(),
        KeyAction::PageUp => tree.dispatch_page_up(),
        KeyAction::PageDown => tree.dispatch_page_down(),
        KeyAction::ScrollUp => tree.dispatch_scroll_up(),
        KeyAction::ScrollDown => tree.dispatch_scroll_down(),
    }
}
