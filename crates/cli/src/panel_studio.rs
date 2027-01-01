//! Standalone `.htmlx` panel studio host driving `StudioSession`, `AdaptiveRenderer`, and TCP streaming.

use crate::args::ServeArgs;
use crate::panel_bridge::PanelBridgeServer;
use crate::panel_codec::PanelEditorCmd;
use crate::panel_studio_json::parse_studio_cmd_json;
use krui_preview::{
    ArtboardPreset, DeviceFramePreset, PanelFrameState, PreviewOverlayKind, ReloadOutcome,
    StudioCommand, StudioSession, VirtualBufferMap, encode_rle_rgba_frame, normalize_path_key,
};
use krui_renderer::AdaptiveRenderer;
use krui_scene::{ActiveBackendKind, GpuResourceLimits};
use krui_style::ColorSchemePreference;
use std::collections::HashMap;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

const VIRTUAL_DEBOUNCE: Duration = Duration::from_millis(16);
const DISK_POLL_INTERVAL: Duration = Duration::from_millis(250);
const LOOP_IDLE_WAIT: Duration = Duration::from_millis(8);

struct ReloadWatchState {
    vbufs: VirtualBufferMap,
    disk_meta: HashMap<PathBuf, (Option<SystemTime>, u64)>,
    last_disk_poll: Instant,
    pending_reload_since: Option<Instant>,
}

struct FrameEmitState {
    frame_seq: u32,
    last_pixel_hash: u64,
    last_frame_us: u128,
    shutdown: bool,
    force_emit: bool,
}

/// Owns the live preview `StudioSession`, `AdaptiveRenderer`, virtual buffers, and disk mtimes.
pub struct StandalonePanelStudioHost {
    session: StudioSession,
    renderer: AdaptiveRenderer,
    watch: ReloadWatchState,
    emit: FrameEmitState,
}

impl StandalonePanelStudioHost {
    pub fn start(args: &ServeArgs) -> Result<Self, String> {
        let vbufs = VirtualBufferMap::new();
        let mut session = StudioSession::start(
            &args.watch_path,
            ArtboardPreset::Desktop1280x800,
            args.theme,
            &vbufs,
        )
        .map_err(|d| format!("{}:{}:{} — {}", d.file, d.line, d.column, d.message))?;
        session.set_device_frame(args.device_frame);
        if !args.extra_stylesheets.is_empty() {
            session.set_extra_stylesheets(args.extra_stylesheets.clone(), &vbufs);
        }
        let (pw, ph) = session.physical_size();
        let renderer = AdaptiveRenderer::try_new(
            pw.max(1),
            ph.max(1),
            args.backend,
            GpuResourceLimits::default(),
        )?;
        let disk_meta = snapshot_disk_meta(session.tracked_files());
        Ok(Self {
            session,
            renderer,
            watch: ReloadWatchState {
                vbufs,
                disk_meta,
                last_disk_poll: Instant::now(),
                pending_reload_since: None,
            },
            emit: FrameEmitState {
                frame_seq: 0,
                last_pixel_hash: 0,
                last_frame_us: 0,
                shutdown: false,
                force_emit: true,
            },
        })
    }

    #[must_use]
    pub const fn should_shutdown(&self) -> bool {
        self.emit.shutdown
    }

    /// Runs one non-blocking tick: processes IDE commands, debounced reloads, disk polling, and rendering.
    pub fn tick(&mut self, bridge: &mut PanelBridgeServer) {
        let cmds = bridge.poll_commands();
        for cmd in cmds {
            self.handle_cmd(cmd, bridge);
        }

        if self.session.flush_pending_binds(&self.watch.vbufs) {
            self.emit.force_emit = true;
        }

        if let Some(since) = self.watch.pending_reload_since
            && since.elapsed() >= VIRTUAL_DEBOUNCE
        {
            self.watch.pending_reload_since = None;
            let outcome = self.session.reload(&self.watch.vbufs);
            self.handle_reload_outcome(outcome, bridge);
        }

        if self.watch.last_disk_poll.elapsed() >= DISK_POLL_INTERVAL {
            self.watch.last_disk_poll = Instant::now();
            let current = snapshot_disk_meta(self.session.tracked_files());
            if current != self.watch.disk_meta {
                self.watch.disk_meta = current;
                let outcome = self.session.reload(&self.watch.vbufs);
                self.handle_reload_outcome(outcome, bridge);
            }
        }

        if bridge.has_clients() && (self.emit.force_emit || self.session.is_dirty()) {
            self.emit_frame_and_sync(bridge);
        }
    }

