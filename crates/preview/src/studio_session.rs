//! Unified `.htmlx` live preview studio session orchestrating parsing, state, CSS hot-patching,
//! picking/source-sync overlays, and interactive Run-mode input forwarding.

use crate::device_frame::{
    DeviceFramePreset, PreviewOverlayFlags, PreviewOverlayKind, PreviewThemeChoice,
};
use crate::eval_state::PreviewStateStore;
use crate::mounter::{
    MountOptions, PendingBindMutation, PreviewNodeMeta, StyleCollectCtx, collect_stylesheets_only,
    compile_and_mount,
};
use crate::overlay::{OverlayContext, draw_studio_overlays};
use crate::panel_wire::{PreviewDiagnostic, StudioCommand, panel_key_to_key_info};
use crate::studio_artboard::{ArtboardPreset, ArtboardViewport, DiagnosticBannerState};
use crate::studio_inspector::{StudioInspectorState, StudioSnapshot};
use crate::studio_source_sync::resolve_nodes_at_source;
use crate::workspace_index::{VirtualBufferMap, normalize_path_key, read_with_virtual};
use krui_controls::themes::BuiltInTheme;
use krui_core::{HoveredCursorKind, ViewTree};
use krui_scene::PaintScene;
use krui_style::{ColorScheme, ColorSchemePreference, LayoutRect};
use krui_text::TextEngine;
use krui_ui_types::{InputKind, KeyAction, Mods, NodeId};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Focused IME state snapshot emitted to the host bridge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StudioImeState {
    pub enabled: bool,
    pub is_password: bool,
    pub caret_rect: Option<LayoutRect>,
}

/// Outcome returned after applying a reload/buffer update to [`StudioSession`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReloadOutcome {
    Unchanged,
    CssPatched,
    Remounted,
    Failed(PreviewDiagnostic),
}

struct MountedCache {
    tracked_files: Vec<PathBuf>,
    mounted_components: Vec<(PathBuf, String)>,
    node_meta: HashMap<NodeId, PreviewNodeMeta>,
    markup_hash: u64,
    style_hash: u64,
    resolved_theme: Option<BuiltInTheme>,
    stage_root: Option<NodeId>,
    standalone_stage: bool,
    user_css_paths: Vec<PathBuf>,
}

struct ViewportPrefs {
    theme_choice: PreviewThemeChoice,
    scheme_pref: ColorSchemePreference,
    device_frame: Option<DeviceFramePreset>,
    artboard: ArtboardViewport,
    overlays: PreviewOverlayFlags,
    extra_stylesheets: Vec<PathBuf>,
}

#[derive(Default)]
struct SessionCounters {
    reload_count: u64,
    style_patch_count: u64,
    dirty: bool,
}

/// Standalone `.htmlx` live preview session driving `ViewTree` + Studio Inspector overlays.
pub struct StudioSession {
    target_path: PathBuf,
    tree: ViewTree,
    text_engine: TextEngine,
    state: PreviewStateStore,
    bind_queue: Rc<RefCell<Vec<PendingBindMutation>>>,
    cache: MountedCache,
    view: ViewportPrefs,
    inspector: StudioInspectorState,
    banner: DiagnosticBannerState,
    counters: SessionCounters,
}

