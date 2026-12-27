//! IME composition state machine (`ime_enabled`, `ime_preedit`, `ime_commit`, `ime_finish_composing`, `ime_disabled`).

mod caret_rect;
pub use self::caret_rect::{caret_rect, CARET_RIGHT_MARGIN};
pub(crate) use self::caret_rect::{
    clamp_vertical_span, resolve_editable_line_caret_rect, resolve_ime_local_caret_rect,
    CaretRectGeom,
};

use crate::view_tree::grapheme::{
    char_to_byte_idx, delete_active_selection_in_node, push_undo_snapshot, sanitize_multiline_text,
    sanitize_single_line_text,
};
use crate::view_tree::node::ImeState;
use crate::view_tree::text_edit::insert_clean_str_at_cursor;
use crate::view_tree::{NodeId, ViewTree, ViewTreeInner};
use krui_a11y::SemanticRole;
use krui_signals::batch;
use std::rc::Rc;

impl ViewTree {
    /// Returns `true` if `ime_target` or the focused `<input>` currently has an active IME preedit composition string.
    pub fn has_active_ime_preedit(&self) -> bool {
        let inner = self.inner.borrow();
        let nid = inner.interaction.ime_target().or_else(|| {
            inner
                .a11y_engine
                .focused_id()
                .and_then(|ak_id| NodeId::try_from(ak_id).ok())
        });
        nid.filter(|&id| inner.node(id).is_some())
            .and_then(|id| inner.text_edit(id))
            .is_some_and(|e| !e.ime_state.preedit.is_empty())
    }

    /// Returns the `ImeState` of `ime_target` (if pinned) or the currently focused `<input>` node, if any.
    pub fn focused_ime_state(&self) -> Option<ImeState> {
        let inner = self.inner.borrow();
        let nid = inner.interaction.ime_target().or_else(|| {
            inner
                .a11y_engine
                .focused_id()
                .and_then(|ak_id| NodeId::try_from(ak_id).ok())
        })?;
        let node = inner.node(nid)?;
        node.role.is_text_editable().then(|| {
            inner
                .text_edit(nid)
                .map(|e| e.ime_state.clone())
                .unwrap_or_default()
        })
    }

    /// Flushes a deferred `pending_blur_commit` on a previously blurred `ime_target` when focus
    /// has moved to another node and the user begins typing or composing in the new focused node.
    pub(crate) fn flush_stale_blur_commit_if_focus_moved(&mut self) {
        let flushed_nid = {
            let mut inner = self.inner.borrow_mut();
            let focused_nid = inner
                .a11y_engine
                .focused_id()
                .and_then(|ak| NodeId::try_from(ak).ok());
            let Some(old_nid) = inner.interaction.ime_target() else {
                return;
            };
            if Some(old_nid) == focused_nid {
                return;
            }
            let is_stale_blur = inner.text_edit(old_nid).is_some_and(|e| {
                e.ime_state.preedit.is_empty() && e.ime_state.pending_blur_commit.is_some()
            });
            if !is_stale_blur {
                return;
            }
            if let Some(ed) = inner.dom.sparse_mut().text_edits.get_mut(&old_nid) {
                ed.ime_state.pending_blur_commit = None;
            }
            inner.interaction.set_ime_target(None);
            old_nid
        };
        if let Some(blur) = flush_deferred_blur_change(&self.inner, flushed_nid) {
            batch(|| (blur.callback)(blur.value));
        }
    }

    /// Notifies the focused `<input>` that the platform IME session has been enabled (`Ime::Enabled`).
    pub fn ime_enabled(&mut self) -> bool {
        self.flush_stale_blur_commit_if_focus_moved();
        self.with_focused_input(|ctx| {
            if ctx.node.is_secret() {
                ctx.edit.ime_state.enabled = false;
                return None;
            }
            ctx.edit.ime_state.enabled = true;
            ctx.edit.ime_state.pending_blur_commit = None;
            Some(())
        })
        .is_some()
    }

