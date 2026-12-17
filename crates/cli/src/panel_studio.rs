//! In-process standalone `.krui` & `<component>` visual studio host for `krui serve --panel`.

mod file_sync;
use file_sync::{
    apply_studio_key_action, collect_disk_meta, collect_studio_tracked_paths, lookup_virtual,
    parse_scheme, remove_normalized_meta, remove_normalized_virtual, set_normalized_virtual,
    CoalescedBatch, StudioEmitState,
};

use crate::panel_bridge::PanelBridgeServer;
use crate::panel_codec::PanelEditorCmd;
use crate::panel_studio_json::parse_studio_cmd_json;
use krui_compiler::VirtualBufferMap;
use krui_core::{ActiveBackendKind, GpuResourceLimits, Mods, RenderBackendPreference};
use krui_preview::{
    encode_rle_rgba_frame, panel_key_to_key_info, ArtboardPreset, PanelFrameState,
    PreviewOverlayFlags, StudioSession, KRFR_PAYLOAD_OFFSET,
};
use krui_renderer::AdaptiveRenderer;
use krui_style::{ColorScheme, ColorSchemePreference};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const DISK_POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Standalone `.krui` / component studio host streaming `"KRFR"`, `stateSync`, and `studioSync`
/// directly over [`PanelBridgeServer`] without spawning a workspace Rust binary.
pub struct StandalonePanelStudioHost {
    studio: StudioSession,
    renderer: AdaptiveRenderer,
    watched_krui: PathBuf,
    virtual_buffers: VirtualBufferMap,
    disk_meta: HashMap<PathBuf, (Option<SystemTime>, u64)>,
    last_disk_poll: Instant,
    frame_seq: u32,
    last_krfr_bytes: Vec<u8>,
    scheme_pref: ColorSchemePreference,
    is_left_down: bool,
    shutdown_requested: bool,
    emit_state: StudioEmitState,
}

impl StandalonePanelStudioHost {
    /// Initializes an in-process studio host from `krui_path`, artboard `preset`, and optional `isolate`.
    pub fn start(
        krui_path: impl AsRef<Path>,
        preset: ArtboardPreset,
        isolate: Option<String>,
    ) -> Result<Self, String> {
        let watched_krui = krui_path.as_ref().to_path_buf();
        if !watched_krui.is_file() {
            return Err(format!(
                "Watched `.krui` file `{}` does not exist",
                watched_krui.display()
            ));
        }
        let (studio, initial_err) =
            match StudioSession::from_file(&watched_krui, preset, isolate.clone()) {
                Ok(s) => (s, None),
                Err(banner) => {
                    let mut fallback = StudioSession::from_source(
                        Some(&watched_krui),
                        "<div id=\"studio-error-placeholder\"></div>",
                        preset,
                        isolate,
                    )
                    .map_err(|e| e.message)?;
                    let _ = fallback.reload_source(
                        &std::fs::read_to_string(&watched_krui).unwrap_or_default(),
                        None,
                    );
                    (fallback, Some(banner))
                }
            };
        let (w, h) = studio.artboard().preset.dimensions();
        let renderer = AdaptiveRenderer::new(
            w.max(1),
            h.max(1),
            RenderBackendPreference::Auto,
            GpuResourceLimits::default(),
        );
        let virtual_buffers = HashMap::new();
        let tracked = collect_studio_tracked_paths(&watched_krui, &studio);
        let disk_meta = collect_disk_meta(&tracked, &virtual_buffers);
        let host = Self {
            studio,
            renderer,
            watched_krui,
            virtual_buffers,
            disk_meta,
            last_disk_poll: Instant::now(),
            frame_seq: 0,
            last_krfr_bytes: Vec::new(),
            scheme_pref: ColorSchemePreference::System,
            is_left_down: false,
            shutdown_requested: false,
            emit_state: StudioEmitState::ForceKrfr,
        };
        let _ = initial_err;
        Ok(host)
    }

    /// Returns `true` when shutdown was requested by client disconnect or `Shutdown`.
    pub fn should_exit(&self, bridge: &PanelBridgeServer) -> bool {
        self.shutdown_requested || bridge.should_exit()
    }

    /// Borrows the underlying [`StudioSession`].
    pub fn studio(&self) -> &StudioSession {
        &self.studio
    }

