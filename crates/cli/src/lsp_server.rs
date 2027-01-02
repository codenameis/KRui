//! Zero-dependency stdio JSON-RPC 2.0 LSP server (`krui lsp`) powered by `krui-preview`.

use crate::lsp_json::{
    JsonValue, file_uri_to_path, format_code_actions, format_completion_list, format_definition,
    format_hover, format_initialize_result, format_publish_diagnostics, format_rpc_error,
    format_rpc_result, format_widget_catalog, parse_json, read_lsp_message, write_lsp_message,
};
use krui_preview::{
    IntelPosition, VirtualBufferMap, WorkspaceIntelCache, analyze_document, code_actions_at,
    complete_at, definition_at, find_workspace_root, hover_at, list_widget_catalog,
    normalize_path_key, read_with_virtual,
};
use std::collections::BTreeMap;
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

/// Stateful LSP 3.17 server session backed by an in-memory virtual buffer overlay.
#[derive(Default)]
pub struct LspServer {
    workspace_root: Option<PathBuf>,
    vbufs: VirtualBufferMap,
    open_htmlx: BTreeMap<String, (String, PathBuf)>,
    cache: WorkspaceIntelCache,
    shutdown_requested: bool,
}

/// Runs `krui lsp` on locked stdio streams. Returns `Ok(true)` after clean `shutdown` + `exit`.
pub fn run_lsp_stdio() -> Result<bool, String> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = BufWriter::new(stdout.lock());
    let mut server = LspServer::default();
    while let Some(raw) =
        read_lsp_message(&mut reader).map_err(|err| format!("failed reading LSP frame: {err}"))?
    {
        let msg = match parse_json(&raw) {
            Ok(v) => v,
            Err(err) => {
                eprintln!("[krui lsp] ignoring malformed JSON: {err}");
                continue;
            }
        };
        let should_exit = server
            .handle_message(&msg, &mut writer)
            .map_err(|err| format!("failed writing LSP frame: {err}"))?;
        if should_exit {
            return Ok(server.shutdown_requested);
        }
    }
    Ok(server.shutdown_requested)
}

impl LspServer {
    /// Handles a single decoded JSON-RPC message. Returns `true` when `exit` is received.
    pub fn handle_message(&mut self, msg: &JsonValue, out: &mut impl Write) -> io::Result<bool> {
        let Some(method) = msg.get("method").and_then(JsonValue::as_str) else {
            return Ok(false);
        };
        let id = msg.get("id");
        let params = msg.get("params");

        match method {
            "initialize" => {
                self.workspace_root = params.and_then(extract_root_path);
                if let Some(id_val) = id {
                    write_lsp_message(
                        out,
                        &format_rpc_result(&id_val.to_id_json(), &format_initialize_result()),
                    )?;
                }
            }
            "initialized" => {}
            "shutdown" => {
                self.shutdown_requested = true;
                if let Some(id_val) = id {
                    write_lsp_message(out, &format_rpc_result(&id_val.to_id_json(), "null"))?;
                }
            }
            "exit" => return Ok(true),
            "textDocument/didOpen" => self.handle_did_open(params, out)?,
            "textDocument/didChange" => self.handle_did_change(params, out)?,
            "textDocument/didSave" => self.handle_did_save(params, out)?,
            "textDocument/didClose" => self.handle_did_close(params, out)?,
            "textDocument/completion" => self.handle_completion(id, params, out)?,
            "textDocument/hover" => self.handle_hover(id, params, out)?,
            "textDocument/definition" => self.handle_definition(id, params, out)?,
            "textDocument/codeAction" => self.handle_code_action(id, params, out)?,
            "krui/widgetCatalog" => self.handle_widget_catalog(id, params, out)?,
            _ => {
                if let Some(id_val) = id {
                    write_lsp_message(
                        out,
                        &format_rpc_error(
                            &id_val.to_id_json(),
                            -32601,
                            &format!("method not found: {method}"),
                        ),
                    )?;
                }
            }
        }
        Ok(false)
    }

    fn root_for(&self, doc_path: &Path) -> PathBuf {
        self.workspace_root
            .clone()
            .unwrap_or_else(|| find_workspace_root(doc_path))
    }

    fn handle_did_open(
        &mut self,
        params: Option<&JsonValue>,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let Some(td) = params.and_then(|p| p.get("textDocument")) else {
            return Ok(());
        };
        let (Some(uri), Some(text)) = (
            td.get("uri").and_then(JsonValue::as_str),
            td.get("text").and_then(JsonValue::as_str),
        ) else {
            return Ok(());
        };
        let Some(path) = file_uri_to_path(uri) else {
            return Ok(());
        };
        let key = normalize_path_key(&path);
        self.vbufs.insert(key.clone(), text.to_string());
        self.cache.invalidate_path(&path);
        if is_ext(&path, "htmlx") {
            self.open_htmlx.insert(key, (uri.to_string(), path.clone()));
            self.publish_for_path(uri, &path, text, out)?;
        } else if is_ext(&path, "rs") || is_ext(&path, "css") {
            self.republish_all_open_htmlx(out)?;
        }
        Ok(())
    }

