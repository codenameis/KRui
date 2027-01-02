//! Zero-dependency JSON formatters for `stateSync`, diagnostics, and source-navigation packets.

use krui_preview::{PanelFrameState, PreviewDiagnostic};

#[must_use]
pub fn json_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

#[must_use]
pub fn finite_f32(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

#[must_use]
pub fn format_state_sync_json(state: &PanelFrameState) -> String {
    let frame_json = state.device_frame_code.as_deref().map_or_else(
        || "null".to_string(),
        |s| format!(r#""{}""#, json_escape(s)),
    );
    let caret_json = match state.caret_rect {
        Some((x, y, w, h)) => format!(
            "[{:.2},{:.2},{:.2},{:.2}]",
            finite_f32(x),
            finite_f32(y),
            finite_f32(w),
            finite_f32(h)
        ),
        None => "null".to_string(),
    };
    format!(
        concat!(
            r#"{{"kind":"stateSync","seq":{},"width":{},"height":{},"backend":"{}","#,
            r#""theme":"{}","deviceFrame":{},"overlays":{{"relayout":{},"fps":{},"hit":{},"guides":{}}},"#,
            r#""nodeCount":{},"relayoutPasses":{},"reloadCount":{},"frameUs":{},"#,
            r#""cursor":"{}","imeFocused":{},"isPassword":{},"caretRect":{}}}"#
        ),
        state.seq,
        state.width,
        state.height,
        json_escape(&state.backend_name),
        json_escape(&state.theme_code),
        frame_json,
        state.overlays.relayout(),
        state.overlays.fps(),
        state.overlays.hit(),
        state.overlays.guides(),
        state.node_count,
        state.relayout_passes,
        state.reload_count,
        state.frame_us,
        json_escape(&state.cursor_kind),
        state.ime_focused,
        state.is_password,
        caret_json
    )
}

#[must_use]
pub fn format_compile_ok_json(file: &str, bytes: usize) -> String {
    format!(
        r#"{{"kind":"compileOk","file":"{}","bytes":{}}}"#,
        json_escape(file),
        bytes
    )
}

#[must_use]
pub fn format_compile_error_json(diag: &PreviewDiagnostic) -> String {
    format!(
        r#"{{"kind":"compileError","file":"{}","line":{},"column":{},"message":"{}"}}"#,
        json_escape(&diag.file),
        diag.line,
        diag.column,
        json_escape(&diag.message)
    )
}

#[must_use]
pub fn format_jump_to_source_json(
    file: &str,
    line: u32,
    column: u32,
    end_line: u32,
    end_column: u32,
) -> String {
    format!(
        r#"{{"kind":"jumpToSource","file":"{}","line":{},"column":{},"endLine":{},"endColumn":{}}}"#,
        json_escape(file),
        line,
        column,
        end_line,
        end_column
    )
}
