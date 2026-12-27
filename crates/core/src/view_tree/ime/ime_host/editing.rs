use super::{
    build_node_editing_state, clamp_to_char_boundary_floor, compute_surrounding_delete_char_range,
    next_grapheme_char_idx, prev_grapheme_char_idx, resolve_host_input_node_id, EditingState,
    EditorActionKind, ImeEvent, InputKind, TextInputHost,
};
use crate::view_tree::grapheme::push_undo_snapshot;
use crate::view_tree::node::{byte_to_char_idx, char_to_byte_idx, snap_char_to_grapheme_boundary};
use crate::view_tree::ViewTree;
use krui_a11y::SemanticRole;
use krui_signals::batch;
use std::ops::Range;

const MASKED_BULLET_UTF8_LEN: usize = '•'.len_utf8();

type SurroundingDeletePlan = (
    Option<(usize, usize)>,
    Option<(usize, usize)>,
    usize,
    Option<usize>,
);

fn resolve_surrounding_delete_plan(
    text: &str,
    is_secret: bool,
    (cur, anchor_opt, char_count): (usize, Option<usize>, usize),
    (before_bytes, after_bytes): (usize, usize),
) -> SurroundingDeletePlan {
    let (sel_lo, sel_hi) = match anchor_opt {
        Some(anchor) => {
            let a = anchor.min(char_count);
            (a.min(cur), a.max(cur))
        }
        None => (cur, cur),
    };
    if is_secret {
        let lo = snap_char_to_grapheme_boundary(text, sel_lo);
        let hi = snap_char_to_grapheme_boundary(text, sel_hi);
        let before_chars = before_bytes.div_ceil(MASKED_BULLET_UTF8_LEN);
        let after_chars = after_bytes.div_ceil(MASKED_BULLET_UTF8_LEN);
        let mut bs = lo;
        for _ in 0..before_chars {
            if bs == 0 {
                break;
            }
            bs = prev_grapheme_char_idx(text, bs);
        }
        let mut ae = hi;
        for _ in 0..after_chars {
            if ae >= char_count {
                break;
            }
            ae = next_grapheme_char_idx(text, ae);
        }
        let snapped_cur = snap_char_to_grapheme_boundary(text, cur);
        let snapped_anchor =
            anchor_opt.map(|a| snap_char_to_grapheme_boundary(text, a.min(char_count)));
        (
            (bs < lo).then_some((bs, lo)),
            (hi < ae).then_some((hi, ae)),
            snapped_cur,
            snapped_anchor,
        )
    } else {
        (
            compute_surrounding_delete_char_range(text, sel_lo, before_bytes, 0),
            compute_surrounding_delete_char_range(text, sel_hi, 0, after_bytes),
            cur,
            anchor_opt.map(|a| a.min(char_count)),
        )
    }
}

impl ViewTree {
    /// Dispatches a platform-neutral [`ImeEvent`] into `ime_target` or the focused `<input>`.
    pub fn dispatch_ime_event(&mut self, event: ImeEvent) -> bool {
        match event {
            ImeEvent::Enabled => self.ime_enabled(),
            ImeEvent::Preedit {
                text,
                cursor_offset,
            } => self.ime_preedit(&text, cursor_offset),
            ImeEvent::SetComposing { text, cursor } => self.ime_preedit(&text, cursor),
            ImeEvent::Commit(text) => self.ime_commit(&text),
            ImeEvent::FinishComposing => self.ime_finish_composing(),
            ImeEvent::DeleteSurrounding {
                before_bytes,
                after_bytes,
            } => self.ime_delete_surrounding(before_bytes, after_bytes),
            ImeEvent::SetSelection(range) => self.ime_set_selection(range),
            ImeEvent::EditorAction(action) => self.ime_editor_action(action),
            ImeEvent::Disabled => self.ime_disabled(),
        }
    }

    /// Deletes `before_bytes` UTF-8 bytes before the cursor/selection and `after_bytes` UTF-8 bytes
    /// after the cursor/selection on the focused `<input>` while preserving any active selection.
    pub fn ime_delete_surrounding(&mut self, before_bytes: usize, after_bytes: usize) -> bool {
        if before_bytes == 0 && after_bytes == 0 {
            return false;
        }
        self.flush_stale_blur_commit_if_focus_moved();
        let Some((cb, updated_text)) = self.with_focused_input(|ctx| {
            if !ctx.edit.ime_state.preedit.is_empty() {
                return None;
            }
            let char_count = ctx.node.text.chars().count();
            let cur = ctx.edit.cursor_char_idx.min(char_count);
            let (before_range, after_range, cur_out, anchor_out) = resolve_surrounding_delete_plan(
                &ctx.node.text,
                ctx.node.is_secret(),
                (cur, ctx.edit.selection_anchor_char_idx, char_count),
                (before_bytes, after_bytes),
            );
            if before_range.is_none() && after_range.is_none() {
                return None;
            }
            push_undo_snapshot(ctx);
            if let Some((a0, a1)) = after_range {
                let b0 = char_to_byte_idx(&ctx.node.text, a0);
                let b1 = char_to_byte_idx(&ctx.node.text, a1);
                ctx.node.text.replace_range(b0..b1, "");
            }
            let mut shift = 0_usize;
            if let Some((p0, p1)) = before_range {
                let b0 = char_to_byte_idx(&ctx.node.text, p0);
                let b1 = char_to_byte_idx(&ctx.node.text, p1);
                ctx.node.text.replace_range(b0..b1, "");
                shift = p1 - p0;
            }
            ctx.edit.cursor_char_idx = cur_out.saturating_sub(shift);
            ctx.edit.selection_anchor_char_idx = anchor_out.map(|a| a.saturating_sub(shift));
            ctx.edit.preferred_x = None;
            ctx.edit.needs_caret_scroll = true;
            ctx.node.set_text_dirty(true);
            Some((ctx.on_input.clone(), ctx.node.text.clone()))
        }) else {
            return false;
        };
        if let Some(on_input) = cb {
            batch(|| on_input(updated_text));
        }
        true
    }