    fn handle_did_change(
        &mut self,
        params: Option<&JsonValue>,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let Some(uri) = params
            .and_then(|p| p.get("textDocument"))
            .and_then(|td| td.get("uri"))
            .and_then(JsonValue::as_str)
        else {
            return Ok(());
        };
        let Some(text) = params
            .and_then(|p| p.get("contentChanges"))
            .and_then(JsonValue::as_array)
            .and_then(|arr| arr.last())
            .and_then(|c| c.get("text"))
            .and_then(JsonValue::as_str)
        else {
            return Ok(());
        };
        let Some(path) = file_uri_to_path(uri) else {
            return Ok(());
        };
        let key = normalize_path_key(&path);
        self.vbufs.insert(key.clone(), text.to_string());
        self.cache.invalidate_path(&path);
        if is_ext(&path, "htmlx") {
            self.open_htmlx.insert(key, (uri.to_string(), path.clone()));
            self.publish_for_path(uri, &path, text, out)?;
        } else if is_ext(&path, "rs") || is_ext(&path, "css") {
            self.republish_all_open_htmlx(out)?;
        }
        Ok(())
    }

    fn handle_did_save(
        &mut self,
        params: Option<&JsonValue>,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let Some(uri) = params
            .and_then(|p| p.get("textDocument"))
            .and_then(|td| td.get("uri"))
            .and_then(JsonValue::as_str)
        else {
            return Ok(());
        };
        let Some(path) = file_uri_to_path(uri) else {
            return Ok(());
        };
        if let Some(text) = params
            .and_then(|p| p.get("text"))
            .and_then(JsonValue::as_str)
        {
            self.vbufs
                .insert(normalize_path_key(&path), text.to_string());
        }
        self.cache.invalidate_path(&path);
        if is_ext(&path, "htmlx") {
            if let Ok(text) = read_with_virtual(&path, &self.vbufs) {
                self.publish_for_path(uri, &path, &text, out)?;
            }
        } else if is_ext(&path, "rs") || is_ext(&path, "css") {
            self.republish_all_open_htmlx(out)?;
        }
        Ok(())
    }

    fn handle_did_close(
        &mut self,
        params: Option<&JsonValue>,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let Some(uri) = params
            .and_then(|p| p.get("textDocument"))
            .and_then(|td| td.get("uri"))
            .and_then(JsonValue::as_str)
        else {
            return Ok(());
        };
        let Some(path) = file_uri_to_path(uri) else {
            return Ok(());
        };
        let key = normalize_path_key(&path);
        self.vbufs.remove(&key);
        self.open_htmlx.remove(&key);
        self.cache.invalidate_path(&path);
        if is_ext(&path, "htmlx") {
            write_lsp_message(out, &format_publish_diagnostics(uri, &[]))?;
        } else if is_ext(&path, "rs") || is_ext(&path, "css") {
            self.republish_all_open_htmlx(out)?;
        }
        Ok(())
    }

    fn handle_completion(
        &mut self,
        id: Option<&JsonValue>,
        params: Option<&JsonValue>,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let Some(id_val) = id else {
            return Ok(());
        };
        let Some((_, path, pos, src)) = self.extract_doc_request(params) else {
            return write_lsp_message(out, &format_rpc_result(&id_val.to_id_json(), "null"));
        };
        let root = self.root_for(&path);
        let items = complete_at(&path, &src, pos, &root, &self.vbufs, &mut self.cache);
        write_lsp_message(
            out,
            &format_rpc_result(&id_val.to_id_json(), &format_completion_list(&items)),
        )
    }

    fn handle_hover(
        &mut self,
        id: Option<&JsonValue>,
        params: Option<&JsonValue>,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let Some(id_val) = id else {
            return Ok(());
        };
        let Some((_, path, pos, src)) = self.extract_doc_request(params) else {
            return write_lsp_message(out, &format_rpc_result(&id_val.to_id_json(), "null"));
        };
        let root = self.root_for(&path);
        let result = hover_at(&path, &src, pos, &root, &self.vbufs, &mut self.cache)
            .map_or_else(|| "null".to_string(), |h| format_hover(&h));
        write_lsp_message(out, &format_rpc_result(&id_val.to_id_json(), &result))
    }

