//! Bidirectional TCP bridge between `krui serve --panel` and embedded IDE side panels.

use crate::panel_codec::{
    encode_json_packet, encode_krfr_packet, format_building_json, format_compile_error_json,
    format_compile_ok_json, format_jump_to_source_json, format_state_sync_json, PanelEditorCmd,
    PanelSocketConn,
};
use crate::panel_json::format_jump_to_source_range_json;
use crate::panel_studio::StandalonePanelStudioHost;
use crate::panel_studio_json::{format_studio_sync_json, parse_studio_cmd_json};
use crate::{
    build_preview_app_target_with_cancel, spawn_staged_after_build, try_setup_adb_reverse,
    ChildKillGuard, ServeOptions, ServeSession,
};
use krui_compiler::CompileError;
use krui_preview::{
    ArtboardPreset, DeviceFramePreset, InspectedNodeWire, PanelFrameState, PanelInputEvent,
    PreviewCommand, PreviewOverlayKind, PreviewResponse, StudioSnapshot,
};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_PANEL_CLIENTS: usize = 16;

const VIRTUAL_COMPILE_COOLDOWN: Duration = Duration::from_millis(16);
const ACTIVE_PANEL_LOOP_SLEEP: Duration = Duration::from_millis(3);
const IDLE_PANEL_LOOP_SLEEP: Duration = Duration::from_millis(12);
const PANEL_LOOP_SLEEP: Duration = Duration::from_millis(12);
const BUILD_POLL_SLEEP: Duration = Duration::from_millis(30);
const RUST_POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Non-blocking TCP bridge server accepting IDE side-panel hosts (`extension.js`) and
/// multiplexing `"KRFR"` binary framebuffers, `stateSync`/`studioSync` JSON, input events,
/// and unsaved editor buffer updates onto a live [`ServeSession`] or standalone studio host.
pub struct PanelBridgeServer {
    listener: TcpListener,
    local_addr: SocketAddr,
    clients: Vec<PanelSocketConn>,
    had_client: bool,
    shutdown_requested: bool,
    active_frame: Option<DeviceFramePreset>,
    pending_inspect_click: Option<(f32, f32)>,
    dirty_virtual_since: Option<Instant>,
    last_virtual_compile: Option<Instant>,
    last_status_packet: Option<Vec<u8>>,
    last_compile_packet: Option<Vec<u8>>,
    last_studio_packet: Option<Vec<u8>>,
    last_krfr_packet: Option<Vec<u8>>,
}

impl PanelBridgeServer {
    /// Binds a non-blocking TCP bridge listener on `addr` (e.g. `"127.0.0.1:0"`).
    pub fn bind(addr: &str) -> std::io::Result<Self> {
        let listener = TcpListener::bind(addr)?;
        listener.set_nonblocking(true)?;
        let local_addr = listener.local_addr()?;
        Ok(Self {
            listener,
            local_addr,
            clients: Vec::new(),
            had_client: false,
            shutdown_requested: false,
            active_frame: None,
            pending_inspect_click: None,
            dirty_virtual_since: None,
            last_virtual_compile: None,
            last_status_packet: None,
            last_compile_packet: None,
            last_studio_packet: None,
            last_krfr_packet: None,
        })
    }

    /// Returns the bound local socket address (`127.0.0.1:<port>`).
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Returns the number of currently connected IDE panel clients.
    pub fn client_count(&self) -> usize {
        self.clients.len()
    }

    /// Returns `true` when `Shutdown` was received or the IDE client closed the socket.
    pub fn should_exit(&self) -> bool {
        self.shutdown_requested || (self.had_client && self.clients.is_empty())
    }

    /// Sets the tracked device frame preset used when mapping inspect-click coordinates.
    pub fn set_active_frame(&mut self, frame: Option<DeviceFramePreset>) {
        self.active_frame = frame;
    }

    /// Accepts waiting TCP clients and flushes pending socket outbound buffers.
    pub fn accept_and_flush(&mut self) {
        self.accept_clients();
        self.flush_client_writes();
    }

