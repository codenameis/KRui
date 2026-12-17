//! End-to-end integration test for `krui serve --panel`, `PanelBridgeServer`,
//! `EmbeddedPanelDriver`, real `krui-renderer` `"KRFR"` streaming, Korean IME, and `--watch` resolution.

#![cfg(feature = "preview")]
#![forbid(unsafe_code)]

use krui::dev_hot_reload::{
    compile_krui_source, decode_rle_rgba_frame, mount_compiled_document_with_registry,
};
use krui::*;
use krui_cli::panel_codec::{
    OP_CMD_BUFFER_UPDATE, OP_CMD_IME_COMMIT, OP_CMD_IME_PREEDIT, OP_CMD_INSPECT_CLICK,
    OP_CMD_POINTER_DOWN, OP_CMD_POINTER_UP, OP_CMD_SET_COLOR_SCHEME, OP_CMD_SHUTDOWN,
    OP_CMD_STUDIO_JSON, OP_CMD_SWITCH_TARGET, OP_SERVER_JSON, OP_SERVER_KRFR,
};
use krui_cli::{
    parse_cli_args, preview_binary_path_for_opts, resolve_effective_target,
    should_run_standalone_studio, PanelBridgeServer, ServeOptions, ServeSession,
    StandalonePanelStudioHost,
};
use krui_preview::{ArtboardPreset, ALL_COMPONENTS_ISOLATE_KEY};
use krui_winit::embed_panel::EmbeddedPanelDriver;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

struct NoopHooks;
impl WindowEventHooks for NoopHooks {}

#[state_holder]
#[derive(Clone)]
struct PanelE2eVm {
    pub name: Signal<String>,
    pub count: Signal<i32>,
}

impl PanelE2eVm {
    fn new() -> Self {
        Self {
            name: Signal::new(String::new()),
            count: Signal::new(0_i32),
        }
    }

    pub fn bump(&self) {
        self.count.update(|v| *v += 1);
    }
}

fn wrap_panel_vm_registry(vm: PanelE2eVm) -> krui_ui_types::MethodOverlayRegistry {
    let vm_call = vm.clone();
    krui_ui_types::MethodOverlayRegistry::new(
        Rc::new(vm),
        vec![krui_ui_types::ActionMeta {
            name: "bump".to_string(),
            arg_count: 0,
        }],
        move |name, args| {
            if name != "bump" {
                return None;
            }
            if !args.is_empty() {
                return Some(Err(krui_ui_types::CallError::ArityMismatch {
                    method: name.to_string(),
                    expected: 0,
                    actual: args.len(),
                }));
            }
            vm_call.bump();
            Some(Ok(krui_ui_types::Value::Unit))
        },
        |name, args| {
            if name != "bump" {
                return None;
            }
            if !args.is_empty() {
                return Some(Err(krui_ui_types::CallError::ArityMismatch {
                    method: name.to_string(),
                    expected: 0,
                    actual: args.len(),
                }));
            }
            Some(Ok(krui_ui_types::Value::Unit))
        },
    )
}

struct TestEditorClient {
    stream: TcpStream,
    buf: Vec<u8>,
    jsons: Vec<String>,
    frames: Vec<Vec<u8>>,
}

impl TestEditorClient {
    fn connect(addr: SocketAddr) -> Self {
        let stream = TcpStream::connect(addr).expect("connect bridge");
        stream.set_nonblocking(true).expect("nonblocking");
        Self {
            stream,
            buf: Vec::new(),
            jsons: Vec::new(),
            frames: Vec::new(),
        }
    }

    fn send_cmd(&mut self, opcode: u8, payload: &[u8]) {
        let _ = self.stream.set_nonblocking(false);
        let mut pkt = Vec::with_capacity(5 + payload.len());
        pkt.extend_from_slice(&((1 + payload.len()) as u32).to_le_bytes());
        pkt.push(opcode);
        pkt.extend_from_slice(payload);
        self.stream.write_all(&pkt).expect("write cmd");
        let _ = self.stream.set_nonblocking(true);
    }

