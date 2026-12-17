#![cfg(feature = "preview")]
#![forbid(unsafe_code)]

use krui_cli::panel_codec::{OP_CMD_BUFFER_UPDATE, OP_SERVER_JSON, OP_SERVER_KRFR};
use krui_cli::{PanelBridgeServer, StandalonePanelStudioHost};
use krui_core::{DrawPrimitive, PaintScene, ScopeRegistry, ViewTree};
use krui_preview::{
    compile_krui_source_from_path, decode_rle_rgba_frame, mount_compiled_document_with_registry,
    ArtboardPreset, DevFileWatcher,
};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let unique = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "krui_wave4_{tag}_{}_{}",
            std::process::id(),
            unique
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct BridgeTestClient {
    stream: TcpStream,
    buf: Vec<u8>,
    frames: Vec<Vec<u8>>,
    jsons: Vec<String>,
}

impl BridgeTestClient {
    fn connect(addr: SocketAddr) -> Self {
        let stream = TcpStream::connect(addr).expect("connect bridge");
        stream.set_nonblocking(true).expect("nonblocking");
        Self {
            stream,
            buf: Vec::new(),
            frames: Vec::new(),
            jsons: Vec::new(),
        }
    }

    fn send_cmd(&mut self, opcode: u8, payload: &[u8]) {
        let _ = self.stream.set_nonblocking(false);
        let mut pkt = Vec::with_capacity(5 + payload.len());
        pkt.extend_from_slice(&((1 + payload.len()) as u32).to_le_bytes());
        pkt.push(opcode);
        pkt.extend_from_slice(payload);
        self.stream.write_all(&pkt).expect("write packet");
        let _ = self.stream.set_nonblocking(true);
    }