    /// Drains any decoded [`PanelEditorCmd`] items queued from connected panel clients.
    pub fn poll_client_cmds(&mut self) -> Vec<PanelEditorCmd> {
        self.poll_client_commands()
    }

    /// Flushes all pending outbound bytes onto connected panel sockets immediately.
    pub fn flush_all_clients(&mut self) {
        self.flush_client_writes();
    }

    /// Broadcasts `stateSync` + optional `"KRFR"` binary frame directly onto panel clients.
    pub fn broadcast_panel_frame(&mut self, state: PanelFrameState) {
        self.emit_panel_frame(state);
    }

    /// Broadcasts and caches a `studioSync` JSON packet to all connected panel clients.
    pub fn broadcast_studio_sync(&mut self, snapshot: &StudioSnapshot) {
        self.emit_studio_sync(snapshot);
    }

    /// Broadcasts a `jumpToSource` JSON event to connected panel clients.
    pub fn broadcast_jump_to_source(
        &mut self,
        file: &str,
        line: usize,
        column: usize,
        tag: &str,
        id: Option<&str>,
    ) {
        let json = format_jump_to_source_json(file, line, column, tag, id);
        self.broadcast_raw(&encode_json_packet(&json));
    }

    /// Broadcasts a `jumpToSource` JSON event including closing span metadata.
    #[expect(
        clippy::too_many_arguments,
        reason = "Flat range coordinates avoid adding a one-off wire struct"
    )]
    pub fn broadcast_jump_to_source_range(
        &mut self,
        file: &str,
        line: usize,
        column: usize,
        end_line: usize,
        end_column: usize,
        tag: &str,
        id: Option<&str>,
    ) {
        let json =
            format_jump_to_source_range_json(file, line, column, end_line, end_column, tag, id);
        self.broadcast_raw(&encode_json_packet(&json));
    }

    /// Broadcasts `{"kind":"building",...}` to connected clients and caches it for late joiners.
    pub fn broadcast_building(&mut self, target: &str, message: &str) {
        let pkt = encode_json_packet(&format_building_json(target, message));
        self.last_status_packet = Some(pkt.clone());
        self.broadcast_raw(&pkt);
    }

    /// Seeds initial `compileOk` / `compileError` packet from `session` startup status.
    pub fn seed_initial_compile_state(&mut self, session: &ServeSession) {
        let path_str = session.watched_krui_path().to_string_lossy().into_owned();
        let json = match session.initial_compile_error() {
            Some(err) => format_compile_error_json(err, &path_str),
            None => format_compile_ok_json(&path_str, 0),
        };
        self.last_compile_packet = Some(encode_json_packet(&json));
    }

    /// Broadcasts a compile result (`compileOk` or `compileError`) and caches it for new clients.
    pub fn broadcast_compile_result(&mut self, file: &Path, res: &Result<usize, CompileError>) {
        let file_str = file.to_string_lossy();
        let json = match res {
            Ok(bytes) => format_compile_ok_json(&file_str, *bytes),
            Err(err) => format_compile_error_json(err, &file_str),
        };
        let pkt = encode_json_packet(&json);
        self.last_compile_packet = Some(pkt.clone());
        self.broadcast_raw(&pkt);
    }

    /// Accepts waiting clients and drains commands during initial `cargo build`.
    pub fn accept_and_poll_during_build(&mut self, session: &mut ServeSession) {
        self.accept_clients();
        self.flush_client_writes();
        let cmds = self.poll_client_commands();
        for cmd in cmds {
            self.dispatch_editor_cmd(session, cmd);
        }
        self.flush_virtual_buffers(session, false);
    }

    /// Executes one non-blocking bridge tick: accepts clients, handles editor commands,
    /// flushes debounced virtual buffers, and forwards `ServeSession` frames/inspections.
    pub fn step(&mut self, session: &mut ServeSession) -> bool {
        self.accept_clients();
        self.flush_client_writes();
        let cmds = self.poll_client_commands();
        let had_cmds = !cmds.is_empty();
        for cmd in cmds {
            self.dispatch_editor_cmd(session, cmd);
        }
        self.flush_virtual_buffers(session, false);
        let responses = session.poll_responses();
        let had_responses = !responses.is_empty();
        for resp in responses {
            self.handle_preview_response(session, resp);
        }
        had_cmds || had_responses
    }

    fn accept_clients(&mut self) {
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if self.clients.len() >= MAX_PANEL_CLIENTS {
                        drop(stream);
                        continue;
                    }
                    let Ok(mut conn) = PanelSocketConn::new(stream) else {
                        continue;
                    };
                    for cached in [
                        &self.last_status_packet,
                        &self.last_compile_packet,
                        &self.last_studio_packet,
                        &self.last_krfr_packet,
                    ]
                    .into_iter()
                    .flatten()
                    {
                        let _ = conn.send_raw_packet(cached);
                    }
                    self.clients.push(conn);
                    self.had_client = true;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }

    fn poll_client_commands(&mut self) -> Vec<PanelEditorCmd> {
        let mut cmds = Vec::new();
        let mut idx = 0;
        while idx < self.clients.len() {
            let drop_client = match drain_socket_cmds(&mut self.clients[idx], &mut cmds) {
                Ok(()) => false,
                Err(_) => true,
            };
            if drop_client {
                self.clients.swap_remove(idx);
            } else {
                idx += 1;
            }
        }
        cmds
    }

    fn dispatch_editor_cmd(&mut self, session: &mut ServeSession, cmd: PanelEditorCmd) {
        match cmd {
            PanelEditorCmd::SetDeviceFrame { slug } => {
                let frame = parse_device_frame_slug(&slug);
                self.active_frame = frame;
                session.send_command(&PreviewCommand::SetDeviceFrame(frame));
            }
            PanelEditorCmd::SetOverlay { enabled, slug } => {
                if let Some(kind) = PreviewOverlayKind::parse(&slug) {
                    session.send_command(&PreviewCommand::SetOverlay { kind, enabled });
                }
            }
            PanelEditorCmd::Restart => session.send_command(&PreviewCommand::Restart),
            PanelEditorCmd::InspectClick { x, y } => {
                self.pending_inspect_click = Some((x, y));
                session.send_command(&PreviewCommand::InspectTree);
            }
            PanelEditorCmd::BufferUpdate { path, content } => {
                session.set_virtual_buffer(path, content);
                let immediate = self
                    .last_virtual_compile
                    .is_none_or(|t| t.elapsed() >= VIRTUAL_COMPILE_COOLDOWN);
                self.dirty_virtual_since = Some(Instant::now());
                if immediate {
                    self.flush_virtual_buffers(session, true);
                }
            }
            PanelEditorCmd::BufferSaved { path } => {
                session.remove_virtual_buffer(Path::new(&path));
                self.dirty_virtual_since = None;
                self.last_virtual_compile = Some(Instant::now());
                let res = session.compile_and_broadcast();
                session.refresh_file_fingerprints();
                let target = session.watched_krui_path().to_path_buf();
                self.broadcast_compile_result(&target, &res);
            }
            PanelEditorCmd::StudioJson { json } => match parse_studio_cmd_json(&json) {
                Ok(studio_cmd) => session.send_command(&PreviewCommand::Studio(studio_cmd)),
                Err(msg) => {
                    let target = session.watched_krui_path().to_path_buf();
                    self.broadcast_compile_result(&target, &Err(CompileError::new(1, 1, msg)));
                }
            },
            PanelEditorCmd::Shutdown => self.shutdown_requested = true,
            other => {
                if let Some(ev) = editor_cmd_to_panel_input(other) {
                    session.send_command(&PreviewCommand::PanelInput(ev));
                }
            }
        }
    }

    fn flush_virtual_buffers(&mut self, session: &mut ServeSession, force: bool) {
        let Some(since) = self.dirty_virtual_since else {
            return;
        };
        if !force && since.elapsed() < VIRTUAL_COMPILE_COOLDOWN {
            return;
        }
        self.dirty_virtual_since = None;
        self.last_virtual_compile = Some(Instant::now());
        let res = session.compile_virtual_and_broadcast();
        let target = session.watched_krui_path().to_path_buf();
        self.broadcast_compile_result(&target, &res);
    }

    fn handle_preview_response(&mut self, session: &ServeSession, resp: PreviewResponse) {
        match resp {
            PreviewResponse::PanelFrame(state) => self.emit_panel_frame(state),
            PreviewResponse::TreeInspection(nodes) => self.resolve_inspect_click(session, &nodes),
            PreviewResponse::StudioSync(snap) => self.emit_studio_sync(&snap),
            PreviewResponse::Error(msg) => {
                let target = session.watched_krui_path().to_path_buf();
                self.broadcast_compile_result(&target, &Err(CompileError::new(1, 1, msg)));
            }
            _ => {}
        }
    }

    fn emit_studio_sync(&mut self, snap: &StudioSnapshot) {
        let pkt = encode_json_packet(&format_studio_sync_json(snap));
        self.last_studio_packet = Some(pkt.clone());
        self.broadcast_raw(&pkt);
    }

    fn emit_panel_frame(&mut self, mut state: PanelFrameState) {
        let krfr = std::mem::take(&mut state.krfr_bytes);
        let state_pkt = encode_json_packet(&format_state_sync_json(&state));
        self.last_status_packet = Some(state_pkt.clone());
        self.broadcast_raw(&state_pkt);
        if !krfr.is_empty() {
            let krfr_pkt = encode_krfr_packet(&krfr);
            self.last_krfr_packet = Some(krfr_pkt.clone());
            self.broadcast_raw(&krfr_pkt);
        }
    }

    fn resolve_inspect_click(&mut self, session: &ServeSession, nodes: &[InspectedNodeWire]) {
        let Some((wx, wy)) = self.pending_inspect_click.take() else {
            return;
        };
        let mapped = match self.active_frame {
            Some(preset) => preset.map_window_to_screen_point(wx, wy),
            None => Some((wx, wy)),
        };
        let Some((sx, sy)) = mapped else {
            return;
        };
        let best = nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.source_line > 0 && rect_contains(n.rect, sx, sy))
            .max_by_key(|(idx, n)| (n.depth, *idx))
            .map(|(_, n)| n);
        if let Some(node) = best {
            let file = node
                .source_file
                .clone()
                .unwrap_or_else(|| session.watched_krui_path().to_string_lossy().into_owned());
            let json = format_jump_to_source_range_json(
                &file,
                node.source_line as usize,
                node.source_column.max(1) as usize,
                node.end_line as usize,
                node.end_column as usize,
                &node.tag,
                node.element_id.as_deref(),
            );
            self.broadcast_raw(&encode_json_packet(&json));
        }
    }

    fn flush_client_writes(&mut self) {
        let mut idx = 0;
        while idx < self.clients.len() {
            if self.clients[idx].flush_pending_writes().is_err() {
                self.clients.swap_remove(idx);
            } else {
                idx += 1;
            }
        }
    }

    fn broadcast_raw(&mut self, packet: &[u8]) {
        let mut idx = 0;
        while idx < self.clients.len() {
            if self.clients[idx].send_raw_packet(packet).is_err() {
                self.clients.swap_remove(idx);
            } else {
                idx += 1;
            }
        }
    }
}