    fn send_click(&mut self, center: (f32, f32)) {
        let mut down = Vec::with_capacity(18);
        down.extend_from_slice(&center.0.to_le_bytes());
        down.extend_from_slice(&center.1.to_le_bytes());
        down.push(0);
        down.push(0);
        down.extend_from_slice(&10_u64.to_le_bytes());
        self.send_cmd(OP_CMD_POINTER_DOWN, &down);

        let mut up = Vec::with_capacity(8);
        up.extend_from_slice(&center.0.to_le_bytes());
        up.extend_from_slice(&center.1.to_le_bytes());
        self.send_cmd(OP_CMD_POINTER_UP, &up);
    }

    fn drain(&mut self) {
        let mut tmp = [0u8; 8192];
        loop {
            match self.stream.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => self.buf.extend_from_slice(&tmp[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => panic!("editor socket read error: {e}"),
            }
        }
        while self.buf.len() >= 4 {
            let body_len =
                u32::from_le_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize;
            if self.buf.len() < 4 + body_len {
                break;
            }
            let opcode = self.buf[4];
            let payload = self.buf[5..4 + body_len].to_vec();
            self.buf.drain(..4 + body_len);
            if opcode == OP_SERVER_KRFR {
                self.frames.push(payload);
            } else if opcode == OP_SERVER_JSON {
                self.jsons
                    .push(String::from_utf8(payload).expect("utf8 json"));
            }
        }
    }

    fn wait_readable(&self, timeout: Duration) {
        if self.buf.is_empty() {
            let _ = krui_preview::protocol::wait_stream_readable(&self.stream, timeout);
        }
    }
}

fn pump_until<F>(
    driver: &mut EmbeddedPanelDriver<NoopHooks>,
    bridge: &mut PanelBridgeServer,
    session: &mut ServeSession,
    editor: &mut TestEditorClient,
    mut cond: F,
) where
    F: FnMut(&EmbeddedPanelDriver<NoopHooks>, &TestEditorClient, &PanelBridgeServer, bool) -> bool,
{
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        let driver_ok = driver.step().is_ok();
        let _ = bridge.step(session);
        editor.drain();
        if cond(driver, editor, bridge, driver_ok) {
            return;
        }
        editor.wait_readable(Duration::from_millis(5));
    }
    panic!("Timed out waiting for panel bridge condition");
}

fn node_center(driver: &EmbeddedPanelDriver<NoopHooks>, id_attr: &str) -> (f32, f32) {
    let nid = driver.session.tree.find_by_id(id_attr).expect(id_attr);
    let r = driver.session.tree.node_layout(nid).expect("node layout");
    (r.x + r.width * 0.5, r.y + r.height * 0.5)
}

#[test]
fn resolve_effective_target_infers_example_and_host_page() {
    let gallery = ServeOptions {
        watch_path: Some(PathBuf::from("apps/showcase/views/component_gallery.krui")),
        ..Default::default()
    };
    let (ex, path) = resolve_effective_target(&gallery);
    assert_eq!(ex, None);
    assert_eq!(
        path,
        PathBuf::from("apps/showcase/views/component_gallery.krui")
    );

    let comp = ServeOptions {
        watch_path: Some(PathBuf::from(
            "apps/showcase/views/components/ActionsPanel.krui",
        )),
        ..Default::default()
    };
    let (ex_card, path_card) = resolve_effective_target(&comp);
    assert_eq!(ex_card, None);
    assert_eq!(
        path_card,
        PathBuf::from("apps/showcase/views/component_gallery.krui")
    );

    let css = ServeOptions {
        watch_path: Some(PathBuf::from("apps/showcase/views/component_gallery.css")),
        ..Default::default()
    };
    let (ex_css, path_css) = resolve_effective_target(&css);
    assert_eq!(ex_css, None);
    assert_eq!(
        path_css,
        PathBuf::from("apps/showcase/views/component_gallery.krui")
    );

    let nav = ServeOptions {
        watch_path: Some(PathBuf::from("src/views/showcase_nav.krui")),
        ..Default::default()
    };
    let (ex_nav, path_nav) = resolve_effective_target(&nav);
    assert_eq!(ex_nav, None);
    assert_eq!(
        path_nav,
        PathBuf::from("apps/showcase/views/component_gallery.krui")
    );

    assert_standalone_studio_and_app_override_targets();
}