impl StudioSession {
    /// Initializes a preview session for `target_htmlx`.
    pub fn start(
        target_htmlx: &Path,
        preset: ArtboardPreset,
        theme_choice: PreviewThemeChoice,
        vbufs: &VirtualBufferMap,
    ) -> Result<Self, PreviewDiagnostic> {
        let bind_queue = Rc::new(RefCell::new(Vec::new()));
        let mut tree = ViewTree::new();
        let mount_opts = MountOptions {
            theme_choice,
            dark_mode: false,
            extra_stylesheets: &[],
            state_override: None,
        };
        let (mounted, state) =
            compile_and_mount(&mut tree, target_htmlx, vbufs, &mount_opts, &bind_queue)?;
        let scheme_pref = ColorSchemePreference::System;
        tree.set_color_scheme_preference(scheme_pref);
        sync_dark_mode_class(&mut tree, mounted.stage_root);
        Ok(Self {
            target_path: target_htmlx.to_path_buf(),
            tree,
            text_engine: TextEngine::new(),
            state,
            bind_queue,
            cache: MountedCache {
                tracked_files: mounted.tracked_files,
                mounted_components: mounted.mounted_components,
                node_meta: mounted.node_meta,
                markup_hash: mounted.markup_hash,
                style_hash: mounted.style_hash,
                resolved_theme: mounted.resolved_theme,
                stage_root: mounted.stage_root,
                standalone_stage: mounted.standalone_stage,
                user_css_paths: mounted.user_css_paths,
            },
            view: ViewportPrefs {
                theme_choice,
                scheme_pref,
                device_frame: None,
                artboard: ArtboardViewport::new(preset),
                overlays: PreviewOverlayFlags::default(),
                extra_stylesheets: Vec::new(),
            },
            inspector: StudioInspectorState {
                pick_mode: true,
                ..StudioInspectorState::default()
            },
            banner: DiagnosticBannerState::default(),
            counters: SessionCounters {
                dirty: true,
                ..SessionCounters::default()
            },
        })
    }

    #[must_use]
    pub fn target_path(&self) -> &Path {
        &self.target_path
    }

    #[must_use]
    pub fn tracked_files(&self) -> &[PathBuf] {
        &self.cache.tracked_files
    }

