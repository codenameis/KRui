#![cfg(feature = "preview")]
#![forbid(unsafe_code)]

use krui::*;
use krui_cli::panel_codec::{OP_CMD_STUDIO_JSON, OP_SERVER_JSON};
use krui_cli::{PanelBridgeServer, ServeSession};
use krui_compiler::source_paths_match;
use krui_preview::{find_live_nodes_at_source, ArtboardPreset, StudioSession};
use krui_winit::embed_panel::EmbeddedPanelDriver;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct NoopHooks;
impl WindowEventHooks for NoopHooks {}

#[state_holder]
#[derive(Clone)]
struct SyncLiveVm {
    pub label: Signal<String>,
}

impl SyncLiveVm {
    fn new() -> Self {
        Self {
            label: Signal::new("초기값".to_string()),
        }
    }

    pub fn save(&self) {
        self.label.set("저장됨".to_string());
    }
}

struct SyncTestClient {
    stream: TcpStream,
    buf: Vec<u8>,
    jsons: Vec<String>,
}

impl SyncTestClient {
    fn connect(addr: SocketAddr) -> Self {
        let stream = TcpStream::connect(addr).expect("connect bridge");
        stream.set_nonblocking(true).expect("nonblocking");
        Self {
            stream,
            buf: Vec::new(),
            jsons: Vec::new(),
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
                Err(e) => panic!("read socket: {e}"),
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
            if opcode == OP_SERVER_JSON {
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

fn make_temp_dir(label: &str) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "krui_source_sync_{label}_{}_{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn utf16_col_1based(line_text: &str, byte_offset: usize) -> u32 {
    line_text[..byte_offset].encode_utf16().count() as u32 + 1
}

fn pump_sync_client<F>(
    driver: &mut EmbeddedPanelDriver<NoopHooks>,
    bridge: &mut PanelBridgeServer,
    serve: &mut ServeSession,
    client: &mut SyncTestClient,
    mut pred: F,
) where
    F: FnMut(&SyncTestClient) -> bool,
{
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let _ = driver.step();
        let _ = bridge.step(serve);
        client.drain();
        if pred(client) {
            return;
        }
        client.wait_readable(Duration::from_millis(5));
    }
    panic!(
        "timed out waiting for bridge studioSync; jsons={:?}",
        client.jsons
    );
}

#[test]
fn editor_to_canvas_korean_utf16_innermost_for_loops_and_windows_path_sync() {
    let dir = make_temp_dir("korean_for");
    let app_path = dir.join("app.krui");
    let src = concat!(
        "<style>\n",
        "  .box { display: flex; flex-direction: column; width: 360px; padding: 10px; gap: 6px; }\n",
        "  .btn { width: 120px; height: 34px; }\n",
        "  .row { height: 28px; }\n",
        "</style>\n",
        "<div id=\"wrap\" class=\"box\">\n",
        "  <span id=\"ko\">한글 텍스트</span><button id=\"save\" class=\"btn\">저장하기</button>\n",
        "  <ul id=\"list\">\n",
        "    <for each={item in state.items} key={item.id}>\n",
        "      <li class=\"row\">{item.title}</li>\n",
        "    </for>\n",
        "  </ul>\n",
        "</div>\n",
    );
    std::fs::write(&app_path, src).expect("write app.krui");

    let mut session = StudioSession::from_file(&app_path, ArtboardPreset::Desktop1280x800, None)
        .expect("mount studio session");
    let _ = session.push_list_item("state.items");
    let _ = session.push_list_item("state.items");
    session.relayout_now();

    let lines: Vec<&str> = src.lines().collect();
    let tag_line_idx = lines
        .iter()
        .position(|l| l.contains("<button id=\"save\""))
        .expect("button line");
    let tag_line = lines[tag_line_idx];
    let text_inside_btn = tag_line.find("저장").expect("korean text inside button");
    let col_in_btn = utf16_col_1based(tag_line, text_inside_btn);
    let line_1based = (tag_line_idx + 1) as u32;

    let norm_slashes = app_path.to_string_lossy().replace('\\', "/").to_lowercase();
    let verbatim = format!(r"\\?\{}", app_path.display());

    assert!(session.select_at_source(Some(&norm_slashes), line_1based, col_in_btn));
    let selected = session.snapshot().selected.expect("selected button");
    assert_eq!(selected.tag, "button");
    assert_eq!(selected.element_id.as_deref(), Some("save"));
    assert!(source_paths_match(
        selected.source_file.as_deref(),
        Some(&verbatim)
    ));

    let li_line_idx = lines
        .iter()
        .position(|l| l.contains("<li class=\"row\""))
        .expect("li line");
    let li_col = utf16_col_1based(
        lines[li_line_idx],
        lines[li_line_idx].find("<li").expect("li"),
    );
    let watched_str = app_path.to_string_lossy().into_owned();
    let (primary, secondary) = find_live_nodes_at_source(
        &[],
        session.tree(),
        Some(&watched_str),
        Some(&verbatim),
        (li_line_idx + 1) as u32,
        li_col,
    );
    assert!(primary.is_some());
    assert!(
        !secondary.is_empty(),
        "expected repeated <for> secondary matches"
    );

    let (base_scene, _) = session.tree_mut().build_paint_scene(1280, 800);
    assert!(session.select_at_source(Some(&verbatim), (li_line_idx + 1) as u32, li_col));
    let overlay_scene = session.render_paint_scene();
    assert!(overlay_scene.primitives.len() > base_scene.primitives.len());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn canvas_to_editor_nested_external_component_and_standalone_offset_zero() {
    let dir = make_temp_dir("ext_comp");
    let comp_dir = dir.join("components");
    std::fs::create_dir_all(&comp_dir).expect("create components dir");
    let card_path = comp_dir.join("Card.krui");
    let card_src = concat!(
        "<component name=\"Card\">\n",
        "  <div id=\"card-root\" style=\"display:flex; padding:8px; width:260px; height:110px;\">\n",
        "    <button id=\"card-btn\" style=\"width:120px; height:36px;\">확인 버튼</button>\n",
        "  </div>\n",
        "</component>\n",
    );
    std::fs::write(&card_path, card_src).expect("write Card.krui");

    let app_path = dir.join("app.krui");
    let app_src = concat!(
        "<div id=\"host\" style=\"display:flex; width:400px; height:240px;\">\n",
        "  <Card />\n",
        "</div>\n",
    );
    std::fs::write(&app_path, app_src).expect("write app.krui");

    let mut session = StudioSession::from_file(&app_path, ArtboardPreset::Desktop1280x800, None)
        .expect("mount app with component");
    session.relayout_now();
    let btn_rect = session
        .tree()
        .inspect_nodes()
        .into_iter()
        .find(|n| n.element_id.as_deref() == Some("card-btn"))
        .expect("card-btn inspected")
        .world_rect;
    let picked = session
        .pick_artboard(
            btn_rect.x + btn_rect.width * 0.5,
            btn_rect.y + btn_rect.height * 0.5,
        )
        .expect("pick card-btn");
    assert_eq!(picked.tag, "button");
    assert_eq!(picked.element_id.as_deref(), Some("card-btn"));
    assert_eq!(picked.source_line, 3);
    assert_eq!(picked.end_line, 3);
    assert!(picked.end_column > picked.source_column);
    assert!(source_paths_match(
        picked.source_file.as_deref(),
        Some(&card_path.to_string_lossy())
    ));
    let call_site = picked.call_site.as_ref().expect("picked call_site");
    assert_eq!(call_site.start_line, 2);
    assert!(source_paths_match(
        call_site.file.as_deref(),
        Some(&app_path.to_string_lossy())
    ));

    let mut standalone =
        StudioSession::from_file(&card_path, ArtboardPreset::Desktop1280x800, None)
            .expect("mount standalone Card.krui");
    standalone.relayout_now();
    let standalone_btn = standalone
        .tree()
        .inspect_nodes()
        .into_iter()
        .find(|n| n.element_id.as_deref() == Some("card-btn"))
        .expect("standalone card-btn");
    assert_eq!(standalone_btn.source_line, 3);
    assert_eq!(standalone_btn.end_line, 3);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn live_krui_macro_static_ir_and_embedded_panel_select_at_source() {
    let dir = make_temp_dir("macro_live");
    let watch_krui = dir.join("live.krui");
    std::fs::write(&watch_krui, "<div id=\"placeholder\"></div>").expect("write dummy krui");

    let mut serve = ServeSession::start(&watch_krui, 0, None).expect("start serve");
    let mut bridge = PanelBridgeServer::bind("127.0.0.1:0").expect("bind bridge");
    let mut engine = EngineSession::new_isolated(420, 260, RenderBackendPreference::ForceTinySkia);
    let vm = engine.reactive_session.enter(SyncLiveVm::new);

    {
        let vm = vm.clone();
        engine.tree.mount_with(move || {
            krui!(
                r#"
                <div id="live-root" style="display:flex; flex-direction:column; width:380px; height:220px;">
                  <span id="ko-lbl">상태: {vm.label}</span>
                  <button id="macro-save" onclick={vm.save}>저장 실행</button>
                </div>
                "#
            )
        });
    }
    let _ = engine.tree.build_paint_scene(420, 260);
    let macro_btn = engine
        .tree
        .inspect_nodes()
        .into_iter()
        .find(|n| n.element_id.as_deref() == Some("macro-save"))
        .expect("macro-save in ViewTree");
    assert!(macro_btn.source_line > 0 && macro_btn.source_column > 0);
    assert!(macro_btn.end_line >= macro_btn.source_line && macro_btn.end_column > 0);

    let mut driver = EmbeddedPanelDriver::new_connected(
        engine,
        None,
        NoopHooks,
        &serve.local_addr().to_string(),
    )
    .expect("connect driver");
    let mut client = SyncTestClient::connect(bridge.local_addr());

    let cmd_json = format!(
        r#"{{"cmd":"selectAtSource","line":{},"column":{}}}"#,
        macro_btn.source_line,
        macro_btn.source_column + 2
    );
    client.send_studio_json(&cmd_json);
    pump_sync_client(&mut driver, &mut bridge, &mut serve, &mut client, |c| {
        c.jsons.iter().any(|j| {
            j.contains(r#""kind":"studioSync""#)
                && j.contains(r#""id":"macro-save""#)
                && j.contains(r#""endLine":"#)
                && j.contains(r#""endColumn":"#)
        })
    });

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn component_call_site_dual_span_tracks_per_instance_and_preserves_slots_and_pick_mode() {
    let dir = make_temp_dir("dual_span");
    let comp_dir = dir.join("components");
    std::fs::create_dir_all(&comp_dir).expect("create components dir");
    let card_path = comp_dir.join("Card.krui");
    let card_src = concat!(
        "<component name=\"Card\">\n",
        "  <div id=\"card-root\" style=\"display:flex; padding:6px;\">\n",
        "    <button class=\"card-btn\">카드</button>\n",
        "    <slot />\n",
        "  </div>\n",
        "</component>\n",
    );
    std::fs::write(&card_path, card_src).expect("write Card.krui");

    let app_path = dir.join("app.krui");
    let app_src = concat!(
        "<div id=\"app-root\" style=\"display:flex; flex-direction:column;\">\n",
        "  <Card>\n",
        "    <span id=\"slot-child\">슬롯</span>\n",
        "  </Card>\n",
        "  <Card />\n",
        "</div>\n",
    );
    std::fs::write(&app_path, app_src).expect("write app.krui");

    let mut session = StudioSession::from_file(&app_path, ArtboardPreset::Desktop1280x800, None)
        .expect("mount app");
    session
        .apply_studio_command(
            krui_preview::StudioCommand::SetPickMode { enabled: true },
            None,
        )
        .expect("enable pick mode");
    let snap = session.snapshot();
    let card_roots: Vec<_> = snap
        .visual_tree
        .iter()
        .filter(|r| r.element_id.as_deref() == Some("card-root"))
        .collect();
    assert_eq!(card_roots.len(), 2, "two Card invocations expected");
    assert_eq!(
        card_roots[0].call_site.as_ref().map(|c| c.start_line),
        Some(2)
    );
    assert_eq!(
        card_roots[1].call_site.as_ref().map(|c| c.start_line),
        Some(5)
    );
    assert!(source_paths_match(
        card_roots[0].source_file.as_deref(),
        Some(&card_path.to_string_lossy())
    ));
    let slot_row = snap
        .visual_tree
        .iter()
        .find(|r| r.element_id.as_deref() == Some("slot-child"))
        .expect("slot-child row");
    assert_eq!(slot_row.source_line, 3);
    assert!(slot_row.call_site.is_none());

    let app_str = app_path.to_string_lossy().into_owned();
    assert!(session.select_at_source(Some(&app_str), 5, 4));
    let picked_second = session.snapshot().selected.expect("second card selected");
    assert_eq!(picked_second.element_id.as_deref(), Some("card-root"));
    assert_eq!(
        picked_second.call_site.as_ref().map(|c| c.start_line),
        Some(5)
    );

    assert!(session.select_at_source(Some(&app_str), 3, 6));
    let picked_slot = session.snapshot().selected.expect("slot child selected");
    assert_eq!(picked_slot.element_id.as_deref(), Some("slot-child"));

    session
        .switch_target_file(&card_path, None, None)
        .expect("switch target preserves pick mode");
    assert!(session.snapshot().pick_mode);

    let _ = std::fs::remove_dir_all(&dir);
}
