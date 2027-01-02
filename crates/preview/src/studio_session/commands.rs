//! `StudioCommand` dispatch, atomic Workbench remounting, key routing, and dark-mode class sync.

use super::{
    ArtboardPreset, ColorScheme, HostPageMountArgs, MatrixThemeSplit, MountedCache,
    PreviewThemeChoice, ReloadOutcome, StudioCommand, StudioSession, StyleCollectCtx,
    VirtualBufferMap, WorkbenchBuildCtx, WorkbenchMode, mount_host_page_view,
    mount_styled_workbench_view, normalize_path_key, resolve_nodes_at_source,
};
use krui_core::ViewTree;
use krui_ui_types::NodeId;
use std::path::{Path, PathBuf};

impl StudioSession {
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
            StudioCommand::SetWorkbenchMode { mode } => {
                let Some(next) = WorkbenchMode::parse(&mode) else {
                    return false;
                };
                self.remount_with_mode(next, vbufs)
            }
            StudioCommand::SetContainerWidth { width } => {
                self.remount_with_width(width.map(|w| w.clamp(160, 1280)), vbufs)
            }
            StudioCommand::SetMatrixThemeSplit { enabled } => {
                let split = if enabled {
                    MatrixThemeSplit::LightDark
                } else {
                    MatrixThemeSplit::Single
                };
                self.remount_with_split(split, vbufs)
            }
            StudioCommand::ResetState => {
                let outcome = self.reload_inner(vbufs, None, true);
                if matches!(outcome, ReloadOutcome::Remounted) && self.is_overlay_workbench_mode() {
                    let _ = self.apply_workbench_remount(vbufs);
                }
                self.counters.dirty = true;
                true
            }
            StudioCommand::SetHostPreview { file } => self.apply_host_preview_cmd(file, vbufs),
        }
    }

    fn remount_with_mode(&mut self, next: WorkbenchMode, vbufs: &VirtualBufferMap) -> bool {
        let prev = self.view.workbench.mode;
        self.view.workbench.mode = next;
        if self.apply_workbench_remount(vbufs) {
            true
        } else {
            self.view.workbench.mode = prev;
            false
        }
    }

    fn remount_with_width(&mut self, next: Option<u32>, vbufs: &VirtualBufferMap) -> bool {
        let prev = self.view.workbench.container_width;
        self.view.workbench.container_width = next;
        if self.apply_workbench_remount(vbufs) {
            true
        } else {
            self.view.workbench.container_width = prev;
            false
        }
    }

    fn remount_with_split(&mut self, next: MatrixThemeSplit, vbufs: &VirtualBufferMap) -> bool {
        let prev = self.view.workbench.theme_split;
        self.view.workbench.theme_split = next;
        if self.apply_workbench_remount(vbufs) {
            true
        } else {
            self.view.workbench.theme_split = prev;
            false
        }
    }

    fn apply_host_preview_cmd(&mut self, file: Option<String>, vbufs: &VirtualBufferMap) -> bool {
        if let Some(ref f) = file {
            let key = normalize_path_key(Path::new(f));
            let allowed = self
                .view
                .workbench
                .hosts
                .iter()
                .any(|h| normalize_path_key(Path::new(&h.file)) == key);
            if !allowed {
                return false;
            }
        }
        let prev_host = self.view.workbench.active_host.clone();
        let prev_mode = self.view.workbench.mode;
        self.view.workbench.active_host = file;
        if self.view.workbench.active_host.is_some() {
            self.view.workbench.mode = WorkbenchMode::HostPage;
        } else if self.view.workbench.mode == WorkbenchMode::HostPage {
            self.view.workbench.mode = WorkbenchMode::ComponentFit;
        }
        if self.apply_workbench_remount(vbufs) {
            true
        } else {
            self.view.workbench.active_host = prev_host;
            self.view.workbench.mode = prev_mode;
            false
        }
    }

    pub(super) fn apply_workbench_remount(&mut self, vbufs: &VirtualBufferMap) -> bool {
        let dark_mode = self.tree.effective_color_scheme() == ColorScheme::Dark;
        match self.view.workbench.mode {
            WorkbenchMode::VariantMatrix | WorkbenchMode::ContextShell(_) => {
                let ctx = WorkbenchBuildCtx {
                    target_htmlx: &self.target_path,
                    vbufs,
                    store: &self.state,
                    contract: self.view.workbench.contract.as_ref(),
                    resolved_theme: self.cache.resolved_theme,
                    dark_mode,
                    bind_queue: &self.bind_queue,
                };
                let style_ctx = StyleCollectCtx {
                    target_htmlx: &self.target_path,
                    vbufs,
                    resolved_theme: self.cache.resolved_theme,
                    user_css_paths: &self.cache.user_css_paths,
                    extra_stylesheets: &self.view.extra_stylesheets,
                    standalone_stage: true,
                    mounted_components: &self.cache.mounted_components,
                    tracked_files: &self.cache.tracked_files,
                };
                let Some(out) = mount_styled_workbench_view(
                    &ctx,
                    self.view.workbench.mode,
                    self.view.workbench.theme_split,
                    self.view.scheme_pref,
                    &style_ctx,
                ) else {
                    return false;
                };
                self.tree = out.tree;
                self.cache.stage_root = Some(out.stage_root);
                self.cache.node_meta = out.node_meta;
                self.cache.widget_root = None;
                self.clear_inspector();
                self.view.workbench.measured_size = out.size;
                self.view.artboard.set_custom_size(out.size.0, out.size.1);
                self.counters.dirty = true;
                true
            }
            WorkbenchMode::HostPage => {
                let Some(host_file) = self
                    .view
                    .workbench
                    .active_host
                    .clone()
                    .or_else(|| self.view.workbench.hosts.first().map(|h| h.file.clone()))
                else {
                    return false;
                };
                let Some(out) = mount_host_page_view(&HostPageMountArgs {
                    host_file,
                    vbufs,
                    theme_choice: self.view.theme_choice,
                    dark_mode,
                    scheme_pref: self.view.scheme_pref,
                    extra_stylesheets: &self.view.extra_stylesheets,
                    bind_queue: &self.bind_queue,
                }) else {
                    return false;
                };
                self.view.workbench.active_host = Some(out.host_file);
                self.view.artboard.set_custom_size(1280, 800);
                self.tree = out.tree;
                let m = out.mounted;
                self.cache = MountedCache {
                    tracked_files: m.tracked_files,
                    mounted_components: m.mounted_components,
                    node_meta: m.node_meta,
                    markup_hash: m.markup_hash,
                    style_hash: m.style_hash,
                    resolved_theme: m.resolved_theme,
                    stage_root: m.stage_root,
                    widget_root: m.widget_root,
                    standalone_stage: m.standalone_stage,
                    user_css_paths: m.user_css_paths,
                };
                self.clear_inspector();
                self.counters.dirty = true;
                true
            }
            WorkbenchMode::ComponentFit | WorkbenchMode::FullPage => {
                let st = self.state.clone();
                drop(self.reload_inner(vbufs, Some(&st), true));
                true
            }
        }
    }

    pub(super) fn is_overlay_workbench_mode(&self) -> bool {
        matches!(
            self.view.workbench.mode,
            WorkbenchMode::VariantMatrix | WorkbenchMode::ContextShell(_) | WorkbenchMode::HostPage
        )
    }

    pub(super) fn clear_inspector(&mut self) {
        self.inspector.selected = None;
        self.inspector.hovered = None;
        self.inspector.secondary_matches.clear();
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
        if self.is_overlay_workbench_mode() {
            let _ = self.apply_workbench_remount(vbufs);
        }
        true
    }

    fn remount_if_changed(&mut self, changed: bool, vbufs: &VirtualBufferMap) -> bool {
        if !changed {
            return false;
        }
        let st = self.state.clone();
        drop(self.reload_inner(vbufs, Some(&st), true));
        if self.is_overlay_workbench_mode() {
            let _ = self.apply_workbench_remount(vbufs);
        }
        true
    }
}

pub(super) fn apply_studio_key_action(tree: &mut ViewTree, action: krui_ui_types::KeyAction) {
    use krui_ui_types::KeyAction;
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

/// Synchronizes the `krui-theme-dark` class on `stage_root` with the active color scheme.
pub(super) fn sync_dark_mode_class(tree: &mut ViewTree, stage_root: Option<NodeId>) {
    let Some(root_id) = stage_root else { return };
    let is_dark = tree.effective_color_scheme() == ColorScheme::Dark;
    let Some(snap) = tree.inspect_node(root_id) else {
        return;
    };
    let mut classes = snap.classes;
    if is_dark == classes.iter().any(|c| c == "krui-theme-dark") {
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