    /// Sets the active selection or caret range in UTF-8 byte offsets within the focused `<input>`'s
    /// committed text (snapped to extended grapheme cluster boundaries).
    pub fn ime_set_selection(&mut self, range: Range<usize>) -> bool {
        self.flush_stale_blur_commit_if_focus_moved();
        self.with_focused_input(|ctx| {
            let (start_char, end_char) = if ctx.node.is_secret() {
                let char_count = ctx.node.text.chars().count();
                let sc = snap_char_to_grapheme_boundary(
                    &ctx.node.text,
                    (range.start / MASKED_BULLET_UTF8_LEN).min(char_count),
                );
                let ec = snap_char_to_grapheme_boundary(
                    &ctx.node.text,
                    (range.end / MASKED_BULLET_UTF8_LEN).min(char_count),
                );
                (sc, ec)
            } else {
                let start_byte = clamp_to_char_boundary_floor(&ctx.node.text, range.start);
                let end_byte = clamp_to_char_boundary_floor(&ctx.node.text, range.end);
                (
                    snap_char_to_grapheme_boundary(
                        &ctx.node.text,
                        byte_to_char_idx(&ctx.node.text, start_byte),
                    ),
                    snap_char_to_grapheme_boundary(
                        &ctx.node.text,
                        byte_to_char_idx(&ctx.node.text, end_byte),
                    ),
                )
            };
            if start_char == end_char {
                ctx.edit.selection_anchor_char_idx = None;
                ctx.edit.cursor_char_idx = end_char;
            } else {
                ctx.edit.selection_anchor_char_idx = Some(start_char.min(end_char));
                ctx.edit.cursor_char_idx = start_char.max(end_char);
            }
            ctx.edit.preferred_x = None;
            ctx.edit.needs_caret_scroll = true;
            Some(())
        })
        .is_some()
    }

    /// Executes an [`EditorActionKind`] (`Done`, `Search`, `Send`, `Go` -> commits composition & triggers
    /// `onchange`; `Next` -> `Tab`; `Previous` -> `Shift+Tab`).
    pub fn ime_editor_action(&mut self, action: EditorActionKind) -> bool {
        let _ = self.ime_finish_composing();
        match action {
            EditorActionKind::Next => self.dispatch_key_tab(false).is_some(),
            EditorActionKind::Previous => self.dispatch_key_tab(true).is_some(),
            EditorActionKind::Done
            | EditorActionKind::Search
            | EditorActionKind::Send
            | EditorActionKind::Go => self.dispatch_key_enter(),
        }
    }

    /// Returns the current [`EditingState`] of the active host `<input>` node, if any.
    pub fn focused_editing_state(&self) -> Option<EditingState> {
        let inner = self.inner.borrow();
        let nid = resolve_host_input_node_id(&inner)?;
        build_node_editing_state(&inner, nid)
    }

    /// Returns the [`InputKind`] of the active host `<input>` node, if any.
    pub fn focused_input_kind(&self) -> Option<InputKind> {
        let inner = self.inner.borrow();
        let nid = resolve_host_input_node_id(&inner)?;
        let node = inner.node(nid)?;
        Some(
            if node.is_secret() || node.role == SemanticRole::PasswordInput {
                InputKind::Password
            } else {
                inner.control(nid).map_or(InputKind::Text, |c| c.input_kind)
            },
        )
    }

    /// Returns the opaque node identity (`A11yId`) of the active host `<input>` or `ime_target`.
    pub fn focused_ime_node_key(&self) -> Option<u64> {
        let inner = self.inner.borrow();
        resolve_host_input_node_id(&inner).map(|nid| crate::view_tree::A11yId::from(nid).0)
    }

    /// Returns the opaque node key and [`EditingState`] of the node targeted by `ime_commit`
    /// (`ime_target` if pinned, otherwise the currently focused editable node).
    pub fn ime_commit_target_state(&self) -> Option<(u64, EditingState)> {
        let inner = self.inner.borrow();
        let nid = inner.interaction.ime_target().or_else(|| {
            inner
                .a11y_engine
                .focused_id()
                .and_then(|ak_id| crate::view_tree::NodeId::try_from(ak_id).ok())
        })?;
        let node = inner.node(nid)?;
        if node.is_disabled() || !node.role.is_text_editable() {
            return None;
        }
        let state = build_node_editing_state(&inner, nid)?;
        Some((crate::view_tree::A11yId::from(nid).0, state))
    }

    /// Synchronizes a [`TextInputHost`] with the `ViewTree`'s active `<input>` focus, [`InputKind`],
    /// caret area, and [`EditingState`].
    pub fn sync_text_input_host<H: TextInputHost + ?Sized>(&self, host: &mut H) {
        host.set_focused_node_identity(self.focused_ime_node_key());
        if let (Some(kind), Some(rect), Some(state)) = (
            self.focused_input_kind(),
            self.focused_ime_cursor_area(),
            self.focused_editing_state(),
        ) {
            host.show_keyboard(kind);
            host.set_caret_rect(rect);
            host.set_editing_state(&state);
        } else {
            host.hide_keyboard();
        }
    }
}