    #[must_use]
    pub fn active_diagnostic(&self) -> Option<&PreviewDiagnostic> {
        self.banner.active.as_ref()
    }

    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.counters.dirty || self.tree.is_paint_dirty()
    }

    #[must_use]
    pub fn device_frame(&self) -> Option<DeviceFramePreset> {
        self.view.device_frame
    }

    #[must_use]
    pub fn overlays(&self) -> PreviewOverlayFlags {
        self.view.overlays
    }

    #[must_use]
    pub fn theme_choice(&self) -> PreviewThemeChoice {
        self.view.theme_choice
    }

    #[must_use]
    pub fn resolved_theme(&self) -> Option<BuiltInTheme> {
        self.cache.resolved_theme
    }

    #[must_use]
    pub fn stage_root(&self) -> Option<NodeId> {
        self.cache.stage_root
    }

    /// Installs explicit unscoped user stylesheets (from `--css` / `krui.previewStylesheets`)
    /// and remounts so they participate in cascade order and disk hot-patching.
    pub fn set_extra_stylesheets(&mut self, paths: Vec<PathBuf>, vbufs: &VirtualBufferMap) {
        self.view.extra_stylesheets = paths;
        let st = self.state.clone();
        drop(self.reload_inner(vbufs, Some(&st), true));
    }

    #[must_use]
    pub fn scheme_pref(&self) -> ColorSchemePreference {
        self.view.scheme_pref
    }

    #[must_use]
    pub fn node_count(&self) -> usize {
        self.tree.node_count()
    }

    #[must_use]
    pub fn relayout_passes(&self) -> u64 {
        self.tree.relayout_passes()
    }

    #[must_use]
    pub fn reload_count(&self) -> u64 {
        self.counters.reload_count
    }

    #[must_use]
    pub fn physical_size(&self) -> (u32, u32) {
        self.view.device_frame.map_or_else(
            || self.view.artboard.physical_size(),
            DeviceFramePreset::viewport_size,
        )
    }

    #[must_use]
    pub fn logical_size(&self) -> (u32, u32) {
        self.view.device_frame.map_or_else(
            || self.view.artboard.logical_size(),
            DeviceFramePreset::viewport_size,
        )
    }

    #[must_use]
    pub fn cursor_kind(&self) -> &'static str {
        if self.inspector.pick_mode {
            return "default";
        }
        match self.tree.hovered_cursor_kind() {
            HoveredCursorKind::Text => "text",
            HoveredCursorKind::Pointer => "pointer",
            _ => "default",
        }
    }

    #[must_use]
    pub fn ime_state(&self) -> StudioImeState {
        let kind = self.tree.focused_input_kind();
        let is_password = kind == Some(InputKind::Password);
        StudioImeState {
            enabled: kind.is_some() && !is_password,
            is_password,
            caret_rect: self.tree.focused_ime_cursor_area(),
        }
    }

    pub fn set_color_scheme(&mut self, pref: ColorSchemePreference) {
        if self.view.scheme_pref != pref {
            self.view.scheme_pref = pref;
            self.tree.set_color_scheme_preference(pref);
            sync_dark_mode_class(&mut self.tree, self.cache.stage_root);
            self.counters.dirty = true;
        }
    }

    pub fn set_device_frame(&mut self, frame: Option<DeviceFramePreset>) {
        if self.view.device_frame != frame {
            self.view.device_frame = frame;
            self.counters.dirty = true;
        }
    }

    pub fn set_overlay(&mut self, kind: PreviewOverlayKind, enabled: bool) {
        self.view.overlays.set(kind, enabled);
        self.counters.dirty = true;
    }

    pub fn resize_logical(&mut self, width: u32, height: u32) {
        if self.view.device_frame.is_none() {
            self.view.artboard.set_custom_size(width, height);
            self.counters.dirty = true;
        }
    }

    /// Switches preview to a new `.htmlx` file while preserving current viewport/theme prefs.
    pub fn switch_target(
        &mut self,
        target_htmlx: &Path,
        vbufs: &VirtualBufferMap,
    ) -> ReloadOutcome {
        self.target_path = target_htmlx.to_path_buf();
        let outcome = self.reload_inner(vbufs, None, true);
        if matches!(outcome, ReloadOutcome::Remounted) {
            self.inspector.selected = None;
            self.inspector.hovered = None;
            self.inspector.secondary_matches.clear();
        }
        outcome
    }

    /// Reloads the active target, fast-patching stylesheets when markup is unchanged.
    pub fn reload(&mut self, vbufs: &VirtualBufferMap) -> ReloadOutcome {
        let st = self.state.clone();
        self.reload_inner(vbufs, Some(&st), false)
    }

    /// Forces a fresh remount re-reading sibling `.rs` defaults (e.g., on `.rs` save or Restart).
    pub fn restart(&mut self, vbufs: &VirtualBufferMap) -> ReloadOutcome {
        self.reload_inner(vbufs, None, true)
    }

    /// Drains any pending Run-mode `bind:*` mutations and refreshes the tree.
    pub fn flush_pending_binds(&mut self, vbufs: &VirtualBufferMap) -> bool {
        let pending: Vec<PendingBindMutation> = std::mem::take(&mut *self.bind_queue.borrow_mut());
        if pending.is_empty() {
            return false;
        }
        for item in pending {
            let _ = self.state.mutate_field(&item.path, item.kind, &item.value);
        }
        let st = self.state.clone();
        drop(self.reload_inner(vbufs, Some(&st), true));
        true
    }

    /// Applies one JSON `StudioCommand` from the VS Code webview.
    pub fn apply_command(&mut self, cmd: StudioCommand, vbufs: &VirtualBufferMap) -> bool {
        match cmd {
            StudioCommand::SetPreset { slug } => self.apply_preset(&slug),
            StudioCommand::SetCustomSize { width, height } => {
                self.view.artboard.set_custom_size(width, height);
                self.counters.dirty = true;
                true
            }
            StudioCommand::SetRenderScale { scale } => {
                let changed = self.view.artboard.set_render_scale(scale);
                self.counters.dirty |= changed;
                changed
            }
            StudioCommand::SetTheme { slug } => self.apply_theme(&slug, vbufs),
            StudioCommand::SetPickMode { enabled } => {
                self.inspector.pick_mode = enabled;
                self.counters.dirty = true;
                true
            }
            StudioCommand::PickAt { x, y } => {
                self.inspector.selected = self
                    .tree
                    .hit_test_any(x, y)
                    .filter(|id| self.cache.node_meta.contains_key(id));
                self.inspector.secondary_matches.clear();
                self.counters.dirty = true;
                true
            }
            StudioCommand::HoverAt { x, y } => {
                let hit = self
                    .tree
                    .hit_test_any(x, y)
                    .filter(|id| self.cache.node_meta.contains_key(id));
                let changed = hit != self.inspector.hovered;
                if changed {
                    self.inspector.hovered = hit;
                    self.counters.dirty = true;
                }
                changed
            }
            StudioCommand::SelectNode { path_key } => {
                self.inspector.selected = self
                    .cache
                    .node_meta
                    .iter()
                    .find(|(_, m)| m.path_key == path_key)
                    .map(|(&id, _)| id);
                self.inspector.secondary_matches.clear();
                self.counters.dirty = true;
                true
            }
            StudioCommand::SelectAtSource { file, line, column } => {
                let target_file = if file.is_empty() {
                    self.target_path.clone()
                } else {
                    PathBuf::from(file)
                };
                let (primary, secondary) =
                    resolve_nodes_at_source(&self.cache.node_meta, &target_file, line, column);
                self.inspector.selected = primary;
                self.inspector.secondary_matches = secondary;
                self.counters.dirty = true;
                true
            }
            StudioCommand::MutateField { path, kind, value } => {
                let changed = self.state.mutate_field(&path, &kind, &value);
                self.remount_if_changed(changed, vbufs)
            }
            StudioCommand::PushListItem { path } => {
                let changed = self.state.push_list_item(&path);
                self.remount_if_changed(changed, vbufs)
            }
            StudioCommand::PopListItem { path } => {
                let changed = self.state.pop_list_item(&path);
                self.remount_if_changed(changed, vbufs)
            }
            StudioCommand::InvokeAction { path: _ } | StudioCommand::RequestSync => {
                self.counters.dirty = true;
                true
            }
        }
    }

    pub fn handle_pointer_down(&mut self, x: f32, y: f32, mod_bits: u8, time_ms: u64) {
        let mods = Mods::NONE
            .with_shift((mod_bits & 1) != 0)
            .with_ctrl((mod_bits & 2) != 0)
            .with_alt((mod_bits & 4) != 0);
        let _ = self
            .tree
            .dispatch_pointer_down_with_mods_at_time(x, y, mods, time_ms);
        self.counters.dirty = true;
    }

    pub fn handle_pointer_move(&mut self, x: f32, y: f32) {
        let _ = self.tree.dispatch_pointer_move(x, y);
        self.counters.dirty = true;
    }

    pub fn handle_pointer_up(&mut self, x: f32, y: f32) {
        let _ = self.tree.dispatch_pointer_up_at(x, y);
        self.counters.dirty = true;
    }

    pub fn handle_pointer_leave(&mut self) {
        let _ = self.tree.dispatch_pointer_leave();
        self.counters.dirty = true;
    }

    pub fn handle_wheel(&mut self, x: f32, y: f32, delta_y: f32) {
        let _ = self.tree.dispatch_wheel(x, y, 0.0, delta_y, Mods::NONE);
        self.counters.dirty = true;
    }

    pub fn handle_key_down(&mut self, key: &str, mod_bits: u8, repeat: bool) {
        let (info, mods) = panel_key_to_key_info(key, mod_bits);
        let action = self.tree.dispatch_routed_key(&info, mods, repeat);
        apply_studio_key_action(&mut self.tree, action);
        self.counters.dirty = true;
    }

    pub fn handle_ime_preedit(&mut self, text: &str, start: usize, end: usize) {
        let _ = self.tree.ime_preedit(text, Some((start, end)));
        self.counters.dirty = true;
    }

    pub fn handle_ime_commit(&mut self, text: &str) {
        let _ = self.tree.ime_commit(text);
        self.counters.dirty = true;
    }

    /// Builds the `PaintScene` with HiDPI scale and Studio overlays composited on top.
    pub fn build_paint_scene(&mut self, last_frame_us: u128) -> PaintScene {
        let (lw, lh) = self.logical_size();
        let (pw, _ph) = self.physical_size();
        let scale = (pw as f32 / lw.max(1) as f32).max(1.0);
        self.tree.set_scale_factor(scale);
        let (mut scene, _relayout) = self.tree.build_paint_scene(lw, lh);
        scene.scale_factor = scale;
        draw_studio_overlays(
            &mut scene,
            &mut self.text_engine,
            &OverlayContext {
                tree: &self.tree,
                node_meta: &self.cache.node_meta,
                inspector: &self.inspector,
                overlays: self.view.overlays,
                diagnostic: self.banner.active.as_ref(),
                last_frame_us,
            },
        );
        self.counters.dirty = false;
        scene
    }

    /// Produces the current `StudioSnapshot` JSON model for the VS Code Studio drawer.
    #[must_use]
    pub fn snapshot(&self) -> StudioSnapshot {
        let (w, h) = self.logical_size();
        StudioSnapshot {
            preset: self.view.artboard.preset.slug(),
            width: w,
            height: h,
            render_scale: self.view.artboard.render_scale,
            theme: self.view.theme_choice.slug().to_string(),
            resolved_theme: self.cache.resolved_theme.map(|t| t.slug().to_string()),
            pick_mode: self.inspector.pick_mode,
            reload_count: self.counters.reload_count,
            style_patch_count: self.counters.style_patch_count,
            selected: self
                .inspector
                .build_selected_detail(&self.tree, &self.cache.node_meta),
            visual_tree: self
                .inspector
                .build_visual_tree(&self.tree, &self.cache.node_meta),
            fields: self.state.field_snapshots(),
            actions: self.state.actions().to_vec(),
        }
    }

    fn apply_preset(&mut self, slug: &str) -> bool {
        let Some(p) = ArtboardPreset::parse(slug) else {
            return false;
        };
        self.view.artboard.set_preset(p);
        self.counters.dirty = true;
        true
    }

    fn apply_theme(&mut self, slug: &str, vbufs: &VirtualBufferMap) -> bool {
        let Some(choice) = PreviewThemeChoice::parse(slug) else {
            return false;
        };
        self.view.theme_choice = choice;
        let st = self.state.clone();
        drop(self.reload_inner(vbufs, Some(&st), true));
        true
    }

    fn remount_if_changed(&mut self, changed: bool, vbufs: &VirtualBufferMap) -> bool {
        if !changed {
            return false;
        }
        let st = self.state.clone();
        drop(self.reload_inner(vbufs, Some(&st), true));
        true
    }

    fn reload_inner(
        &mut self,
        vbufs: &VirtualBufferMap,
        state_override: Option<&PreviewStateStore>,
        force_remount: bool,
    ) -> ReloadOutcome {
        let same_target =
            self.cache.mounted_components.first().is_some_and(|(p, _)| {
                normalize_path_key(p) == normalize_path_key(&self.target_path)
            });
        let style_ctx = StyleCollectCtx {
            target_htmlx: &self.target_path,
            vbufs,
            resolved_theme: self.cache.resolved_theme,
            user_css_paths: &self.cache.user_css_paths,
            extra_stylesheets: &self.view.extra_stylesheets,
            standalone_stage: self.cache.standalone_stage,
            mounted_components: &self.cache.mounted_components,
            tracked_files: &self.cache.tracked_files,
        };
        if !force_remount
            && same_target
            && self.markup_is_unchanged(vbufs)
            && let Ok(patched) = collect_stylesheets_only(&style_ctx)
        {
            if patched.style_hash == self.cache.style_hash {
                if self.banner.active.is_none() {
                    return ReloadOutcome::Unchanged;
                }
                self.cache.tracked_files = patched.next_tracked_files;
                self.banner.clear();
                self.counters.dirty = true;
                return ReloadOutcome::CssPatched;
            }
            let refs: Vec<&str> = patched.sheets.iter().map(String::as_str).collect();
            self.tree.replace_author_stylesheets(&refs);
            self.cache.style_hash = patched.style_hash;
            self.cache.tracked_files = patched.next_tracked_files;
            self.counters.style_patch_count = self.counters.style_patch_count.saturating_add(1);
            self.banner.clear();
            self.counters.dirty = true;
            return ReloadOutcome::CssPatched;
        }

        let mut next_tree = ViewTree::new();
        next_tree.set_color_scheme_preference(self.view.scheme_pref);
        let dark_mode = next_tree.effective_color_scheme() == ColorScheme::Dark;
        let mount_opts = MountOptions {
            theme_choice: self.view.theme_choice,
            dark_mode,
            extra_stylesheets: &self.view.extra_stylesheets,
            state_override: same_target.then_some(state_override).flatten(),
        };
        match compile_and_mount(
            &mut next_tree,
            &self.target_path,
            vbufs,
            &mount_opts,
            &self.bind_queue,
        ) {
            Ok((mounted, next_state)) => {
                if !force_remount
                    && same_target
                    && self.banner.active.is_none()
                    && mounted.markup_hash == self.cache.markup_hash
                    && mounted.style_hash == self.cache.style_hash
                {
                    return ReloadOutcome::Unchanged;
                }
                if !same_target {
                    self.inspector.selected = None;
                    self.inspector.hovered = None;
                    self.inspector.secondary_matches.clear();
                }
                next_tree.set_color_scheme_preference(self.view.scheme_pref);
                sync_dark_mode_class(&mut next_tree, mounted.stage_root);
                self.tree = next_tree;
                self.state = next_state;
                self.cache = MountedCache {
                    tracked_files: mounted.tracked_files,
                    mounted_components: mounted.mounted_components,
                    node_meta: mounted.node_meta,
                    markup_hash: mounted.markup_hash,
                    style_hash: mounted.style_hash,
                    resolved_theme: mounted.resolved_theme,
                    stage_root: mounted.stage_root,
                    standalone_stage: mounted.standalone_stage,
                    user_css_paths: mounted.user_css_paths,
                };
                self.banner.clear();
                self.counters.reload_count = self.counters.reload_count.saturating_add(1);
                self.counters.dirty = true;
                ReloadOutcome::Remounted
            }
            Err(diag) => {
                self.banner.set(diag.clone());
                self.counters.dirty = true;
                ReloadOutcome::Failed(diag)
            }
        }
    }

    fn markup_is_unchanged(&self, vbufs: &VirtualBufferMap) -> bool {
        let mut sources = BTreeMap::new();
        for path in &self.cache.tracked_files {
            if !path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("htmlx"))
            {
                continue;
            }
            let Ok(src) = read_with_virtual(path, vbufs) else {
                return false;
            };
            let mut fh = std::collections::hash_map::DefaultHasher::new();
            src.hash(&mut fh);
            sources.insert(normalize_path_key(path), fh.finish());
        }
        if sources.is_empty() {
            return false;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for (k, v) in &sources {
            k.hash(&mut h);
            v.hash(&mut h);
        }
        h.finish() == self.cache.markup_hash
    }
}

