//! Layer-0 pure sparse component data structures, byte/grapheme indexing, and display composition.

use super::super::node::{ElementNode, ImeState, NodeId};
use crate::view_tree::ViewTreeInner;
use krui_a11y::SemanticRole;
use krui_signals::Scope;
use krui_style::Color;
use krui_ui_types::CanvasCommand;
use krui_ui_types::{ButtonKind, ImageSource, InputKind, SvgVectorTemplate};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

const FNV_OFFSET_BASIS_A: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_OFFSET_BASIS_B: u64 = 0x9e37_79b9_7f4a_7c15;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// Sparse form control metadata (`<select>` options, radio groups, range bounds, validation flags).
#[derive(Clone)]
pub(crate) struct ControlData {
    pub(crate) input_kind: InputKind,
    pub(crate) title: Option<String>,
    pub(crate) label_for: Option<String>,
    pub(crate) control_name: Option<String>,
    pub(crate) range_bounds: (f32, f32, f32),
    pub(crate) is_required: bool,
    pub(crate) tabindex: Option<i32>,
    pub(crate) button_kind: ButtonKind,
    pub(crate) select_options: Vec<(String, String, bool)>,
    pub(crate) selected_option_idx: Option<usize>,
    pub(crate) initial_text: Option<String>,
    pub(crate) initial_checked: Option<bool>,
    pub(crate) on_checked_change: Option<Rc<dyn Fn(bool)>>,
    pub(crate) on_submit: Option<Rc<dyn Fn()>>,
    pub(crate) on_reset: Option<Rc<dyn Fn()>>,
}

impl Default for ControlData {
    fn default() -> Self {
        Self {
            input_kind: InputKind::Text,
            title: None,
            label_for: None,
            control_name: None,
            range_bounds: (0.0, 100.0, 1.0),
            is_required: false,
            tabindex: None,
            button_kind: ButtonKind::Auto,
            select_options: Vec::new(),
            selected_option_idx: None,
            initial_text: None,
            initial_checked: None,
            on_checked_change: None,
            on_submit: None,
            on_reset: None,
        }
    }
}

/// Sparse scroll offsets and cached content overflow bounds for `overflow: scroll` and `<ul>` containers.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ScrollData {
    pub(crate) scroll_x: f32,
    pub(crate) scroll_y: f32,
    pub(crate) cached_max_scroll_x: f32,
    pub(crate) cached_max_scroll_y: f32,
}

/// Snapshot of a node's text buffer, caret position, and selection anchor for Undo/Redo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEditSnapshot {
    /// Text buffer content captured before an edit.
    pub text: String,
    /// Caret character index captured before an edit.
    pub cursor_char_idx: usize,
    /// Optional selection anchor character index captured before an edit.
    pub selection_anchor_char_idx: Option<usize>,
}

/// Sparse text editing, selection, IME composition, undo/redo, and inner scroll state
/// allocated only for `<input>`, `<textarea>`, and actively selected text nodes.
#[derive(Clone, Debug, Default)]
pub(crate) struct TextEditData {
    pub(crate) placeholder: String,
    pub(crate) committed_value_on_focus: String,
    pub(crate) cursor_char_idx: usize,
    pub(crate) selection_anchor_char_idx: Option<usize>,
    pub(crate) preferred_x: Option<f32>,
    pub(crate) needs_caret_scroll: bool,
    pub(crate) ime_state: ImeState,
    pub(crate) undo_stack: VecDeque<TextEditSnapshot>,
    pub(crate) redo_stack: VecDeque<TextEditSnapshot>,
    pub(crate) scroll_x: f32,
    pub(crate) scroll_y: f32,
}

/// Split mutable borrow bundle combining an [`ElementNode`] with its [`TextEditData`] and input listener.
pub(crate) struct NodeEditBorrow<'a> {
    pub(crate) node: &'a mut ElementNode,
    pub(crate) edit: &'a mut TextEditData,
    pub(crate) on_input: Option<Rc<dyn Fn(String)>>,
}

