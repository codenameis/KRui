//! Standalone `.htmlx` panel studio host driving `StudioSession`, `AdaptiveRenderer`, and TCP streaming.

use crate::args::ServeArgs;
use crate::panel_bridge::PanelBridgeServer;
use crate::panel_codec::PanelEditorCmd;
use crate::panel_studio_json::parse_studio_cmd_json;
use krui_preview::{
    ArtboardPreset, DeviceFramePreset, PanelFrameState, PreviewDiagnostic, PreviewOverlayKind,
    ReloadOutcome, StudioCommand, StudioSession, VirtualBufferMap, encode_rle_rgba_frame,
    normalize_path_key,
};
use krui_renderer::AdaptiveRenderer;
use krui_scene::{ActiveBackendKind, GpuResourceLimits};
use krui_style::ColorSchemePreference;
use std::collections::HashMap;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const VIRTUAL_DEBOUNCE: Duration = Duration::from_millis(16);
const DISK_POLL_INTERVAL: Duration = Duration::from_millis(250);
const LOOP_IDLE_WAIT: Duration = Duration::from_millis(8);
const MAX_VIRTUAL_BUFFERS: usize = 256;
const MAX_VIRTUAL_BUFFER_BYTES: usize = 16 * 1024 * 1024;

struct ReloadWatchState {
    vbufs: VirtualBufferMap,
    disk_meta: HashMap<PathBuf, (Option<SystemTime>, u64)>,
    last_disk_poll: Instant,
    pending_reload_since: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EmitPending {
    None,
    SyncOnly,
    SyncAndKrfr,
}

impl EmitPending {
    fn request_sync(&mut self) {
        if *self == Self::None {
            *self = Self::SyncOnly;
        }
    }

    fn request_krfr(&mut self) {
        *self = Self::SyncAndKrfr;
    }
}

struct FrameEmitState {
    frame_seq: u32,
    last_pixel_hash: Option<u64>,
    last_frame_us: u128,
    last_accepted_total: u64,
    shutdown: bool,
    pending: EmitPending,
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
        let mut session = StudioSession::start_or_diagnostic(
            &args.watch_path,
            ArtboardPreset::Desktop1280x800,
            args.theme,
            &vbufs,
        );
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
        let disk_meta = snapshot_session_disk_meta(&session);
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
                last_pixel_hash: None,
                last_frame_us: 0,
                last_accepted_total: 0,
                shutdown: false,
                pending: EmitPending::SyncAndKrfr,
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
            self.emit.pending.request_sync();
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
            let current = snapshot_session_disk_meta(&self.session);
            if current != self.watch.disk_meta {
                let rs_changed = any_changed_path_has_ext(&self.watch.disk_meta, &current, "rs");
                self.watch.disk_meta = current;
                let outcome = if rs_changed {
                    self.session.restart(&self.watch.vbufs)
                } else {
                    self.session.reload(&self.watch.vbufs)
                };
                self.handle_reload_outcome(outcome, bridge);
            }
        }

        let accepted_total = bridge.accepted_total();
        if accepted_total > self.emit.last_accepted_total {
            self.emit.pending.request_krfr();
            if let Some(diag) = self.session.active_diagnostic() {
                bridge.broadcast_compile_error(diag);
            }
        }
        self.emit.last_accepted_total = accepted_total;