    fn handle_cmd(&mut self, cmd: PanelEditorCmd, bridge: &mut PanelBridgeServer) {
        match cmd {
            PanelEditorCmd::Refresh => self.emit.force_emit = true,
            PanelEditorCmd::Resize { width, height } => {
                self.session
                    .resize_logical(u32::from(width), u32::from(height));
                self.emit.force_emit = true;
            }
            PanelEditorCmd::PointerDown {
                x,
                y,
                button: _,
                mods,
                time_ms,
            } => {
                self.session.handle_pointer_down(x, y, mods, time_ms);
                self.emit.force_emit = true;
            }
            PanelEditorCmd::PointerMove { x, y } => self.session.handle_pointer_move(x, y),
            PanelEditorCmd::PointerUp { x, y } => {
                self.session.handle_pointer_up(x, y);
                self.emit.force_emit = true;
            }
            PanelEditorCmd::PointerLeave => self.session.handle_pointer_leave(),
            PanelEditorCmd::Wheel { x, y, delta_y } => {
                self.session.handle_wheel(x, y, delta_y);
                self.emit.force_emit = true;
            }
            PanelEditorCmd::KeyDown { key, mods } => {
                self.session
                    .handle_key_down(&key, mods & 0x07, (mods & 0x08) != 0);
                self.emit.force_emit = true;
            }
            PanelEditorCmd::ImePreedit {
                text,
                cursor_start,
                cursor_end,
            } => {
                self.session
                    .handle_ime_preedit(&text, cursor_start, cursor_end);
                self.emit.force_emit = true;
            }
            PanelEditorCmd::ImeCommit { text } => {
                self.session.handle_ime_commit(&text);
                self.emit.force_emit = true;
            }
            PanelEditorCmd::SetColorScheme(slug) => {
                self.session.set_color_scheme(parse_color_scheme(&slug));
                self.emit.force_emit = true;
            }
            PanelEditorCmd::SetDeviceFrame(slug) => {
                self.session
                    .set_device_frame(DeviceFramePreset::parse(&slug));
                self.emit.force_emit = true;
            }
            PanelEditorCmd::SetOverlay { slug, enabled } => {
                if let Some(kind) = PreviewOverlayKind::parse(&slug) {
                    self.session.set_overlay(kind, enabled);
                    self.emit.force_emit = true;
                }
            }
            PanelEditorCmd::Restart => {
                let outcome = self.session.restart(&self.watch.vbufs);
                self.handle_reload_outcome(outcome, bridge);
            }
            PanelEditorCmd::InspectClick { x, y } => {
                let _ = self
                    .session
                    .apply_command(StudioCommand::PickAt { x, y }, &self.watch.vbufs);
                let snap = self.session.snapshot();
                if let Some(sel) = &snap.selected
                    && sel.line > 0
                {
                    bridge.broadcast_jump_to_source(
                        &sel.source_file,
                        sel.line,
                        sel.column,
                        sel.end_line,
                        sel.end_column,
                    );
                }
                self.emit.force_emit = true;
            }
            PanelEditorCmd::BufferUpdate { file_path, content } => {
                let key = normalize_path_key(&PathBuf::from(&file_path));
                self.watch.vbufs.insert(key, content);
                self.watch.pending_reload_since = Some(Instant::now());
            }
            PanelEditorCmd::BufferSaved { file_path } => {
                let p = PathBuf::from(&file_path);
                self.watch.vbufs.remove(&normalize_path_key(&p));
                let outcome = if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                    self.session.restart(&self.watch.vbufs)
                } else {
                    self.session.reload(&self.watch.vbufs)
                };
                self.watch.disk_meta = snapshot_disk_meta(self.session.tracked_files());
                self.handle_reload_outcome(outcome, bridge);
            }
            PanelEditorCmd::StudioJson(raw) => {
                if let Some(sc) = parse_studio_cmd_json(&raw)
                    && self.session.apply_command(sc, &self.watch.vbufs)
                {
                    self.emit.force_emit = true;
                }
            }
            PanelEditorCmd::SwitchTarget(target) => {
                let path = PathBuf::from(target);
                let outcome = self.session.switch_target(&path, &self.watch.vbufs);
                self.watch.disk_meta = snapshot_disk_meta(self.session.tracked_files());
                self.handle_reload_outcome(outcome, bridge);
            }
            PanelEditorCmd::Shutdown => self.emit.shutdown = true,
        }
    }

    fn handle_reload_outcome(&mut self, outcome: ReloadOutcome, bridge: &mut PanelBridgeServer) {
        match outcome {
            ReloadOutcome::Unchanged => {}
            ReloadOutcome::CssPatched | ReloadOutcome::Remounted => {
                self.watch.disk_meta = snapshot_disk_meta(self.session.tracked_files());
                let file = self.session.target_path().to_string_lossy().to_string();
                let bytes = fs::metadata(self.session.target_path())
                    .map(|m| m.len() as usize)
                    .unwrap_or(0);
                bridge.broadcast_compile_ok(&file, bytes);
                self.emit.force_emit = true;
            }
            ReloadOutcome::Failed(diag) => {
                bridge.broadcast_compile_error(&diag);
                self.emit.force_emit = true;
            }
        }
    }

    fn emit_frame_and_sync(&mut self, bridge: &mut PanelBridgeServer) {
        let t0 = Instant::now();
        let scene = self.session.build_paint_scene(self.emit.last_frame_us);
        let _stats = self.renderer.render_scene(&scene);
        self.emit.last_frame_us = t0.elapsed().as_micros();
        self.emit.frame_seq = self.emit.frame_seq.saturating_add(1);
        let force_was_set = self.emit.force_emit;
        self.emit.force_emit = false;

        let (pw, ph) = self
            .renderer
            .framebuffer_dimensions()
            .unwrap_or_else(|| self.session.physical_size());
        let w_u16 = u16::try_from(pw.min(u16::MAX as u32)).unwrap_or(u16::MAX);
        let h_u16 = u16::try_from(ph.min(u16::MAX as u32)).unwrap_or(u16::MAX);

        if let Some(rgba) = self.renderer.framebuffer_rgba() {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            w_u16.hash(&mut h);
            h_u16.hash(&mut h);
            rgba.hash(&mut h);
            let px_hash = h.finish();
            if force_was_set || px_hash != self.emit.last_pixel_hash {
                self.emit.last_pixel_hash = px_hash;
                let krfr = encode_rle_rgba_frame(self.emit.frame_seq, w_u16, h_u16, rgba);
                bridge.broadcast_krfr(&krfr);
            }
        }

        let ime = self.session.ime_state();
        let backend_name = match self.renderer.backend_kind() {
            ActiveBackendKind::Wgpu => "Wgpu",
            ActiveBackendKind::TinySkiaCpuFallback => "TinySkia",
        };
        let state_msg = PanelFrameState {
            seq: self.emit.frame_seq,
            width: w_u16,
            height: h_u16,
            backend_name: backend_name.to_string(),
            theme_code: match self.session.scheme_pref() {
                ColorSchemePreference::System => "system",
                ColorSchemePreference::Light => "light",
                ColorSchemePreference::Dark => "dark",
            }
            .to_string(),
            device_frame_code: self.session.device_frame().map(|f| f.slug().to_string()),
            overlays: self.session.overlays(),
            node_count: self.session.node_count(),
            relayout_passes: self.session.relayout_passes(),
            reload_count: self.session.reload_count(),
            frame_us: self.emit.last_frame_us,
            cursor_kind: self.session.cursor_kind().to_string(),
            ime_focused: ime.enabled,
            is_password: ime.is_password,
            caret_rect: ime.caret_rect.map(|r| (r.x, r.y, r.width, r.height)),
        };
        bridge.broadcast_state_sync(&state_msg);
        bridge.broadcast_studio_sync(&self.session.snapshot());
    }
}

