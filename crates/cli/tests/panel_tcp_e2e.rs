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
    let mut order = Vec::new();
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
                order.push("krfr");
            } else if op == OP_SERVER_JSON {
                let txt = String::from_utf8(body).expect("utf8 json");
                if txt.contains(r#""kind":"studioSync""#) {
                    received_studio = true;
                    order.push("studioSync");
                }
                if txt.contains(r#""kind":"stateSync""#) {
                    received_state = true;
                    order.push("stateSync");
                }
            }
        }
    }
    assert!(received_krfr, "expected KRFR packet");
    assert!(received_state, "expected stateSync JSON");
    assert!(received_studio, "expected studioSync JSON");
    assert_eq!(
        &order[..3],
        &["studioSync", "stateSync", "krfr"],
        "metadata must arrive before KRFR pixel frame: {order:?}"
    );
    assert_canvas_bg_and_krfr_dedupe(&mut host, &mut bridge, &mut client, &mut rx_raw);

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

fn extract_u16_field(json: &str, key: &str) -> Option<u16> {
    let needle = format!("\"{key}\":");
    let rest = json.split_once(&needle)?.1;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<u16>().ok()
}

#[test]
fn panel_tcp_hidpi_render_scale_keeps_state_sync_logical() {
    let root = repo_root();
    let color_well = root.join("crates/widgets/src/liquid_glass/color_well.htmlx");
    let args = ServeArgs {
        watch_path: color_well,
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
    client
        .write_all(&encode_framed_packet(
            OP_CMD_STUDIO_JSON,
            br#"{"cmd":"setRenderScale","scale":2.0}"#,
        ))
        .expect("send setRenderScale");

    let (mut krfr_dims, mut state_dims, mut studio_dims) = (None, None, None);
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline
        && (krfr_dims.is_none() || state_dims.is_none() || studio_dims.is_none())
    {
        host.tick(&mut bridge);
        for (op, body) in read_packets(
            &mut client,
            &mut rx_raw,
            Instant::now() + Duration::from_millis(20),
        ) {
            if op == OP_SERVER_KRFR {
                let (_seq, w, h, _rgba) = decode_rle_rgba_frame(&body).expect("valid KRFR");
                krfr_dims = Some((w, h));
            } else if op == OP_SERVER_JSON {
                let txt = String::from_utf8(body).expect("utf8 json");
                if txt.contains(r#""kind":"stateSync""#) {
                    state_dims = Some((
                        extract_u16_field(&txt, "width").expect("state width"),
                        extract_u16_field(&txt, "height").expect("state height"),
                    ));
                } else if txt.contains(r#""kind":"studioSync""#)
                    && txt.contains(r#""renderScale":2"#)
                {
                    let art = txt.split_once(r#""artboard":{"#).expect("artboard").1;
                    studio_dims = Some((
                        extract_u16_field(art, "width").expect("artboard width"),
                        extract_u16_field(art, "height").expect("artboard height"),
                    ));
                }
            }
        }
    }
    let (pw, ph) = krfr_dims.expect("expected HiDPI KRFR frame");
    let (sw, sh) = state_dims.expect("expected stateSync dims");
    let (lw, lh) = studio_dims.expect("expected studioSync artboard dims");
    assert_eq!((sw, sh), (lw, lh), "stateSync must report logical dims");
    assert!(
        pw >= lw * 2 - 1 && ph >= lh * 2 - 1,
        "KRFR must carry 2x physical pixels: got {pw}x{ph} for logical {lw}x{lh}"
    );
    let mut idle_krfr = 0usize;
    for _ in 0..5 {
        host.tick(&mut bridge);
        for (op, _) in read_packets(
            &mut client,
            &mut rx_raw,
            Instant::now() + Duration::from_millis(10),
        ) {
            if op == OP_SERVER_KRFR {
                idle_krfr += 1;
            }
        }
    }
    assert_eq!(
        idle_krfr, 0,
        "idle loop must emit zero duplicate KRFR frames"
    );
    client
        .write_all(&encode_framed_packet(OP_CMD_SHUTDOWN, &[]))
        .expect("send shutdown");
}

#[test]
fn panel_tcp_starts_on_syntax_error_and_recovers_without_exit() {
    let tmp = std::env::temp_dir().join(format!("krui_cli_diag_start_{}", std::process::id()));
    drop(std::fs::remove_dir_all(&tmp));
    std::fs::create_dir_all(&tmp).expect("mkdir tmp");
    let broken = tmp.join("broken.htmlx");
    std::fs::write(&broken, "<div><span>unclosed</div>").expect("write broken");
    let args = ServeArgs {
        watch_path: broken.clone(),
        port: 0,
        device_frame: None,
        theme: PreviewThemeChoice::None,
        backend: RenderBackendPreference::ForceTinySkia,
        extra_stylesheets: Vec::new(),
    };
    let mut bridge = PanelBridgeServer::bind(0).expect("bind loopback");
    let addr = bridge.local_addr();
    let mut host = StandalonePanelStudioHost::start(&args).expect("host must stay alive on error");
    let mut client = TcpStream::connect(addr).expect("connect client");
    client.set_nonblocking(true).expect("nonblocking client");
    let mut rx_raw = Vec::new();
    assert!(
        wait_for_json_packet(
            &mut host,
            &mut bridge,
            &mut client,
            &mut rx_raw,
            &[r#""kind":"compileError""#],
        ),
        "expected initial compileError broadcast on connect"
    );

    let path_str = broken.to_string_lossy();
    let path_bytes = path_str.as_bytes();
    let mut upd = Vec::with_capacity(4 + path_bytes.len() + 32);
    upd.extend_from_slice(&(path_bytes.len() as u32).to_le_bytes());
    upd.extend_from_slice(path_bytes);
    upd.extend_from_slice(b"<div>fixed</div>");
    client
        .write_all(&encode_framed_packet(OP_CMD_BUFFER_UPDATE, &upd))
        .expect("send valid buffer update");
    assert!(
        wait_for_json_packet(
            &mut host,
            &mut bridge,
            &mut client,
            &mut rx_raw,
            &[r#""kind":"compileOk""#],
        ),
        "expected recovery compileOk after buffer fix"
    );
    client
        .write_all(&encode_framed_packet(OP_CMD_SHUTDOWN, &[]))
        .expect("send shutdown");
    drop(std::fs::remove_dir_all(&tmp));
}

#[test]
fn panel_tcp_glassmorphism_guides_toggle_and_static_determinism() {
    use krui_cli::panel_codec::OP_CMD_SET_OVERLAY;
    let root = repo_root();
    for rel in [
        "crates/widgets/src/liquid_glass/color_well.htmlx",
        "apps/showcase/src/ui/pages/liquid_glass_page.htmlx",
    ] {
        let target = root.join(rel);
        let args = ServeArgs {
            watch_path: target,
            port: 0,
            device_frame: None,
            theme: PreviewThemeChoice::Auto,
            backend: RenderBackendPreference::Auto,
            extra_stylesheets: Vec::new(),
        };
        let mut bridge = PanelBridgeServer::bind(0).expect("bind loopback");
        let addr = bridge.local_addr();
        let mut host = StandalonePanelStudioHost::start(&args).expect("start glass host");
        let mut client = TcpStream::connect(addr).expect("connect client");
        client.set_nonblocking(true).expect("nonblocking client");
        let mut rx_raw = Vec::new();
        assert!(
            wait_for_json_packet(
                &mut host,
                &mut bridge,
                &mut client,
                &mut rx_raw,
                &[r#""kind":"stateSync""#, r#""guides":true"#],
            ),
            "expected guides:true by default for {rel}"
        );

        let mut off_body = vec![0_u8];
        off_body.extend_from_slice(b"guides");
        client
            .write_all(&encode_framed_packet(OP_CMD_SET_OVERLAY, &off_body))
            .expect("send guides off");
        assert!(
            wait_for_json_packet(
                &mut host,
                &mut bridge,
                &mut client,
                &mut rx_raw,
                &[r#""kind":"stateSync""#, r#""guides":false"#],
            ),
            "expected guides:false after toggle for {rel}"
        );

        // Request an explicit frame after toggling guides off (prior KRFR packets were drained above).
        client
            .write_all(&encode_framed_packet(
                krui_cli::panel_codec::OP_CMD_REFRESH,
                &[],
            ))
            .expect("send refresh for first frame");
        let mut first_rgba: Option<Vec<u8>> = None;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && first_rgba.is_none() {
            host.tick(&mut bridge);
            for (op, body) in read_packets(
                &mut client,
                &mut rx_raw,
                Instant::now() + Duration::from_millis(20),
            ) {
                if op == OP_SERVER_KRFR {
                    let (_seq, _w, _h, rgba) = decode_rle_rgba_frame(&body).expect("valid KRFR");
                    first_rgba = Some(rgba);
                }
            }
        }
        assert!(
            first_rgba.is_some(),
            "expected rendered KRFR frame for {rel}"
        );
        // Refresh must emit identical pixels deterministically for static Glassmorphism scenes.
        client
            .write_all(&encode_framed_packet(
                krui_cli::panel_codec::OP_CMD_REFRESH,
                &[],
            ))
            .expect("send refresh");
        let mut second_rgba: Option<Vec<u8>> = None;
        let deadline2 = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline2 && second_rgba.is_none() {
            host.tick(&mut bridge);
            for (op, body) in read_packets(
                &mut client,
                &mut rx_raw,
                Instant::now() + Duration::from_millis(20),
            ) {
                if op == OP_SERVER_KRFR {
                    let (_seq, _w, _h, rgba) = decode_rle_rgba_frame(&body).expect("valid KRFR");
                    second_rgba = Some(rgba);
                }
            }
        }
        assert_eq!(
            first_rgba, second_rgba,
            "consecutive static Glassmorphism frames must be byte-identical for {rel}"
        );

        let mut idle_krfr = 0usize;
        for _ in 0..5 {
            host.tick(&mut bridge);
            for (op, _) in read_packets(
                &mut client,
                &mut rx_raw,
                Instant::now() + Duration::from_millis(10),
            ) {
                if op == OP_SERVER_KRFR {
                    idle_krfr += 1;
                }
            }
        }
        assert_eq!(
            idle_krfr, 0,
            "idle Glassmorphism loop must emit 0 KRFR for {rel}"
        );
        client
            .write_all(&encode_framed_packet(OP_CMD_SHUTDOWN, &[]))
            .expect("send shutdown");
    }
}

#[test]
fn panel_tcp_renders_theme_checker_and_overrides_solid_custom_bg_pixels() {
    let root = repo_root();
    for (rel, expected) in [
        (
            "crates/widgets/src/standard/checkbox_field.htmlx",
            [0xf3, 0xee, 0xf8, 255],
        ),
        (
            "crates/widgets/src/liquid_glass/color_well.htmlx",
            [0xe6, 0xee, 0xfc, 255],
        ),
    ] {
        let args = ServeArgs {
            watch_path: root.join(rel),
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

        let checker_px = wait_for_krfr_corner(&mut host, &mut bridge, &mut client, &mut rx_raw)
            .expect("initial checker KRFR");
        assert_eq!(
            checker_px, expected,
            "default Checker corner pixel must match theme palette for {rel}, got {checker_px:?}"
        );

        client
            .write_all(&encode_framed_packet(
                OP_CMD_STUDIO_JSON,
                br##"{"cmd":"setCanvasBg","bg":"#1a2b3c"}"##,
            ))
            .expect("send custom bg");
        let (saw_sync, custom_px) = wait_for_studio_sync_and_krfr_corner(
            &mut host,
            &mut bridge,
            &mut client,
            &mut rx_raw,
            &[
                r#""kind":"studioSync""#,
                r##""canvasBackground":"#1a2b3c""##,
                r#""effectiveColorScheme":"dark""#,
            ],
        );
        assert!(
            saw_sync,
            "dark custom bg must report effectiveColorScheme=dark for {rel}"
        );
        let custom_px = custom_px.expect("custom bg KRFR");
        assert_eq!(
            custom_px,
            [0x1a, 0x2b, 0x3c, 255],
            "custom bg corner pixel must override theme surface for {rel}, got {custom_px:?}"
        );
        client
            .write_all(&encode_framed_packet(OP_CMD_SHUTDOWN, &[]))
            .expect("send shutdown");
    }
}

fn wait_for_studio_sync_and_krfr_corner(
    host: &mut StandalonePanelStudioHost,
    bridge: &mut PanelBridgeServer,
    client: &mut TcpStream,
    rx_raw: &mut Vec<u8>,
    required_json: &[&str],
) -> (bool, Option<[u8; 4]>) {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut saw_sync = false;
    let mut corner = None;
    while Instant::now() < deadline && (!saw_sync || corner.is_none()) {
        host.tick(bridge);
        for (op, body) in read_packets(client, rx_raw, Instant::now() + Duration::from_millis(20)) {
            if op == OP_SERVER_JSON {
                if let Ok(txt) = std::str::from_utf8(&body)
                    && required_json.iter().all(|needle| txt.contains(needle))
                {
                    saw_sync = true;
                }
            } else if op == OP_SERVER_KRFR
                && let Ok((_seq, _w, _h, rgba)) = decode_rle_rgba_frame(&body)
                && rgba.len() >= 4
            {
                corner = Some([rgba[0], rgba[1], rgba[2], rgba[3]]);
            }
        }
    }
    (saw_sync, corner)
}

fn assert_canvas_bg_and_krfr_dedupe(
    host: &mut StandalonePanelStudioHost,
    bridge: &mut PanelBridgeServer,
    client: &mut TcpStream,
    rx_raw: &mut Vec<u8>,
) {
    assert_eq!(
        client
            .write_all(&encode_framed_packet(
                OP_CMD_STUDIO_JSON,
                br##"{"cmd":"setCanvasBg","bg":"#1a2b3c"}"##,
            ))
            .map_err(|e| e.to_string()),
        Ok(())
    );
    assert!(
        wait_for_json_packet(
            host,
            bridge,
            client,
            rx_raw,
            &[
                r#""kind":"studioSync""#,
                r##""canvasBackground":"#1a2b3c""##
            ],
        ),
        "expected studioSync with custom canvasBackground"
    );
    let mut dup_krfr = 0usize;
    assert_eq!(
        client
            .write_all(&encode_framed_packet(
                OP_CMD_STUDIO_JSON,
                br#"{"cmd":"requestSync"}"#,
            ))
            .map_err(|e| e.to_string()),
        Ok(())
    );
    let dedupe_deadline = Instant::now() + Duration::from_millis(200);
    while Instant::now() < dedupe_deadline {
        host.tick(bridge);
        for (op, _) in read_packets(client, rx_raw, Instant::now() + Duration::from_millis(15)) {
            if op == OP_SERVER_KRFR {
                dup_krfr += 1;
            }
        }
    }
    assert_eq!(
        dup_krfr, 0,
        "requestSync with unchanged pixels must skip duplicate KRFR"
    );
}

fn wait_for_krfr_corner(
    host: &mut StandalonePanelStudioHost,
    bridge: &mut PanelBridgeServer,
    client: &mut TcpStream,
    rx_raw: &mut Vec<u8>,
) -> Option<[u8; 4]> {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        host.tick(bridge);
        for (op, body) in read_packets(client, rx_raw, Instant::now() + Duration::from_millis(20)) {
            if op == OP_SERVER_KRFR
                && let Ok((_seq, _w, _h, rgba)) = decode_rle_rgba_frame(&body)
                && rgba.len() >= 4
            {
                return Some([rgba[0], rgba[1], rgba[2], rgba[3]]);
            }
        }
    }
    None
}