    fn drain(&mut self) {
        let mut chunk = [0u8; 8192];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => panic!("socket read failed: {e}"),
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

fn pump_studio_until<F>(
    host: &mut StandalonePanelStudioHost,
    bridge: &mut PanelBridgeServer,
    client: &mut BridgeTestClient,
    mut cond: F,
) where
    F: FnMut(&BridgeTestClient) -> bool,
{
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        let _ = host.step_with_bridge(bridge);
        client.drain();
        if cond(client) {
            return;
        }
        client.wait_readable(Duration::from_millis(4));
    }
    panic!("Timed out waiting for standalone studio condition");
}

fn encode_buffer_update(path: &Path, content: &str) -> Vec<u8> {
    let path_str = path.to_string_lossy();
    let p = path_str.as_bytes();
    let c = content.as_bytes();
    let mut out = Vec::with_capacity(4 + p.len() + c.len());
    out.extend_from_slice(&(p.len() as u32).to_le_bytes());
    out.extend_from_slice(p);
    out.extend_from_slice(c);
    out
}

fn sample_large_box_rgba(scene: &PaintScene) -> Option<[u8; 4]> {
    scene.primitives.iter().find_map(|prim| match prim {
        DrawPrimitive::StyledBox {
            rect,
            background_color,
            ..
        } if rect.width >= 150.0 && rect.height >= 60.0 && background_color.a > 0 => Some([
            background_color.r,
            background_color.g,
            background_color.b,
            background_color.a,
        ]),
        _ => None,
    })
}

fn mount_initial_tree(krui_path: &Path) -> (ViewTree, DevFileWatcher) {
    let src = std::fs::read_to_string(krui_path).expect("read krui");
    let doc = compile_krui_source_from_path(krui_path, &src).expect("compile initial");
    let mut tree = ViewTree::new();
    let reg = Rc::new(ScopeRegistry::new());
    let _ = mount_compiled_document_with_registry(&mut tree, &doc, reg);
    let watcher = DevFileWatcher::new(krui_path).expect("watcher");
    (tree, watcher)
}

#[test]
fn single_shot_css_edit_updates_first_frame_even_with_same_mtime() {
    let dir = TempDirGuard::new("css_mtime");
    let css_path = dir.path().join("theme.css");
    let krui_path = dir.path().join("app.krui");
    std::fs::write(
        &css_path,
        ".box { width: 240px; height: 120px; background-color: #ef4444; }\n",
    )
    .expect("write css");
    std::fs::write(
        &krui_path,
        r#"<link rel="stylesheet" href="theme.css" /><div id="box" class="box"></div>"#,
    )
    .expect("write krui");

    let (mut tree, mut watcher) = mount_initial_tree(&krui_path);
    let (s0, _) = tree.build_paint_scene(400, 300);
    assert_eq!(sample_large_box_rgba(&s0), Some([239, 68, 68, 255]));

    let orig_mtime = std::fs::metadata(&css_path)
        .expect("css meta")
        .modified()
        .expect("mtime");
    std::fs::write(
        &css_path,
        ".box { width: 240px; height: 120px; background-color: #22c55e; }\n",
    )
    .expect("rewrite css");
    std::fs::OpenOptions::new()
        .write(true)
        .open(&css_path)
        .expect("reopen css")
        .set_modified(orig_mtime)
        .expect("restore mtime");

    assert!(watcher.poll_and_patch(&mut tree).is_some());
    assert!(watcher.style_patch_count() >= 1);
    let (s1, _) = tree.build_paint_scene(400, 300);
    assert_eq!(sample_large_box_rgba(&s1), Some([34, 197, 94, 255]));
}

#[test]
fn single_shot_krui_markup_edit_updates_first_frame() {
    let dir = TempDirGuard::new("krui_markup");
    let krui_path = dir.path().join("app.krui");
    std::fs::write(
        &krui_path,
        r#"<style>.card { width: 220px; height: 100px; background-color: #2563eb; }</style><div class="card"><p>Alpha</p></div>"#,
    )
    .expect("write krui");

    let (mut tree, mut watcher) = mount_initial_tree(&krui_path);
    let (s0, _) = tree.build_paint_scene(400, 300);
    assert_eq!(sample_large_box_rgba(&s0), Some([37, 99, 235, 255]));

    std::fs::write(
        &krui_path,
        r#"<style>.card { width: 220px; height: 100px; background-color: #f59e0b; }</style><div class="card"><button id="act">Go</button></div>"#,
    )
    .expect("update krui");

    assert!(watcher.poll_and_patch(&mut tree).is_some());
    assert_eq!(watcher.reload_count(), 1);
    assert!(tree.find_by_id("act").is_some());
    let (s1, _) = tree.build_paint_scene(400, 300);
    assert_eq!(sample_large_box_rgba(&s1), Some([245, 158, 11, 255]));
}

#[test]
fn single_shot_syntax_error_preserves_ui_and_recovers_in_one_edit() {
    let dir = TempDirGuard::new("syntax_recover");
    let krui_path = dir.path().join("app.krui");
    std::fs::write(
        &krui_path,
        r#"<style>.card { width: 220px; height: 100px; background-color: #2563eb; }</style><div class="card"><p>Stable</p></div>"#,
    )
    .expect("write krui");

    let (mut tree, mut watcher) = mount_initial_tree(&krui_path);
    std::fs::write(&krui_path, "<div class=\"broken").expect("write broken krui");
    let _ = watcher.poll_and_patch(&mut tree);
    assert!(watcher.last_compile_error().is_some());
    let (preserved, _) = tree.build_paint_scene(400, 300);
    assert_eq!(sample_large_box_rgba(&preserved), Some([37, 99, 235, 255]));

    std::fs::write(
        &krui_path,
        r#"<style>.card { width: 220px; height: 100px; background-color: #10b981; }</style><div class="card"><p>Recovered</p></div>"#,
    )
    .expect("fix krui");
    assert!(watcher.poll_and_patch(&mut tree).is_some());
    assert!(watcher.last_compile_error().is_none());
    let (recovered, _) = tree.build_paint_scene(400, 300);
    assert_eq!(sample_large_box_rgba(&recovered), Some([16, 185, 129, 255]));
}

#[test]
fn single_shot_panel_bridge_buffer_update_streams_immediate_krfr_and_studio_sync() {
    let dir = TempDirGuard::new("panel_buf");
    let krui_path = dir.path().join("studio.krui");
    std::fs::write(
        &krui_path,
        r#"<style>.hero { width: 800px; height: 480px; background-color: #ff0000; }</style><div id="hero" class="hero">Hello</div>"#,
    )
    .expect("write studio krui");

    let mut bridge = PanelBridgeServer::bind("127.0.0.1:0").expect("bind bridge");
    let mut host = StandalonePanelStudioHost::start(&krui_path, ArtboardPreset::Hmi800x480, None)
        .expect("start standalone studio host");
    host.seed_bridge_state(&mut bridge);

    let mut client = BridgeTestClient::connect(bridge.local_addr());
    pump_studio_until(&mut host, &mut bridge, &mut client, |c| {
        !c.frames.is_empty() && c.jsons.iter().any(|j| j.contains(r#""kind":"studioSync""#))
    });
    let (_, w0, h0, rgba0) = decode_rle_rgba_frame(&client.frames[0]).expect("decode initial krfr");
    assert_eq!((w0, h0), (800, 480));
    let center_off = ((240 * 800) + 400) * 4;
    assert_eq!(&rgba0[center_off..center_off + 4], &[255, 0, 0, 255]);

    client.frames.clear();
    client.jsons.clear();
    let updated_src = r#"<style>.hero { width: 800px; height: 480px; background-color: #00ff00; }</style><div id="hero" class="hero"><button id="ok">OK</button></div>"#;
    client.send_cmd(
        OP_CMD_BUFFER_UPDATE,
        &encode_buffer_update(&krui_path, updated_src),
    );
    pump_studio_until(&mut host, &mut bridge, &mut client, |c| {
        !c.frames.is_empty()
            && c.jsons.iter().any(|j| j.contains(r#""kind":"compileOk""#))
            && c.jsons
                .iter()
                .any(|j| j.contains(r#""kind":"studioSync""#) && j.contains(r#""reloadCount":1"#))
    });
    let (_, w1, h1, rgba1) = decode_rle_rgba_frame(&client.frames[0]).expect("decode updated krfr");
    assert_eq!((w1, h1), (800, 480));
    assert_eq!(&rgba1[center_off..center_off + 4], &[0, 255, 0, 255]);
}