fn drain_socket_cmds(
    conn: &mut PanelSocketConn,
    out: &mut Vec<PanelEditorCmd>,
) -> std::io::Result<()> {
    while let Some(cmd) = conn.try_recv_cmd()? {
        out.push(cmd);
    }
    Ok(())
}

fn rect_contains(rect: (f32, f32, f32, f32), x: f32, y: f32) -> bool {
    x >= rect.0 && y >= rect.1 && x <= rect.0 + rect.2 && y <= rect.1 + rect.3
}

fn parse_device_frame_slug(slug: &str) -> Option<DeviceFramePreset> {
    let trimmed = slug.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") || trimmed == "desktop" {
        None
    } else {
        DeviceFramePreset::parse(trimmed)
    }
}

fn editor_cmd_to_panel_input(cmd: PanelEditorCmd) -> Option<PanelInputEvent> {
    match cmd {
        PanelEditorCmd::RequestRefresh => Some(PanelInputEvent::RequestRefresh),
        PanelEditorCmd::Resize { width, height } => Some(PanelInputEvent::Resize { width, height }),
        PanelEditorCmd::PointerDown {
            x,
            y,
            button,
            shift,
            ctrl,
            alt,
            time_ms,
        } => Some(PanelInputEvent::PointerDown {
            x,
            y,
            button,
            shift,
            ctrl,
            alt,
            time_ms,
        }),
        PanelEditorCmd::PointerMove { x, y } => Some(PanelInputEvent::PointerMove { x, y }),
        PanelEditorCmd::PointerUp { x, y } => Some(PanelInputEvent::PointerUp { x, y }),
        PanelEditorCmd::PointerLeave => Some(PanelInputEvent::PointerLeave),
        PanelEditorCmd::Wheel { x, y, delta_y } => Some(PanelInputEvent::Wheel { x, y, delta_y }),
        PanelEditorCmd::KeyDown {
            key,
            shift,
            ctrl,
            alt,
            repeat,
        } => Some(PanelInputEvent::KeyDown {
            key,
            shift,
            ctrl,
            alt,
            repeat,
        }),
        PanelEditorCmd::ImePreedit {
            cursor_start,
            cursor_end,
            text,
        } => Some(PanelInputEvent::ImePreedit {
            text,
            cursor_start,
            cursor_end,
        }),
        PanelEditorCmd::ImeCommit { text } => Some(PanelInputEvent::ImeCommit { text }),
        PanelEditorCmd::SetColorScheme { slug } => {
            parse_color_scheme_slug(&slug).map(PanelInputEvent::SetColorScheme)
        }
        _ => None,
    }
}

