//! End-to-end stdio JSON-RPC 2.0 test spawning the real `krui lsp` binary.
#![cfg(test)]

use krui_cli::lsp_json::{parse_json, path_to_file_uri, read_lsp_message, write_lsp_message};
use std::fs;
use std::io::{BufReader, BufWriter};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("krui_lsp_e2e_{}_{seq}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl std::ops::Deref for TempDir {
    type Target = std::path::Path;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.0));
    }
}

fn temp_lsp_dir() -> TempDir {
    TempDir::new()
}

fn read_until_id(
    reader: &mut BufReader<std::process::ChildStdout>,
    target_id: u64,
) -> krui_cli::lsp_json::JsonValue {
    loop {
        let raw = read_lsp_message(reader)
            .expect("read frame")
            .expect("unexpected EOF waiting for response");
        let val = parse_json(&raw).expect("parse json");
        if val.get("id").and_then(|v| v.as_u32()) == Some(u32::try_from(target_id).unwrap()) {
            return val;
        }
    }
}

fn read_diagnostics_notif(
    reader: &mut BufReader<std::process::ChildStdout>,
) -> krui_cli::lsp_json::JsonValue {
    loop {
        let raw = read_lsp_message(reader)
            .expect("read frame")
            .expect("unexpected EOF waiting for diagnostics");
        let val = parse_json(&raw).expect("parse json");
        if val.get("method").and_then(|v| v.as_str()) == Some("textDocument/publishDiagnostics") {
            return val;
        }
    }
}

fn send_did_open(
    stdin: &mut BufWriter<std::process::ChildStdin>,
    uri: &str,
    lang: &str,
    text: &str,
) {
    let escaped = krui_cli::panel_json::json_escape(text);
    write_lsp_message(
        stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{uri}","languageId":"{lang}","version":1,"text":"{escaped}"}}}}}}"#
        ),
    )
    .expect("send didOpen");
}

#[test]
fn lsp_stdio_serves_diagnostics_intel_and_revalidates_on_rs_change() {
    let dir = temp_fixture();
    let htmlx_path = dir.join("counter.htmlx");
    let rs_path = dir.join("counter.rs");
    let css_path = dir.join("counter.css");
    let htmlx_src =
        "<div class=\"cardz\"><span>{title}</span><button @click={inc}>+</button></div>";
    let rs_src = r#"
#[derive(Widget)]
pub struct Counter {
    count: i32,
}
impl Counter {
    fn inc(&mut self) {}
}
"#;
    let css_src = ".card { padding: 8px; }";
    fs::write(&htmlx_path, htmlx_src).expect("write htmlx");
    fs::write(&rs_path, rs_src).expect("write rs");
    fs::write(&css_path, css_src).expect("write css");

    let mut child = Command::new(env!("CARGO_BIN_EXE_krui"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn krui lsp");
    let mut stdin = BufWriter::new(child.stdin.take().expect("stdin"));
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));

    let (htmlx_uri, rs_uri, root_uri) = (
        path_to_file_uri(&htmlx_path),
        path_to_file_uri(&rs_path),
        path_to_file_uri(&dir),
    );

    // 1. initialize
    write_lsp_message(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"rootUri":"{root_uri}","capabilities":{{}}}}}}"#
        ),
    )
    .expect("send initialize");
    let init_res = read_until_id(&mut stdout, 1);
    assert!(
        init_res
            .get("result")
            .and_then(|r| r.get("capabilities"))
            .and_then(|c| c.get("completionProvider"))
            .is_some()
    );
    write_lsp_message(
        &mut stdin,
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
    )
    .expect("send initialized");

    // 2. didOpen htmlx -> expect missing `title` Error
    send_did_open(&mut stdin, &htmlx_uri, "htmlx", htmlx_src);
    let diag1 = read_diagnostics_notif(&mut stdout);
    let diags1 = diag1
        .get("params")
        .and_then(|p| p.get("diagnostics"))
        .and_then(|d| d.as_array())
        .expect("diag array");
    assert_eq!(diags1.len(), 1);
    assert_eq!(
        diags1[0].get("code").and_then(|v| v.as_str()),
        Some("unknown-field")
    );

    // 3. didChange sibling .rs to add `title: Prop<String>` -> auto-republish clears error and emits CSS Warning!
    let updated_rs = r#"
