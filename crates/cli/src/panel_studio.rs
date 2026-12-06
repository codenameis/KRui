//! In-process standalone `.krui` & `<component>` visual studio host for `krui serve --panel`.

use crate::panel_bridge::PanelBridgeServer;
use crate::panel_codec::PanelEditorCmd;
use crate::panel_studio_json::parse_studio_cmd_json;
use crate::{collect_path_fingerprints, normalize_virtual_key, tracked_doc_paths};
use krui_compiler::VirtualBufferMap;
use krui_core::{
    ActiveBackendKind, GpuResourceLimits, KeyInfo, Mods, RenderBackendPreference,
};
use krui_preview::{
    encode_rle_rgba_frame, ArtboardPreset, PanelFrameState, PreviewOverlayFlags, StudioSession,
};
use krui_renderer::AdaptiveRenderer;
use krui_style::{ColorScheme, ColorSchemePreference};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

/// Standalone `.krui` / component studio host streaming `"KRFR"`, `stateSync`, and `studioSync`
/// directly over [`PanelBridgeServer`] without spawning a workspace Rust binary.
pub struct StandalonePanelStudioHost {
    studio: StudioSession,
    renderer: AdaptiveRenderer,
    watched_krui: PathBuf,
    virtual_buffers: VirtualBufferMap,
    fingerprints: HashMap<PathBuf, (Option<SystemTime>, u64)>,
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
        let (studio, initial_err) = match StudioSession::from_file(&watched_krui, preset, isolate.clone()) {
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
            RenderBackendPreference::ForceTinySkia,
            GpuResourceLimits::default(),
        );
        let tracked = collect_studio_tracked_paths(&watched_krui, &studio);
        let fingerprints = collect_path_fingerprints(&tracked);
        let host = Self {
            studio,
            renderer,
            watched_krui,
            virtual_buffers: HashMap::new(),
            fingerprints,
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

    /// Executes one non-blocking host step: accepts clients, applies editor/studio commands,
    /// checks disk fingerprint changes, renders `"KRFR"`, and broadcasts frames + `studioSync`.
    pub fn step_with_bridge(&mut self, bridge: &mut PanelBridgeServer) -> bool {
        bridge.accept_and_flush();
        let cmds = bridge.poll_client_cmds();
        let had_cmds = !cmds.is_empty();
        for cmd in cmds {
            self.handle_editor_cmd(bridge, cmd);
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

    fn handle_editor_cmd(&mut self, bridge: &mut PanelBridgeServer, cmd: PanelEditorCmd) {
        match cmd {
            PanelEditorCmd::Shutdown => self.shutdown_requested = true,
            PanelEditorCmd::RequestRefresh => {
                self.emit_pending = true;
                self.force_krfr = true;
            }
            PanelEditorCmd::Resize { width, height } => {
                if matches!(self.studio.artboard().preset, krui_preview::ArtboardPreset::Custom { .. }) {
                    self.studio.set_custom_size(u32::from(width), u32::from(height));
                    self.emit_pending = true;
                }
            }
            PanelEditorCmd::SetColorScheme { slug } => {
                self.scheme_pref = parse_scheme(&slug);
                self.studio
                    .tree_mut()
                    .set_color_scheme_preference(self.scheme_pref);
                self.emit_pending = true;
                self.force_krfr = true;
            }
            PanelEditorCmd::Restart => {
                let _ = self.reload_from_active_source(bridge);
                self.emit_pending = true;
                self.force_krfr = true;
            }
            PanelEditorCmd::InspectClick { x, y } => {
                if let Some(detail) = self.studio.pick_artboard(x, y) {
                    if detail.source_line > 0 {
                        bridge.broadcast_jump_to_source(
                            &self.watched_krui.to_string_lossy(),
                            detail.source_line as usize,
                            detail.source_column.max(1) as usize,
                            &detail.tag,
                            detail.element_id.as_deref(),
                        );
                    }
                }
                self.emit_pending = true;
                self.force_krfr = true;
            }
            PanelEditorCmd::BufferUpdate { path, content } => {
                set_normalized_virtual(&mut self.virtual_buffers, Path::new(&path), content);
                let _ = self.reload_from_active_source(bridge);
                self.emit_pending = true;
                self.force_krfr = true;
            }
            PanelEditorCmd::BufferSaved { path } => {
                remove_normalized_virtual(&mut self.virtual_buffers, Path::new(&path));
                self.refresh_fingerprints();
                let _ = self.reload_from_active_source(bridge);
                self.refresh_fingerprints();
                self.emit_pending = true;
                self.force_krfr = true;
            }
            PanelEditorCmd::StudioJson { json } => {
                match parse_studio_cmd_json(&json)
                    .and_then(|c| self.studio.apply_studio_command(c, Some(&self.virtual_buffers)))
                {
                    Ok(_) => {
                        self.emit_pending = true;
                        self.force_krfr = true;
                    }
                    Err(msg) => {
                        let ce = krui_compiler::CompileError::new(1, 1, msg);
                        bridge.broadcast_compile_result(&self.watched_krui, &Err(ce));
                    }
                }
            }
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
                let _ = self
                    .studio
                    .tree_mut()
                    .dispatch_routed_key(&map_panel_key(&key), mods, repeat);
            }
            PanelEditorCmd::ImePreedit {
                cursor_start,
                cursor_end,
                text,
            } => {
                let _ = self.studio.tree_mut().dispatch_ime_event(krui_core::ImeEvent::Enabled);
                let _ = self.studio.tree_mut().dispatch_ime_event(
                    krui_core::ImeEvent::Preedit {
                        text,
                        cursor_offset: Some((cursor_start, cursor_end)),
                    },
                );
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
        let tracked = collect_studio_tracked_paths(&self.watched_krui, &self.studio);
        let cur = collect_path_fingerprints(&tracked);
        if cur == self.fingerprints {
            return false;
        }
        self.fingerprints = cur;
        let _ = self.reload_from_active_source(bridge);
        self.refresh_fingerprints();
        self.emit_pending = true;
        self.force_krfr = true;
        true
    }

    fn refresh_fingerprints(&mut self) {
        let tracked = collect_studio_tracked_paths(&self.watched_krui, &self.studio);
        self.fingerprints = collect_path_fingerprints(&tracked);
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
        let krfr = self.renderer.framebuffer_rgba().map_or_else(Vec::new, |fb| {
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
        let state = PanelFrameState {
            seq: self.frame_seq,
            width: phys_w,
            height: phys_h,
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
            caret_rect: tree.focused_ime_cursor_area().map(|r| (r.x, r.y, r.width, r.height)),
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
        "Enter" => KeyInfo::Enter,
        " " | "Spacebar" => KeyInfo::Space,
        other => KeyInfo::Other(other.to_string()),
    }
}