    /// Seeds initial `compileOk`/`compileError` and `studioSync` state onto `bridge`.
    pub fn seed_bridge_state(&self, bridge: &mut PanelBridgeServer) {
        if let Some(banner) = self.studio.diagnostic_banner() {
            let ce = krui_compiler::CompileError::new(
                banner.line as usize,
                banner.column as usize,
                banner.message.clone(),
            )
            .with_file(PathBuf::from(&banner.file));
            bridge.broadcast_compile_result(&self.watched_krui, &Err(ce));
        } else {
            bridge.broadcast_compile_result(&self.watched_krui, &Ok(1));
        }
        bridge.broadcast_studio_sync(&self.studio.snapshot());
    }

    /// Executes one non-blocking host step: accepts clients, applies coalesced editor/studio
    /// commands, checks disk metadata changes, renders `"KRFR"`, and broadcasts frames + `studioSync`.
    pub fn step_with_bridge(&mut self, bridge: &mut PanelBridgeServer) -> bool {
        bridge.accept_and_flush();
        let cmds = bridge.poll_client_cmds();
        let had_cmds = !cmds.is_empty();
        if had_cmds {
            self.apply_coalesced_cmds(bridge, cmds);
        }
        let disk_changed = self.poll_disk_changes(bridge);
        if self.emit_state != StudioEmitState::Idle || !self.has_rendered() {
            self.render_and_push(bridge);
            bridge.flush_all_clients();
            return true;
        }
        bridge.flush_all_clients();
        had_cmds || disk_changed
    }

    fn has_rendered(&self) -> bool {
        self.frame_seq > 0
    }

    fn apply_coalesced_cmds(&mut self, bridge: &mut PanelBridgeServer, cmds: Vec<PanelEditorCmd>) {
        let mut batch = CoalescedBatch::default();
        for cmd in cmds {
            self.queue_or_apply_cmd(bridge, cmd, &mut batch);
        }
        self.flush_pending_batch(bridge, &mut batch);
    }

    fn queue_or_apply_cmd(
        &mut self,
        bridge: &mut PanelBridgeServer,
        cmd: PanelEditorCmd,
        batch: &mut CoalescedBatch,
    ) {
        match cmd {
            PanelEditorCmd::Resize { width, height } => {
                batch.pending_resize = Some((width, height));
            }
            PanelEditorCmd::PointerMove { x, y } => {
                batch.pending_pointer_move = Some((x, y));
            }
            PanelEditorCmd::BufferUpdate { path, content } => {
                let p = Path::new(&path);
                set_normalized_virtual(&mut self.virtual_buffers, p, content);
                remove_normalized_meta(&mut self.disk_meta, p);
                batch.needs_reload = true;
            }
            PanelEditorCmd::BufferSaved { path } => {
                remove_normalized_virtual(&mut self.virtual_buffers, Path::new(&path));
                batch.needs_meta_refresh = true;
                batch.needs_reload = true;
            }
            PanelEditorCmd::SwitchTarget { path } => {
                batch.pending_switch = Some(PathBuf::from(path));
                batch.needs_reload = false;
                batch.needs_meta_refresh = true;
            }
            PanelEditorCmd::Restart => {
                batch.needs_reload = true;
            }
            other => {
                self.flush_pending_source(bridge, batch);
                if matches!(
                    other,
                    PanelEditorCmd::InspectClick { .. }
                        | PanelEditorCmd::PointerDown { .. }
                        | PanelEditorCmd::PointerUp { .. }
                        | PanelEditorCmd::PointerLeave
                        | PanelEditorCmd::Wheel { .. }
                ) {
                    self.flush_pending_viewport_and_pointer(batch);
                }
                self.apply_immediate_cmd(bridge, other);
            }
        }
    }

    fn flush_pending_source(&mut self, bridge: &mut PanelBridgeServer, batch: &mut CoalescedBatch) {
        if let Some(new_path) = batch.pending_switch.take() {
            batch.needs_reload = false;
            batch.needs_meta_refresh = false;
            let _ = self.switch_target(bridge, &new_path);
            return;
        }
        if batch.needs_meta_refresh {
            batch.needs_meta_refresh = false;
            self.refresh_disk_meta();
        }
        if batch.needs_reload {
            batch.needs_reload = false;
            let _ = self.reload_from_active_source(bridge);
            self.refresh_disk_meta();
            self.emit_state = StudioEmitState::ForceKrfr;
        }
    }

