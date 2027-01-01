//! TCP loopback E2E test for `krui-cli` (`PanelBridgeServer` + `StandalonePanelStudioHost`).

use krui_cli::args::ServeArgs;
use krui_cli::panel_bridge::PanelBridgeServer;
use krui_cli::panel_codec::{
    OP_CMD_BUFFER_UPDATE, OP_CMD_SHUTDOWN, OP_CMD_STUDIO_JSON, OP_CMD_SWITCH_TARGET,
    OP_SERVER_JSON, OP_SERVER_KRFR, encode_framed_packet,
};
use krui_cli::panel_studio::StandalonePanelStudioHost;
use krui_preview::{PreviewThemeChoice, decode_rle_rgba_frame};
use krui_scene::RenderBackendPreference;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn repo_root() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    assert!(root.join("Cargo.toml").is_file(), "workspace root missing");
    root
}

fn read_packets(
    stream: &mut TcpStream,
    raw: &mut Vec<u8>,
    deadline: Instant,
) -> Vec<(u8, Vec<u8>)> {
    let mut buf = [0_u8; 8192];
    let mut packets = Vec::new();
    while Instant::now() < deadline {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(err) => {
                assert_eq!(err.kind(), ErrorKind::WouldBlock, "read error: {err}");
                break;
            }
        }
    }
    while raw.len() >= 4 {
        let len = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize;
        if raw.len() < 4 + len {
            break;
        }
        packets.push((raw[4], raw[5..4 + len].to_vec()));
        raw.drain(..4 + len);
    }
    packets
}

fn wait_for_json_packet(
    host: &mut StandalonePanelStudioHost,
    bridge: &mut PanelBridgeServer,
    client: &mut TcpStream,
    rx_raw: &mut Vec<u8>,
    must_contain: &[&str],
) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        host.tick(bridge);
        for (op, body) in read_packets(client, rx_raw, Instant::now() + Duration::from_millis(20)) {
            if op == OP_SERVER_JSON
                && let Ok(txt) = String::from_utf8(body)
                && must_contain.iter().all(|needle| txt.contains(needle))
            {
                return true;
            }
        }
    }
    false
}

#[test]
fn panel_tcp_streams_krfr_state_studio_and_handles_commands() {
    let root = repo_root();
    let common = root.join("apps/showcase/src/ui/pages/common_page.htmlx");
    let main = root.join("apps/showcase/src/ui/pages/main_page.htmlx");
    let args = ServeArgs {
        watch_path: common.clone(),
        port: 0,
        device_frame: None,
        theme: PreviewThemeChoice::Auto,
        backend: RenderBackendPreference::ForceTinySkia,
        extra_stylesheets: Vec::new(),
    };

    let mut bridge = PanelBridgeServer::bind(0).expect("bind loopback");
    let addr = bridge.local_addr();
    let mut host = StandalonePanelStudioHost::start(&args).expect("start host");

    let mut client = TcpStream::connect(addr).expect("connect client");
    client.set_nonblocking(true).expect("nonblocking client");

    let mut rx_raw = Vec::new();
    host.tick(&mut bridge);
    let (mut received_krfr, mut received_state, mut received_studio) = (false, false, false);
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && !(received_krfr && received_state && received_studio) {
        host.tick(&mut bridge);
        for (op, body) in read_packets(
            &mut client,
            &mut rx_raw,
            Instant::now() + Duration::from_millis(20),
        ) {
            if op == OP_SERVER_KRFR {
                let (_seq, w, h, rgba) = decode_rle_rgba_frame(&body).expect("valid KRFR");
                assert!(w >= 240 && h >= 200 && rgba.len() == usize::from(w) * usize::from(h) * 4);
                received_krfr = true;
            } else if op == OP_SERVER_JSON {
                let txt = String::from_utf8(body).expect("utf8 json");
                received_state |= txt.contains(r#""kind":"stateSync""#);
                received_studio |= txt.contains(r#""kind":"studioSync""#);
            }
        }
    }
    assert!(received_krfr, "expected KRFR packet");
    assert!(received_state, "expected stateSync JSON");
    assert!(received_studio, "expected studioSync JSON");

    client
        .write_all(&encode_framed_packet(
            OP_CMD_STUDIO_JSON,
            br#"{"cmd":"setTheme","slug":"tailwind"}"#,
        ))
        .expect("send setTheme");
    assert!(
        wait_for_json_packet(
            &mut host,
            &mut bridge,
            &mut client,
            &mut rx_raw,
            &[r#""kind":"studioSync""#, r#""theme":"tailwind""#],
        ),
        "expected studioSync with theme tailwind"
    );

    let path_str = common.to_string_lossy();
    let path_bytes = path_str.as_bytes();
    let mut upd = Vec::with_capacity(4 + path_bytes.len() + 32);
    upd.extend_from_slice(&(path_bytes.len() as u32).to_le_bytes());
    upd.extend_from_slice(path_bytes);
    upd.extend_from_slice(b"<div><span>live</span></div>");
    client
        .write_all(&encode_framed_packet(OP_CMD_BUFFER_UPDATE, &upd))
        .expect("send buffer update");
    assert!(
        wait_for_json_packet(
            &mut host,
            &mut bridge,
            &mut client,
            &mut rx_raw,
            &[r#""kind":"compileOk""#],
        ),
        "expected compileOk after OP_CMD_BUFFER_UPDATE"
    );

    client
        .write_all(&encode_framed_packet(
            OP_CMD_SWITCH_TARGET,
            main.to_string_lossy().as_bytes(),
        ))
        .expect("send switch target");
    assert!(
        wait_for_json_packet(
            &mut host,
            &mut bridge,
            &mut client,
            &mut rx_raw,
            &[
                r#""kind":"studioSync""#,
                r#""visualTree""#,
                "main_page.htmlx"
            ],
        ),
        "expected visualTree to contain main_page.htmlx after SWITCH_TARGET"
    );

    client
        .write_all(&encode_framed_packet(OP_CMD_SHUTDOWN, &[]))
        .expect("send shutdown");
    for _ in 0..10 {
        host.tick(&mut bridge);
        if host.should_shutdown() {
            break;
        }
    }
    assert!(host.should_shutdown(), "expected SHUTDOWN to stop loop");
}