    /// Updates the in-progress IME composition string (`Ime::Preedit(text, cursor_offset)`)
    /// on `ime_target` (or pins the currently focused `<input>` as `ime_target` when composition starts).
    pub fn ime_preedit(&mut self, preedit: &str, cursor_offset: Option<(usize, usize)>) -> bool {
        if !preedit.is_empty() {
            self.flush_stale_blur_commit_if_focus_moved();
        }
        self.with_ime_target_or_focused_input_opts(true, |ctx, _nid| {
            if ctx.node.is_secret() {
                return None;
            }
            let clean = if ctx.node.role == SemanticRole::MultilineTextInput {
                sanitize_multiline_text(preedit)
            } else {
                sanitize_single_line_text(preedit)
            };
            ctx.edit.ime_state.enabled = true;
            let sel_deleted = if !clean.is_empty() {
                if ctx
                    .edit
                    .selection_anchor_char_idx
                    .is_some_and(|a| a != ctx.edit.cursor_char_idx)
                {
                    push_undo_snapshot(ctx);
                }
                let d = delete_active_selection_in_node(ctx);
                ctx.edit.ime_state.pending_blur_commit = None;
                d
            } else {
                false
            };
            let keep_pinned = !clean.is_empty() || ctx.edit.ime_state.pending_blur_commit.is_some();
            let clamped_cursor = cursor_offset.map(|(s, e)| {
                let a = clean.floor_char_boundary(s.min(clean.len()));
                let b = clean.floor_char_boundary(e.min(clean.len()));
                (a.min(b), a.max(b))
            });
            let text_changed = sel_deleted || ctx.edit.ime_state.preedit != clean;
            let cursor_changed = ctx.edit.ime_state.preedit_cursor != clamped_cursor;
            if text_changed || cursor_changed {
                ctx.edit.ime_state.preedit = clean;
                ctx.edit.ime_state.preedit_cursor = clamped_cursor;
                ctx.edit.preferred_x = None;
                ctx.edit.needs_caret_scroll = true;
                if text_changed {
                    ctx.node.set_text_dirty(true);
                }
            }
            Some(((), keep_pinned))
        })
        .is_some()
    }

    /// Commits finalized IME text (`Ime::Commit(text)`) into `ime_target` (or the focused `<input>`),
    /// always unpinning `ime_target` when composition finishes.
    pub fn ime_commit(&mut self, raw_committed: &str) -> bool {
        let Some((nid, cb, updated_text, had_pending_blur, handled)) = self
            .with_ime_target_or_focused_input(|ctx, nid| {
                if ctx.node.is_secret() {
                    return None;
                }
                let clean = if ctx.node.role == SemanticRole::MultilineTextInput {
                    sanitize_multiline_text(raw_committed)
                } else {
                    sanitize_single_line_text(raw_committed)
                };
                ctx.edit.ime_state.enabled = true;
                ctx.edit.ime_state.preedit.clear();
                ctx.edit.ime_state.preedit_cursor = None;
                ctx.edit.preferred_x = None;
                ctx.edit.needs_caret_scroll = true;
                ctx.node.set_text_dirty(true);

                if let Some((start_char, end_char, blur_committed)) =
                    ctx.edit.ime_state.pending_blur_commit.take()
                {
                    if clean.is_empty() || blur_committed == clean {
                        return Some(((nid, None, String::new(), true, true), false));
                    }
                    let char_count = ctx.node.text.chars().count();
                    let s = start_char.min(char_count);
                    let e = end_char.min(char_count).max(s);
                    let b0 = char_to_byte_idx(&ctx.node.text, s);
                    let b1 = char_to_byte_idx(&ctx.node.text, e);
                    if ctx.node.text.get(b0..b1) != Some(blur_committed.as_str()) {
                        return Some(((nid, None, String::new(), true, false), false));
                    }
                    push_undo_snapshot(ctx);
                    ctx.node.text.replace_range(b0..b1, &clean);
                    ctx.edit.cursor_char_idx = s + clean.chars().count();
                    ctx.edit.selection_anchor_char_idx = None;
                    return Some((
                        (nid, ctx.on_input.clone(), ctx.node.text.clone(), true, true),
                        false,
                    ));
                }
                if clean.is_empty() {
                    return Some(((nid, None, String::new(), false, false), false));
                }
                let (cb, txt) = insert_clean_str_at_cursor(ctx, &clean);
                Some(((nid, cb, txt, false, true), false))
            })
        else {
            return false;
        };

        let blur_change = had_pending_blur
            .then(|| flush_deferred_blur_change(&self.inner, nid))
            .flatten();
        if let Some(on_input) = cb {
            batch(|| on_input(updated_text));
        }
        if let Some(blur) = blur_change {
            batch(|| (blur.callback)(blur.value));
        }
        handled
    }

    /// Finishes an active IME composition in-place (`ImeEvent::FinishComposing`), committing any
    /// remaining `preedit` into `ime_target` and unpinning `ime_target`.
    pub fn ime_finish_composing(&mut self) -> bool {
        let Some((nid, cb, updated_text, had_pending_blur)) = self
            .with_ime_target_or_focused_input(|ctx, nid| {
                if ctx.node.is_secret() {
                    return None;
                }
                let had_pending = ctx.edit.ime_state.pending_blur_commit.take().is_some();
                ctx.edit.ime_state.preedit_cursor = None;
                if ctx.edit.ime_state.preedit.is_empty() {
                    return Some(((nid, None, String::new(), had_pending), false));
                }
                let preedit_str = std::mem::take(&mut ctx.edit.ime_state.preedit);
                let (cb, txt) = insert_clean_str_at_cursor(ctx, &preedit_str);
                Some(((nid, cb, txt, had_pending), false))
            })
        else {
            return false;
        };
        let blur_change = had_pending_blur
            .then(|| flush_deferred_blur_change(&self.inner, nid))
            .flatten();
        if let Some(on_input) = cb {
            batch(|| on_input(updated_text));
        }
        if let Some(blur) = blur_change {
            batch(|| (blur.callback)(blur.value));
        }
        true
    }