    fn flush_pending_viewport_and_pointer(&mut self, batch: &mut CoalescedBatch) {
        if let Some((width, height)) = batch.pending_resize.take() {
            if matches!(
                self.studio.artboard().preset,
                krui_preview::ArtboardPreset::Custom { .. }
            ) {
                self.studio
                    .set_custom_size(u32::from(width), u32::from(height));
                self.emit_state.mark_emit_pending();
            }
        }
        if let Some((x, y)) = batch.pending_pointer_move.take() {
            self.dispatch_input_cmd(PanelEditorCmd::PointerMove { x, y });
        }
    }

    fn flush_pending_batch(&mut self, bridge: &mut PanelBridgeServer, batch: &mut CoalescedBatch) {
        self.flush_pending_source(bridge, batch);
        self.flush_pending_viewport_and_pointer(batch);
    }

    fn apply_immediate_cmd(&mut self, bridge: &mut PanelBridgeServer, cmd: PanelEditorCmd) {
        match cmd {
            PanelEditorCmd::Shutdown => self.shutdown_requested = true,
            PanelEditorCmd::RequestRefresh => {
                self.emit_state = StudioEmitState::ForceKrfr;
            }
            PanelEditorCmd::SetColorScheme { slug } => {
                self.scheme_pref = parse_scheme(&slug);
                self.studio
                    .tree_mut()
                    .set_color_scheme_preference(self.scheme_pref);
                self.emit_state = StudioEmitState::ForceKrfr;
            }
            PanelEditorCmd::InspectClick { x, y } => {
                if let Some(detail) = self.studio.pick_artboard(x, y) {
                    if detail.source_line > 0 {
                        let file = detail
                            .source_file
                            .as_deref()
                            .map(str::to_string)
                            .unwrap_or_else(|| self.watched_krui.to_string_lossy().into_owned());
                        bridge.broadcast_jump_to_source_range(
                            &file,
                            detail.source_line as usize,
                            detail.source_column.max(1) as usize,
                            detail.end_line as usize,
                            detail.end_column as usize,
                            &detail.tag,
                            detail.element_id.as_deref(),
                        );
                    }
                }
                self.emit_state = StudioEmitState::ForceKrfr;
            }
            PanelEditorCmd::StudioJson { json } => match parse_studio_cmd_json(&json) {
                Ok(cmd) => {
                    let is_source_sync =
                        matches!(cmd, krui_preview::StudioCommand::SelectAtSource { .. });
                    match self
                        .studio
                        .apply_studio_command(cmd, Some(&self.virtual_buffers))
                    {
                        Ok(changed) => {
                            if changed || !is_source_sync {
                                self.emit_state = StudioEmitState::ForceKrfr;
                            }
                        }
                        Err(msg) => {
                            let ce = krui_compiler::CompileError::new(1, 1, msg);
                            bridge.broadcast_compile_result(&self.watched_krui, &Err(ce));
                        }
                    }
                }
                Err(msg) => {
                    let ce = krui_compiler::CompileError::new(1, 1, msg);
                    bridge.broadcast_compile_result(&self.watched_krui, &Err(ce));
                }
            },
            other => self.dispatch_input_cmd(other),
        }
    }

    fn dispatch_input_cmd(&mut self, cmd: PanelEditorCmd) {
        let art = self.studio.artboard().clone();
        match cmd {
            PanelEditorCmd::PointerDown {
                x,
                y,
                button,
                shift,
                ctrl,
                alt,
                time_ms,
            } => {
                if button == 0 {
                    if let Some((ax, ay)) = art.canvas_to_artboard(x, y) {
                        self.is_left_down = true;
                        let mods = Mods {
                            ctrl,
                            alt,
                            shift,
                            super_key: false,
                        };
                        let _ = self
                            .studio
                            .tree_mut()
                            .dispatch_pointer_down_with_mods_at_time(ax, ay, mods, time_ms);
                    }
                }
            }
            PanelEditorCmd::PointerMove { x, y } => {
                if let Some((ax, ay)) = art.canvas_to_artboard(x, y) {
                    if self.is_left_down {
                        let _ = self.studio.tree_mut().dispatch_pointer_drag(ax, ay);
                    }
                    let _ = self.studio.tree_mut().dispatch_pointer_move(ax, ay);
                }
            }
            PanelEditorCmd::PointerUp { x, y } => {
                self.is_left_down = false;
                if let Some((ax, ay)) = art.canvas_to_artboard(x, y) {
                    let _ = self.studio.tree_mut().dispatch_pointer_up_at(ax, ay);
                }
                self.studio.tree_mut().end_pointer_drag();
            }
            PanelEditorCmd::PointerLeave => {
                let _ = self.studio.tree_mut().dispatch_pointer_leave();
            }
            PanelEditorCmd::Wheel { x, y, delta_y } => {
                if let Some((ax, ay)) = art.canvas_to_artboard(x, y) {
                    let _ = self.studio.tree_mut().dispatch_scroll(ax, ay, -delta_y);
                }
            }
            other => self.dispatch_key_or_ime_cmd(other),
        }
        self.emit_state.mark_emit_pending();
    }

