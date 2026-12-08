//! Unified pure-KRui preview studio session orchestrating standalone/live registry binding,
//! non-destructive error recovery, artboard viewport sizing, picking/inspector sync, and studio commands.

pub use crate::studio_shell::{
    build_studio_snapshot, collect_field_snapshots, parse_studio_field_value, StudioFieldSnapshot,
    StudioInspectorShellRegistry, StudioReloadKind, StudioSnapshot,
};

use crate::design_context::{component_at_line, has_only_component_declarations, DesignContext};
use crate::inspector::{
    collect_document_node_metadata, invoke_registry_action, mutate_registry_field,
    InspectorNodeMeta,
};
use crate::panel_wire::StudioCommand;
use crate::studio_artboard::{
    ArtboardPreset, ArtboardViewport, DiagnosticBannerState, ResizeHandleKind,
};
use crate::studio_inspector::{draw_studio_overlays, SelectedNodeDetail, StudioInspectorState};
use crate::style_patch::apply_studio_style_patch_in_place;
use crate::synthetic_registry::{
    compile_studio_krui_with_context, list_declared_components, SyntheticRegistry,
};
use crate::{mount_compiled_document_with_registry, reload_studio_document_unchecked};
use krui_compiler::{CompiledDocument, VirtualBufferMap};
use krui_core::{CallError, PaintScene, RegistryRef, Value, ViewTree};
use krui_text::TextEngine;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// End-to-end visual studio session managing target `ViewTree`, registry, artboard, and inspector.
pub struct StudioSession {
    tree: ViewTree,
    registry: RegistryRef,
    synthetic: Option<Rc<SyntheticRegistry>>,
    last_doc: Option<CompiledDocument>,
    doc_meta: Vec<InspectorNodeMeta>,
    available_components: Vec<String>,
    artboard: ArtboardViewport,
    inspector: StudioInspectorState,
    diagnostic: Option<DiagnosticBannerState>,
    source_path: Option<PathBuf>,
    last_source: String,
    default_theme: Option<String>,
    manual_isolate: bool,
    reload_count: u64,
    style_patch_count: u64,
    text_engine: Option<TextEngine>,
}

impl StudioSession {
    /// Launches a studio session from `.krui` source using an auto-synthesized [`SyntheticRegistry`].
    pub fn from_source(
        path: Option<&Path>,
        source: &str,
        preset: ArtboardPreset,
        isolate_component: Option<String>,
    ) -> Result<Self, DiagnosticBannerState> {
        let (doc, ctx) =
            compile_studio_krui_with_context(path, source, None, isolate_component.as_deref())
                .map_err(|e| DiagnosticBannerState::from_compile_error(&e, path))?;
        let syn = Rc::new(SyntheticRegistry::from_document(&doc));
        let reg: RegistryRef = syn.clone();
        let mut session = Self::mount_compiled(
            path,
            source,
            doc,
            reg,
            Some(syn),
            (preset, isolate_component, ctx),
        );
        session.relayout_now();
        Ok(session)
    }

    /// Launches a studio session bound to a live Rust `#[state_holder]`/`#[component]` registry.
    pub fn from_source_with_registry(
        path: Option<&Path>,
        source: &str,
        registry: RegistryRef,
        preset: ArtboardPreset,
        isolate_component: Option<String>,
    ) -> Result<Self, DiagnosticBannerState> {
        let (doc, ctx) =
            compile_studio_krui_with_context(path, source, None, isolate_component.as_deref())
                .map_err(|e| DiagnosticBannerState::from_compile_error(&e, path))?;
        let mut session = Self::mount_compiled(
            path,
            source,
            doc,
            registry,
            None,
            (preset, isolate_component, ctx),
        );
        session.relayout_now();
        Ok(session)
    }