        if bridge.client_count() > 0
            && (self.emit.pending != EmitPending::None || self.session.is_dirty())
        {
            self.emit_frame_and_sync(bridge);
        }
    }

    fn handle_cmd(&mut self, cmd: PanelEditorCmd, bridge: &mut PanelBridgeServer) {
        match cmd {
            PanelEditorCmd::Refresh => self.emit.pending.request_krfr(),
            PanelEditorCmd::Resize { width, height } => {
                if self
                    .session
                    .resize_logical(u32::from(width), u32::from(height))
                {
                    self.emit.pending.request_sync();
                }
            }
            PanelEditorCmd::PointerDown {
                x,
                y,
                button: _,
                mods,
                time_ms,
            } => {
                self.session.handle_pointer_down(x, y, mods, time_ms);
                self.emit.pending.request_sync();
            }
            PanelEditorCmd::PointerMove { x, y } => self.session.handle_pointer_move(x, y),
            PanelEditorCmd::PointerUp { x, y } => {
                self.session.handle_pointer_up(x, y);
                self.emit.pending.request_sync();
            }
            PanelEditorCmd::PointerLeave => self.session.handle_pointer_leave(),
            PanelEditorCmd::Wheel { x, y, delta_y } => {
                self.session.handle_wheel(x, y, delta_y);
                self.emit.pending.request_sync();
            }
            PanelEditorCmd::KeyDown { key, mods } => {
                self.session
                    .handle_key_down(&key, mods & 0x07, (mods & 0x08) != 0);
                self.emit.pending.request_sync();
            }
            PanelEditorCmd::ImePreedit {
                text,
                cursor_start,
                cursor_end,
            } => {
                self.session
                    .handle_ime_preedit(&text, cursor_start, cursor_end);
                self.emit.pending.request_sync();
            }
            PanelEditorCmd::ImeCommit { text } => {
                self.session.handle_ime_commit(&text);
                self.emit.pending.request_sync();
            }
            PanelEditorCmd::SetColorScheme(slug) => {
                self.session.set_color_scheme(parse_color_scheme(&slug));
                self.emit.pending.request_sync();
            }
            PanelEditorCmd::SetDeviceFrame(slug) => {
                self.session
                    .set_device_frame(DeviceFramePreset::parse(&slug));
                self.emit.pending.request_sync();
            }
            PanelEditorCmd::SetOverlay { slug, enabled } => {
                if let Some(kind) = PreviewOverlayKind::parse(&slug) {
                    self.session.set_overlay(kind, enabled);
                    self.emit.pending.request_sync();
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
                self.emit.pending.request_sync();
            }
            PanelEditorCmd::BufferUpdate { file_path, content } => {
                self.store_virtual_buffer(&file_path, content, bridge);
            }
            PanelEditorCmd::BufferSaved { file_path } => {
                self.handle_buffer_saved(&file_path, bridge);
            }
            PanelEditorCmd::StudioJson(raw) => {
                if let Some(sc) = parse_studio_cmd_json(&raw)
                    && self.session.apply_command(sc, &self.watch.vbufs)
                {
                    self.emit.pending.request_sync();
                }
            }
            PanelEditorCmd::SwitchTarget(target) => {
                let path = PathBuf::from(target);
                let outcome = self.session.switch_target(&path, &self.watch.vbufs);
                self.watch.disk_meta = snapshot_session_disk_meta(&self.session);
                self.handle_reload_outcome(outcome, bridge);
            }
            PanelEditorCmd::Shutdown => self.emit.shutdown = true,
        }
    }

    fn handle_buffer_saved(&mut self, file_path: &str, bridge: &mut PanelBridgeServer) {
        let p = PathBuf::from(file_path);
        let saved_key = normalize_path_key(&p);
        self.watch.vbufs.remove(&saved_key);
        let is_rs = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("rs"));
        let outcome = if is_rs {
            if self.is_relevant_rs_path(&saved_key) {
                self.session.restart(&self.watch.vbufs)
            } else {
                ReloadOutcome::Unchanged
            }
        } else {
            self.session.reload(&self.watch.vbufs)
        };
        self.watch.disk_meta = snapshot_session_disk_meta(&self.session);
        self.handle_reload_outcome(outcome, bridge);
    }

    fn is_relevant_rs_path(&self, saved_key: &str) -> bool {
        let sibling_rs = self.session.target_path().with_extension("rs");
        if normalize_path_key(&sibling_rs) == saved_key {
            return true;
        }
        self.session
            .tracked_files()
            .iter()
            .any(|p| normalize_path_key(p) == saved_key)
    }

    fn store_virtual_buffer(
        &mut self,
        file_path: &str,
        content: String,
        bridge: &mut PanelBridgeServer,
    ) {
        let key = normalize_path_key(&PathBuf::from(file_path));
        let total_bytes: usize = self
            .watch
            .vbufs
            .iter()
            .filter(|(k, _)| *k != &key)
            .map(|(_, v)| v.len())
            .sum();
        let within_count =
            self.watch.vbufs.contains_key(&key) || self.watch.vbufs.len() < MAX_VIRTUAL_BUFFERS;
        if !within_count {
            bridge.broadcast_compile_error(&PreviewDiagnostic {
                file: file_path.to_string(),
                line: 1,
                column: 1,
                message: format!("virtual buffer limit exceeded (max {MAX_VIRTUAL_BUFFERS} files)"),
            });
            return;
        }
        if total_bytes.saturating_add(content.len()) > MAX_VIRTUAL_BUFFER_BYTES {
            bridge.broadcast_compile_error(&PreviewDiagnostic {
                file: file_path.to_string(),
                line: 1,
                column: 1,
                message: format!(
                    "virtual buffer byte limit exceeded (max {MAX_VIRTUAL_BUFFER_BYTES} bytes)"
                ),
            });
            return;
        }
        self.watch.vbufs.insert(key, content);
        self.watch.pending_reload_since = Some(Instant::now());
    }

    fn handle_reload_outcome(&mut self, outcome: ReloadOutcome, bridge: &mut PanelBridgeServer) {
        match outcome {
            ReloadOutcome::Unchanged => {}
            ReloadOutcome::CssPatched | ReloadOutcome::Remounted => {
                self.watch.disk_meta = snapshot_session_disk_meta(&self.session);
                let file = self.session.target_path().to_string_lossy().to_string();
                let bytes = fs::metadata(self.session.target_path())
                    .map(|m| m.len() as usize)
                    .unwrap_or(0);
                bridge.broadcast_compile_ok(&file, bytes);
                self.emit.pending.request_sync();
            }
            ReloadOutcome::Failed(diag) => {
                self.watch.disk_meta = snapshot_session_disk_meta(&self.session);
                bridge.broadcast_compile_error(&diag);
                self.emit.pending.request_sync();
            }
        }
    }

    fn emit_frame_and_sync(&mut self, bridge: &mut PanelBridgeServer) {
        let t0 = Instant::now();
        let scene = self.session.build_paint_scene(self.emit.last_frame_us);
        let _stats = self.renderer.render_scene(&scene);
        self.emit.last_frame_us = t0.elapsed().as_micros();
        self.emit.frame_seq = self.emit.frame_seq.saturating_add(1);
        let force_krfr_now = self.emit.pending == EmitPending::SyncAndKrfr;
        self.emit.pending = EmitPending::None;

        let (pw, ph) = self
            .renderer
            .framebuffer_dimensions()
            .unwrap_or_else(|| self.session.physical_size());
        let w_u16 = u16::try_from(pw.min(u16::MAX as u32)).unwrap_or(u16::MAX);
        let h_u16 = u16::try_from(ph.min(u16::MAX as u32)).unwrap_or(u16::MAX);

        let ime = self.session.ime_state();
        let backend_name = match self.renderer.backend_kind() {
            ActiveBackendKind::Wgpu => "Wgpu",
            ActiveBackendKind::TinySkiaCpuFallback => "TinySkia",
        };
        let (lw, lh) = self.session.logical_size();
        let lw_u16 = u16::try_from(lw.min(u16::MAX as u32)).unwrap_or(u16::MAX);
        let lh_u16 = u16::try_from(lh.min(u16::MAX as u32)).unwrap_or(u16::MAX);
        let state_msg = PanelFrameState {
            seq: self.emit.frame_seq,
            width: lw_u16,
            height: lh_u16,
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
        // [Protocol Order]: Send metadata before pixel frame so webview commits both atomically.
        bridge.broadcast_studio_sync(&self.session.snapshot());
        bridge.broadcast_state_sync(&state_msg);

        if let Some(rgba) = self.renderer.framebuffer_rgba() {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            w_u16.hash(&mut h);
            h_u16.hash(&mut h);
            rgba.hash(&mut h);
            let px_hash = h.finish();
            if force_krfr_now || self.emit.last_pixel_hash != Some(px_hash) {
                self.emit.last_pixel_hash = Some(px_hash);
                let krfr = encode_rle_rgba_frame(self.emit.frame_seq, w_u16, h_u16, rgba);
                bridge.broadcast_krfr(&krfr);
            }
        }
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

fn any_changed_path_has_ext(
    prev: &HashMap<PathBuf, (Option<SystemTime>, u64)>,
    next: &HashMap<PathBuf, (Option<SystemTime>, u64)>,
    ext: &str,
) -> bool {
    let has_ext = |p: &Path| {
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
    };
    prev.iter()
        .any(|(p, meta)| has_ext(p) && next.get(p) != Some(meta))
        || next
            .iter()
            .any(|(p, meta)| has_ext(p) && prev.get(p) != Some(meta))
}

fn parse_color_scheme(slug: &str) -> ColorSchemePreference {
    match slug.trim().to_ascii_lowercase().as_str() {
        "light" => ColorSchemePreference::Light,
        "dark" => ColorSchemePreference::Dark,
        _ => ColorSchemePreference::System,
    }
}

fn snapshot_session_disk_meta(
    session: &StudioSession,
) -> HashMap<PathBuf, (Option<SystemTime>, u64)> {
    let diag_file = session
        .active_diagnostic()
        .map(|d| Path::new(&d.file))
        .filter(|p| !p.as_os_str().is_empty());
    snapshot_disk_meta(session.target_path(), session.tracked_files(), diag_file)
}

fn snapshot_disk_meta(
    target_path: &Path,
    paths: &[PathBuf],
    diagnostic_file: Option<&Path>,
) -> HashMap<PathBuf, (Option<SystemTime>, u64)> {
    let mut map = HashMap::with_capacity(paths.len().saturating_mul(2).saturating_add(4));
    record_disk_stat(&mut map, target_path);
    record_disk_stat(&mut map, &target_path.with_extension("css"));
    record_disk_stat(&mut map, &target_path.with_extension("rs"));
    if let Some(diag_path) = diagnostic_file {
        record_disk_stat(&mut map, diag_path);
    }
    if target_path
        .file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|s| !s.eq_ignore_ascii_case("main_page"))
        && let Some(dir) = target_path.parent()
    {
        record_disk_stat(&mut map, &dir.join("main_page.css"));
    }
    for path in paths {
        record_disk_stat(&mut map, path);
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("htmlx"))
        {
            record_disk_stat(&mut map, &path.with_extension("css"));
        }
    }
    map
}

