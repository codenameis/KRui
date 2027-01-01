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

fn read_packets(stream: &mut TcpStream, deadline: Instant) -> Vec<(u8, Vec<u8>)> {
    let mut raw = Vec::new();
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

    host.tick(&mut bridge);
    let mut received_krfr = false;
    let mut received_state = false;
    let mut received_studio = false;
    let mut rx_raw = Vec::new();
    let mut chunk = [0_u8; 16384];
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && !(received_krfr && received_state && received_studio) {
        host.tick(&mut bridge);
        match client.read(&mut chunk) {
            Ok(n) if n > 0 => rx_raw.extend_from_slice(&chunk[..n]),
            Ok(_) | Err(_) => {}
        }
        while rx_raw.len() >= 4 {
            let len = u32::from_le_bytes([rx_raw[0], rx_raw[1], rx_raw[2], rx_raw[3]]) as usize;
            if rx_raw.len() < 4 + len {
                break;
            }
            let op = rx_raw[4];
            let body = rx_raw[5..4 + len].to_vec();
            rx_raw.drain(..4 + len);
            if op == OP_SERVER_KRFR {
                let (_seq, w, h, rgba) = decode_rle_rgba_frame(&body).expect("valid KRFR");
                assert!(w >= 240 && h >= 200 && rgba.len() == usize::from(w) * usize::from(h) * 4);
                received_krfr = true;
            } else if op == OP_SERVER_JSON {
                let txt = String::from_utf8(body).expect("utf8 json");
                if txt.contains(r#""kind":"stateSync""#) {
                    received_state = true;
                }
                if txt.contains(r#""kind":"studioSync""#) {
                    received_studio = true;
                }
            }
        }
    }
    assert!(received_krfr, "expected KRFR packet");
    assert!(received_state, "expected stateSync JSON");
    assert!(received_studio, "expected studioSync JSON");

    // Send theme change, buffer update, switch target, and shutdown.
    client
        .write_all(&encode_framed_packet(
            OP_CMD_STUDIO_JSON,
            br#"{"cmd":"setTheme","slug":"tailwind"}"#,
        ))
        .expect("send setTheme");
    let path_str = common.to_string_lossy();
    let path_bytes = path_str.as_bytes();
    let mut upd = Vec::with_capacity(4 + path_bytes.len() + 32);
    upd.extend_from_slice(&(path_bytes.len() as u32).to_le_bytes());
    upd.extend_from_slice(path_bytes);
    upd.extend_from_slice(b"<div><span>live</span></div>");
    client
        .write_all(&encode_framed_packet(OP_CMD_BUFFER_UPDATE, &upd))
        .expect("send buffer update");
    client
        .write_all(&encode_framed_packet(
            OP_CMD_SWITCH_TARGET,
            main.to_string_lossy().as_bytes(),
        ))
        .expect("send switch target");
    client
        .write_all(&encode_framed_packet(OP_CMD_SHUTDOWN, &[]))
        .expect("send shutdown");

    for _ in 0..10 {
        host.tick(&mut bridge);
        if host.should_shutdown() {
            break;
        }
    }
    drop(read_packets(
        &mut client,
        Instant::now() + Duration::from_millis(50),
    ));
    assert!(host.should_shutdown(), "expected SHUTDOWN to stop loop");
}