    /// Reads `path` from disk and starts a standalone studio session.
    pub fn from_file(
        path: &Path,
        preset: ArtboardPreset,
        isolate_component: Option<String>,
    ) -> Result<Self, DiagnosticBannerState> {
        let source = std::fs::read_to_string(path).map_err(|e| DiagnosticBannerState {
            file: path.to_string_lossy().into_owned(),
            line: 1,
            column: 1,
            message: format!("Failed to read `{}`: {e}", path.display()),
            recovery_active: false,
        })?;
        Self::from_source(Some(path), &source, preset, isolate_component)
    }

    fn mount_compiled(
        path: Option<&Path>,
        source: &str,
        doc: CompiledDocument,
        registry: RegistryRef,
        synthetic: Option<Rc<SyntheticRegistry>>,
        config: (ArtboardPreset, Option<String>, DesignContext),
    ) -> Self {
        let (preset, isolate_component, ctx) = config;
        let mut tree = ViewTree::new();
        tree.set_root_attribute("data-theme", ctx.default_theme.as_deref());
        let _ = mount_compiled_document_with_registry(&mut tree, &doc, registry.clone());
        let doc_meta = collect_document_node_metadata(&doc);
        let available_components = list_declared_components(source);
        let manual_isolate = isolate_component
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let mut artboard = ArtboardViewport::new(preset);
        artboard.set_isolated_component(isolate_component);
        Self {
            tree,
            registry,
            synthetic,
            last_doc: Some(doc),
            doc_meta,
            available_components,
            artboard,
            inspector: StudioInspectorState::default(),
            diagnostic: None,
            source_path: path.map(Path::to_path_buf),
            last_source: source.to_string(),
            default_theme: ctx.default_theme,
            manual_isolate,
            reload_count: 0,
            style_patch_count: 0,
            text_engine: None,
        }
    }

    /// Recompiles and applies `source` atomically; on error preserves the previous valid `ViewTree`
    /// and activates [`DiagnosticBannerState`].
    pub fn reload_source(
        &mut self,
        source: &str,
        vbufs: Option<&VirtualBufferMap>,
    ) -> Result<StudioReloadKind, DiagnosticBannerState> {
        let (doc, ctx) = compile_studio_krui_with_context(
            self.source_path.as_deref(),
            source,
            vbufs,
            self.artboard.isolated_component.as_deref(),
        )
        .map_err(|err| {
            let banner =
                DiagnosticBannerState::from_compile_error(&err, self.source_path.as_deref());
            self.diagnostic = Some(banner.clone());
            banner
        })?;
        let prev_theme = self.default_theme.clone();
        if prev_theme != ctx.default_theme {
            self.default_theme = ctx.default_theme;
            self.tree
                .set_root_attribute("data-theme", self.default_theme.as_deref());
        }
        match self.apply_compiled_doc(doc, Some(source.to_string())) {
            Ok(kind) => Ok(kind),
            Err(banner) => {
                if self.default_theme != prev_theme {
                    self.default_theme = prev_theme;
                    self.tree
                        .set_root_attribute("data-theme", self.default_theme.as_deref());
                }
                Err(banner)
            }
        }
    }

