//! In-process standalone `.krui` & `<component>` visual studio host for `krui serve --panel`.

use crate::panel_bridge::PanelBridgeServer;
use crate::panel_codec::PanelEditorCmd;
use crate::panel_studio_json::parse_studio_cmd_json;
use crate::{normalize_virtual_key, tracked_doc_paths};
use krui_compiler::VirtualBufferMap;
use krui_core::{
    ActiveBackendKind, GpuResourceLimits, KeyAction, KeyInfo, Mods, RenderBackendPreference,
};
use krui_preview::{
    encode_rle_rgba_frame, ArtboardPreset, PanelFrameState, PreviewOverlayFlags, StudioSession,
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
    emit_pending: bool,
    force_krfr: bool,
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
            emit_pending: true,
            force_krfr: true,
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
        if self.emit_pending || !self.has_rendered() {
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
            self.emit_pending = true;
            self.force_krfr = true;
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
                self.emit_pending = true;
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
                self.emit_pending = true;
                self.force_krfr = true;
            }
            PanelEditorCmd::SetColorScheme { slug } => {
                self.scheme_pref = parse_scheme(&slug);
                self.studio
                    .tree_mut()
                    .set_color_scheme_preference(self.scheme_pref);
                self.emit_pending = true;
                self.force_krfr = true;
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
                self.emit_pending = true;
                self.force_krfr = true;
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
                                self.emit_pending = true;
                                self.force_krfr = true;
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
                let action = tree.dispatch_routed_key(&map_panel_key(&key), mods, repeat);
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
        self.emit_pending = true;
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
        self.emit_pending = true;
        self.force_krfr = true;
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
        self.emit_pending = true;
        self.force_krfr = true;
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
                if self.force_krfr || encoded != self.last_krfr_bytes {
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
        self.emit_pending = false;
        self.force_krfr = false;
    }
}

fn collect_studio_tracked_paths(watched_krui: &Path, studio: &StudioSession) -> Vec<PathBuf> {
    let (css, comps) = studio.last_document().map_or((&[][..], &[][..]), |d| {
        (
            d.external_css_paths.as_slice(),
            d.external_component_paths.as_slice(),
        )
    });
    tracked_doc_paths(watched_krui, css, comps)
}

#[derive(Default)]
struct CoalescedBatch {
    pending_switch: Option<PathBuf>,
    pending_resize: Option<(u16, u16)>,
    pending_pointer_move: Option<(f32, f32)>,
    needs_reload: bool,
    needs_meta_refresh: bool,
}

fn collect_disk_meta(
    paths: &[PathBuf],
    vbufs: &VirtualBufferMap,
) -> HashMap<PathBuf, (Option<SystemTime>, u64)> {
    paths
        .iter()
        .filter(|p| lookup_virtual(vbufs, p).is_none())
        .map(|p| {
            let meta = std::fs::metadata(p).ok();
            let modified = meta.as_ref().and_then(|m| m.modified().ok());
            let len = meta.map_or(0, |m| m.len());
            (p.clone(), (modified, len))
        })
        .collect()
}

fn remove_normalized_meta(map: &mut HashMap<PathBuf, (Option<SystemTime>, u64)>, path: &Path) {
    let needle = normalize_virtual_key(path);
    map.retain(|k, _| normalize_virtual_key(k) != needle);
}

fn set_normalized_virtual(map: &mut VirtualBufferMap, path: &Path, content: String) {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let needle = normalize_virtual_key(&canonical);
    map.retain(|k, _| normalize_virtual_key(k) != needle);
    map.insert(canonical, content);
}

fn remove_normalized_virtual(map: &mut VirtualBufferMap, path: &Path) {
    let needle = normalize_virtual_key(path);
    map.retain(|k, _| normalize_virtual_key(k) != needle);
}

fn lookup_virtual<'a>(map: &'a VirtualBufferMap, path: &Path) -> Option<&'a str> {
    let needle = normalize_virtual_key(path);
    map.iter()
        .find(|(k, _)| normalize_virtual_key(k) == needle)
        .map(|(_, v)| v.as_str())
}

fn parse_scheme(slug: &str) -> ColorSchemePreference {
    match slug.trim().to_ascii_lowercase().as_str() {
        "light" => ColorSchemePreference::Light,
        "dark" => ColorSchemePreference::Dark,
        _ => ColorSchemePreference::System,
    }
}

fn apply_studio_key_action(tree: &mut krui_core::ViewTree, action: KeyAction) -> bool {
    match action {
        KeyAction::None | KeyAction::Copy | KeyAction::Paste => false,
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
        KeyAction::Cut => tree.cut_selected_text().is_some(),
        KeyAction::Undo => tree.dispatch_undo(),
        KeyAction::Redo => tree.dispatch_redo(),
        KeyAction::PageUp => tree.dispatch_page_up(),
        KeyAction::PageDown => tree.dispatch_page_down(),
        KeyAction::ScrollUp => tree.dispatch_scroll_up(),
        KeyAction::ScrollDown => tree.dispatch_scroll_down(),
    }
}

fn map_panel_key(key: &str) -> KeyInfo {
    match key {
        "Escape" => KeyInfo::Escape,
        "Tab" => KeyInfo::Tab,
        "Backspace" => KeyInfo::Backspace,
        "Delete" => KeyInfo::Delete,
        "ArrowLeft" => KeyInfo::ArrowLeft,
        "ArrowRight" => KeyInfo::ArrowRight,
        "ArrowUp" => KeyInfo::ArrowUp,
        "ArrowDown" => KeyInfo::ArrowDown,
        "Home" => KeyInfo::Home,
        "End" => KeyInfo::End,
        "PageUp" => KeyInfo::PageUp,
        "PageDown" => KeyInfo::PageDown,
        "Enter" => KeyInfo::Enter,
        " " | "Spacebar" => KeyInfo::Space,
        other => single_printable_or_other(other),
    }
}

fn single_printable_or_other(key: &str) -> KeyInfo {
    let mut chars = key.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        if !ch.is_control() {
            return KeyInfo::Character {
                logical: key.to_string(),
                text: Some(key.to_string()),
            };
        }
    }
    KeyInfo::Other(key.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_studio_key_action_supports_ctrl_shift_word_selection_and_map_panel_key() {
        assert_eq!(
            map_panel_key("a"),
            KeyInfo::Character {
                logical: "a".to_string(),
                text: Some("a".to_string()),
            }
        );
        assert_eq!(map_panel_key("PageUp"), KeyInfo::PageUp);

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