#[derive(Widget)]
pub struct Counter {
    count: i32,
    title: Prop<String>,
}
impl Counter {
    fn inc(&mut self) {}
}
"#;
    send_did_open(&mut stdin, &rs_uri, "rust", updated_rs);
    let diag2 = read_diagnostics_notif(&mut stdout);
    let diags2 = diag2
        .get("params")
        .and_then(|p| p.get("diagnostics"))
        .and_then(|d| d.as_array())
        .expect("diag2 array");
    assert!(
        diags2
            .iter()
            .any(|d| d.get("severity").and_then(|s| s.as_u32()) == Some(2)
                && d.get("code").and_then(|c| c.as_str()) == Some("unknown-css-class")),
        "expected Warning for .cardz typo, got {diags2:?}"
    );
    assert!(
        !diags2
            .iter()
            .any(|d| d.get("severity").and_then(|s| s.as_u32()) == Some(1)),
        "expected no Error after adding title, got {diags2:?}"
    );

    // 4. completion, hover, definition, codeAction, krui/widgetCatalog
    assert_lsp_intel_queries(&mut stdin, &mut stdout, &htmlx_uri);

    // 5. shutdown + exit -> exit code 0
    write_lsp_message(
        &mut stdin,
        r#"{"jsonrpc":"2.0","id":7,"method":"shutdown","params":null}"#,
    )
    .expect("send shutdown");
    let shut = read_until_id(&mut stdout, 7);
    assert_eq!(
        shut.get("result"),
        Some(&krui_cli::lsp_json::JsonValue::Null)
    );
    write_lsp_message(
        &mut stdin,
        r#"{"jsonrpc":"2.0","method":"exit","params":null}"#,
    )
    .expect("send exit");
    let status = child.wait().expect("wait child");
    assert!(status.success(), "expected exit 0, got {status}");
}

fn assert_lsp_intel_queries(
    stdin: &mut BufWriter<std::process::ChildStdin>,
    stdout: &mut BufReader<std::process::ChildStdout>,
    htmlx_uri: &str,
) {
    write_lsp_message(
        stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":2,"method":"textDocument/completion","params":{{"textDocument":{{"uri":"{htmlx_uri}"}},"position":{{"line":0,"character":26}}}}}}"#
        ),
    )
    .expect("send completion");
    let comp = read_until_id(stdout, 2);
    let items = comp
        .get("result")
        .and_then(|r| r.get("items"))
        .and_then(|i| i.as_array())
        .expect("completion items");
    assert!(
        items
            .iter()
            .any(|i| i.get("label").and_then(|l| l.as_str()) == Some("title"))
    );

    write_lsp_message(
        stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":3,"method":"textDocument/hover","params":{{"textDocument":{{"uri":"{htmlx_uri}"}},"position":{{"line":0,"character":28}}}}}}"#
        ),
    )
    .expect("send hover");
    let hover = read_until_id(stdout, 3);
    assert!(
        hover
            .get("result")
            .and_then(|r| r.get("contents"))
            .and_then(|c| c.get("value"))
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.contains("Prop<String>"))
    );

    write_lsp_message(
        stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":4,"method":"textDocument/definition","params":{{"textDocument":{{"uri":"{htmlx_uri}"}},"position":{{"line":0,"character":28}}}}}}"#
        ),
    )
    .expect("send definition");
    let def = read_until_id(stdout, 4);
    assert!(
        def.get("result")
            .and_then(|r| r.get("uri"))
            .and_then(|u| u.as_str())
            .is_some_and(|u| u.ends_with("counter.rs"))
    );

    write_lsp_message(
        stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":5,"method":"textDocument/codeAction","params":{{"textDocument":{{"uri":"{htmlx_uri}"}},"range":{{"start":{{"line":0,"character":12}},"end":{{"line":0,"character":17}}}},"context":{{"diagnostics":[]}}}}}}"#
        ),
    )
    .expect("send codeAction");
    let actions = read_until_id(stdout, 5);
    assert!(
        actions
            .get("result")
            .and_then(|r| r.as_array())
            .is_some_and(|arr| arr.iter().any(|a| a
                .get("title")
                .and_then(|t| t.as_str())
                .is_some_and(|s| s.contains("card"))))
    );

    write_lsp_message(
        stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":6,"method":"krui/widgetCatalog","params":{{"textDocument":{{"uri":"{htmlx_uri}"}}}}}}"#
        ),
    )
    .expect("send widgetCatalog");
    let catalog = read_until_id(stdout, 6);
    assert!(
        catalog
            .get("result")
            .and_then(|r| r.as_array())
            .is_some_and(|arr| arr
                .iter()
                .any(|c| c.get("tag").and_then(|t| t.as_str()) == Some("counter")))
    );
}

fn temp_fixture() -> TempDir {
    temp_lsp_dir()
}