    /// Switches this studio session to a new `.krui` file without recreating the process or renderer.
    pub fn switch_target_file(
        &mut self,
        new_path: &Path,
        vbufs: Option<&VirtualBufferMap>,
        isolate_component: Option<String>,
    ) -> Result<StudioReloadKind, DiagnosticBannerState> {
        let src = read_target_with_virtual(new_path, vbufs).map_err(|e| {
            let banner = DiagnosticBannerState {
                file: new_path.to_string_lossy().into_owned(),
                line: 1,
                column: 1,
                message: format!("Failed to read `{}`: {e}", new_path.display()),
                recovery_active: false,
            };
            self.diagnostic = Some(banner.clone());
            banner
        })?;
        let next_manual_isolate = isolate_component
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let (doc, ctx) = compile_studio_krui_with_context(
            Some(new_path),
            &src,
            vbufs,
            isolate_component.as_deref(),
        )
        .map_err(|err| {
            let banner = DiagnosticBannerState::from_compile_error(&err, Some(new_path));
            self.diagnostic = Some(banner.clone());
            banner
        })?;
        let next_syn = self
            .synthetic
            .as_ref()
            .map(|_| Rc::new(SyntheticRegistry::from_document(&doc)));
        let next_reg = next_syn
            .as_ref()
            .map_or_else(|| self.registry.clone(), |s| s.clone() as RegistryRef);
        let prev_theme = self.default_theme.clone();
        self.tree
            .set_root_attribute("data-theme", ctx.default_theme.as_deref());
        if let Err(err) = reload_studio_document_unchecked(&mut self.tree, &doc, next_reg.clone()) {
            self.tree
                .set_root_attribute("data-theme", prev_theme.as_deref());
            let banner = DiagnosticBannerState::from_compile_error(&err, Some(new_path));
            self.diagnostic = Some(banner.clone());
            return Err(banner);
        }
        self.source_path = Some(new_path.to_path_buf());
        self.manual_isolate = next_manual_isolate;
        self.artboard.set_isolated_component(isolate_component);
        let prev_pick_mode = self.inspector.pick_mode;
        self.inspector = StudioInspectorState {
            pick_mode: prev_pick_mode,
            ..StudioInspectorState::default()
        };
        if let Some(fresh) = next_syn {
            self.registry = next_reg;
            self.synthetic = Some(fresh);
        }
        self.default_theme = ctx.default_theme;
        self.reload_count += 1;
        self.diagnostic = None;
        self.doc_meta = collect_document_node_metadata(&doc);
        self.available_components = list_declared_components(&src);
        self.last_source = src;
        self.last_doc = Some(doc);
        self.inspector.rebind_after_reload(&self.tree);
        self.relayout_now();
        Ok(StudioReloadKind::FullRemount)
    }

    /// Applies an already-compiled document, preserving synthetic values and clearing diagnostics.
    pub fn apply_compiled_doc(
        &mut self,
        doc: CompiledDocument,
        source_text: Option<String>,
    ) -> Result<StudioReloadKind, DiagnosticBannerState> {
        if let Some(syn) = &self.synthetic {
            syn.sync_with_document(&doc);
        }
        let kind = match self.try_fast_patch_or_remount(&doc) {
            Ok(k) => k,
            Err(banner) => {
                self.diagnostic = Some(banner.clone());
                return Err(banner);
            }
        };
        self.reload_count += 1;
        self.diagnostic = None;
        self.doc_meta = collect_document_node_metadata(&doc);
        if let Some(src) = source_text {
            self.available_components = list_declared_components(&src);
            self.last_source = src;
        }
        self.last_doc = Some(doc);
        self.inspector.rebind_after_reload(&self.tree);
        self.relayout_now();
        Ok(kind)
    }

    fn try_fast_patch_or_remount(
        &mut self,
        doc: &CompiledDocument,
    ) -> Result<StudioReloadKind, DiagnosticBannerState> {
        if let Some(prev) = &self.last_doc {
            match apply_studio_style_patch_in_place(&mut self.tree, prev, doc, &self.registry) {
                Ok(Some(_)) => {
                    self.style_patch_count += 1;
                    return Ok(StudioReloadKind::CssFastPatch);
                }
                Ok(None) => {}
                Err(err) => {
                    return Err(DiagnosticBannerState::from_compile_error(
                        &err,
                        self.source_path.as_deref(),
                    ));
                }
            }
        }
        reload_studio_document_unchecked(&mut self.tree, doc, self.registry.clone()).map_err(
            |err| DiagnosticBannerState::from_compile_error(&err, self.source_path.as_deref()),
        )?;
        Ok(StudioReloadKind::FullRemount)
    }