    fn handle_definition(
        &mut self,
        id: Option<&JsonValue>,
        params: Option<&JsonValue>,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let Some(id_val) = id else {
            return Ok(());
        };
        let Some((_, path, pos, src)) = self.extract_doc_request(params) else {
            return write_lsp_message(out, &format_rpc_result(&id_val.to_id_json(), "null"));
        };
        let root = self.root_for(&path);
        let result = definition_at(&path, &src, pos, &root, &self.vbufs, &mut self.cache)
            .map_or_else(|| "null".to_string(), |d| format_definition(&d));
        write_lsp_message(out, &format_rpc_result(&id_val.to_id_json(), &result))
    }

    fn handle_code_action(
        &mut self,
        id: Option<&JsonValue>,
        params: Option<&JsonValue>,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let Some(id_val) = id else {
            return Ok(());
        };
        let Some(uri) = params
            .and_then(|p| p.get("textDocument"))
            .and_then(|td| td.get("uri"))
            .and_then(JsonValue::as_str)
        else {
            return write_lsp_message(out, &format_rpc_result(&id_val.to_id_json(), "[]"));
        };
        let Some(path) = file_uri_to_path(uri) else {
            return write_lsp_message(out, &format_rpc_result(&id_val.to_id_json(), "[]"));
        };
        let pos = params
            .and_then(|p| p.get("range"))
            .and_then(|r| r.get("start"))
            .and_then(parse_position)
            .unwrap_or(IntelPosition {
                line: 0,
                col_utf16: 0,
            });
        let Ok(src) = read_with_virtual(&path, &self.vbufs) else {
            return write_lsp_message(out, &format_rpc_result(&id_val.to_id_json(), "[]"));
        };
        let root = self.root_for(&path);
        let actions = code_actions_at(&path, &src, pos, &root, &self.vbufs, &mut self.cache);
        write_lsp_message(
            out,
            &format_rpc_result(&id_val.to_id_json(), &format_code_actions(uri, &actions)),
        )
    }

    fn handle_widget_catalog(
        &mut self,
        id: Option<&JsonValue>,
        params: Option<&JsonValue>,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let Some(id_val) = id else {
            return Ok(());
        };
        let doc_path = params
            .and_then(|p| p.get("textDocument"))
            .and_then(|td| td.get("uri"))
            .and_then(JsonValue::as_str)
            .or_else(|| {
                params
                    .and_then(|p| p.get("uri"))
                    .and_then(JsonValue::as_str)
            })
            .and_then(file_uri_to_path)
            .or_else(|| self.workspace_root.clone())
            .unwrap_or_else(|| PathBuf::from("."));
        let root = self.root_for(&doc_path);
        let contracts = list_widget_catalog(&doc_path, &root, &self.vbufs, &mut self.cache);
        write_lsp_message(
            out,
            &format_rpc_result(&id_val.to_id_json(), &format_widget_catalog(&contracts)),
        )
    }

    fn extract_doc_request(
        &self,
        params: Option<&JsonValue>,
    ) -> Option<(String, PathBuf, IntelPosition, String)> {
        let uri = params?
            .get("textDocument")?
            .get("uri")?
            .as_str()?
            .to_string();
        let path = file_uri_to_path(&uri)?;
        let pos = parse_position(params?.get("position")?)?;
        let src = read_with_virtual(&path, &self.vbufs).ok()?;
        Some((uri, path, pos, src))
    }

    fn publish_for_path(
        &mut self,
        uri: &str,
        path: &Path,
        src: &str,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let root = self.root_for(path);
        let diags = analyze_document(path, src, &root, &self.vbufs, &mut self.cache);
        write_lsp_message(out, &format_publish_diagnostics(uri, &diags))
    }

    fn republish_all_open_htmlx(&mut self, out: &mut impl Write) -> io::Result<()> {
        let open: Vec<(String, PathBuf)> = self.open_htmlx.values().cloned().collect();
        for (uri, path) in open {
            if let Ok(src) = read_with_virtual(&path, &self.vbufs) {
                self.publish_for_path(&uri, &path, &src, out)?;
            }
        }
        Ok(())
    }
}

fn extract_root_path(params: &JsonValue) -> Option<PathBuf> {
    if let Some(uri) = params.get("rootUri").and_then(JsonValue::as_str)
        && let Some(path) = file_uri_to_path(uri)
    {
        return Some(path);
    }
    params
        .get("rootPath")
        .and_then(JsonValue::as_str)
        .map(PathBuf::from)
}

fn parse_position(val: &JsonValue) -> Option<IntelPosition> {
    Some(IntelPosition {
        line: val.get("line")?.as_u32()?,
        col_utf16: val.get("character")?.as_u32()?,
    })
}

fn is_ext(path: &Path, expected: &str) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(expected))
}
