//! Length-prefixed TCP packet codec matching `editors/vscode-krui/src/panel_protocol.js` 1-to-1.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;

/// Maximum permitted `[u32 LE body_len]` packet size across the IDE panel TCP bridge (32 MiB).
pub const MAX_PANEL_PACKET_BYTES: usize = 32 * 1024 * 1024;
const MAX_RX_BUFFER_BYTES: usize = MAX_PANEL_PACKET_BYTES + 4;
const MAX_TX_BACKLOG_BYTES: usize = 4 * MAX_PANEL_PACKET_BYTES;
/// Server -> Editor opcode carrying raw `"KRFR"` binary RLE framebuffer bytes.
pub const OP_SERVER_KRFR: u8 = 0x01;
/// Server -> Editor opcode carrying UTF-8 JSON control/state/diagnostic messages.
pub const OP_SERVER_JSON: u8 = 0x02;

pub const OP_CMD_REFRESH: u8 = 0x01;
pub const OP_CMD_RESIZE: u8 = 0x02;
pub const OP_CMD_POINTER_DOWN: u8 = 0x03;
pub const OP_CMD_POINTER_MOVE: u8 = 0x04;
pub const OP_CMD_POINTER_UP: u8 = 0x05;
pub const OP_CMD_POINTER_LEAVE: u8 = 0x06;
pub const OP_CMD_WHEEL: u8 = 0x07;
pub const OP_CMD_KEY_DOWN: u8 = 0x08;
pub const OP_CMD_IME_PREEDIT: u8 = 0x09;
pub const OP_CMD_IME_COMMIT: u8 = 0x0a;
pub const OP_CMD_SET_COLOR_SCHEME: u8 = 0x0b;
pub const OP_CMD_SET_DEVICE_FRAME: u8 = 0x0c;
pub const OP_CMD_SET_OVERLAY: u8 = 0x0d;
pub const OP_CMD_RESTART: u8 = 0x0e;
pub const OP_CMD_INSPECT_CLICK: u8 = 0x0f;
pub const OP_CMD_BUFFER_UPDATE: u8 = 0x10;
pub const OP_CMD_BUFFER_SAVED: u8 = 0x11;
pub const OP_CMD_STUDIO_JSON: u8 = 0x12;
pub const OP_CMD_SWITCH_TARGET: u8 = 0x13;
pub const OP_CMD_SHUTDOWN: u8 = 0xff;

/// Decoded command received from an IDE panel client.
#[derive(Clone, Debug, PartialEq)]
pub enum PanelEditorCmd {
    Refresh,
    Resize {
        width: u16,
        height: u16,
    },
    PointerDown {
        x: f32,
        y: f32,
        button: u8,
        mods: u8,
        time_ms: u64,
    },
    PointerMove {
        x: f32,
        y: f32,
    },
    PointerUp {
        x: f32,
        y: f32,
    },
    PointerLeave,
    Wheel {
        x: f32,
        y: f32,
        delta_y: f32,
    },
    KeyDown {
        key: String,
        mods: u8,
    },
    ImePreedit {
        text: String,
        cursor_start: usize,
        cursor_end: usize,
    },
    ImeCommit {
        text: String,
    },
    SetColorScheme(String),
    SetDeviceFrame(String),
    SetOverlay {
        slug: String,
        enabled: bool,
    },
    Restart,
    InspectClick {
        x: f32,
        y: f32,
    },
    BufferUpdate {
        file_path: String,
        content: String,
    },
    BufferSaved {
        file_path: String,
    },
    StudioJson(String),
    SwitchTarget(String),
    Shutdown,
}

#[must_use]
pub fn encode_framed_packet(opcode: u8, body: &[u8]) -> Vec<u8> {
    let body_len = u32::try_from(1_usize.saturating_add(body.len())).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(5_usize.saturating_add(body.len()));
    out.extend_from_slice(&body_len.to_le_bytes());
    out.push(opcode);
    out.extend_from_slice(body);
    out
}

#[must_use]
pub fn encode_krfr_packet(krfr_bytes: &[u8]) -> Vec<u8> {
    encode_framed_packet(OP_SERVER_KRFR, krfr_bytes)
}

#[must_use]
pub fn encode_json_packet(json: &str) -> Vec<u8> {
    encode_framed_packet(OP_SERVER_JSON, json.as_bytes())
}

/// Non-blocking TCP connection wrapper handling incremental length-prefixed framing.
pub struct PanelSocketConn {
    stream: TcpStream,
    rx_buf: Vec<u8>,
    tx_queue: VecDeque<u8>,
    closed: bool,
}