fn record_disk_stat(map: &mut HashMap<PathBuf, (Option<SystemTime>, u64)>, path: &Path) {
    if map.contains_key(path) {
        return;
    }
    let meta = fs::metadata(path).ok();
    let mtime = meta.as_ref().and_then(|m| m.modified().ok());
    let len = meta.map_or(0, |m| m.len());
    map.insert(path.to_path_buf(), (mtime, len));
}

#[cfg(test)]
mod tests {
    use super::snapshot_disk_meta;
    use std::fs;

    #[test]
    fn snapshot_disk_meta_tracks_untracked_and_uppercase_sibling_css() -> Result<(), String> {
        let tmp = std::env::temp_dir().join(format!("krui_panel_disk_meta_{}", std::process::id()));
        drop(fs::remove_dir_all(&tmp));
        fs::create_dir_all(&tmp).map_err(|e| format!("mkdir failed: {e}"))?;
        let htmlx = tmp.join("UpperCard.HTMLX");
        let css = tmp.join("UpperCard.css");
        let diag_css = tmp.join("diag_err.css");
        fs::write(&htmlx, "<div>Card</div>").map_err(|e| format!("write htmlx: {e}"))?;

        let tracked = vec![htmlx.clone()];
        let initial = snapshot_disk_meta(&htmlx, &tracked, None);

        fs::write(&css, ".a{}").map_err(|e| format!("create css: {e}"))?;
        let created = snapshot_disk_meta(&htmlx, &tracked, None);
        assert_ne!(
            initial, created,
            "creating sibling css must change snapshot"
        );

        fs::write(&css, ".a { width: 120px; }").map_err(|e| format!("modify css: {e}"))?;
        let modified = snapshot_disk_meta(&htmlx, &tracked, None);
        assert_ne!(
            created, modified,
            "modifying sibling css must change snapshot"
        );

        fs::remove_file(&css).map_err(|e| format!("delete css: {e}"))?;
        let deleted = snapshot_disk_meta(&htmlx, &tracked, None);
        assert_ne!(
            modified, deleted,
            "deleting sibling css must change snapshot"
        );

        fs::write(&css, ".a { width: 90px; }").map_err(|e| format!("recreate css: {e}"))?;
        let recreated = snapshot_disk_meta(&htmlx, &tracked, None);
        assert_ne!(
            deleted, recreated,
            "recreating sibling css must change snapshot"
        );

        fs::write(&diag_css, [0xff_u8, 0xfe]).map_err(|e| format!("write diag css: {e}"))?;
        let diag_before = snapshot_disk_meta(&htmlx, &tracked, Some(&diag_css));
        fs::write(&diag_css, ".ok { width: 10px; }").map_err(|e| format!("fix diag css: {e}"))?;
        let diag_after = snapshot_disk_meta(&htmlx, &tracked, Some(&diag_css));
        assert_ne!(
            diag_before, diag_after,
            "fixing untracked diagnostic file on disk must change snapshot"
        );

        drop(fs::remove_dir_all(&tmp));
        Ok(())
    }
}
