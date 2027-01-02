//! Unified `.htmlx` live preview studio session orchestrating parsing, state, CSS hot-patching,
//! picking/source-sync overlays, and interactive Run-mode input forwarding.

mod commands;

use crate::device_frame::{
    BackdropCache, CanvasBackground, DeviceFramePreset, PreviewOverlayFlags, PreviewOverlayKind,
    PreviewThemeChoice,
};
use crate::eval_state::PreviewStateStore;
use crate::mounter::{
    MountOptions, PendingBindMutation, PreviewNodeMeta, SchemeState,
    apply_effective_scheme_to_tree, compile_and_mount, sync_stage_background_classes,
};
use crate::overlay::{OverlayContext, draw_studio_overlays};
use crate::panel_wire::{
    PreviewDiagnostic, StudioCommand, apply_studio_key_action, panel_key_to_key_info,
};
use crate::studio_artboard::{ArtboardPreset, ArtboardViewport, DiagnosticBannerState};
use crate::studio_inspector::{StudioInspectorState, StudioSnapshot};
use crate::studio_source_sync::resolve_nodes_at_source;
use crate::studio_workbench::{
    HostPageMountArgs, MatrixThemeSplit, MountSyncArgs, WorkbenchBuildCtx, WorkbenchMode,
    WorkbenchState, mount_host_page_view, mount_styled_workbench_view, sync_workbench_on_mount,
};
use crate::workspace_index::{VirtualBufferMap, normalize_path_key};
use krui_core::{HoveredCursorKind, ViewTree};
use krui_scene::PaintScene;
use krui_style::{ColorScheme, ColorSchemePreference, LayoutRect};
use krui_text::TextEngine;
use krui_ui_types::{InputKind, Mods, NodeId};
use krui_widgets::themes::BuiltInTheme;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

const MAX_CACHED_TARGETS: usize = 16;

enum ReloadStateMode<'a> {
    Fresh,
    SameTarget(&'a PreviewStateStore),
    TargetSwitch(Option<&'a PreviewStateStore>),
}

#[derive(Clone)]
pub(super) struct CachedTargetPrefs {
    pub(super) state: PreviewStateStore,
    pub(super) mode: WorkbenchMode,
    pub(super) container_width: Option<u32>,
    pub(super) theme_split: MatrixThemeSplit,
    pub(super) active_host: Option<String>,
}

struct TargetHistory {
    path: PathBuf,
    cache: VecDeque<(String, CachedTargetPrefs)>,
}

impl TargetHistory {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            cache: VecDeque::new(),
        }
    }

    fn save(&mut self, key: String, prefs: CachedTargetPrefs) {
        self.cache.retain(|(k, _)| k != &key);
        self.cache.push_back((key, prefs));
        while self.cache.len() > MAX_CACHED_TARGETS {
            drop(self.cache.pop_front());
        }
    }

    fn peek(&self, key: &str) -> Option<CachedTargetPrefs> {
        self.cache
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, p)| p.clone())
    }

    fn remove(&mut self, key: &str) {
        if let Some(pos) = self.cache.iter().position(|(k, _)| k == key) {
            drop(self.cache.remove(pos));
        }
    }
}

struct RuntimeTreeState {
    tree: ViewTree,
    text_engine: TextEngine,
    state: PreviewStateStore,
    bind_queue: Rc<RefCell<Vec<PendingBindMutation>>>,
    backdrop_cache: BackdropCache,
}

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
    mounted_target_path: PathBuf,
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
    scheme: SchemeState,
    canvas_bg: CanvasBackground,
    external_hud: bool,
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
    target: TargetHistory,
    rt: RuntimeTreeState,
    cache: MountedCache,
    view: ViewportPrefs,
    inspector: StudioInspectorState,
    banner: DiagnosticBannerState,
    counters: SessionCounters,
}

