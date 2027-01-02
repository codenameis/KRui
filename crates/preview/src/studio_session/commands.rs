//! `StudioCommand` dispatch, atomic Workbench remounting, key routing, and dark-mode class sync.

use super::{
    ArtboardPreset, CachedTargetPrefs, CanvasBackground, ColorScheme, HostPageMountArgs,
    MatrixThemeSplit, MountedCache, PreviewThemeChoice, ReloadOutcome, ReloadStateMode,
    StudioCommand, StudioSession, VirtualBufferMap, WorkbenchBuildCtx, WorkbenchMode,
    mount_host_page_view, mount_styled_workbench_view, normalize_path_key, resolve_nodes_at_source,
    sync_stage_background_classes, uses_canvas_bg_override_for,
};
use crate::device_frame::{CheckerPalette, prepend_checker_backdrop};
use crate::mounter::{StyleCollectCtx, apply_effective_scheme_to_tree};
use crate::studio_workbench::remeasure_fit_if_needed;
use krui_scene::PaintScene;
use krui_style::ColorSchemePreference;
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
                if !enabled {
                    self.inspector.hovered = None;
                }
                self.counters.dirty = true;
                true
            }
            StudioCommand::PickAt { x, y } => {
                self.inspector.selected = self
                    .rt
                    .tree
                    .hit_test_any(x, y)
                    .filter(|id| self.cache.node_meta.contains_key(id));
                self.inspector.secondary_matches.clear();
                self.counters.dirty = true;
                true
            }
            StudioCommand::HoverAt { x, y } => self.apply_hover_at(x, y),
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
                self.apply_select_at_source(file, line, column)
            }
            StudioCommand::MutateField { path, kind, value } => {
                let changed = self.rt.state.mutate_field(&path, &kind, &value);
                self.remount_if_changed(changed, vbufs)
            }
            StudioCommand::PushListItem { path } => {
                let changed = self.rt.state.push_list_item(&path);
                self.remount_if_changed(changed, vbufs)
            }
            StudioCommand::PopListItem { path } => {
                let changed = self.rt.state.pop_list_item(&path);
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
            StudioCommand::SetContainerWidth { width } => self.apply_container_width(width),
            StudioCommand::SetCanvasBackground { bg } => self.apply_canvas_background(&bg),
            StudioCommand::SetExternalHud { enabled } => {
                if self.view.external_hud == enabled {
                    return false;
                }
                self.view.external_hud = enabled;
                self.counters.dirty = true;
                true
            }
            StudioCommand::SetSystemColorScheme { dark } => self.apply_system_color_scheme(dark),
            StudioCommand::SetMatrixThemeSplit { enabled } => {
                let split = if enabled {
                    MatrixThemeSplit::LightDark
                } else {
                    MatrixThemeSplit::Single
                };
                self.remount_with_split(split, vbufs)
            }
            StudioCommand::ResetState => {
                let outcome = self.reload_inner(vbufs, ReloadStateMode::Fresh, true);
                if matches!(outcome, ReloadOutcome::Remounted)
                    && self.view.workbench.mode != WorkbenchMode::HostPage
                    && self.is_overlay_workbench_mode()
                {
                    let _ = self.apply_workbench_remount(vbufs);
                }
                self.counters.dirty = true;
                true
            }
            StudioCommand::SetHostPreview { file } => self.apply_host_preview_cmd(file, vbufs),
        }
    }

    fn apply_hover_at(&mut self, x: f32, y: f32) -> bool {
        if !self.inspector.pick_mode || !self.view.overlays.guides() {
            if self.inspector.hovered.take().is_some() {
                self.counters.dirty = true;
                return true;
            }
            return false;
        }
        let hit = self
            .rt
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

    fn apply_select_at_source(&mut self, file: String, line: u32, column: u32) -> bool {
        let target_file = if file.is_empty() {
            self.target.path.clone()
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

    fn apply_container_width(&mut self, width: Option<u32>) -> bool {
        let next = width.map(|w| w.clamp(160, 1280));
        if self.view.workbench.container_width == next {
            return false;
        }
        self.view.workbench.container_width = next;
        self.sync_stage_appearance();
        self.counters.dirty = true;
        true
    }

    fn apply_system_color_scheme(&mut self, dark: bool) -> bool {
        let next = if dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
        if self.view.scheme.system == next {
            return false;
        }
        let prev_eff = self.effective_color_scheme();
        self.view.scheme.system = next;
        let next_eff = self.effective_color_scheme();
        self.sync_active_scheme();
        if next_eff != prev_eff {
            self.counters.dirty = true;
            true
        } else {
            false
        }
    }

    fn apply_canvas_background(&mut self, bg: &str) -> bool {
        let Some(next) = CanvasBackground::parse(bg) else {
            return false;
        };
        let reset_pref = next.recommended_color_scheme().is_some()
            && self.view.scheme.pref != ColorSchemePreference::System;
        if self.view.canvas_bg == next && !reset_pref {
            return false;
        }
        self.view.canvas_bg = next;
        if reset_pref {
            self.view.scheme.pref = ColorSchemePreference::System;
        }
        self.sync_active_scheme();
        self.sync_stage_appearance();
        self.counters.dirty = true;
        true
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

    pub(super) fn restore_cached_workbench_prefs(
        &mut self,
        prefs: CachedTargetPrefs,
        vbufs: &VirtualBufferMap,
    ) {
        let prev_mode = self.view.workbench.mode;
        let prev_cw = self.view.workbench.container_width;
        let prev_split = self.view.workbench.theme_split;
        let prev_host = self.view.workbench.active_host.clone();
        let host_allowed = prefs.active_host.as_ref().is_none_or(|af| {
            let key = normalize_path_key(Path::new(af));
            self.view
                .workbench
                .hosts
                .iter()
                .any(|h| normalize_path_key(Path::new(&h.file)) == key)
        });
        if host_allowed {
            self.view.workbench.active_host = prefs.active_host;
        }
        self.view.workbench.container_width = prefs.container_width;
        self.view.workbench.theme_split = prefs.theme_split;
        let mode_can_apply = prefs.mode != self.view.workbench.mode
            && (prefs.mode != WorkbenchMode::HostPage || host_allowed)
            && (self.view.workbench.is_standalone || prefs.mode == WorkbenchMode::HostPage);
        if mode_can_apply {
            self.view.workbench.mode = prefs.mode;
            if !self.apply_workbench_remount(vbufs) {
                self.view.workbench.mode = prev_mode;
                self.view.workbench.container_width = prev_cw;
                self.view.workbench.theme_split = prev_split;
                self.view.workbench.active_host = prev_host;
            }
        } else if prefs.container_width != prev_cw {
            remeasure_fit_if_needed(
                &mut self.view.workbench,
                &mut self.rt.tree,
                self.cache.widget_root,
            );
            self.sync_stage_appearance();
        }
    }

    pub(super) fn apply_workbench_remount(&mut self, vbufs: &VirtualBufferMap) -> bool {
        let dark_mode = self.effective_color_scheme() == ColorScheme::Dark;
        match self.view.workbench.mode {
            WorkbenchMode::VariantMatrix | WorkbenchMode::ContextShell(_) => {
                let ctx = WorkbenchBuildCtx {
                    target_htmlx: &self.target.path,
                    vbufs,
                    store: &self.rt.state,
                    contract: self.view.workbench.contract.as_ref(),
                    resolved_theme: self.cache.resolved_theme,
                    dark_mode,
                    bind_queue: &self.rt.bind_queue,
                };
                let style_ctx = StyleCollectCtx {
                    target_htmlx: &self.target.path,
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
                    self.view.scheme.pref,
                    &style_ctx,
                ) else {
                    return false;
                };
                self.rt.tree = out.tree;
                self.cache.stage_root = Some(out.stage_root);
                self.cache.node_meta = out.node_meta;
                self.cache.widget_root = None;
                self.clear_inspector();
                self.view.workbench.measured_size = out.size;
                self.sync_active_scheme();
                self.sync_stage_appearance();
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
                    scheme_pref: self.view.scheme.pref,
                    extra_stylesheets: &self.view.extra_stylesheets,
                    bind_queue: &self.rt.bind_queue,
                }) else {
                    return false;
                };
                self.view.workbench.active_host = Some(out.host_file);
                self.view.artboard.set_custom_size(1280, 800);
                self.rt.tree = out.tree;
                let m = out.mounted;
                self.cache = MountedCache {
                    mounted_target_path: self.target.path.clone(),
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
                let eff = self.effective_color_scheme();
                apply_effective_scheme_to_tree(
                    &mut self.rt.tree,
                    self.view.scheme.pref,
                    eff,
                    self.cache.stage_root,
                    false,
                );
                self.clear_inspector();
                self.counters.dirty = true;
                true
            }
            WorkbenchMode::ComponentFit | WorkbenchMode::FullPage => {
                let st = self.rt.state.clone();
                let outcome = self.reload_inner(vbufs, ReloadStateMode::SameTarget(&st), true);
                !matches!(outcome, ReloadOutcome::Failed(_))
            }
        }
    }

    pub(super) fn refresh_measured_size(&mut self) {
        if self.view.workbench.is_standalone
            && self.view.workbench.mode == WorkbenchMode::ComponentFit
            && let Some(rect) = self
                .cache
                .widget_root
                .and_then(|id| self.rt.tree.node_layout(id))
            && rect.width.is_finite()
            && rect.height.is_finite()
        {
            self.view.workbench.measured_size = (
                rect.width.round().max(1.0) as u32,
                rect.height.round().max(1.0) as u32,
            );
        }
    }

    pub(super) fn uses_canvas_bg_override(&self) -> bool {
        uses_canvas_bg_override_for(self.cache.standalone_stage, self.view.workbench.mode)
    }

    pub(super) fn is_split_matrix(&self) -> bool {
        self.view.workbench.mode == WorkbenchMode::VariantMatrix
            && self.view.workbench.theme_split == MatrixThemeSplit::LightDark
    }

    pub(super) fn try_patch_stylesheets(
        &mut self,
        vbufs: &VirtualBufferMap,
    ) -> Option<ReloadOutcome> {
        if !crate::mounter::markup_is_unchanged(
            &self.cache.tracked_files,
            self.cache.markup_hash,
            vbufs,
        ) {
            return None;
        }
        let style_ctx = StyleCollectCtx {
            target_htmlx: &self.target.path,
            vbufs,
            resolved_theme: self.cache.resolved_theme,
            user_css_paths: &self.cache.user_css_paths,
            extra_stylesheets: &self.view.extra_stylesheets,
            standalone_stage: self.cache.standalone_stage,
            mounted_components: &self.cache.mounted_components,
            tracked_files: &self.cache.tracked_files,
        };
        let patched = crate::mounter::collect_stylesheets_only(&style_ctx).ok()?;
        if patched.style_hash == self.cache.style_hash {
            if self.banner.active.is_none() {
                return Some(ReloadOutcome::Unchanged);
            }
            self.cache.tracked_files = patched.next_tracked_files;
            self.banner.clear();
            self.counters.dirty = true;
            return Some(ReloadOutcome::CssPatched);
        }
        let refs: Vec<&str> = patched.sheets.iter().map(String::as_str).collect();
        self.rt.tree.replace_author_stylesheets(&refs);
        self.cache.style_hash = patched.style_hash;
        self.cache.tracked_files = patched.next_tracked_files;
        remeasure_fit_if_needed(
            &mut self.view.workbench,
            &mut self.rt.tree,
            self.cache.widget_root,
        );
        self.counters.style_patch_count = self.counters.style_patch_count.saturating_add(1);
        self.banner.clear();
        self.counters.dirty = true;
        Some(ReloadOutcome::CssPatched)
    }

    pub(super) fn sync_active_scheme(&mut self) {
        let eff = self.effective_color_scheme();
        let is_split = self.is_split_matrix();
        apply_effective_scheme_to_tree(
            &mut self.rt.tree,
            self.view.scheme.pref,
            eff,
            self.cache.stage_root,
            is_split,
        );
    }

    pub(super) fn apply_scene_backdrop(&mut self, scene: &mut PaintScene, width: u32, height: u32) {
        if !self.uses_canvas_bg_override() {
            return;
        }
        if self.view.canvas_bg == CanvasBackground::Checker {
            let (left, right) = if self.is_split_matrix() {
                (
                    CheckerPalette::for_theme(self.cache.resolved_theme, ColorScheme::Light),
                    Some(CheckerPalette::for_theme(
                        self.cache.resolved_theme,
                        ColorScheme::Dark,
                    )),
                )
            } else {
                (
                    CheckerPalette::for_theme(
                        self.cache.resolved_theme,
                        self.effective_color_scheme(),
                    ),
                    None,
                )
            };
            prepend_checker_backdrop(
                scene,
                width,
                height,
                left,
                right,
                &mut self.rt.backdrop_cache,
            );
        } else {
            scene.clear_color = self.view.canvas_bg.clear_color();
        }
    }

    pub(super) fn sync_stage_appearance(&mut self) {
        if self.is_split_matrix() {
            let Some(root_id) = self.cache.stage_root else {
                return;
            };
            let cols: Vec<_> = self
                .rt
                .tree
                .inspect_tree()
                .into_iter()
                .filter(|s| {
                    s.parent == Some(root_id) && s.classes.iter().any(|c| c == "krui-wb-matrix")
                })
                .map(|s| (s.id, s.classes.iter().any(|c| c == "krui-theme-dark")))
                .collect();
            for (col, is_dark) in cols {
                let col_bg = match self.view.canvas_bg {
                    CanvasBackground::Checker | CanvasBackground::Theme => &self.view.canvas_bg,
                    _ if is_dark => &CanvasBackground::Dark,
                    _ => &CanvasBackground::Light,
                };
                sync_stage_background_classes(
                    &mut self.rt.tree,
                    Some(col),
                    None,
                    col_bg,
                    None,
                    true,
                );
            }
            return;
        }
        let apply_bg = self.uses_canvas_bg_override();
        let cw = if self.view.workbench.mode == WorkbenchMode::ComponentFit {
            self.view.workbench.container_width
        } else {
            None
        };
        sync_stage_background_classes(
            &mut self.rt.tree,
            self.cache.stage_root,
            self.cache.widget_root,
            &self.view.canvas_bg,
            cw,
            apply_bg,
        );
    }

    pub(super) fn reload_host_page_outcome(
        &mut self,
        vbufs: &VirtualBufferMap,
        reset_state: bool,
    ) -> ReloadOutcome {
        let staged_store = if reset_state {
            match crate::mounter::load_root_inputs(&self.target.path, vbufs, None) {
                Ok(loaded) => Some(loaded.store),
                Err(diag) => {
                    self.banner.set(diag.clone());
                    self.counters.dirty = true;
                    return ReloadOutcome::Failed(diag);
                }
            }
        } else {
            None
        };
        if self.apply_workbench_remount(vbufs) {
            if let Some(store) = staged_store {
                self.rt.state = store;
            }
            self.banner.clear();
            self.counters.reload_count = self.counters.reload_count.saturating_add(1);
            ReloadOutcome::Remounted
        } else {
            let diag = crate::panel_wire::PreviewDiagnostic {
                file: self
                    .view
                    .workbench
                    .active_host
                    .clone()
                    .unwrap_or_else(|| self.target.path.to_string_lossy().to_string()),
                line: 1,
                column: 1,
                message: "failed to remount host preview page".to_string(),
            };
            self.banner.set(diag.clone());
            self.counters.dirty = true;
            ReloadOutcome::Failed(diag)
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
        let st = self.rt.state.clone();
        drop(self.reload_inner(vbufs, ReloadStateMode::SameTarget(&st), true));
        if self.view.workbench.mode != WorkbenchMode::HostPage && self.is_overlay_workbench_mode() {
            let _ = self.apply_workbench_remount(vbufs);
        }
        true
    }

    fn remount_if_changed(&mut self, changed: bool, vbufs: &VirtualBufferMap) -> bool {
        if !changed {
            return false;
        }
        let st = self.rt.state.clone();
        drop(self.reload_inner(vbufs, ReloadStateMode::SameTarget(&st), true));
        if self.view.workbench.mode != WorkbenchMode::HostPage && self.is_overlay_workbench_mode() {
            let _ = self.apply_workbench_remount(vbufs);
        }
        true
    }
}