fn parse_color_scheme_slug(slug: &str) -> Option<krui_style::ColorSchemePreference> {
    match slug.trim().to_ascii_lowercase().as_str() {
        "system" | "auto" => Some(krui_style::ColorSchemePreference::System),
        "light" => Some(krui_style::ColorSchemePreference::Light),
        "dark" => Some(krui_style::ColorSchemePreference::Dark),
        _ => None,
    }
}

/// Returns `true` when `opts` should launch the in-process standalone `.krui` studio host.
pub fn should_run_standalone_studio(opts: &ServeOptions, _watch_path: &Path) -> bool {
    if opts
        .studio
        .as_ref()
        .is_some_and(|s| s.explicit_studio || s.isolate_component.is_some())
    {
        return true;
    }
    if opts.example.is_some() || opts.app.is_some() {
        return false;
    }
    opts.panel
}

fn run_standalone_panel_studio(opts: &ServeOptions, watch_path: PathBuf) -> Result<(), String> {
    use std::io::Write;
    let preset = opts
        .studio
        .as_ref()
        .map_or_else(ArtboardPreset::default, |s| s.preset);
    let isolate = opts
        .studio
        .as_ref()
        .and_then(|s| s.isolate_component.clone());
    let mut host = StandalonePanelStudioHost::start(&watch_path, preset, isolate)?;
    let mut bridge = PanelBridgeServer::bind(&format!("{}:0", opts.host))
        .map_err(|e| format!("Failed to bind panel bridge socket: {e}"))?;
    bridge.set_active_frame(opts.frame);
    host.seed_bridge_state(&mut bridge);
    println!("[krui serve] PANEL_ADDR={}", bridge.local_addr());
    let _ = std::io::stdout().flush();
    while !host.should_exit(&bridge) {
        let active = host.step_with_bridge(&mut bridge);
        std::thread::sleep(if active {
            ACTIVE_PANEL_LOOP_SLEEP
        } else {
            IDLE_PANEL_LOOP_SLEEP
        });
    }
    Ok(())
}