impl StudioSession {
    fn from_parts(
        target_path: PathBuf,
        rt: RuntimeTreeState,
        cache: MountedCache,
        view: ViewportPrefs,
        active_diagnostic: Option<PreviewDiagnostic>,
    ) -> Self {
        Self {
            target: TargetHistory::new(target_path),
            rt,
            cache,
            view,
            inspector: StudioInspectorState {
                pick_mode: true,
                ..StudioInspectorState::default()
            },
            banner: DiagnosticBannerState {
                active: active_diagnostic,
            },
            counters: SessionCounters {
                dirty: true,
                ..SessionCounters::default()
            },
        }
    }

    /// Initializes a preview session, falling back to an empty live diagnostic session on error
    /// so `krui serve` stays alive and recovers automatically once the file is fixed or switched.
    #[must_use]
    pub fn start_or_diagnostic(
        target_htmlx: &Path,
        preset: ArtboardPreset,
        theme_choice: PreviewThemeChoice,
        vbufs: &VirtualBufferMap,
    ) -> Self {
        match Self::start(target_htmlx, preset, theme_choice, vbufs) {
            Ok(session) => session,
            Err(diag) => {
                let mut tree = ViewTree::new();
                let scheme = SchemeState::default();
                tree.set_system_color_scheme(scheme.system);
                tree.set_color_scheme_preference(scheme.pref);
                Self::from_parts(
                    target_htmlx.to_path_buf(),
                    RuntimeTreeState {
                        tree,
                        text_engine: TextEngine::new(),
                        state: PreviewStateStore::default(),
                        bind_queue: Rc::new(RefCell::new(Vec::new())),
                        backdrop_cache: BackdropCache::default(),
                    },
                    MountedCache {
                        mounted_target_path: PathBuf::new(),
                        tracked_files: Vec::new(),
                        mounted_components: Vec::new(),
                        node_meta: HashMap::new(),
                        markup_hash: 0,
                        style_hash: 0,
                        resolved_theme: None,
                        stage_root: None,
                        widget_root: None,
                        standalone_stage: false,
                        user_css_paths: Vec::new(),
                    },
                    ViewportPrefs {
                        theme_choice,
                        scheme,
                        canvas_bg: CanvasBackground::default(),
                        external_hud: false,
                        device_frame: None,
                        artboard: ArtboardViewport::new(preset),
                        overlays: PreviewOverlayFlags::default(),
                        extra_stylesheets: Vec::new(),
                        workbench: WorkbenchState::default(),
                    },
                    Some(diag),
                )
            }
        }
    }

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
        let scheme = SchemeState::default();
        let mut workbench = WorkbenchState::default();
        let canvas_bg = CanvasBackground::default();
        sync_workbench_on_mount(
            &mut workbench,
            &mut tree,
            &MountSyncArgs {
                mounted: &mounted,
                target_htmlx,
                vbufs,
                reset_target: true,
            },
        );
        let eff = scheme.resolve(mounted.standalone_stage, &canvas_bg);
        apply_effective_scheme_to_tree(&mut tree, scheme.pref, eff, mounted.stage_root, false);
        let artboard = ArtboardViewport::new(preset);
        sync_stage_background_classes(
            &mut tree,
            mounted.stage_root,
            mounted.widget_root,
            &canvas_bg,
            workbench.container_width,
            mounted.standalone_stage,
        );
        Ok(Self::from_parts(
            target_htmlx.to_path_buf(),
            RuntimeTreeState {
                tree,
                text_engine: TextEngine::new(),
                state,
                bind_queue,
                backdrop_cache: BackdropCache::default(),
            },
            MountedCache {
                mounted_target_path: target_htmlx.to_path_buf(),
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
            ViewportPrefs {
                theme_choice,
                scheme,
                canvas_bg,
                external_hud: false,
                device_frame: None,
                artboard,
                overlays: PreviewOverlayFlags::default(),
                extra_stylesheets: Vec::new(),
                workbench,
            },
            None,
        ))
    }

    #[must_use]
    pub fn target_path(&self) -> &Path {
        &self.target.path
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
        self.counters.dirty || self.rt.tree.is_paint_dirty()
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
        let st = self.rt.state.clone();
        drop(self.reload_inner(vbufs, ReloadStateMode::SameTarget(&st), true));
    }

    #[must_use]
    pub fn scheme_pref(&self) -> ColorSchemePreference {
        self.view.scheme.pref
    }