fn assert_standalone_studio_and_app_override_targets() {
    let panel_comp = parse_cli_args([
        "serve",
        "--panel",
        "--watch",
        "apps/showcase/views/components/ActionsPanel.krui",
    ])
    .expect("--panel component target");
    let (panel_ex, panel_path) = resolve_effective_target(&panel_comp);
    assert_eq!(panel_ex, None);
    assert_eq!(
        panel_path,
        PathBuf::from("apps/showcase/views/components/ActionsPanel.krui")
    );
    assert!(should_run_standalone_studio(&panel_comp, &panel_path));

    let studio_icon = parse_cli_args([
        "serve",
        "--studio",
        "--watch",
        "apps/showcase/views/icons/IconSearch.krui",
    ])
    .expect("--studio icon target");
    let (icon_ex, icon_path) = resolve_effective_target(&studio_icon);
    assert_eq!(icon_ex, None);
    assert_eq!(
        icon_path,
        PathBuf::from("apps/showcase/views/icons/IconSearch.krui")
    );
    assert!(should_run_standalone_studio(&studio_icon, &icon_path));

    let forced_app = parse_cli_args([
        "serve",
        "--panel",
        "--app",
        "showcase",
        "--watch",
        "apps/showcase/views/components/ActionsPanel.krui",
    ])
    .expect("--panel --app override");
    let (_, forced_path) = resolve_effective_target(&forced_app);
    assert!(!should_run_standalone_studio(&forced_app, &forced_path));
}

#[test]
fn resolve_effective_target_and_binary_for_workspace_apps() {
    let target_dir = std::path::Path::new("target");
    let expected_exe = target_dir
        .join("debug")
        .join(format!("demo-app{}", std::env::consts::EXE_SUFFIX));

    let watch_krui = ServeOptions {
        watch_path: Some(PathBuf::from("apps/demo-app/views/app.krui")),
        ..Default::default()
    };
    let (ex, path) = resolve_effective_target(&watch_krui);
    assert_eq!(ex, None);
    assert_eq!(path, PathBuf::from("apps/demo-app/views/app.krui"));
    assert_eq!(
        preview_binary_path_for_opts(target_dir, &watch_krui),
        expected_exe
    );

    let watch_css = ServeOptions {
        watch_path: Some(PathBuf::from("apps/demo-app/views/app.css")),
        ..Default::default()
    };
    let (_, css_root) = resolve_effective_target(&watch_css);
    assert_eq!(css_root, PathBuf::from("apps/demo-app/views/app.krui"));
    assert_eq!(
        preview_binary_path_for_opts(target_dir, &watch_css),
        expected_exe
    );

    let app_flag = parse_cli_args(["serve", "--app", "demo-app"]).expect("valid --app flag");
    assert_eq!(
        preview_binary_path_for_opts(target_dir, &app_flag),
        expected_exe
    );

    let app_with_theme_watch = parse_cli_args([
        "serve",
        "--app",
        "demo-app",
        "--watch",
        "crates/ui/themes/material.css",
    ])
    .expect("--app with shared theme watch must parse");
    let (_, theme_fallback) = resolve_effective_target(&app_with_theme_watch);
    assert_eq!(
        theme_fallback,
        PathBuf::from("apps/demo-app/views/app.krui"),
        "shared theme watch must preserve explicit `--app` fallback"
    );
    assert!(parse_cli_args(["serve", "--app=bad/pkg"]).is_err());
}