    fn dispatch_key_or_ime_cmd(&mut self, cmd: PanelEditorCmd) {
        match cmd {
            PanelEditorCmd::KeyDown {
                key,
                shift,
                ctrl,
                alt,
                repeat,
            } => {
                let mods = Mods {
                    ctrl,
                    alt,
                    shift,
                    super_key: false,
                };
                let tree = self.studio.tree_mut();
                let action = tree.dispatch_routed_key(&panel_key_to_key_info(&key), mods, repeat);
                let _ = apply_studio_key_action(tree, action);
            }
            PanelEditorCmd::ImePreedit {
                cursor_start,
                cursor_end,
                text,
            } => {
                let _ = self
                    .studio
                    .tree_mut()
                    .dispatch_ime_event(krui_core::ImeEvent::Enabled);
                let _ = self
                    .studio
                    .tree_mut()
                    .dispatch_ime_event(krui_core::ImeEvent::Preedit {
                        text,
                        cursor_offset: Some((cursor_start, cursor_end)),
                    });
            }
            PanelEditorCmd::ImeCommit { text } => {
                let _ = self
                    .studio
                    .tree_mut()
                    .dispatch_ime_event(krui_core::ImeEvent::Commit(text));
            }
            _ => {}
        }
    }

    fn switch_target(&mut self, bridge: &mut PanelBridgeServer, new_path: &Path) -> bool {
        self.watched_krui = new_path.to_path_buf();
        let res = self
            .studio
            .switch_target_file(new_path, Some(&self.virtual_buffers), None);
        self.studio
            .tree_mut()
            .set_color_scheme_preference(self.scheme_pref);
        self.refresh_disk_meta();
        self.emit_state = StudioEmitState::ForceKrfr;
        match res {
            Ok(_) => {
                let len = lookup_virtual(&self.virtual_buffers, &self.watched_krui).map_or_else(
                    || std::fs::metadata(&self.watched_krui).map_or(0, |m| m.len() as usize),
                    str::len,
                );
                bridge.broadcast_compile_result(&self.watched_krui, &Ok(len));
                true
            }
            Err(banner) => {
                let ce = krui_compiler::CompileError::new(
                    banner.line as usize,
                    banner.column as usize,
                    banner.message,
                )
                .with_file(PathBuf::from(banner.file));
                bridge.broadcast_compile_result(&self.watched_krui, &Err(ce));
                false
            }
        }
    }

    fn reload_from_active_source(&mut self, bridge: &mut PanelBridgeServer) -> bool {
        let src = lookup_virtual(&self.virtual_buffers, &self.watched_krui)
            .map(str::to_string)
            .or_else(|| std::fs::read_to_string(&self.watched_krui).ok())
            .unwrap_or_default();
        match self.studio.reload_source(&src, Some(&self.virtual_buffers)) {
            Ok(_) => {
                bridge.broadcast_compile_result(&self.watched_krui, &Ok(src.len()));
                true
            }
            Err(banner) => {
                let ce = krui_compiler::CompileError::new(
                    banner.line as usize,
                    banner.column as usize,
                    banner.message,
                )
                .with_file(PathBuf::from(banner.file));
                bridge.broadcast_compile_result(&self.watched_krui, &Err(ce));
                false
            }
        }
    }

    fn poll_disk_changes(&mut self, bridge: &mut PanelBridgeServer) -> bool {
        if self.last_disk_poll.elapsed() < DISK_POLL_INTERVAL {
            return false;
        }
        self.last_disk_poll = Instant::now();
        let tracked = collect_studio_tracked_paths(&self.watched_krui, &self.studio);
        let cur = collect_disk_meta(&tracked, &self.virtual_buffers);
        if cur == self.disk_meta {
            return false;
        }
        self.disk_meta = cur;
        let _ = self.reload_from_active_source(bridge);
        self.refresh_disk_meta();
        self.emit_state = StudioEmitState::ForceKrfr;
        true
    }

    fn refresh_disk_meta(&mut self) {
        let tracked = collect_studio_tracked_paths(&self.watched_krui, &self.studio);
        self.disk_meta = collect_disk_meta(&tracked, &self.virtual_buffers);
        self.last_disk_poll = Instant::now();
    }