fn apply_studio_key_action(tree: &mut ViewTree, action: KeyAction) {
    let _handled = match action {
        KeyAction::None | KeyAction::Copy | KeyAction::Cut | KeyAction::Paste => false,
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
        KeyAction::Undo => tree.dispatch_undo(),
        KeyAction::Redo => tree.dispatch_redo(),
        KeyAction::PageUp => tree.dispatch_page_up(),
        KeyAction::PageDown => tree.dispatch_page_down(),
        KeyAction::ScrollUp => tree.dispatch_scroll_up(),
        KeyAction::ScrollDown => tree.dispatch_scroll_down(),
    };
}

fn sync_dark_mode_class(tree: &mut ViewTree, stage_root: Option<NodeId>) {
    let Some(root_id) = stage_root else {
        return;
    };
    let is_dark = tree.effective_color_scheme() == ColorScheme::Dark;
    let Some(snap) = tree.inspect_node(root_id) else {
        return;
    };
    let mut classes = snap.classes;
    let has_dark = classes.iter().any(|c| c == "krui-theme-dark");
    if is_dark == has_dark {
        return;
    }
    if is_dark {
        classes.push("krui-theme-dark".to_string());
    } else {
        classes.retain(|c| c != "krui-theme-dark");
    }
    let refs: Vec<&str> = classes.iter().map(String::as_str).collect();
    tree.set_element_classes(root_id, &refs);
}