/// Starts the loopback TCP bridge and runs until a `SHUTDOWN` command is received.
pub fn run_panel_studio_loop(args: &ServeArgs) -> Result<(), String> {
    let mut bridge = PanelBridgeServer::bind(args.port)
        .map_err(|err| format!("failed to bind panel TCP port {}: {err}", args.port))?;
    let mut host = StandalonePanelStudioHost::start(args)?;
    let addr = bridge.local_addr();
    println!("[krui serve] PANEL_ADDR={addr}");
    use std::io::Write as _;
    drop(std::io::stdout().flush());

    let (_idle_tx, idle_rx) = std::sync::mpsc::sync_channel::<()>(1);
    while !host.should_shutdown() {
        host.tick(&mut bridge);
        if matches!(
            idle_rx.recv_timeout(LOOP_IDLE_WAIT),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ) {
            break;
        }
    }
    Ok(())
}

fn parse_color_scheme(slug: &str) -> ColorSchemePreference {
    match slug.trim().to_ascii_lowercase().as_str() {
        "light" => ColorSchemePreference::Light,
        "dark" => ColorSchemePreference::Dark,
        _ => ColorSchemePreference::System,
    }
}

fn snapshot_disk_meta(paths: &[PathBuf]) -> HashMap<PathBuf, (Option<SystemTime>, u64)> {
    let mut map = HashMap::with_capacity(paths.len());
    for path in paths {
        let meta = fs::metadata(path).ok();
        let mtime = meta.as_ref().and_then(|m| m.modified().ok());
        let len = meta.map_or(0, |m| m.len());
        map.insert(path.clone(), (mtime, len));
    }
    map
}