const INITIAL_KRUISRC: &str = r#"
<style>
  .root { display: flex; flex-direction: column; width: 420px; height: 320px; padding: 16px; gap: 12px; background-color: #111827; }
  .field { width: 260px; height: 38px; background-color: #1f2937; color: #f8fafc; }
  .btn { width: 180px; height: 42px; background-color: #2563eb; color: #ffffff; }
</style>
<div class="root">
  <h2 id="hdr">Count: {vm.count} | {vm.name}</h2>
  <input id="name" class="field" bind:value={vm.name} />
  <input id="secret" class="field" type="password" />
  <button id="inc" class="btn" onclick={vm.bump}>Bump</button>
</div>
"#;

struct PanelE2eHarness {
    driver: EmbeddedPanelDriver<NoopHooks>,
    bridge: PanelBridgeServer,
    session: ServeSession,
    editor: TestEditorClient,
    vm: PanelE2eVm,
    temp_krui: PathBuf,
}

impl Drop for PanelE2eHarness {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.temp_krui);
    }
}

fn setup_panel_e2e() -> PanelE2eHarness {
    let temp_krui =
        std::env::temp_dir().join(format!("krui_panel_e2e_{}.krui", std::process::id()));
    std::fs::write(&temp_krui, INITIAL_KRUISRC).expect("write temp krui");

    let session = ServeSession::start(&temp_krui, 0, None).expect("serve session");
    let bridge = PanelBridgeServer::bind("127.0.0.1:0").expect("bind bridge");
    let mut engine = EngineSession::new_isolated(420, 320, RenderBackendPreference::Auto);
    let vm = engine.reactive_session.enter(PanelE2eVm::new);
    let mut reg = ScopeRegistry::new();
    reg.insert_registry("vm", wrap_panel_vm_registry(vm.clone()));
    let doc = compile_krui_source(INITIAL_KRUISRC).expect("compile");
    engine.reactive_session.enter(|| {
        let _ = mount_compiled_document_with_registry(&mut engine.tree, &doc, Rc::new(reg));
    });
    let driver = EmbeddedPanelDriver::new_connected(
        engine,
        None,
        NoopHooks,
        &session.local_addr().to_string(),
    )
    .expect("panel driver");
    let editor = TestEditorClient::connect(bridge.local_addr());
    PanelE2eHarness {
        driver,
        bridge,
        session,
        editor,
        vm,
        temp_krui,
    }
}

#[test]
fn panel_live_preview_e2e_renders_inputs_korean_ime_reloads_and_inspects() {
    let mut h = setup_panel_e2e();
    pump_until(
        &mut h.driver,
        &mut h.bridge,
        &mut h.session,
        &mut h.editor,
        |_, ed, _, _| {
            !ed.frames.is_empty() && ed.jsons.iter().any(|j| j.contains(r#""kind":"stateSync""#))
        },
    );
    let (_, w, h_px, initial_rgba) =
        decode_rle_rgba_frame(&h.editor.frames[0]).expect("decode krfr");
    assert_eq!((w, h_px), (420, 320));
    let distinct = initial_rgba
        .as_chunks::<4>()
        .0
        .iter()
        .collect::<std::collections::HashSet<_>>();
    assert!(distinct.len() > 2);

    verify_inspect_and_click(
        &mut h.driver,
        &mut h.bridge,
        &mut h.session,
        &mut h.editor,
        &h.vm,
        &initial_rgba,
    );
    verify_korean_ime_and_password(
        &mut h.driver,
        &mut h.bridge,
        &mut h.session,
        &mut h.editor,
        &h.vm,
    );
    verify_virtual_reload_error_and_shutdown(
        &mut h.driver,
        &mut h.bridge,
        &mut h.session,
        &mut h.editor,
        &h.vm,
        &h.temp_krui,
    );
}

fn verify_inspect_and_click(
    driver: &mut EmbeddedPanelDriver<NoopHooks>,
    bridge: &mut PanelBridgeServer,
    session: &mut ServeSession,
    editor: &mut TestEditorClient,
    vm: &PanelE2eVm,
    initial_rgba: &[u8],
) {
    let inc_center = node_center(driver, "inc");
    let mut inspect_payload = Vec::with_capacity(8);
    inspect_payload.extend_from_slice(&inc_center.0.to_le_bytes());
    inspect_payload.extend_from_slice(&inc_center.1.to_le_bytes());
    editor.jsons.clear();
    editor.send_cmd(OP_CMD_INSPECT_CLICK, &inspect_payload);
    pump_until(&mut *driver, bridge, session, editor, |_, ed, _, _| {
        ed.jsons
            .iter()
            .any(|j| j.contains(r#""kind":"jumpToSource""#) && j.contains(r#""id":"inc""#))
    });

    editor.frames.clear();
    editor.send_click(inc_center);
    pump_until(driver, bridge, session, editor, |drv, ed, _, _| {
        drv.session.reactive_session.enter(|| vm.count.get() == 1) && !ed.frames.is_empty()
    });
    let (_, _, _, updated_rgba) = decode_rle_rgba_frame(editor.frames.last().unwrap()).unwrap();
    assert_ne!(initial_rgba, updated_rgba.as_slice());
}

fn verify_korean_ime_and_password(
    driver: &mut EmbeddedPanelDriver<NoopHooks>,
    bridge: &mut PanelBridgeServer,
    session: &mut ServeSession,
    editor: &mut TestEditorClient,
    vm: &PanelE2eVm,
) {
    editor.jsons.clear();
    editor.send_click(node_center(driver, "name"));
    pump_until(driver, bridge, session, editor, |_, ed, _, _| {
        ed.jsons
            .iter()
            .any(|j| j.contains(r#""imeFocused":true"#) && j.contains(r#""isPassword":false"#))
    });

    let mut preedit = Vec::new();
    preedit.extend_from_slice(&0_u32.to_le_bytes());
    preedit.extend_from_slice(&("한".len() as u32).to_le_bytes());
    preedit.extend_from_slice("한".as_bytes());
    editor.send_cmd(OP_CMD_IME_PREEDIT, &preedit);
    editor.send_cmd(OP_CMD_IME_COMMIT, "한글".as_bytes());
    pump_until(driver, bridge, session, editor, |drv, _, _, _| {
        drv.session
            .reactive_session
            .enter(|| vm.name.get() == "한글")
    });

    assert_eq!(
        driver.session.reactive_session.enter(|| vm.name.get()),
        "한글"
    );

    editor.jsons.clear();
    editor.send_click(node_center(driver, "secret"));
    pump_until(driver, bridge, session, editor, |_, ed, _, _| {
        ed.jsons
            .iter()
            .any(|j| j.contains(r#""imeFocused":false"#) && j.contains(r#""isPassword":true"#))
    });
    assert!(editor
        .jsons
        .iter()
        .any(|j| j.contains(r#""imeFocused":false"#) && j.contains(r#""isPassword":true"#)));
}

fn build_buffer_update_payload(path: &std::path::Path, content: &str) -> Vec<u8> {
    let path_str = path.to_string_lossy();
    let mut payload = Vec::with_capacity(4 + path_str.len() + content.len());
    payload.extend_from_slice(&(path_str.len() as u32).to_le_bytes());
    payload.extend_from_slice(path_str.as_bytes());
    payload.extend_from_slice(content.as_bytes());
    payload
}

fn verify_virtual_reload_error_and_shutdown(
    driver: &mut EmbeddedPanelDriver<NoopHooks>,
    bridge: &mut PanelBridgeServer,
    session: &mut ServeSession,
    editor: &mut TestEditorClient,
    vm: &PanelE2eVm,
    temp_krui: &std::path::Path,
) {
    let edited = INITIAL_KRUISRC.replace("Bump</button>", "Bump Live</button>");
    let payload = build_buffer_update_payload(temp_krui, &edited);
    editor.jsons.clear();
    editor.send_cmd(OP_CMD_BUFFER_UPDATE, &payload);
    pump_until(driver, bridge, session, editor, |_, ed, _, _| {
        ed.jsons.iter().any(|j| j.contains(r#""kind":"compileOk""#))
            && ed.jsons.iter().any(|j| j.contains(r#""reloadCount":2"#))
    });
    assert_eq!(
        driver.session.reactive_session.enter(|| vm.name.get()),
        "한글"
    );

    let bad_payload =
        build_buffer_update_payload(temp_krui, "<BogusComponent>invalid</BogusComponent>");
    editor.jsons.clear();
    editor.send_cmd(OP_CMD_BUFFER_UPDATE, &bad_payload);
    pump_until(driver, bridge, session, editor, |_, ed, _, driver_ok| {
        driver_ok
            && ed
                .jsons
                .iter()
                .any(|j| j.contains(r#""kind":"compileError""#))
    });

    editor.send_cmd(OP_CMD_SHUTDOWN, &[]);
    pump_until(driver, bridge, session, editor, |_, _, br, _| {
        br.should_exit()
    });
    assert!(bridge.should_exit());
}

#[test]
fn panel_color_scheme_command_updates_scheme_without_disconnect() {
    let mut h = setup_panel_e2e();
    pump_until(
        &mut h.driver,
        &mut h.bridge,
        &mut h.session,
        &mut h.editor,
        |_, ed, _, _| ed.jsons.iter().any(|j| j.contains(r#""kind":"stateSync""#)),
    );

    h.editor.jsons.clear();
    h.editor.send_cmd(OP_CMD_SET_COLOR_SCHEME, b"dark");
    pump_until(
        &mut h.driver,
        &mut h.bridge,
        &mut h.session,
        &mut h.editor,
        |_, ed, _, _| ed.jsons.iter().any(|j| j.contains(r#""theme":"dark""#)),
    );
    assert!(!h.bridge.should_exit());

    h.editor.jsons.clear();
    h.editor.send_cmd(OP_CMD_SET_COLOR_SCHEME, b"light");
    pump_until(
        &mut h.driver,
        &mut h.bridge,
        &mut h.session,
        &mut h.editor,
        |_, ed, _, _| ed.jsons.iter().any(|j| j.contains(r#""theme":"light""#)),
    );

    // Unknown/legacy slugs must be ignored cleanly without dropping the TCP session.
    h.editor.send_cmd(OP_CMD_SET_COLOR_SCHEME, b"fluent");
    let _ = h.driver.step();
    let _ = h.bridge.step(&mut h.session);
    assert!(!h.bridge.should_exit());

    h.editor.send_cmd(OP_CMD_SHUTDOWN, &[]);
    pump_until(
        &mut h.driver,
        &mut h.bridge,
        &mut h.session,
        &mut h.editor,
        |_, _, br, _| br.should_exit(),
    );
    assert!(h.bridge.should_exit());
}

fn pump_studio_until<F>(
    host: &mut StandalonePanelStudioHost,
    bridge: &mut PanelBridgeServer,
    client: &mut TestEditorClient,
    mut cond: F,
) where
    F: FnMut(&StandalonePanelStudioHost, &TestEditorClient) -> bool,
{
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let _ = host.step_with_bridge(bridge);
        client.drain();
        if cond(host, client) {
            return;
        }
        client.wait_readable(Duration::from_millis(8));
    }
    panic!(
        "Timed out waiting for studio E2E condition; jsons={:?}",
        client.jsons
    );
}

#[test]
fn standalone_panel_isolates_showcase_subcomponent_with_inherited_theme() {
    let nav_path = krui_integration_tests::workspace_root()
        .join("apps/showcase/views/components/NavigationPanel.krui");
    let mut host =
        StandalonePanelStudioHost::start(&nav_path, ArtboardPreset::Desktop1280x800, None)
            .expect("start NavigationPanel studio");
    let mut bridge = PanelBridgeServer::bind("127.0.0.1:0").expect("bind");
    host.seed_bridge_state(&mut bridge);
    let mut client = TestEditorClient::connect(bridge.local_addr());
    pump_studio_until(&mut host, &mut bridge, &mut client, |_, ed| {
        !ed.frames.is_empty()
            && ed
                .jsons
                .iter()
                .any(|j| j.contains(r#""kind":"studioSync""#))
    });
    assert!(host.studio().diagnostic_banner().is_none());
    assert!(host.studio().tree().find_by_id("main-site-rail").is_none());
    assert!(host.studio().tree().node_count() > 3);
    let (_, w, h, rgba) =
        decode_rle_rgba_frame(client.frames.last().expect("frame")).expect("decode");
    assert_eq!((w, h), (1280, 800));
    let distinct = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .collect::<std::collections::HashSet<_>>();
    assert!(distinct.len() > 2);
}

#[test]
fn standalone_panel_previews_ui_kit_multicomponent_file() {
    let actions_path =
        krui_integration_tests::workspace_root().join("crates/ui/components/actions.krui");
    let src = std::fs::read_to_string(&actions_path).expect("read actions.krui");
    let fab_line = src
        .lines()
        .position(|l| l.contains("<component name=\"Fab\""))
        .map(|i| (i + 1) as u32)
        .expect("Fab component line");
    let mut host =
        StandalonePanelStudioHost::start(&actions_path, ArtboardPreset::Desktop1280x800, None)
            .expect("start actions.krui studio");
    let mut bridge = PanelBridgeServer::bind("127.0.0.1:0").expect("bind");
    host.seed_bridge_state(&mut bridge);
    let mut client = TestEditorClient::connect(bridge.local_addr());
    pump_studio_until(&mut host, &mut bridge, &mut client, |_, ed| {
        !ed.frames.is_empty()
            && ed
                .jsons
                .iter()
                .any(|j| j.contains(r#""kind":"studioSync""#))
    });
    assert!(host.studio().diagnostic_banner().is_none());
    assert!(host.studio().snapshot().available_components.len() > 1);

    let sel_cmd = format!(
        r#"{{"cmd":"selectAtSource","file":"{}","line":{fab_line},"column":1}}"#,
        krui_cli::panel_codec::json_escape(&actions_path.to_string_lossy()),
    );
    client.send_cmd(OP_CMD_STUDIO_JSON, sel_cmd.as_bytes());
    pump_studio_until(&mut host, &mut bridge, &mut client, |h, _| {
        h.studio().artboard().isolated_component.as_deref() == Some("Fab")
    });

    let sheet_cmd = format!(r#"{{"cmd":"isolate","name":"{ALL_COMPONENTS_ISOLATE_KEY}"}}"#);
    client.send_cmd(OP_CMD_STUDIO_JSON, sheet_cmd.as_bytes());
    pump_studio_until(&mut host, &mut bridge, &mut client, |h, _| {
        h.studio().artboard().isolated_component.as_deref() == Some(ALL_COMPONENTS_ISOLATE_KEY)
    });
    assert!(host.studio().diagnostic_banner().is_none());
    assert!(host.studio().tree().node_count() > 3);
}

#[test]
fn standalone_panel_switches_target_and_coalesces_buffer_bursts() {
    let root = krui_integration_tests::workspace_root();
    let home_path = root.join("apps/showcase/views/components/ComponentsPage.krui");
    let inputs_path = root.join("apps/showcase/views/components/TextInputsPanel.krui");
    let orig_home = std::fs::read_to_string(&home_path).expect("read ComponentsPage");

    let mut host =
        StandalonePanelStudioHost::start(&home_path, ArtboardPreset::Desktop1280x800, None)
            .expect("start ComponentsPage studio");
    let mut bridge = PanelBridgeServer::bind("127.0.0.1:0").expect("bind");
    host.seed_bridge_state(&mut bridge);
    let mut client = TestEditorClient::connect(bridge.local_addr());
    pump_studio_until(&mut host, &mut bridge, &mut client, |_, ed| {
        !ed.frames.is_empty()
            && ed
                .jsons
                .iter()
                .any(|j| j.contains(r#""kind":"studioSync""#))
    });
    assert!(host.studio().tree().find_by_id("cat-tab-actions").is_some());

    let baseline_reloads = host.studio().snapshot().reload_count;
    client.jsons.clear();
    for i in 0..10 {
        let updated = format!("{orig_home}\n<div id=\"burst-sentinel-{i}\">v{i}</div>\n");
        client.send_cmd(
            OP_CMD_BUFFER_UPDATE,
            &build_buffer_update_payload(&home_path, &updated),
        );
    }
    let _ = bridge.wait_for_activity(Duration::from_millis(5));
    pump_studio_until(&mut host, &mut bridge, &mut client, |h, _| {
        h.studio().tree().find_by_id("burst-sentinel-9").is_some()
    });
    let after_reloads = host.studio().snapshot().reload_count;
    assert!(
        after_reloads - baseline_reloads <= 2,
        "10-packet burst must coalesce (reloads: {baseline_reloads} -> {after_reloads})"
    );
    assert!(host
        .studio()
        .tree()
        .find_by_id("burst-sentinel-0")
        .is_none());

    client.jsons.clear();
    client.frames.clear();
    client.send_cmd(
        OP_CMD_SWITCH_TARGET,
        inputs_path.to_string_lossy().as_bytes(),
    );
    pump_studio_until(&mut host, &mut bridge, &mut client, |h, ed| {
        !ed.frames.is_empty()
            && ed.jsons.iter().any(|j| j.contains(r#""kind":"compileOk""#))
            && h.studio().tree().find_by_id("tf-name-filled").is_some()
    });
    assert!(host.studio().tree().find_by_id("cat-tab-actions").is_none());
    assert!(host.studio().diagnostic_banner().is_none());
}