    /// Applies one [`StudioCommand`] and returns `Ok(true)` if the studio state or UI changed.
    pub fn apply_studio_command(
        &mut self,
        cmd: StudioCommand,
        vbufs: Option<&VirtualBufferMap>,
    ) -> Result<bool, String> {
        match cmd {
            StudioCommand::RequestSync => Ok(true),
            StudioCommand::SetPreset { slug } => {
                let preset = ArtboardPreset::parse(&slug)
                    .ok_or_else(|| format!("Unknown artboard preset `{slug}`"))?;
                self.set_preset(preset);
                Ok(true)
            }
            StudioCommand::SetCustomSize { width, height } => {
                self.set_custom_size(width, height);
                Ok(true)
            }
            StudioCommand::SetZoom { zoom } => Ok(self.artboard.set_zoom(zoom)),
            StudioCommand::SetRenderScale { scale } => Ok(self.set_render_scale(scale)),
            StudioCommand::Pan { dx, dy } => Ok(self.artboard.pan_by(dx, dy)),
            StudioCommand::ResetView => {
                self.artboard.reset_view();
                Ok(true)
            }
            StudioCommand::IsolateComponent { name } => {
                let normalized = name.filter(|s| !s.trim().is_empty());
                self.manual_isolate = normalized.is_some();
                self.artboard.set_isolated_component(normalized);
                let src = self.last_source.clone();
                self.reload_source(&src, vbufs)
                    .map(|_| true)
                    .map_err(|b| b.summary_line())
            }
            StudioCommand::SetPickMode { enabled } => {
                self.inspector.set_pick_mode(enabled);
                Ok(true)
            }
            StudioCommand::HoverAt { x, y } => Ok(self.hover_artboard(x, y).is_some()),
            StudioCommand::PickAt { x, y } => Ok(self.pick_artboard(x, y).is_some()),
            StudioCommand::SelectNodePath { path_key } => {
                Ok(self.select_tree_node(path_key.as_deref()))
            }
            StudioCommand::SelectAtSource { file, line, column } => {
                Ok(self.select_at_source_with_vbufs(file.as_deref(), line, column, vbufs))
            }
            StudioCommand::MutateField { path, kind, value } => {
                let parsed = parse_studio_field_value(&kind, &value)?;
                self.mutate_field(&path, parsed)
                    .map_err(|e| e.to_string())?;
                Ok(true)
            }
            StudioCommand::PushListItem { path } => self.push_list_item(&path).map(|_| true),
            StudioCommand::PopListItem { path } => self.pop_list_item(&path).map(|_| true),
            StudioCommand::InvokeAction { path } => {
                self.invoke_action(&path).map_err(|e| e.to_string())?;
                Ok(true)
            }
        }
    }

    /// Switches artboard preset and immediately relayouts `ViewTree`.
    pub fn set_preset(&mut self, preset: ArtboardPreset) {
        self.artboard.set_preset(preset);
        self.relayout_now();
    }

    /// Sets custom artboard size and immediately relayouts `ViewTree`.
    pub fn set_custom_size(&mut self, width: u32, height: u32) {
        self.artboard.set_custom_size(width, height);
        self.relayout_now();
    }

    /// Sets Hi-Res physical rasterization scale factor and updates `ViewTree` glyph/cache scaling.
    pub fn set_render_scale(&mut self, scale: f32) -> bool {
        let changed = self.artboard.set_render_scale(scale);
        if changed {
            self.tree.set_scale_factor(self.artboard.render_scale);
            self.relayout_now();
        }
        changed
    }

    /// Applies handle drag resize and immediately relayouts `ViewTree` if size changed.
    pub fn drag_resize(&mut self, handle: ResizeHandleKind, dx: f32, dy: f32) -> bool {
        if self.artboard.drag_resize_handle(handle, dx, dy) {
            self.relayout_now();
            true
        } else {
            false
        }
    }

