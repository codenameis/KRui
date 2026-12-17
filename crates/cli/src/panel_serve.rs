//! Panel-mode `krui serve --panel` and standalone `.krui` studio session entrypoints.

use crate::panel_bridge::PanelBridgeServer;
use crate::panel_studio::StandalonePanelStudioHost;
use crate::{
    build_preview_app_target_with_cancel, spawn_staged_after_build, try_setup_adb_reverse,
    BuildCancelToken, ChildKillGuard, ServeOptions, ServeSession,
};
use krui_compiler::CompileError;
use krui_preview::{ArtboardPreset, PreviewCommand};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const ACTIVE_PANEL_LOOP_SLEEP: Duration = Duration::from_millis(3);
const IDLE_PANEL_LOOP_SLEEP: Duration = Duration::from_millis(12);
const PANEL_LOOP_SLEEP: Duration = Duration::from_millis(12);
const BUILD_POLL_SLEEP: Duration = Duration::from_millis(30);
const RUST_POLL_INTERVAL: Duration = Duration::from_millis(250);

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
        let _ = bridge.wait_for_activity(if active {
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
            let _ = bridge.wait_for_activity(PANEL_LOOP_SLEEP);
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
    let cancel_build = BuildCancelToken::new();
    let cancel_worker = cancel_build.clone();
    let (done_tx, done_rx) = std::sync::mpsc::sync_channel::<()>(1);
    let handle = std::thread::spawn(move || {
        let res = build_preview_app_target_with_cancel(&build_opts, &cancel_worker);
        let _ = done_tx.try_send(());
        res
    });
    loop {
        bridge.accept_and_poll_during_build(session);
        if bridge.should_exit() {
            cancel_build.cancel();
            break;
        }
        match done_rx.recv_timeout(BUILD_POLL_SLEEP) {
            Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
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