    fn render_and_push(&mut self, bridge: &mut PanelBridgeServer) {
        let start = Instant::now();
        let scene = self.studio.render_paint_scene();
        let _ = self.renderer.render_scene(&scene);
        let (fb_w, fb_h) = self
            .renderer
            .framebuffer_dimensions()
            .unwrap_or((scene.width.max(1), scene.height.max(1)));
        let phys_w = fb_w.clamp(1, u16::MAX as u32) as u16;
        let phys_h = fb_h.clamp(1, u16::MAX as u32) as u16;
        self.frame_seq = self.frame_seq.wrapping_add(1);
        let krfr = self
            .renderer
            .framebuffer_rgba()
            .map_or_else(Vec::new, |fb| {
                let encoded = encode_rle_rgba_frame(self.frame_seq, phys_w, phys_h, fb);
                if self.emit_state == StudioEmitState::ForceKrfr
                    || self.last_krfr_bytes.get(KRFR_PAYLOAD_OFFSET..)
                        != encoded.get(KRFR_PAYLOAD_OFFSET..)
                {
                    self.last_krfr_bytes = encoded.clone();
                    encoded
                } else {
                    Vec::new()
                }
            });
        let snap = self.studio.snapshot();
        let tree = self.studio.tree();
        let logical_w = snap.artboard.width.clamp(1, u16::MAX as u32) as u16;
        let logical_h = snap.artboard.height.clamp(1, u16::MAX as u32) as u16;
        let state = PanelFrameState {
            seq: self.frame_seq,
            width: logical_w,
            height: logical_h,
            backend_name: match self.renderer.backend_kind() {
                ActiveBackendKind::Wgpu => "Wgpu".to_string(),
                ActiveBackendKind::TinySkiaCpuFallback => "TinySkia".to_string(),
            },
            theme_code: match tree.effective_color_scheme() {
                ColorScheme::Dark => "dark".to_string(),
                ColorScheme::Light => "light".to_string(),
            },
            device_frame_code: None,
            overlays: PreviewOverlayFlags::default(),
            node_count: tree.node_count(),
            relayout_passes: tree.relayout_passes(),
            reload_count: snap.reload_count,
            frame_us: start.elapsed().as_micros() as u64,
            cursor_kind: "default".to_string(),
            ime_focused: tree.focused_input_rect().is_some(),
            is_password: tree.focused_input_kind() == Some(krui_core::InputKind::Password),
            caret_rect: tree
                .focused_ime_cursor_area()
                .map(|r| (r.x, r.y, r.width, r.height)),
            krfr_bytes: krfr,
        };
        bridge.broadcast_panel_frame(state);
        bridge.broadcast_studio_sync(&snap);
        self.emit_state = StudioEmitState::Idle;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krui_core::KeyAction;

    #[test]
    fn apply_studio_key_action_supports_ctrl_shift_word_selection_and_map_panel_key() {
        assert_eq!(
            panel_key_to_key_info("a"),
            krui_core::KeyInfo::Character {
                logical: "a".to_string(),
                text: Some("a".to_string()),
            }
        );
        assert_eq!(panel_key_to_key_info("PageUp"), krui_core::KeyInfo::PageUp);

        let src = r#"<input id="inp" style="width:240px;height:36px;" value="alpha beta gamma" />"#;
        let mut studio =
            StudioSession::from_source(None, src, ArtboardPreset::Desktop1280x800, None)
                .expect("mount input");
        studio.relayout_now();
        let tree = studio.tree_mut();
        assert!(tree.dispatch_key_tab(false).is_some());
        assert!(apply_studio_key_action(tree, KeyAction::SelectAll));
        assert_eq!(tree.selected_text().as_deref(), Some("alpha beta gamma"));
        assert!(apply_studio_key_action(tree, KeyAction::SelectWordLeft));
        assert_eq!(tree.selected_text().as_deref(), Some("alpha beta "));
        assert!(apply_studio_key_action(tree, KeyAction::SelectWordRight));
        assert_eq!(tree.selected_text().as_deref(), Some("alpha beta gamma"));
        assert!(apply_studio_key_action(tree, KeyAction::SelectWordLeft));
        assert!(apply_studio_key_action(tree, KeyAction::Backspace));
        let nid = tree.find_by_id("inp").expect("inp");
        assert_eq!(tree.node_text(nid).as_deref(), Some("gamma"));
    }
}
