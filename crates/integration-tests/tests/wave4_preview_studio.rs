#![cfg(feature = "preview")]
#![forbid(unsafe_code)]

use krui::*;
use krui_cli::panel_codec::{OP_CMD_STUDIO_JSON, OP_SERVER_JSON, OP_SERVER_KRFR};
use krui_cli::{parse_cli_args, PanelBridgeServer, ServeSession, StudioServeConfig};
use krui_core::{DrawPrimitive, Value};
use krui_preview::{
    clamp_studio_render_scale, compile_krui_source, mount_compiled_document_with_registry,
    ArtboardPreset, DeviceFramePreset, ResizeHandleKind, StudioCommand, StudioSession,
};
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
struct StudioLiveVm {
    pub label: Signal<String>,
    pub flag: Signal<bool>,
    pub ticks: Signal<i32>,
}

impl StudioLiveVm {
    fn new() -> Self {
        Self {
            label: Signal::new("Initial".to_string()),
            flag: Signal::new(false),
            ticks: Signal::new(0_i32),
        }
    }

    pub fn tick(&self) {
        self.ticks.update(|v| *v += 1);
    }
}

fn wrap_studio_vm_registry(vm: StudioLiveVm) -> krui_ui_types::MethodOverlayRegistry {
    let vm_call = vm.clone();
    krui_ui_types::MethodOverlayRegistry::new(
        Rc::new(vm),
        vec![krui_ui_types::ActionMeta {
            name: "tick".to_string(),
            arg_count: 0,
        }],
        move |name, args| {
            if name != "tick" {
                return None;
            }
            if !args.is_empty() {
                return Some(Err(krui_ui_types::CallError::ArityMismatch {
                    method: name.to_string(),
                    expected: 0,
                    actual: args.len(),
                }));
            }
            vm_call.tick();
            Some(Ok(krui_ui_types::Value::Unit))
        },
        |name, args| {
            if name != "tick" {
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

struct StudioPanelClient {
    stream: TcpStream,
    buf: Vec<u8>,
    jsons: Vec<String>,
    frames: Vec<Vec<u8>>,
}

impl StudioPanelClient {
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

    fn send_studio_json(&mut self, json: &str) {
        let payload = json.as_bytes();
        let _ = self.stream.set_nonblocking(false);
        let mut pkt = Vec::with_capacity(5 + payload.len());
        pkt.extend_from_slice(&((1 + payload.len()) as u32).to_le_bytes());
        pkt.push(OP_CMD_STUDIO_JSON);
        pkt.extend_from_slice(payload);
        self.stream.write_all(&pkt).expect("write studio cmd");
        let _ = self.stream.set_nonblocking(true);
    }

    fn drain(&mut self) {
        let mut tmp = [0u8; 8192];
        loop {
            match self.stream.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => self.buf.extend_from_slice(&tmp[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => panic!("read error: {e}"),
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

fn pump_live_panel<F>(
    driver: &mut EmbeddedPanelDriver<NoopHooks>,
    bridge: &mut PanelBridgeServer,
    session: &mut ServeSession,
    client: &mut StudioPanelClient,
    mut cond: F,
) where
    F: FnMut(&EmbeddedPanelDriver<NoopHooks>, &StudioPanelClient) -> bool,
{
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        let _ = driver.step();
        let _ = bridge.step(session);
        client.drain();
        if cond(driver, client) {
            return;
        }
        client.wait_readable(Duration::from_millis(5));
    }
    panic!("Timed out waiting for live panel studio condition");
}

#[test]
fn standalone_krui_and_component_isolation_with_synthetic_registry_mutations() {
    let src = r#"
<component name="Badge">
  <div id="badge" class="badge">{props.label}</div>
</component>
<style>
  .root { display: flex; flex-direction: column; width: 400px; gap: 8px; padding: 12px; }
  .badge { padding: 4px 8px; background-color: #1d4ed8; color: #ffffff; }
  .row { height: 24px; color: #e2e8f0; }
</style>
<div class="root">
  <h1>{vm.title}</h1>
  <p>{vm.count}</p>
  <if test={vm.enabled}>
    <Badge label="Active" />
  </if>
  <for each={item in vm.items} key={item.id}>
    <div class="row">{item.label}</div>
  </for>
  <button id="save-btn" onclick={vm.save}>Save</button>
</div>
"#;
    let mut session = StudioSession::from_source(
        Some(&PathBuf::from("standalone.krui")),
        src,
        ArtboardPreset::Desktop1280x800,
        None,
    )
    .expect("mount standalone studio");

    let snap0 = session.snapshot();
    assert!(snap0.is_synthetic);
    assert!(snap0.available_components.contains(&"Badge".to_string()));
    assert!(snap0.fields.iter().any(|f| f.name == "vm.title"));
    assert!(snap0.fields.iter().any(|f| f.name == "vm.enabled"));
    assert!(snap0.fields.iter().any(|f| f.name == "vm.items"));
    assert!(snap0.actions.iter().any(|a| a == "vm.save"));

    let _ = session
        .toggle_bool_field("vm.enabled")
        .expect("toggle bool");
    session
        .mutate_field("vm.title", Value::Str("Updated".to_string()))
        .expect("mutate title");
    assert_eq!(session.push_list_item("vm.items").expect("push list"), 3);
    assert_eq!(session.pop_list_item("vm.items").expect("pop list"), 2);
    let _ = session.invoke_action("vm.save").expect("invoke action");
    assert!(session.action_log().iter().any(|e| e == "vm.save"));

    let edited = src.replace("Save", "Commit");
    assert!(session.reload_source(&edited, None).is_ok());
    let title_after = session
        .snapshot()
        .fields
        .into_iter()
        .find(|f| f.name == "vm.title")
        .expect("vm.title field");
    assert_eq!(title_after.value_display, "Updated");

    assert!(session
        .apply_studio_command(
            StudioCommand::IsolateComponent {
                name: Some("Badge".to_string()),
            },
            None,
        )
        .expect("isolate Badge"));
    let iso_snap = session.snapshot();
    assert_eq!(
        iso_snap.artboard.isolated_component.as_deref(),
        Some("Badge")
    );
    let scene = session.render_paint_scene();
    assert!(!scene.primitives.is_empty());
}

fn cqw_box_width(session: &StudioSession) -> f32 {
    let nid = session.tree().find_by_id("box").expect("box node");
    session.tree().node_layout(nid).expect("box layout").width
}

#[test]
fn artboard_presets_drag_resize_cqw_relayout_and_zoom_guards() {
    let src = r#"
<style>
  .shell { container-type: inline-size; width: 100%; height: 100%; }
  .card { width: 50cqw; height: 80px; background-color: #3b82f6; }
</style>
<div class="shell"><div id="box" class="card">Box</div></div>
"#;
    let mut session = StudioSession::from_source(None, src, ArtboardPreset::Hmi800x480, None)
        .expect("mount cqw studio");
    assert!((cqw_box_width(&session) - 400.0).abs() < 1.5);

    session.set_preset(ArtboardPreset::Hmi1024x600);
    assert!((cqw_box_width(&session) - 512.0).abs() < 1.5);

    session.set_preset(ArtboardPreset::Desktop1280x800);
    assert!((cqw_box_width(&session) - 640.0).abs() < 1.5);

    session.set_preset(ArtboardPreset::Desktop1920x1080);
    assert!((cqw_box_width(&session) - 960.0).abs() < 1.5);

    session.set_preset(ArtboardPreset::Hmi800x480);
    assert!(session.drag_resize(ResizeHandleKind::Corner, 100.0, 50.0));
    assert_eq!(
        (session.artboard().width, session.artboard().height),
        (900, 530)
    );
    assert!((cqw_box_width(&session) - 450.0).abs() < 1.5);

    assert_studio_zoom_pan_guards_and_reset(&mut session);
}

fn assert_studio_zoom_pan_guards_and_reset(session: &mut StudioSession) {
    assert!(session
        .apply_studio_command(StudioCommand::SetZoom { zoom: 2.0 }, None)
        .expect("set zoom"));
    assert!(session
        .apply_studio_command(StudioCommand::Pan { dx: 12.0, dy: -8.0 }, None)
        .expect("pan"));
    assert!((session.artboard().zoom - 2.0).abs() < 0.01);

    assert!(!session
        .apply_studio_command(StudioCommand::SetZoom { zoom: f32::NAN }, None)
        .expect("reject NaN zoom"));
    assert!(!session
        .apply_studio_command(
            StudioCommand::SetZoom {
                zoom: f32::INFINITY
            },
            None
        )
        .expect("reject inf zoom"));
    assert!(!session
        .apply_studio_command(
            StudioCommand::Pan {
                dx: f32::NAN,
                dy: 1.0,
            },
            None,
        )
        .expect("reject NaN pan"));
    assert!(!session.drag_resize(ResizeHandleKind::Right, f32::NAN, 0.0));

    assert!(session
        .apply_studio_command(StudioCommand::ResetView, None)
        .expect("reset view"));
    assert!((session.artboard().zoom - 1.0).abs() < 0.01);
    assert_eq!(
        (session.artboard().pan_x, session.artboard().pan_y),
        (0.0, 0.0)
    );
}

#[test]
fn canvas_hit_test_picking_gizmo_and_reverse_tree_selection() {
    let src = r#"
<component name="PanelCard">
  <div id="card" class="card">
    <button id="cta" class="cta">Run</button>
  </div>
</component>
<style>
  .card { margin: 12px; padding: 16px; border: 2px solid #ffffff; width: 280px; height: 140px; }
  .cta { width: 120px; height: 40px; background-color: #2563eb; color: #ffffff; }
</style>
<PanelCard />
"#;
    let mut session = StudioSession::from_source(None, src, ArtboardPreset::Desktop1280x800, None)
        .expect("mount inspector studio");
    let cta_nid = session.tree().find_by_id("cta").expect("cta node");
    let cta_rect = session.tree().node_layout(cta_nid).expect("cta layout");
    let cx = cta_rect.x + cta_rect.width * 0.5;
    let cy = cta_rect.y + cta_rect.height * 0.5;

    let (base_scene, _) = session.tree_mut().build_paint_scene(1280, 800);
    let _ = session.hover_artboard(cx, cy);
    let picked = session.pick_artboard(cx, cy).expect("pick cta");
    assert_eq!(picked.tag, "button");
    assert_eq!(picked.element_id.as_deref(), Some("cta"));
    assert_eq!(picked.component_scope.as_deref(), Some("PanelCard"));
    assert!(picked.source_line > 0 && picked.source_column > 0);
    assert!(picked.box_model.border_rect.2 > 0.0 && picked.box_model.border_rect.3 > 0.0);

    let gizmo_scene = session.render_paint_scene();
    assert!(gizmo_scene.primitives.len() > base_scene.primitives.len());

    assert!(!session.select_tree_node(None));
    let card_path = session
        .snapshot()
        .visual_tree
        .into_iter()
        .find(|row| row.element_id.as_deref() == Some("card"))
        .expect("card row")
        .path_key;
    assert!(session.select_tree_node(Some(&card_path)));
    let selected_after = session.snapshot().selected.expect("selected card");
    assert_eq!(selected_after.element_id.as_deref(), Some("card"));
}

#[test]
fn cli_studio_flags_compose_without_conflicts() {
    let parsed_iso = parse_cli_args([
        "serve",
        "--panel",
        "--preset",
        "hmi-800x480",
        "--isolate",
        "Card",
    ])
    .expect("parse --panel --preset --isolate");
    assert!(parsed_iso.panel);
    assert_eq!(
        parsed_iso.studio,
        Some(StudioServeConfig {
            preset: ArtboardPreset::Hmi800x480,
            isolate_component: Some("Card".to_string()),
            explicit_studio: false,
        })
    );

    let parsed_combo = parse_cli_args([
        "serve",
        "--panel",
        "--studio",
        "--frame",
        "iphone-15",
        "--preset",
        "desktop-1280x800",
    ])
    .expect("parse --panel --studio --frame --preset");
    assert!(parsed_combo.panel);
    assert_eq!(parsed_combo.frame, Some(DeviceFramePreset::Iphone15));
    assert_eq!(
        parsed_combo.studio.as_ref().map(|s| s.explicit_studio),
        Some(true)
    );
}

#[test]
fn live_state_holder_panel_studio_commands_work_over_bridge() {
    let src = r#"
<style>
  .root { display: flex; flex-direction: column; width: 400px; height: 280px; padding: 12px; gap: 8px; background-color: #0f172a; }
  .inp { width: 220px; height: 34px; color: #f8fafc; }
  .btn { width: 120px; height: 36px; background-color: #2563eb; color: #ffffff; }
</style>
<div class="root">
  <h1 id="hdr">{vm.label} | {vm.ticks} | {vm.flag}</h1>
  <input id="name" class="inp" bind:value={vm.label} />
  <button id="tick" class="btn" onclick={vm.tick}>Tick</button>
</div>
"#;
    let temp_krui = std::env::temp_dir().join(format!(
        "krui_wave4_live_studio_{}.krui",
        std::process::id()
    ));
    std::fs::write(&temp_krui, src).expect("write temp krui");

    let mut serve_session = ServeSession::start(&temp_krui, 0, None).expect("serve session");
    let mut bridge = PanelBridgeServer::bind("127.0.0.1:0").expect("bind bridge");
    let mut engine = EngineSession::new_isolated(400, 280, RenderBackendPreference::ForceTinySkia);
    let vm = engine.reactive_session.enter(StudioLiveVm::new);
    let mut reg = ScopeRegistry::new();
    reg.insert_registry("vm", wrap_studio_vm_registry(vm.clone()));
    let doc = compile_krui_source(src).expect("compile");
    engine.reactive_session.enter(|| {
        let _ = mount_compiled_document_with_registry(&mut engine.tree, &doc, Rc::new(reg));
    });

    let mut driver = EmbeddedPanelDriver::new_connected(
        engine,
        None,
        NoopHooks,
        &serve_session.local_addr().to_string(),
    )
    .expect("embedded panel driver");
    let mut client = StudioPanelClient::connect(bridge.local_addr());

    client.send_studio_json(r#"{"cmd":"requestSync"}"#);
    pump_live_panel(
        &mut driver,
        &mut bridge,
        &mut serve_session,
        &mut client,
        |_, c| {
            c.jsons.iter().any(|j| {
                j.contains(r#""kind":"studioSync""#) && j.contains(r#""isSynthetic":false"#)
            })
        },
    );

    client.jsons.clear();
    client.send_studio_json(r#"{"cmd":"setPreset","slug":"hmi-800x480"}"#);
    client.send_studio_json(
        r#"{"cmd":"mutateField","path":"vm.label","kind":"string","value":"HMI Ready"}"#,
    );
    client.send_studio_json(r#"{"cmd":"invokeAction","path":"vm.tick"}"#);

    pump_live_panel(
        &mut driver,
        &mut bridge,
        &mut serve_session,
        &mut client,
        |drv, c| {
            let (label_ok, ticks_ok) = drv
                .session
                .reactive_session
                .enter(|| (vm.label.get() == "HMI Ready", vm.ticks.get() == 1));
            label_ok
                && ticks_ok
                && c.jsons.iter().any(|j| {
                    j.contains(r#""preset":"hmi-800x480""#)
                        && j.contains(r#""width":800"#)
                        && j.contains(r#""value":"HMI Ready""#)
                })
        },
    );
    let (label, ticks) = driver
        .session
        .reactive_session
        .enter(|| (vm.label.get(), vm.ticks.get()));
    assert_eq!((label.as_str(), ticks), ("HMI Ready", 1));
    let _ = std::fs::remove_file(&temp_krui);
}

#[test]
fn hi_res_render_scale_renders_physical_framebuffer_and_respects_pixel_budget() {
    let src = r#"
<style>
  .box { width: 320px; height: 120px; font-size: 20px; background-color: #1e293b; color: #f8fafc; }
</style>
<div id="box" class="box">Hi-Res Zoom Crisp Text</div>
"#;
    let mut session = StudioSession::from_source(None, src, ArtboardPreset::Desktop1280x800, None)
        .expect("mount session");

    assert!(!session
        .apply_studio_command(StudioCommand::SetRenderScale { scale: f32::NAN }, None)
        .expect("reject NaN render scale"));
    assert!(!session
        .apply_studio_command(
            StudioCommand::SetRenderScale {
                scale: f32::INFINITY
            },
            None
        )
        .expect("reject inf render scale"));
    assert!(!session
        .apply_studio_command(StudioCommand::SetRenderScale { scale: -1.0 }, None)
        .expect("reject negative render scale"));

    assert!(session
        .apply_studio_command(StudioCommand::SetRenderScale { scale: 2.0 }, None)
        .expect("apply 2x render scale"));
    assert!((session.snapshot().artboard.render_scale - 2.0).abs() < 0.01);

    let scene_2x = session.render_paint_scene();
    assert_eq!((scene_2x.width, scene_2x.height), (1280, 800));
    assert!((scene_2x.scale_factor - 2.0).abs() < 0.01);

    let mut renderer = AdaptiveRenderer::new(
        1280,
        800,
        RenderBackendPreference::ForceTinySkia,
        GpuResourceLimits::default(),
    );
    let _ = renderer.render_scene(&scene_2x);
    assert_eq!(renderer.framebuffer_dimensions(), Some((2560, 1600)));

    assert_hi_res_clamp_1080p_and_reset(&mut session, &mut renderer);
}

fn assert_hi_res_clamp_1080p_and_reset(
    session: &mut StudioSession,
    renderer: &mut AdaptiveRenderer,
) {
    assert!(session
        .apply_studio_command(StudioCommand::SetRenderScale { scale: 3.0 }, None)
        .expect("apply clamped 3x on 1280x800"));
    assert!(
        (session.artboard().render_scale - clamp_studio_render_scale(3.0, 1280, 800)).abs() < 0.01
    );

    session.set_preset(ArtboardPreset::Desktop1920x1080);
    assert!((session.artboard().render_scale - 2.0).abs() < 0.01);
    let scene_1080p_2x = session.render_paint_scene();
    let _ = renderer.render_scene(&scene_1080p_2x);
    assert_eq!(renderer.framebuffer_dimensions(), Some((3840, 2160)));

    assert!(session
        .apply_studio_command(StudioCommand::ResetView, None)
        .expect("reset view"));
    assert!((session.artboard().render_scale - 1.0).abs() < 0.01);
    let scene_1x = session.render_paint_scene();
    assert!((scene_1x.scale_factor - 1.0).abs() < 0.01);
}

#[test]
fn selected_box_gizmo_uses_non_overlapping_hollow_rings_and_soft_content_alpha() {
    let src = r#"
<style>
  .card { margin: 16px; border: 4px solid #ffffff; padding: 12px; width: 140px; height: 80px; }
  .txt { color: #ffffff; }
</style>
<div id="card" class="card"><span class="txt">Readable Content</span></div>
"#;
    let mut session = StudioSession::from_source(None, src, ArtboardPreset::Desktop1280x800, None)
        .expect("mount gizmo test");
    let (base_scene, _) = session.tree_mut().build_paint_scene(1280, 800);
    let base_len = base_scene.primitives.len();

    let card_path = session
        .snapshot()
        .visual_tree
        .into_iter()
        .find(|row| row.element_id.as_deref() == Some("card"))
        .expect("card row")
        .path_key;
    assert!(session.select_tree_node(Some(&card_path)));

    let selected = session.snapshot().selected.expect("selected card");
    let c = selected.box_model.content_rect;
    let cx = c.0 + c.2 * 0.5;
    let cy = c.1 + c.3 * 0.5;

    let gizmo_scene = session.render_paint_scene();
    let filled_center_alphas: Vec<u8> = gizmo_scene.primitives[base_len..]
        .iter()
        .filter_map(|prim| match prim {
            DrawPrimitive::StyledBox {
                rect,
                background_color,
                ..
            } if background_color.a > 0
                && cx >= rect.x
                && cx <= rect.x + rect.width
                && cy >= rect.y
                && cy <= rect.y + rect.height =>
            {
                Some(background_color.a)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        filled_center_alphas.len(),
        1,
        "hollow rings must not stack over content center"
    );
    assert!(
        filled_center_alphas[0] <= 24,
        "content fill must stay soft (alpha={})",
        filled_center_alphas[0]
    );
}
