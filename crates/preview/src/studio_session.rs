//! Unified `.htmlx` live preview studio session orchestrating parsing, state, CSS hot-patching,
//! picking/source-sync overlays, and interactive Run-mode input forwarding.

mod commands;
use commands::{apply_studio_key_action, sync_dark_mode_class};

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
use crate::studio_workbench::{
    HostPageMountArgs, MatrixThemeSplit, MountSyncArgs, WorkbenchBuildCtx, WorkbenchMode,
    WorkbenchState, mount_host_page_view, mount_styled_workbench_view, remeasure_fit_if_needed,
    sync_workbench_on_mount,
};
use crate::workspace_index::{VirtualBufferMap, normalize_path_key};
use krui_controls::themes::BuiltInTheme;
use krui_core::{HoveredCursorKind, ViewTree};
use krui_scene::PaintScene;
use krui_style::{ColorScheme, ColorSchemePreference, LayoutRect};
use krui_text::TextEngine;
use krui_ui_types::{InputKind, Mods, NodeId};
use std::cell::RefCell;
use std::collections::HashMap;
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
    widget_root: Option<NodeId>,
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
    workbench: WorkbenchState,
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
        let mut artboard = ArtboardViewport::new(preset);
        let mut workbench = WorkbenchState::default();
        sync_workbench_on_mount(
            &mut workbench,
            &mut artboard,
            &mut tree,
            &MountSyncArgs {
                mounted: &mounted,
                target_htmlx,
                vbufs,
                reset_target: true,
            },
        );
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
                widget_root: mounted.widget_root,
                standalone_stage: mounted.standalone_stage,
                user_css_paths: mounted.user_css_paths,
            },
            view: ViewportPrefs {
                theme_choice,
                scheme_pref,
                device_frame: None,
                artboard,
                overlays: PreviewOverlayFlags::default(),
                extra_stylesheets: Vec::new(),
                workbench,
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
            let is_split = self.view.workbench.mode == WorkbenchMode::VariantMatrix
                && self.view.workbench.theme_split == MatrixThemeSplit::LightDark;
            if !is_split {
                sync_dark_mode_class(&mut self.tree, self.cache.stage_root);
            }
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
        if self.view.device_frame.is_some() {
            return;
        }
        if self.view.workbench.is_standalone && self.view.workbench.mode != WorkbenchMode::FullPage
        {
            return;
        }
        self.view.artboard.set_custom_size(width, height);
        self.counters.dirty = true;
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
        let outcome = self.reload_inner(vbufs, Some(&st), false);
        if matches!(outcome, ReloadOutcome::Remounted) && self.is_overlay_workbench_mode() {
            let _ = self.apply_workbench_remount(vbufs);
        }
        outcome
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
        let _ = self.tree.drain_cold_idle();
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
            workbench: self.view.workbench.snapshot(&self.state),
        }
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
            && crate::mounter::markup_is_unchanged(
                &self.cache.tracked_files,
                self.cache.markup_hash,
                vbufs,
            )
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
            remeasure_fit_if_needed(
                &mut self.view.workbench,
                &mut self.view.artboard,
                &mut self.tree,
                self.cache.widget_root,
            );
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
                sync_workbench_on_mount(
                    &mut self.view.workbench,
                    &mut self.view.artboard,
                    &mut next_tree,
                    &MountSyncArgs {
                        mounted: &mounted,
                        target_htmlx: &self.target_path,
                        vbufs,
                        reset_target: !same_target,
                    },
                );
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
                    widget_root: mounted.widget_root,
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
}