    /// Hover hit-tests in outer canvas coordinates via [`ArtboardViewport::canvas_to_artboard`].
    pub fn hover_artboard(&mut self, canvas_x: f32, canvas_y: f32) -> Option<SelectedNodeDetail> {
        let (ax, ay) = self.artboard.canvas_to_artboard(canvas_x, canvas_y)?;
        self.relayout_now();
        let _ = self.inspector.hover_at(&self.tree, ax, ay);
        self.inspector.selected_detail(&self.tree, &self.doc_meta)
    }

    /// Click hit-tests in outer canvas coordinates and updates selected node detail.
    pub fn pick_artboard(&mut self, canvas_x: f32, canvas_y: f32) -> Option<SelectedNodeDetail> {
        let (ax, ay) = self.artboard.canvas_to_artboard(canvas_x, canvas_y)?;
        self.relayout_now();
        let _ = self.inspector.pick_at(&self.tree, ax, ay);
        self.inspector.selected_detail(&self.tree, &self.doc_meta)
    }

    /// Selects a node in reverse from the visual tree panel by its structural `path_key`.
    pub fn select_tree_node(&mut self, path_key: Option<&str>) -> bool {
        self.inspector.select_by_path_key(&self.tree, path_key)
    }

    /// Selects the innermost live node (and repeated siblings) matching `(file, line, column)`,
    /// automatically isolating the component under the cursor in multi-`<component>` files unless pinned.
    pub fn select_at_source(&mut self, file: Option<&str>, line: u32, column: u32) -> bool {
        self.select_at_source_with_vbufs(file, line, column, None)
    }

