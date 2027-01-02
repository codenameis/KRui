//! Non-blocking loopback TCP bridge multiplexing `"KRFR"` frames and JSON studio messages.

use crate::panel_codec::{PanelEditorCmd, PanelSocketConn, encode_json_packet, encode_krfr_packet};
use crate::panel_json::{
    format_compile_error_json, format_compile_ok_json, format_jump_to_source_json,
    format_state_sync_json,
};
use crate::panel_studio_json::format_studio_sync_json;
use krui_preview::{PanelFrameState, PreviewDiagnostic, StudioSnapshot};
use std::io::ErrorKind;
use std::net::{SocketAddr, TcpListener};

const MAX_PANEL_CLIENTS: usize = 8;

/// Loopback TCP server accepting VS Code webview host connections.
pub struct PanelBridgeServer {
    listener: TcpListener,
    addr: SocketAddr,
    clients: Vec<PanelSocketConn>,
    accepted_total: u64,
}

impl PanelBridgeServer {
    pub fn bind(port: u16) -> Result<Self, std::io::Error> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        Ok(Self {
            listener,
            addr,
            clients: Vec::new(),
            accepted_total: 0,
        })
    }

    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    #[must_use]
    pub fn has_clients(&self) -> bool {
        !self.clients.is_empty()
    }

    #[must_use]
    pub fn client_count(&self) -> usize {
        self.clients.len()
    }

    #[must_use]
    pub const fn accepted_total(&self) -> u64 {
        self.accepted_total
    }

    /// Accepts new clients and drains all decoded editor commands across connected sockets.
    pub fn poll_commands(&mut self) -> Vec<PanelEditorCmd> {
        while self.clients.len() < MAX_PANEL_CLIENTS {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Ok(conn) = PanelSocketConn::new(stream) {
                        self.clients.push(conn);
                        self.accepted_total = self.accepted_total.saturating_add(1);
                    }
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
        let mut cmds = Vec::new();
        for client in &mut self.clients {
            let _ = client.flush_tx();
            cmds.extend(client.drain_commands());
        }
        self.clients.retain(|c| !c.is_closed());
        cmds
    }

    pub fn broadcast_krfr(&mut self, krfr_bytes: &[u8]) {
        self.broadcast_raw(&encode_krfr_packet(krfr_bytes));
    }

    pub fn broadcast_state_sync(&mut self, state: &PanelFrameState) {
        self.broadcast_raw(&encode_json_packet(&format_state_sync_json(state)));
    }

    pub fn broadcast_studio_sync(&mut self, snap: &StudioSnapshot) {
        self.broadcast_raw(&encode_json_packet(&format_studio_sync_json(snap)));
    }

    pub fn broadcast_compile_ok(&mut self, file: &str, bytes: usize) {
        self.broadcast_raw(&encode_json_packet(&format_compile_ok_json(file, bytes)));
    }

    pub fn broadcast_compile_error(&mut self, diag: &PreviewDiagnostic) {
        self.broadcast_raw(&encode_json_packet(&format_compile_error_json(diag)));
    }

    pub fn broadcast_jump_to_source(
        &mut self,
        file: &str,
        line: u32,
        column: u32,
        end_line: u32,
        end_column: u32,
    ) {
        self.broadcast_raw(&encode_json_packet(&format_jump_to_source_json(
            file, line, column, end_line, end_column,
        )));
    }

    fn broadcast_raw(&mut self, packet: &[u8]) {
        self.clients.retain_mut(|c| c.write_packet(packet));
    }
}