pub(crate) fn run_panel_serve(opts: ServeOptions, watch_path: PathBuf) -> Result<(), String> {
    use std::io::Write;
    if should_run_standalone_studio(&opts, &watch_path) {
        return run_standalone_panel_studio(&opts, watch_path);
    }
    let mut session = ServeSession::start_with_host(&watch_path, &opts.host, opts.port, opts.frame)
        .map_err(|e| format!("Failed to start `krui serve --panel`: {e}"))?;
    if let Some(st) = &opts.studio {
        session.set_isolate_component(st.isolate_component.clone());
    }
    let mut bridge = PanelBridgeServer::bind("127.0.0.1:0")
        .map_err(|e| format!("Failed to bind panel bridge socket: {e}"))?;
    bridge.set_active_frame(opts.frame);
    bridge.seed_initial_compile_state(&session);
    println!("[krui serve] PANEL_ADDR={}", bridge.local_addr());
    let _ = std::io::stdout().flush();

    if opts.android {
        let _ = try_setup_adb_reverse(session.local_addr().port());
    }
    for &ov in &opts.overlays {
        session.send_command(&PreviewCommand::SetOverlay {
            kind: ov,
            enabled: true,
        });
    }
    let mut child_guard = ChildKillGuard(None);
    rebuild_panel_child_async(
        &opts,
        &watch_path,
        &mut session,
        &mut bridge,
        &mut child_guard,
        true,
    )?;
    if let Some(st) = &opts.studio {
        session.send_command(&PreviewCommand::Studio(
            krui_preview::StudioCommand::SetPreset {
                slug: st.preset.slug(),
            },
        ));
    }
    let mut last_rust_poll = Instant::now();

    while !bridge.should_exit() {
        let active = bridge.step(&mut session);
        if let Some(err) = crate::process_stage::poll_exited_preview_child(&mut child_guard.0) {
            bridge.broadcast_compile_result(&watch_path, &Err(CompileError::new(1, 1, err)));
        }
        if let Some(change) = session.poll_file_changes() {
            bridge.broadcast_compile_result(&watch_path, &change);
        }
        if last_rust_poll.elapsed() >= RUST_POLL_INTERVAL {
            last_rust_poll = Instant::now();
            if session.poll_rust_changes() {
                rebuild_panel_child_async(
                    &opts,
                    &watch_path,
                    &mut session,
                    &mut bridge,
                    &mut child_guard,
                    false,
                )?;
                last_rust_poll = Instant::now();
            }
        }
        if !active {
            std::thread::sleep(PANEL_LOOP_SLEEP);
        }
    }
    Ok(())
}

