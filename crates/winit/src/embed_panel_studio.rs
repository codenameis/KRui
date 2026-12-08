//! Studio artboard, canvas picking, box-model gizmo, and live `ScopeRegistry` bridge for `EmbeddedPanelDriver`.

use crate::preview::{
    build_studio_snapshot, collect_document_node_metadata, invoke_registry_action,
    mutate_registry_field, parse_studio_field_value, ArtboardPreset, ArtboardViewport,
    CompileError, CompiledDocument, DiagnosticBannerState, InspectorNodeMeta, StudioCommand,
    StudioInspectorState, StudioOverlayPainter, StudioSnapshot,
};
use crate::session::EngineSession;
use krui_core::{PaintScene, Registry, ScopeRegistry};

/// Tracks artboard, picking selection, compiled node metadata, and gizmo overlays for `--panel` studio hosts.
#[derive(Default)]
pub(crate) struct EmbeddedPanelStudioState {
    pub(crate) viewport: ArtboardViewport,
    pub(crate) inspector: StudioInspectorState,
    pub(crate) doc_meta: Vec<InspectorNodeMeta>,
    pub(crate) painter: StudioOverlayPainter,
    pub(crate) dirty_sync: bool,
}

impl EmbeddedPanelStudioState {
    pub(crate) fn sync_doc_meta(&mut self, doc: Option<&CompiledDocument>) {
        if let Some(d) = doc {
            self.doc_meta = collect_document_node_metadata(d);
        }
    }

    pub(crate) fn decorate_overlays(&mut self, tree: &krui_core::ViewTree, scene: &mut PaintScene) {
        self.painter
            .draw(tree, &self.doc_meta, &self.inspector, None, scene);
    }

    pub(crate) fn apply_commands(
        &mut self,
        cmds: Vec<StudioCommand>,
        session: &mut EngineSession,
        base_size: &mut (u32, u32),
        has_device_frame: bool,
    ) -> Result<bool, String> {
        if cmds.is_empty() {
            return Ok(false);
        }
        let reg_ref = session.tree.preview_registry();
        let fallback_reg = ScopeRegistry::new();
        let reg_dyn: &dyn Registry = reg_ref.as_deref().unwrap_or(&fallback_reg as &dyn Registry);
        let mut any_changed = false;
        let mut first_err: Option<String> = None;
        for cmd in cmds {
            match self.apply_one(cmd, session, reg_dyn, base_size, has_device_frame) {
                Ok(true) => any_changed = true,
                Ok(false) => {}
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
            }
            self.dirty_sync = true;
        }
        if let Some(err) = first_err {
            return Err(err);
        }
        Ok(any_changed)
    }

    fn apply_one(
        &mut self,
        cmd: StudioCommand,
        session: &mut EngineSession,
        reg: &dyn Registry,
        base_size: &mut (u32, u32),
        has_device_frame: bool,
    ) -> Result<bool, String> {
        match cmd {
            StudioCommand::RequestSync => Ok(true),
            StudioCommand::SetPreset { slug } => {
                let preset = ArtboardPreset::parse(&slug)
                    .ok_or_else(|| format!("Unknown artboard preset `{slug}`"))?;
                self.viewport.set_preset(preset);
                apply_viewport_size(&self.viewport, session, base_size, has_device_frame);
                Ok(true)
            }
            StudioCommand::SetCustomSize { width, height } => {
                self.viewport.set_custom_size(width, height);
                apply_viewport_size(&self.viewport, session, base_size, has_device_frame);
                Ok(true)
            }
            StudioCommand::SetZoom { zoom } => Ok(self.viewport.set_zoom(zoom)),
            StudioCommand::SetRenderScale { scale } => Ok(self.viewport.set_render_scale(scale)),
            StudioCommand::Pan { dx, dy } => Ok(self.viewport.pan_by(dx, dy)),
            StudioCommand::ResetView => {
                self.viewport.reset_view();
                Ok(true)
            }
            StudioCommand::IsolateComponent { name } => {
                self.viewport.set_isolated_component(name);
                Ok(true)
            }
            StudioCommand::SetPickMode { enabled } => {
                self.inspector.set_pick_mode(enabled);
                Ok(true)
            }
            StudioCommand::HoverAt { x, y } => Ok(self
                .viewport
                .canvas_to_artboard(x, y)
                .is_some_and(|(ax, ay)| self.inspector.hover_at(&session.tree, ax, ay).is_some())),
            StudioCommand::PickAt { x, y } => {
                if let Some((ax, ay)) = self.viewport.canvas_to_artboard(x, y) {
                    let _ = self.inspector.pick_at(&session.tree, ax, ay);
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
            StudioCommand::SelectNodePath { path_key } => {
                self.inspector
                    .select_by_path_key(&session.tree, path_key.as_deref());
                Ok(true)
            }
            StudioCommand::SelectAtSource { file, line, column } => {
                Ok(self.inspector.select_at_source(
                    &self.doc_meta,
                    &session.tree,
                    None,
                    file.as_deref(),
                    line,
                    column,
                ))
            }
            StudioCommand::MutateField { path, kind, value } => {
                let parsed = parse_studio_field_value(&kind, &value)?;
                session
                    .reactive_session
                    .enter(|| mutate_registry_field(reg, &path, parsed).map(|_| true))
                    .map_err(|e| e.to_string())
            }
            StudioCommand::InvokeAction { path } => session
                .reactive_session
                .enter(|| invoke_registry_action(reg, &path, &[]).map(|_| true))
                .map_err(|e| e.to_string()),
            StudioCommand::PushListItem { .. } | StudioCommand::PopListItem { .. } => {
                Err("List item synthesis is not supported in live Rust preview hosts".to_string())
            }
        }
    }

    pub(crate) fn build_snapshot(
        &self,
        session: &EngineSession,
        compile_error: Option<&CompileError>,
        reload_count: u64,
        style_patch_count: u64,
    ) -> StudioSnapshot {
        let reg_ref = session.tree.preview_registry();
        let fallback_reg = ScopeRegistry::new();
        let reg_dyn: &dyn Registry = reg_ref.as_deref().unwrap_or(&fallback_reg as &dyn Registry);
        let diagnostic = compile_error.map(|e| DiagnosticBannerState::from_compile_error(e, None));
        session.reactive_session.enter(|| {
            build_studio_snapshot(
                &session.tree,
                reg_dyn,
                &self.doc_meta,
                &self.inspector,
                &self.viewport,
                diagnostic,
                Vec::new(),
                (reload_count, style_patch_count, false),
            )
        })
    }
}

fn apply_viewport_size(
    viewport: &ArtboardViewport,
    session: &mut EngineSession,
    base_size: &mut (u32, u32),
    has_device_frame: bool,
) {
    *base_size = (viewport.width, viewport.height);
    if !has_device_frame {
        session.width = viewport.width;
        session.height = viewport.height;
    }
}
