"use strict";

const { spawn } = require("child_process");
const path = require("path");

const DEFAULT_REQUEST_TIMEOUT_MS = 8000;
const DID_CHANGE_DEBOUNCE_MS = 100;
const MAX_RESTARTS = 3;
const LSP_TRIGGER_CHARS = ["<", "{", "@", ".", " ", "\""];

function encodeLspFrame(message) {
  const json = JSON.stringify(message);
  const body = Buffer.from(json, "utf8");
  const header = Buffer.from(`Content-Length: ${body.length}\r\n\r\n`, "ascii");
  return Buffer.concat([header, body]);
}

function createLspFrameDecoder(onMessage, onError) {
  let buf = Buffer.alloc(0);
  return function push(chunk) {
    if (!chunk || chunk.length === 0) return;
    buf = Buffer.concat([buf, Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk)]);
    while (buf.length > 0) {
      const headerEnd = buf.indexOf("\r\n\r\n");
      if (headerEnd === -1) return;
      const headerText = buf.subarray(0, headerEnd).toString("ascii");
      let contentLength = -1;
      for (const line of headerText.split("\r\n")) {
        const colon = line.indexOf(":");
        if (colon === -1) continue;
        const name = line.slice(0, colon).trim().toLowerCase();
        if (name === "content-length") {
          contentLength = Number.parseInt(line.slice(colon + 1).trim(), 10);
        }
      }
      if (!Number.isFinite(contentLength) || contentLength < 0) {
        buf = Buffer.alloc(0);
        if (onError) onError(new Error("Invalid LSP Content-Length header"));
        return;
      }
      const frameEnd = headerEnd + 4 + contentLength;
      if (buf.length < frameEnd) return;
      const body = buf.subarray(headerEnd + 4, frameEnd).toString("utf8");
      buf = buf.subarray(frameEnd);
      try {
        onMessage(JSON.parse(body));
      } catch (err) {
        if (onError) onError(err);
      }
    }
  };
}

function pathToFileUri(fsPath) {
  let normalized = String(fsPath).replace(/\\/g, "/");
  if (normalized.startsWith("//?/")) normalized = normalized.slice(4);
  if (!normalized.startsWith("/")) normalized = "/" + normalized;
  const encoded = normalized
    .split("/")
    .map((seg) =>
      /^[a-zA-Z]:$/.test(seg) ? seg : encodeURIComponent(seg)
    )
    .join("/");
  return `file://${encoded}`;
}