pub(crate) struct ComposedInputDisplay {
    pub(crate) display_string: String,
    pub(crate) active_caret_char: usize,
    pub(crate) preedit_range: Option<(usize, usize)>,
    pub(crate) clause_range: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PseudoKind {
    Before,
    After,
    Backdrop,
}

/// Sparse per-node pseudo-element, custom-tag, HTML attribute, and pointer-variable state.
#[derive(Clone, Debug, Default)]
pub(crate) struct PointerAndPseudoData {
    pub(crate) pseudo_host: Option<NodeId>,
    pub(crate) pseudo_kind: Option<PseudoKind>,
    pub(crate) backdrop_pseudo: Option<NodeId>,
    pub(crate) popover_open: bool,
    pub(crate) custom_tag: Option<String>,
    pub(crate) author_inline_style: Option<String>,
    pub(crate) css_vars: Vec<(String, String)>,
    pub(crate) latched_pointer_xy: Option<(f32, f32)>,
    pub(crate) hover_pointer_xy: Option<(f32, f32)>,
    pub(crate) attrs: Vec<(String, String)>,
}

/// Per-node retained raster image, compiled `<svg>` template, and hyperlink metadata.
#[derive(Default)]
pub(crate) struct MediaData {
    pub(crate) image_source: Option<ImageSource>,
    pub(crate) host_mounted_image: bool,
    pub(crate) svg_template: Option<SvgVectorTemplate>,
    pub(crate) svg_cached: Option<(u32, u32, Color, Arc<[CanvasCommand]>)>,
    pub(crate) link_href: Option<String>,
    pub(crate) loaded_src_key: Option<String>,
    pub(crate) load_request_seq: u64,
    pub(crate) load_scope: Option<Scope>,
    pub(crate) loaded_svg_src_key: Option<String>,
    pub(crate) svg_load_request_seq: u64,
    pub(crate) svg_load_scope: Option<Scope>,
    pub(crate) last_media_error: Option<String>,
}

impl Drop for MediaData {
    fn drop(&mut self) {
        if let Some(scope) = self.load_scope.take() {
            scope.dispose();
        }
        if let Some(scope) = self.svg_load_scope.take() {
            scope.dispose();
        }
    }
}

/// Compact 128-bit dual-hash + boundary-byte fingerprint for encoded `<img>` byte slices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct BytesImageCacheKey {
    len: usize,
    hash_a: u64,
    hash_b: u64,
    head_tail: [u8; 16],
}

impl BytesImageCacheKey {
    pub(crate) fn from_bytes(bytes: &[u8]) -> Self {
        let mut hash_a = FNV_OFFSET_BASIS_A;
        for &b in bytes {
            hash_a ^= u64::from(b);
            hash_a = hash_a.wrapping_mul(FNV_PRIME);
        }
        let mut hash_b = FNV_OFFSET_BASIS_B;
        for &b in bytes.iter().rev() {
            hash_b ^= u64::from(b);
            hash_b = hash_b.wrapping_mul(FNV_PRIME);
        }
        hash_b = hash_b.rotate_left(17) ^ (bytes.len() as u64);

        let mut head_tail = [0_u8; 16];
        let head_len = bytes.len().min(8);
        head_tail[..head_len].copy_from_slice(&bytes[..head_len]);
        let tail_len = bytes.len().min(8);
        let tail_start = bytes.len() - tail_len;
        head_tail[8..8 + tail_len].copy_from_slice(&bytes[tail_start..]);

        Self {
            len: bytes.len(),
            hash_a,
            hash_b,
            head_tail,
        }
    }
}

/// Signed delta for live `<dialog>` and negative `z-index` stacking counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StackingCounterDelta {
    pub(crate) dialog: i32,
    pub(crate) neg_z: i32,
}

pub(crate) fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

pub(crate) fn byte_to_char_idx(s: &str, byte_idx: usize) -> usize {
    let clamped = byte_idx.min(s.len());
    s.char_indices().take_while(|&(b, _)| b < clamped).count()
}

/// Snaps an arbitrary character index `target_char_idx` to the nearest extended grapheme cluster boundary.
pub(crate) fn snap_char_to_grapheme_boundary(s: &str, target_char_idx: usize) -> usize {
    let mut acc = 0;
    for g in UnicodeSegmentation::graphemes(s, true) {
        let g_chars = g.chars().count();
        if target_char_idx <= acc {
            return acc;
        }
        if target_char_idx < acc + g_chars {
            let (dist_start, dist_end) = (target_char_idx - acc, (acc + g_chars) - target_char_idx);
            return if dist_start <= dist_end {
                acc
            } else {
                acc + g_chars
            };
        }
        acc += g_chars;
    }
    acc
}