fn rebuild_panel_child_async(
    opts: &ServeOptions,
    watch_path: &Path,
    session: &mut ServeSession,
    bridge: &mut PanelBridgeServer,
    child_guard: &mut ChildKillGuard,
    initial: bool,
) -> Result<(), String> {
    if opts.no_spawn || opts.android {
        return Ok(());
    }
    let app_pkg = crate::args::infer_app_package_from_opts(opts);
    let target = opts
        .example
        .as_deref()
        .or(app_pkg.as_deref())
        .unwrap_or("krui-showcase");
    let msg = if initial {
        format!("Compiling `{target}` with `--features preview`...")
    } else {
        format!("Rebuilding `{target}`...")
    };
    bridge.broadcast_building(target, &msg);
    let build_opts = opts.clone();
    let cancel_build = Arc::new(AtomicBool::new(false));
    let cancel_worker = Arc::clone(&cancel_build);
    let handle = std::thread::spawn(move || {
        build_preview_app_target_with_cancel(&build_opts, &cancel_worker)
    });
    while !handle.is_finished() {
        bridge.accept_and_poll_during_build(session);
        if bridge.should_exit() {
            cancel_build.store(true, Ordering::Relaxed);
            break;
        }
        std::thread::sleep(BUILD_POLL_SLEEP);
    }
    let build_res = handle
        .join()
        .map_err(|_| "Preview build worker thread panicked".to_string())?;
    if bridge.should_exit() {
        return Ok(());
    }
    match build_res {
        Ok(()) => {
            if let Some(mut old_child) = child_guard.0.take() {
                let _ = old_child.kill();
                let _ = old_child.wait();
            }
            let spawned = spawn_staged_after_build(opts, session.local_addr())
                .map_err(|e| format!("Failed to spawn staged panel preview process: {e}"))?;
            child_guard.0 = Some(spawned);
            Ok(())
        }
        Err(err) => {
            let ce = CompileError::new(1, 1, err);
            bridge.broadcast_compile_result(watch_path, &Err(ce));
            Ok(())
        }
    }
}