function fileUriToPath(uri) {
  if (!uri || !String(uri).startsWith("file://")) return "";
  let raw = String(uri).slice("file://".length);
  try {
    raw = decodeURIComponent(raw);
  } catch (_) {}
  if (raw.startsWith("localhost/")) raw = raw.slice("localhost".length);
  if (/^\/[a-zA-Z]:/.test(raw)) raw = raw.slice(1);
  return process.platform === "win32" ? raw.replace(/\//g, "\\") : raw;
}

function isTrackedDoc(doc) {
  if (!doc || !doc.uri || doc.uri.scheme !== "file") return false;
  const name = String(doc.fileName || "").toLowerCase();
  return name.endsWith(".htmlx") || name.endsWith(".rs") || name.endsWith(".css");
}

function languageIdFor(fileName) {
  const low = String(fileName || "").toLowerCase();
  if (low.endsWith(".htmlx")) return "htmlx";
  if (low.endsWith(".css")) return "css";
  return "rust";
}

function mapDiagnosticSeverity(vscode, sev) {
  if (sev === 1) return vscode.DiagnosticSeverity.Error;
  if (sev === 2) return vscode.DiagnosticSeverity.Warning;
  if (sev === 3) return vscode.DiagnosticSeverity.Information;
  return vscode.DiagnosticSeverity.Hint;
}

function toVscodeRange(vscode, range) {
  if (!range || !range.start || !range.end) {
    return new vscode.Range(0, 0, 0, 0);
  }
  return new vscode.Range(
    Math.max(0, Number(range.start.line || 0)),
    Math.max(0, Number(range.start.character || 0)),
    Math.max(0, Number(range.end.line || 0)),
    Math.max(0, Number(range.end.character || 0))
  );
}

function mapCompletionItem(vscode, item) {
  const kind = Number(item.kind || 1);
  const ci = new vscode.CompletionItem(String(item.label || ""), kind);
  if (item.detail) ci.detail = String(item.detail);
  if (item.sortText) ci.sortText = String(item.sortText);
  if (item.documentation && typeof item.documentation.value === "string") {
    ci.documentation = new vscode.MarkdownString(item.documentation.value);
  }
  if (item.insertText !== undefined) {
    ci.insertText =
      item.insertTextFormat === 2
        ? new vscode.SnippetString(String(item.insertText))
        : String(item.insertText);
  }
  return ci;
}

function createKruiLspClient(deps) {
  const { vscode, output, diagnostics, buildCliCommand, findWorkspaceRoot, spawnImpl } = deps;
  const doSpawn = spawnImpl || spawn;
  let child = null;
  let workspaceRoot = "";
  let initialized = false;
  let disposed = false;
  let restartCount = 0;
  let restartTimer = null;
  let nextId = 1;
  const pending = new Map();
  const versions = new Map();
  const changeTimers = new Map();

  function log(msg) {
    if (output && typeof output.appendLine === "function") {
      output.appendLine(`[krui-lsp] ${msg}`);
    }
  }

  function rejectAllPending(reason) {
    for (const entry of pending.values()) {
      clearTimeout(entry.timer);
      entry.resolve(null);
    }
    pending.clear();
  }

  function sendRaw(obj) {
    if (!child || !child.stdin || child.stdin.destroyed || !child.stdin.writable) {
      return false;
    }
    try {
      child.stdin.write(encodeLspFrame(obj));
      return true;
    } catch (err) {
      log(`write failed: ${err.message}`);
      return false;
    }
  }

  function sendNotification(method, params) {
    if (!initialized && method !== "initialized") return;
    sendRaw({ jsonrpc: "2.0", method, params });
  }

  function sendRequest(method, params, timeoutMs) {
    if (!child || (!initialized && method !== "initialize")) {
      return Promise.resolve(null);
    }
    const id = nextId++;
    return new Promise((resolve) => {
      const timer = setTimeout(() => {
        pending.delete(id);
        resolve(null);
      }, timeoutMs || DEFAULT_REQUEST_TIMEOUT_MS);
      if (timer.unref) timer.unref();
      pending.set(id, { resolve, timer });
      if (!sendRaw({ jsonrpc: "2.0", id, method, params })) {
        clearTimeout(timer);
        pending.delete(id);
        resolve(null);
      }
    });
  }

  function handleMessage(msg) {
    if (!msg || typeof msg !== "object") return;
    if (msg.id !== undefined && pending.has(msg.id)) {
      const entry = pending.get(msg.id);
      pending.delete(msg.id);
      clearTimeout(entry.timer);
      if (msg.error) {
        log(`RPC error (${msg.error.code}): ${msg.error.message}`);
        entry.resolve(null);
      } else {
        entry.resolve(msg.result);
      }
      return;
    }
    if (msg.method === "textDocument/publishDiagnostics" && msg.params) {
      const fsPath = fileUriToPath(msg.params.uri);
      if (!fsPath) return;
      const list = Array.isArray(msg.params.diagnostics) ? msg.params.diagnostics : [];
      const mapped = list.map((d) => {
        const diag = new vscode.Diagnostic(
          toVscodeRange(vscode, d.range),
          String(d.message || "Error"),
          mapDiagnosticSeverity(vscode, d.severity)
        );
        diag.source = String(d.source || "krui");
        if (d.code !== undefined) diag.code = d.code;
        return diag;
      });
      diagnostics.set(vscode.Uri.file(fsPath), mapped);
    }
  }

  function openDocument(doc) {
    if (!initialized || !isTrackedDoc(doc)) return;
    const uri = pathToFileUri(doc.fileName);
    const version = Number(doc.version || 1);
    versions.set(uri, version);
    sendNotification("textDocument/didOpen", {
      textDocument: {
        uri,
        languageId: languageIdFor(doc.fileName),
        version,
        text: doc.getText(),
      },
    });
  }

  function queueChangeDocument(doc) {
    if (!initialized || !isTrackedDoc(doc)) return;
    const uri = pathToFileUri(doc.fileName);
    const prev = changeTimers.get(uri);
    if (prev) clearTimeout(prev);
    const timer = setTimeout(() => {
      changeTimers.delete(uri);
      if (!initialized) return;
      const version = (versions.get(uri) || Number(doc.version || 1)) + 1;
      versions.set(uri, version);
      sendNotification("textDocument/didChange", {
        textDocument: { uri, version },
        contentChanges: [{ text: doc.getText() }],
      });
    }, DID_CHANGE_DEBOUNCE_MS);
    if (timer.unref) timer.unref();
    changeTimers.set(uri, timer);
  }

  function saveDocument(doc) {
    if (!initialized || !isTrackedDoc(doc)) return;
    const uri = pathToFileUri(doc.fileName);
    sendNotification("textDocument/didSave", {
      textDocument: { uri },
      text: doc.getText(),
    });
  }

  function closeDocument(doc) {
    if (!initialized || !isTrackedDoc(doc)) return;
    const uri = pathToFileUri(doc.fileName);
    const prev = changeTimers.get(uri);
    if (prev) {
      clearTimeout(prev);
      changeTimers.delete(uri);
    }
    versions.delete(uri);
    sendNotification("textDocument/didClose", {
      textDocument: { uri },
    });
  }

  function syncAllOpenDocuments() {
    const docs = Array.isArray(vscode.workspace.textDocuments)
      ? vscode.workspace.textDocuments
      : [];
    for (const doc of docs) {
      if (isTrackedDoc(doc)) openDocument(doc);
    }
  }

  function scheduleRestart() {
    if (disposed || restartCount >= MAX_RESTARTS) return;
    const delayMs = 400 * Math.pow(2, restartCount);
    restartCount += 1;
    log(`restarting in ${delayMs}ms (attempt ${restartCount}/${MAX_RESTARTS})`);
    restartTimer = setTimeout(() => {
      restartTimer = null;
      if (!disposed && workspaceRoot) {
        start(workspaceRoot);
      }
    }, delayMs);
    if (restartTimer.unref) restartTimer.unref();
  }

  async function start(rootHint) {
    if (disposed || child) return;
    const root = rootHint || workspaceRoot;
    if (!root) return;
    workspaceRoot = root;
    const { cmd, args } = buildCliCommand(root, ["lsp"]);
    log(`spawning (${root}) ${cmd} ${args.join(" ")}`);
    let proc;
    try {
      proc = doSpawn(cmd, args, { cwd: root, shell: false, windowsHide: true });
    } catch (err) {
      log(`spawn threw: ${err.message}`);
      scheduleRestart();
      return;
    }
    child = proc;
    initialized = false;
    const decoder = createLspFrameDecoder(handleMessage, (err) => log(`frame error: ${err.message}`));
    if (proc.stdout) {
      proc.stdout.on("data", (chunk) => decoder(chunk));
    }
    if (proc.stderr) {
      proc.stderr.on("data", (chunk) => log(String(chunk).trimEnd()));
    }
    proc.on("error", (err) => {
      log(`process error: ${err.message}`);
    });
    proc.on("exit", (code) => {
      const wasActive = child === proc;
      if (wasActive) {
        child = null;
        initialized = false;
        rejectAllPending("exited");
      }
      log(`exited with code ${code}`);
      if (!disposed && wasActive && code !== 0) {
        scheduleRestart();
      }
    });

    const initRes = await sendRequest(
      "initialize",
      {
        processId: process.pid,
        rootUri: pathToFileUri(root),
        rootPath: root,
        capabilities: {
          textDocument: {
            completion: { completionItem: { snippetSupport: true } },
            hover: { contentFormat: ["markdown", "plaintext"] },
          },
        },
      },
      15000
    );
    if (!initRes || child !== proc || disposed) return;
    initialized = true;
    restartCount = 0;
    sendNotification("initialized", {});
    syncAllOpenDocuments();
  }

  function ensureStartedForDoc(doc) {
    if (disposed || child || !doc || !doc.uri || doc.uri.scheme !== "file") return;
    if (!doc.fileName.toLowerCase().endsWith(".htmlx")) return;
    const root = findWorkspaceRoot(doc.fileName) || path.dirname(doc.fileName);
    start(root);
  }

  async function provideCompletionItems(doc, pos) {
    if (!initialized || !doc || doc.uri.scheme !== "file") return [];
    const res = await sendRequest("textDocument/completion", {
      textDocument: { uri: pathToFileUri(doc.fileName) },
      position: { line: pos.line, character: pos.character },
    });
    const items = res && Array.isArray(res.items) ? res.items : Array.isArray(res) ? res : [];
    return items.map((item) => mapCompletionItem(vscode, item));
  }

  async function provideHover(doc, pos) {
    if (!initialized || !doc || doc.uri.scheme !== "file") return null;
    const res = await sendRequest("textDocument/hover", {
      textDocument: { uri: pathToFileUri(doc.fileName) },
      position: { line: pos.line, character: pos.character },
    });
    if (!res || !res.contents) return null;
    const md =
      typeof res.contents === "string"
        ? res.contents
        : String(res.contents.value || "");
    if (!md) return null;
    const range = res.range ? toVscodeRange(vscode, res.range) : undefined;
    return new vscode.Hover(new vscode.MarkdownString(md), range);
  }

  async function provideDefinition(doc, pos) {
    if (!initialized || !doc || doc.uri.scheme !== "file") return null;
    const res = await sendRequest("textDocument/definition", {
      textDocument: { uri: pathToFileUri(doc.fileName) },
      position: { line: pos.line, character: pos.character },
    });
    if (!res || !res.uri) return null;
    const targetPath = fileUriToPath(res.uri);
    if (!targetPath) return null;
    const range = toVscodeRange(vscode, res.range);
    return new vscode.Location(vscode.Uri.file(targetPath), range.start);
  }

  async function provideCodeActions(doc, range) {
    if (!initialized || !doc || doc.uri.scheme !== "file") return [];
    const res = await sendRequest("textDocument/codeAction", {
      textDocument: { uri: pathToFileUri(doc.fileName) },
      range: {
        start: { line: range.start.line, character: range.start.character },
        end: { line: range.end.line, character: range.end.character },
      },
      context: { diagnostics: [] },
    });
    if (!Array.isArray(res)) return [];
    return res.map((act) => {
      const ca = new vscode.CodeAction(
        String(act.title || "Quick Fix"),
        vscode.CodeActionKind.QuickFix
      );
      if (act.edit && act.edit.changes) {
        const wsEdit = new vscode.WorkspaceEdit();
        for (const [uri, edits] of Object.entries(act.edit.changes)) {
          const targetPath = fileUriToPath(uri);
          if (!targetPath || !Array.isArray(edits)) continue;
          const fileUri = vscode.Uri.file(targetPath);
          for (const edit of edits) {
            wsEdit.replace(fileUri, toVscodeRange(vscode, edit.range), String(edit.newText || ""));
          }
        }
        ca.edit = wsEdit;
      }
      return ca;
    });
  }

  async function stop() {
    if (restartTimer) {
      clearTimeout(restartTimer);
      restartTimer = null;
    }
    for (const timer of changeTimers.values()) clearTimeout(timer);
    changeTimers.clear();
    const proc = child;
    child = null;
    if (!proc) return;
    const wasInit = initialized;
    initialized = false;
    rejectAllPending("stopped");
    if (wasInit) {
      try {
        proc.stdin.write(encodeLspFrame({ jsonrpc: "2.0", id: nextId++, method: "shutdown", params: null }));
        proc.stdin.write(encodeLspFrame({ jsonrpc: "2.0", method: "exit", params: null }));
        proc.stdin.end();
      } catch (_) {}
    }
    try {
      proc.kill();
    } catch (_) {}
  }

  async function restart(rootHint) {
    restartCount = 0;
    await stop();
    if (!disposed) {
      diagnostics.clear();
      await start(rootHint || workspaceRoot);
    }
  }

  function dispose() {
    disposed = true;
    stop();
    diagnostics.clear();
  }

  async function fetchWidgetCatalog(docPath) {
    if (!initialized) return [];
    const params = docPath ? { textDocument: { uri: pathToFileUri(docPath) } } : {};
    const res = await sendRequest("krui/widgetCatalog", params);
    return Array.isArray(res) ? res : [];
  }

  return {
    triggerCharacters: LSP_TRIGGER_CHARS,
    isRunning: () => Boolean(child && initialized),
    start,
    restart,
    ensureStartedForDoc,
    openDocument,
    queueChangeDocument,
    saveDocument,
    closeDocument,
    provideCompletionItems,
    provideHover,
    provideDefinition,
    provideCodeActions,
    fetchWidgetCatalog,
    dispose,
  };
}

module.exports = {
  LSP_TRIGGER_CHARS,
  encodeLspFrame,
  createLspFrameDecoder,
  pathToFileUri,
  fileUriToPath,
  createKruiLspClient,
};