    #[must_use]
    pub fn effective_color_scheme(&self) -> ColorScheme {
        self.view
            .scheme
            .resolve(self.uses_canvas_bg_override(), &self.view.canvas_bg)
    }

    #[must_use]
    pub fn node_count(&self) -> usize {
        self.rt.tree.node_count()
    }
    #[must_use]
    pub fn relayout_passes(&self) -> u64 {
        self.rt.tree.relayout_passes()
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
        match self.rt.tree.hovered_cursor_kind() {
            HoveredCursorKind::Text => "text",
            HoveredCursorKind::Pointer => "pointer",
            _ => "default",
        }
    }

    #[must_use]
    pub fn ime_state(&self) -> StudioImeState {
        let kind = self.rt.tree.focused_input_kind();
        let is_password = kind == Some(InputKind::Password);
        StudioImeState {
            enabled: kind.is_some() && !is_password,
            is_password,
            caret_rect: self.rt.tree.focused_ime_cursor_area(),
        }
    }

    pub fn set_color_scheme(&mut self, pref: ColorSchemePreference) {
        if self.view.scheme.pref != pref {
            self.view.scheme.pref = pref;
            self.sync_active_scheme();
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
        if kind == PreviewOverlayKind::Guides && !enabled {
            self.inspector.hovered = None;
        }
        self.counters.dirty = true;
    }

    #[must_use]
    pub fn canvas_background(&self) -> &CanvasBackground {
        &self.view.canvas_bg
    }

    pub fn resize_logical(&mut self, width: u32, height: u32) -> bool {
        if self.view.device_frame.is_some() {
            return false;
        }
        let prev = self.view.artboard.logical_size();
        self.view.artboard.set_custom_size(width, height);
        let changed = self.view.artboard.logical_size() != prev;
        self.counters.dirty |= changed;
        changed
    }

    /// Switches preview to a new `.htmlx` file while preserving current viewport/theme prefs
    /// and restoring cached per-file state/workbench settings from the bounded LRU cache.
    pub fn switch_target(
        &mut self,
        target_htmlx: &Path,
        vbufs: &VirtualBufferMap,
    ) -> ReloadOutcome {
        let current_key = normalize_path_key(&self.target.path);
        let next_key = normalize_path_key(target_htmlx);
        if next_key == current_key && self.banner.active.is_none() {
            return ReloadOutcome::Unchanged;
        }
        self.save_current_target_prefs(current_key);
        let cached = self.target.peek(&next_key);
        self.target.path = target_htmlx.to_path_buf();
        let state_mode = ReloadStateMode::TargetSwitch(cached.as_ref().map(|c| &c.state));
        let outcome = self.reload_inner(vbufs, state_mode, true);
        if matches!(outcome, ReloadOutcome::Remounted) {
            self.target.remove(&next_key);
            self.inspector.selected = None;
            self.inspector.hovered = None;
            self.inspector.secondary_matches.clear();
            if let Some(prefs) = cached {
                self.restore_cached_workbench_prefs(prefs, vbufs);
            }
        }
        outcome
    }

    fn save_current_target_prefs(&mut self, current_key: String) {
        let Some((mounted_path, _)) = self.cache.mounted_components.first() else {
            return;
        };
        let is_host_view = self.view.workbench.mode == WorkbenchMode::HostPage;
        if !is_host_view && normalize_path_key(mounted_path) != current_key {
            return;
        }
        self.target.save(
            current_key,
            CachedTargetPrefs {
                state: self.rt.state.clone(),
                mode: self.view.workbench.mode,
                container_width: self.view.workbench.container_width,
                theme_split: self.view.workbench.theme_split,
                active_host: self.view.workbench.active_host.clone(),
            },
        );
    }

    /// Reloads the active target, fast-patching stylesheets when markup is unchanged.
    pub fn reload(&mut self, vbufs: &VirtualBufferMap) -> ReloadOutcome {
        let st = self.rt.state.clone();
        let outcome = self.reload_inner(vbufs, ReloadStateMode::SameTarget(&st), false);
        if matches!(outcome, ReloadOutcome::Remounted)
            && self.view.workbench.mode != WorkbenchMode::HostPage
            && self.is_overlay_workbench_mode()
        {
            let _ = self.apply_workbench_remount(vbufs);
        }
        outcome
    }

    /// Forces a fresh remount re-reading sibling `.rs` defaults (e.g., on `.rs` save or Restart).
    pub fn restart(&mut self, vbufs: &VirtualBufferMap) -> ReloadOutcome {
        self.reload_inner(vbufs, ReloadStateMode::Fresh, true)
    }

    /// Drains any pending Run-mode `bind:*` mutations and refreshes the tree.
    pub fn flush_pending_binds(&mut self, vbufs: &VirtualBufferMap) -> bool {
        let pending: Vec<PendingBindMutation> =
            std::mem::take(&mut *self.rt.bind_queue.borrow_mut());
        if pending.is_empty() {
            return false;
        }
        for item in pending {
            let _ = self
                .rt
                .state
                .mutate_field(&item.path, item.kind, &item.value);
        }
        let st = self.rt.state.clone();
        drop(self.reload_inner(vbufs, ReloadStateMode::SameTarget(&st), true));
        true
    }

    pub fn handle_pointer_down(&mut self, x: f32, y: f32, mod_bits: u8, time_ms: u64) {
        let mods = Mods::NONE
            .with_shift((mod_bits & 1) != 0)
            .with_ctrl((mod_bits & 2) != 0)
            .with_alt((mod_bits & 4) != 0);
        let _ = self
            .rt
            .tree
            .dispatch_pointer_down_with_mods_at_time(x, y, mods, time_ms);
        self.counters.dirty = true;
    }
    pub fn handle_pointer_move(&mut self, x: f32, y: f32) {
        let _ = self.rt.tree.dispatch_pointer_move(x, y);
        self.counters.dirty = true;
    }
    pub fn handle_pointer_up(&mut self, x: f32, y: f32) {
        let _ = self.rt.tree.dispatch_pointer_up_at(x, y);
        self.counters.dirty = true;
    }
    pub fn handle_pointer_leave(&mut self) {
        let _ = self.rt.tree.dispatch_pointer_leave();
        self.counters.dirty = true;
    }
    pub fn handle_wheel(&mut self, x: f32, y: f32, delta_y: f32) {
        let _ = self.rt.tree.dispatch_wheel(x, y, 0.0, delta_y, Mods::NONE);
        self.counters.dirty = true;
    }

    pub fn handle_key_down(&mut self, key: &str, mod_bits: u8, repeat: bool) {
        let (info, mods) = panel_key_to_key_info(key, mod_bits);
        let action = self.rt.tree.dispatch_routed_key(&info, mods, repeat);
        apply_studio_key_action(&mut self.rt.tree, action);
        self.counters.dirty = true;
    }

    pub fn handle_ime_preedit(&mut self, text: &str, start: usize, end: usize) {
        let _ = self.rt.tree.ime_preedit(text, Some((start, end)));
        self.counters.dirty = true;
    }

    pub fn handle_ime_commit(&mut self, text: &str) {
        let _ = self.rt.tree.ime_commit(text);
        self.counters.dirty = true;
    }

    /// Builds the `PaintScene` with HiDPI scale and Studio overlays composited on top.
    pub fn build_paint_scene(&mut self, last_frame_us: u128) -> PaintScene {
        let (lw, lh) = self.logical_size();
        let (pw, _ph) = self.physical_size();
        let scale = (pw as f32 / lw.max(1) as f32).max(1.0);
        self.rt.tree.set_scale_factor(scale);
        let _ = self.rt.tree.drain_cold_idle();
        let (mut scene, _relayout) = self.rt.tree.build_paint_scene(lw, lh);
        self.apply_scene_backdrop(&mut scene, lw, lh);
        self.refresh_measured_size();
        scene.scale_factor = scale;
        draw_studio_overlays(
            &mut scene,
            &mut self.rt.text_engine,
            &OverlayContext {
                tree: &self.rt.tree,
                node_meta: &self.cache.node_meta,
                inspector: &self.inspector,
                overlays: self.view.overlays,
                diagnostic: self.banner.active.as_ref(),
                last_frame_us,
                external_hud: self.view.external_hud,
                root_component_tag: self.view.workbench.component_tag.as_deref(),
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
            render_scale: if self.view.device_frame.is_some() {
                1.0
            } else {
                self.view.artboard.render_scale
            },
            theme: self.view.theme_choice.slug().to_string(),
            resolved_theme: self.cache.resolved_theme.map(|t| t.slug().to_string()),
            canvas_background: self.view.canvas_bg.slug(),
            effective_color_scheme: match self.effective_color_scheme() {
                ColorScheme::Dark => "dark",
                ColorScheme::Light => "light",
            }
            .to_string(),
            pick_mode: self.inspector.pick_mode,
            reload_count: self.counters.reload_count,
            style_patch_count: self.counters.style_patch_count,
            selected: self
                .inspector
                .build_selected_detail(&self.rt.tree, &self.cache.node_meta),
            visual_tree: self
                .inspector
                .build_visual_tree(&self.rt.tree, &self.cache.node_meta),
            fields: self.rt.state.field_snapshots(),
            actions: self.rt.state.actions().to_vec(),
            workbench: self.view.workbench.snapshot(&self.rt.state),
        }
    }

    fn reload_inner(
        &mut self,
        vbufs: &VirtualBufferMap,
        state_mode: ReloadStateMode<'_>,
        force_remount: bool,
    ) -> ReloadOutcome {
        let is_target_switch = matches!(state_mode, ReloadStateMode::TargetSwitch(_));
        if !is_target_switch && self.view.workbench.mode == WorkbenchMode::HostPage {
            return self
                .reload_host_page_outcome(vbufs, matches!(state_mode, ReloadStateMode::Fresh));
        }
        let same_target = !is_target_switch
            && !self.cache.mounted_target_path.as_os_str().is_empty()
            && normalize_path_key(&self.cache.mounted_target_path)
                == normalize_path_key(&self.target.path);
        if !force_remount
            && same_target
            && let Some(outcome) = self.try_patch_stylesheets(vbufs)
        {
            return outcome;
        }

        let mut next_tree = ViewTree::new();
        let eff = self.effective_color_scheme();
        next_tree.set_system_color_scheme(eff);
        next_tree.set_color_scheme_preference(self.view.scheme.pref);
        let dark_mode = eff == ColorScheme::Dark;
        let mount_opts = MountOptions {
            theme_choice: self.view.theme_choice,
            dark_mode,
            extra_stylesheets: &self.view.extra_stylesheets,
            state_override: match state_mode {
                ReloadStateMode::Fresh => None,
                ReloadStateMode::SameTarget(st) => same_target.then_some(st),
                ReloadStateMode::TargetSwitch(st) => st,
            },
        };
        match compile_and_mount(
            &mut next_tree,
            &self.target.path,
            vbufs,
            &mount_opts,
            &self.rt.bind_queue,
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
                sync_workbench_on_mount(
                    &mut self.view.workbench,
                    &mut next_tree,
                    &MountSyncArgs {
                        mounted: &mounted,
                        target_htmlx: &self.target.path,
                        vbufs,
                        reset_target: !same_target,
                    },
                );
                let next_uses_override =
                    uses_canvas_bg_override_for(mounted.standalone_stage, self.view.workbench.mode);
                let next_eff = self
                    .view
                    .scheme
                    .resolve(next_uses_override, &self.view.canvas_bg);
                apply_effective_scheme_to_tree(
                    &mut next_tree,
                    self.view.scheme.pref,
                    next_eff,
                    mounted.stage_root,
                    self.is_split_matrix(),
                );
                self.rt.tree = next_tree;
                self.rt.state = next_state;
                self.cache = MountedCache {
                    mounted_target_path: self.target.path.clone(),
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
                self.sync_stage_appearance();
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

fn uses_canvas_bg_override_for(standalone_stage: bool, mode: WorkbenchMode) -> bool {
    standalone_stage
        || matches!(
            mode,
            WorkbenchMode::VariantMatrix | WorkbenchMode::ContextShell(_)
        )
}