    /// Cursor-source synchronization with optional unsaved editor `vbufs` for automatic component isolation.
    pub fn select_at_source_with_vbufs(
        &mut self,
        file: Option<&str>,
        line: u32,
        column: u32,
        vbufs: Option<&VirtualBufferMap>,
    ) -> bool {
        let mut switched_component = false;
        let same_target = match (self.source_path.as_deref(), file) {
            (Some(watched), Some(f)) => {
                let w_str = watched.to_string_lossy();
                krui_compiler::source_paths_match(Some(w_str.as_ref()), Some(f))
            }
            (_, None) | (None, Some(_)) => true,
        };
        if same_target
            && !self.manual_isolate
            && self.available_components.len() > 1
            && has_only_component_declarations(&self.last_source)
        {
            let desired = component_at_line(&self.last_source, line);
            if desired != self.artboard.isolated_component {
                self.artboard.set_isolated_component(desired);
                let src = self.last_source.clone();
                if self.reload_source(&src, vbufs).is_ok() {
                    switched_component = true;
                }
            }
        }
        let watched = self
            .source_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());
        self.relayout_now();
        let selected = self.inspector.select_at_source(
            &self.doc_meta,
            &self.tree,
            watched.as_deref(),
            file,
            line,
            column,
        );
        switched_component || selected
    }

    /// Mutates a writable field in the active `Registry` and flushes reactive updates/layout.
    pub fn mutate_field(&mut self, path: &str, value: Value) -> Result<(), CallError> {
        mutate_registry_field(self.registry.as_ref(), path, value)?;
        self.relayout_now();
        Ok(())
    }

    /// Toggles a boolean field cleanly.
    pub fn toggle_bool_field(&mut self, path: &str) -> Result<bool, CallError> {
        let next = match self.registry.get(path) {
            Some(Value::Bool(b)) => !b,
            _ => true,
        };
        self.mutate_field(path, Value::Bool(next))?;
        Ok(next)
    }

    /// Appends one synthesized item to a `<for>` list field (only when backed by `SyntheticRegistry`).
    pub fn push_list_item(&mut self, path: &str) -> Result<usize, String> {
        let syn = self.synthetic.as_ref().ok_or_else(|| {
            "List item synthesis is only available on standalone `.krui` views".to_string()
        })?;
        let new_len = syn.push_list_item(path)?;
        self.relayout_now();
        Ok(new_len)
    }

    /// Pops one item from a `<for>` list field (only when backed by `SyntheticRegistry`).
    pub fn pop_list_item(&mut self, path: &str) -> Result<usize, String> {
        let syn = self.synthetic.as_ref().ok_or_else(|| {
            "List item synthesis is only available on standalone `.krui` views".to_string()
        })?;
        let new_len = syn.pop_list_item(path)?;
        self.relayout_now();
        Ok(new_len)
    }

    /// Invokes a zero-arg command or method on the active `Registry` and updates layout.
    pub fn invoke_action(&mut self, path: &str) -> Result<Value, CallError> {
        let res = invoke_registry_action(self.registry.as_ref(), path, &[])?;
        self.relayout_now();
        Ok(res)
    }

    /// Synchronizes Stylo viewport, flushes Taffy layout, and updates `world_rect`s immediately.
    pub fn relayout_now(&mut self) {
        self.tree.set_scale_factor(self.artboard.render_scale);
        let _ = self
            .tree
            .build_paint_scene(self.artboard.width, self.artboard.height);
    }

    /// Renders target `ViewTree` plus active studio overlays and returns the composed `PaintScene`.
    pub fn render_paint_scene(&mut self) -> PaintScene {
        self.tree.set_scale_factor(self.artboard.render_scale);
        let (mut scene, _) = self
            .tree
            .build_paint_scene(self.artboard.width, self.artboard.height);
        let te = self.text_engine.get_or_insert_with(TextEngine::new);
        draw_studio_overlays(
            &self.tree,
            &self.doc_meta,
            &self.inspector,
            self.diagnostic.as_ref(),
            &mut scene,
            te,
        );
        scene
    }

    /// Builds a full [`StudioSnapshot`] synchronized with current inspector, fields, and actions.
    #[must_use]
    pub fn snapshot(&self) -> StudioSnapshot {
        build_studio_snapshot(
            &self.tree,
            self.registry.as_ref(),
            &self.doc_meta,
            &self.inspector,
            &self.artboard,
            self.diagnostic.clone(),
            self.available_components.clone(),
            (
                self.reload_count,
                self.style_patch_count,
                self.synthetic.is_some(),
            ),
        )
    }

    /// Borrows the underlying `ViewTree`.
    pub fn tree(&self) -> &ViewTree {
        &self.tree
    }

    /// Mutably borrows the underlying `ViewTree`.
    pub fn tree_mut(&mut self) -> &mut ViewTree {
        &mut self.tree
    }

    /// Returns the active [`ArtboardViewport`].
    pub fn artboard(&self) -> &ArtboardViewport {
        &self.artboard
    }

    /// Mutably borrows the active [`ArtboardViewport`].
    pub fn artboard_mut(&mut self) -> &mut ArtboardViewport {
        &mut self.artboard
    }

    /// Returns the active [`StudioInspectorState`].
    pub fn inspector(&self) -> &StudioInspectorState {
        &self.inspector
    }

    /// Returns the active [`DiagnosticBannerState`], if compilation/validation failed.
    pub fn diagnostic_banner(&self) -> Option<&DiagnosticBannerState> {
        self.diagnostic.as_ref()
    }

    /// Returns the latest compiled IR document, if available.
    pub fn last_document(&self) -> Option<&CompiledDocument> {
        self.last_doc.as_ref()
    }

    /// Returns synthetic action invocation log entries (`Vec::new()` for live Rust registries).
    #[must_use]
    pub fn action_log(&self) -> Vec<String> {
        self.synthetic
            .as_ref()
            .map_or_else(Vec::new, |s| s.action_log())
    }
}

fn read_target_with_virtual(
    path: &Path,
    vbufs: Option<&VirtualBufferMap>,
) -> std::io::Result<String> {
    if let Some(map) = vbufs {
        let target_str = path.to_string_lossy();
        for (k, v) in map {
            let key_str = k.to_string_lossy();
            if krui_compiler::source_paths_match(Some(key_str.as_ref()), Some(target_str.as_ref()))
            {
                return Ok(v.clone());
            }
        }
    }
    std::fs::read_to_string(path)
}