    /// Notifies `ime_target` (or the focused `<input>`) that the platform IME session has been disabled (`Ime::Disabled`).
    pub fn ime_disabled(&mut self) -> bool {
        let Some((nid, had_pending_blur)) = self.with_ime_target_or_focused_input(|ctx, nid| {
            ctx.edit.ime_state.enabled = false;
            ctx.edit.ime_state.preedit.clear();
            ctx.edit.ime_state.preedit_cursor = None;
            let had_pending = ctx.edit.ime_state.pending_blur_commit.take().is_some();
            ctx.node.set_text_dirty(true);
            Some(((nid, had_pending), false))
        }) else {
            return false;
        };
        if had_pending_blur {
            if let Some(blur) = flush_deferred_blur_change(&self.inner, nid) {
                batch(|| (blur.callback)(blur.value));
            }
        }
        true
    }
}

struct DeferredBlurChange {
    callback: Rc<dyn Fn(String)>,
    value: String,
}

fn flush_deferred_blur_change(
    inner_rc: &std::rc::Rc<std::cell::RefCell<ViewTreeInner>>,
    nid: NodeId,
) -> Option<DeferredBlurChange> {
    let mut inner = inner_rc.borrow_mut();
    let is_still_focused = inner
        .a11y_engine
        .focused_id()
        .is_some_and(|ak_id| NodeId::try_from(ak_id).ok() == Some(nid));
    if is_still_focused {
        return None;
    }
    let cur_text = inner.node(nid)?.text.clone();
    let changed = inner
        .dom
        .sparse_mut()
        .text_edits
        .get_mut(&nid)
        .is_some_and(|ed| {
            if cur_text != ed.committed_value_on_focus {
                ed.committed_value_on_focus = cur_text.clone();
                true
            } else {
                false
            }
        });
    changed
        .then(|| inner.listeners(nid).and_then(|l| l.on_change.clone()))
        .flatten()
        .map(|callback| DeferredBlurChange {
            callback,
            value: cur_text,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ElementRoleFlags;

    #[test]
    fn focused_ime_cursor_area_does_not_mutate_scroll_or_consume_flag() {
        let mut tree = ViewTree::new();
        let input = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
        tree.set_inline_style(input, "width: 40px; height: 28px;");
        {
            let mut inner = tree.inner.borrow_mut();
            if let Some(n) = inner.node_mut(input) {
                n.text = "abcdefghijklmnopqrstuvwxyz0123456789".to_string();
                n.set_text_dirty(true);
            }
        }
        drop(tree.build_paint_scene(200, 200));
        assert!(tree.dispatch_pointer_down(10.0, 10.0));
        assert!(tree.dispatch_pointer_up());
        {
            let mut inner = tree.inner.borrow_mut();
            let ed = inner.ensure_text_edit(input);
            ed.scroll_x = 12.0;
            ed.scroll_y = 5.0;
            ed.needs_caret_scroll = true;
            ed.cursor_char_idx = 30;
        }
        let rect = tree.focused_ime_cursor_area();
        assert!(rect.is_some());
        let inner = tree.inner.borrow();
        let ed = inner.text_edit(input).expect("text edit");
        assert_eq!(ed.scroll_x, 12.0, "query must not mutate scroll_x");
        assert_eq!(ed.scroll_y, 5.0, "query must not mutate scroll_y");
        assert!(
            ed.needs_caret_scroll,
            "query must not consume needs_caret_scroll"
        );
    }

    #[test]
    fn focused_ime_cursor_area_does_not_mutate_cached_layout_or_text_dirty() {
        let mut tree = ViewTree::new();
        let input = tree.create_element_node(None, "input", None, None, ElementRoleFlags::INPUT);
        tree.set_inline_style(input, "width: 120px; height: 28px;");
        drop(tree.build_paint_scene(200, 200));
        assert!(tree.dispatch_pointer_down(10.0, 10.0));
        assert!(tree.dispatch_pointer_up());
        {
            let mut inner = tree.inner.borrow_mut();
            if let Some(n) = inner.node_mut(input) {
                n.text = "hello world".to_string();
                n.cached_text_layout = None;
                n.set_text_dirty(true);
            }
        }
        let held_borrow = tree.inner.borrow();
        let rect = tree.focused_ime_cursor_area();
        assert!(rect.is_some());
        let node = held_borrow.node(input).expect("input node");
        assert!(node.text_dirty(), "query must not clear text_dirty");
        assert!(
            node.cached_text_layout.is_none(),
            "query must not populate cached_text_layout"
        );
    }
}