impl PanelSocketConn {
    pub fn new(stream: TcpStream) -> Result<Self, std::io::Error> {
        stream.set_nonblocking(true)?;
        stream.set_nodelay(true)?;
        Ok(Self {
            stream,
            rx_buf: Vec::new(),
            tx_queue: VecDeque::new(),
            closed: false,
        })
    }

    #[must_use]
    pub const fn is_closed(&self) -> bool {
        self.closed
    }

    pub fn flush_tx(&mut self) -> bool {
        if self.closed {
            return false;
        }
        while !self.tx_queue.is_empty() {
            let (front, _) = self.tx_queue.as_slices();
            let chunk = if front.is_empty() {
                self.tx_queue.as_slices().1
            } else {
                front
            };
            match self.stream.write(chunk) {
                Ok(0) => {
                    self.closed = true;
                    self.tx_queue.clear();
                    return false;
                }
                Ok(n) => {
                    self.tx_queue.drain(..n);
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => return true,
                Err(_) => {
                    self.closed = true;
                    self.tx_queue.clear();
                    return false;
                }
            }
        }
        true
    }

    pub fn write_packet(&mut self, packet: &[u8]) -> bool {
        if self.closed {
            return false;
        }
        if self.tx_queue.len().saturating_add(packet.len()) > MAX_TX_BACKLOG_BYTES {
            self.closed = true;
            self.tx_queue.clear();
            return false;
        }
        self.tx_queue.extend(packet.iter().copied());
        self.flush_tx()
    }

    pub fn drain_commands(&mut self) -> Vec<PanelEditorCmd> {
        let mut tmp = [0_u8; 8192];
        loop {
            if self.rx_buf.len() >= MAX_RX_BUFFER_BYTES {
                break;
            }
            let max_read = (MAX_RX_BUFFER_BYTES - self.rx_buf.len()).min(tmp.len());
            match self.stream.read(&mut tmp[..max_read]) {
                Ok(0) => {
                    self.closed = true;
                    break;
                }
                Ok(n) => self.rx_buf.extend_from_slice(&tmp[..n]),
                Err(err) if err.kind() == ErrorKind::WouldBlock => break,
                Err(_) => {
                    self.closed = true;
                    break;
                }
            }
        }
        let mut out = Vec::new();
        let mut cursor = 0_usize;
        while self.rx_buf.len().saturating_sub(cursor) >= 4 {
            let hdr = &self.rx_buf[cursor..cursor + 4];
            let body_len = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
            if !(1..=MAX_PANEL_PACKET_BYTES).contains(&body_len) {
                self.closed = true;
                self.rx_buf.clear();
                return out;
            }
            let frame_len = 4 + body_len;
            if self.rx_buf.len().saturating_sub(cursor) < frame_len {
                break;
            }
            let opcode = self.rx_buf[cursor + 4];
            let payload = &self.rx_buf[cursor + 5..cursor + frame_len];
            if let Some(cmd) = decode_editor_cmd(opcode, payload) {
                out.push(cmd);
            }
            cursor += frame_len;
        }
        if cursor > 0 {
            self.rx_buf.drain(..cursor);
        } else if self.rx_buf.len() >= MAX_RX_BUFFER_BYTES {
            self.closed = true;
            self.rx_buf.clear();
        }
        out
    }
}

fn read_f32_le(b: &[u8], off: usize) -> f32 {
    b.get(off..off + 4)
        .and_then(|s| s.try_into().ok())
        .map_or(0.0, f32::from_le_bytes)
}

fn read_u32_le(b: &[u8], off: usize) -> u32 {
    b.get(off..off + 4)
        .and_then(|s| s.try_into().ok())
        .map_or(0, u32::from_le_bytes)
}

fn read_u16_le(b: &[u8], off: usize) -> u16 {
    b.get(off..off + 2)
        .and_then(|s| s.try_into().ok())
        .map_or(0, u16::from_le_bytes)
}

fn read_u64_le(b: &[u8], off: usize) -> u64 {
    b.get(off..off + 8)
        .and_then(|s| s.try_into().ok())
        .map_or(0, u64::from_le_bytes)
}

fn decode_editor_cmd(opcode: u8, payload: &[u8]) -> Option<PanelEditorCmd> {
    match opcode {
        OP_CMD_REFRESH => Some(PanelEditorCmd::Refresh),
        OP_CMD_RESIZE if payload.len() >= 4 => Some(PanelEditorCmd::Resize {
            width: read_u16_le(payload, 0),
            height: read_u16_le(payload, 2),
        }),
        OP_CMD_POINTER_DOWN if payload.len() >= 18 => {
            let x = read_f32_le(payload, 0);
            let y = read_f32_le(payload, 4);
            (x.is_finite() && y.is_finite()).then_some(PanelEditorCmd::PointerDown {
                x,
                y,
                button: payload[8],
                mods: payload[9],
                time_ms: read_u64_le(payload, 10),
            })
        }
        OP_CMD_POINTER_MOVE if payload.len() >= 8 => {
            let x = read_f32_le(payload, 0);
            let y = read_f32_le(payload, 4);
            (x.is_finite() && y.is_finite()).then_some(PanelEditorCmd::PointerMove { x, y })
        }
        OP_CMD_POINTER_UP if payload.len() >= 8 => {
            let x = read_f32_le(payload, 0);
            let y = read_f32_le(payload, 4);
            (x.is_finite() && y.is_finite()).then_some(PanelEditorCmd::PointerUp { x, y })
        }
        OP_CMD_POINTER_LEAVE => Some(PanelEditorCmd::PointerLeave),
        OP_CMD_WHEEL if payload.len() >= 12 => {
            let x = read_f32_le(payload, 0);
            let y = read_f32_le(payload, 4);
            let delta_y = read_f32_le(payload, 8);
            (x.is_finite() && y.is_finite() && delta_y.is_finite())
                .then_some(PanelEditorCmd::Wheel { x, y, delta_y })
        }
        OP_CMD_KEY_DOWN if !payload.is_empty() => Some(PanelEditorCmd::KeyDown {
            mods: payload[0],
            key: String::from_utf8_lossy(&payload[1..]).into_owned(),
        }),
        OP_CMD_IME_PREEDIT if payload.len() >= 8 => Some(PanelEditorCmd::ImePreedit {
            cursor_start: read_u32_le(payload, 0) as usize,
            cursor_end: read_u32_le(payload, 4) as usize,
            text: String::from_utf8_lossy(&payload[8..]).into_owned(),
        }),
        OP_CMD_IME_COMMIT => Some(PanelEditorCmd::ImeCommit {
            text: String::from_utf8_lossy(payload).into_owned(),
        }),
        OP_CMD_SET_COLOR_SCHEME => Some(PanelEditorCmd::SetColorScheme(
            String::from_utf8_lossy(payload).into_owned(),
        )),
        OP_CMD_SET_DEVICE_FRAME => Some(PanelEditorCmd::SetDeviceFrame(
            String::from_utf8_lossy(payload).into_owned(),
        )),
        OP_CMD_SET_OVERLAY if !payload.is_empty() => Some(PanelEditorCmd::SetOverlay {
            enabled: payload[0] != 0,
            slug: String::from_utf8_lossy(&payload[1..]).into_owned(),
        }),
        OP_CMD_RESTART => Some(PanelEditorCmd::Restart),
        OP_CMD_INSPECT_CLICK if payload.len() >= 8 => {
            let x = read_f32_le(payload, 0);
            let y = read_f32_le(payload, 4);
            (x.is_finite() && y.is_finite()).then_some(PanelEditorCmd::InspectClick { x, y })
        }
        OP_CMD_BUFFER_UPDATE if payload.len() >= 4 => {
            let path_len = read_u32_le(payload, 0) as usize;
            let rest = payload.get(4..)?;
            let path_bytes = rest.get(..path_len)?;
            let content_bytes = rest.get(path_len..)?;
            Some(PanelEditorCmd::BufferUpdate {
                file_path: String::from_utf8_lossy(path_bytes).into_owned(),
                content: String::from_utf8_lossy(content_bytes).into_owned(),
            })
        }
        OP_CMD_BUFFER_SAVED => Some(PanelEditorCmd::BufferSaved {
            file_path: String::from_utf8_lossy(payload).into_owned(),
        }),
        OP_CMD_STUDIO_JSON => Some(PanelEditorCmd::StudioJson(
            String::from_utf8_lossy(payload).into_owned(),
        )),
        OP_CMD_SWITCH_TARGET => Some(PanelEditorCmd::SwitchTarget(
            String::from_utf8_lossy(payload).into_owned(),
        )),
        OP_CMD_SHUTDOWN => Some(PanelEditorCmd::Shutdown),
        _ => None,
    }
}