/// Returns the human-readable `<option>` label for the currently selected value of a `<select>` (`ComboBox`) node.
pub(crate) fn select_display_label(inner: &ViewTreeInner, nid: NodeId) -> String {
    let Some(node) = inner.node(nid) else {
        return String::new();
    };
    let Some(ctrl) = inner.control(nid) else {
        return node.text.clone();
    };
    if ctrl.select_options.is_empty() {
        return node.text.clone();
    }
    if let Some((_, label, _)) = ctrl
        .select_options
        .iter()
        .find(|(val, _, _)| *val == node.text)
    {
        return label.clone();
    }
    if let Some(idx) = ctrl.selected_option_idx
        && let Some((_, label, _)) = ctrl.select_options.get(idx)
    {
        return label.clone();
    }
    ctrl.select_options
        .first()
        .map(|(_, label, _)| label.clone())
        .unwrap_or_else(|| node.text.clone())
}

/// Builds the combined display string (`text` with `ime_state.preedit` spliced at `cursor_char_idx`)
/// and returns its caret and IME preedit/clause character ranges.
pub(crate) fn compose_node_display_and_ime_ranges(
    inner: &ViewTreeInner,
    node_id: NodeId,
) -> ComposedInputDisplay {
    let Some(node) = inner.node(node_id) else {
        return ComposedInputDisplay {
            display_string: String::new(),
            active_caret_char: 0,
            preedit_range: None,
            clause_range: None,
        };
    };
    if node.role == SemanticRole::ComboBox {
        let label = select_display_label(inner, node_id);
        let len = label.chars().count();
        return ComposedInputDisplay {
            display_string: label,
            active_caret_char: len,
            preedit_range: None,
            clause_range: None,
        };
    }
    let ed = inner.text_edit(node_id);
    let raw_cur = ed.map_or(0, |e| e.cursor_char_idx);
    let preedit = ed.map_or("", |e| e.ime_state.preedit.as_str());
    let preedit_cursor = ed.and_then(|e| e.ime_state.preedit_cursor);
    let base_chars = node.text.chars().count();
    let cur_idx = snap_char_to_grapheme_boundary(&node.text, raw_cur.min(base_chars));
    let preedit_chars = preedit.chars().count();

    if node.is_secret() {
        return ComposedInputDisplay {
            display_string: "•".repeat(base_chars + preedit_chars),
            active_caret_char: cur_idx + preedit_chars,
            preedit_range: None,
            clause_range: None,
        };
    }
    if preedit.is_empty() {
        return ComposedInputDisplay {
            display_string: node.text.clone(),
            active_caret_char: cur_idx,
            preedit_range: None,
            clause_range: None,
        };
    }
    build_spliced_preedit_display(&node.text, cur_idx, preedit, preedit_chars, preedit_cursor)
}

const fn is_hangul_composition_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{AC00}'..='\u{D7A3}'
            | '\u{1100}'..='\u{11FF}'
            | '\u{3130}'..='\u{318F}'
            | '\u{A960}'..='\u{A97F}'
            | '\u{D7B0}'..='\u{D7FF}'
    )
}

fn build_spliced_preedit_display(
    base_text: &str,
    cur_idx: usize,
    preedit: &str,
    preedit_chars: usize,
    preedit_cursor: Option<(usize, usize)>,
) -> ComposedInputDisplay {
    let byte_idx = char_to_byte_idx(base_text, cur_idx);
    let mut combined = String::with_capacity(base_text.len() + preedit.len());
    combined.push_str(&base_text[..byte_idx]);
    combined.push_str(preedit);
    combined.push_str(&base_text[byte_idx..]);

    let preedit_range = Some((cur_idx, cur_idx + preedit_chars));
    let (active_caret_char, clause_range) = match preedit_cursor {
        Some((0, 0)) if !preedit.is_empty() && preedit.chars().all(is_hangul_composition_char) => {
            (cur_idx + preedit_chars, None)
        }
        Some((b_start, b_end)) => {
            let c_start = cur_idx + byte_to_char_idx(preedit, b_start);
            let c_end = cur_idx + byte_to_char_idx(preedit, b_end);
            let (start, end) = (c_start.min(c_end), c_start.max(c_end));
            (end, (start < end).then_some((start, end)))
        }
        None => (cur_idx + preedit_chars, None),
    };
    ComposedInputDisplay {
        display_string: combined,
        active_caret_char,
        preedit_range,
        clause_range,
    }
}
