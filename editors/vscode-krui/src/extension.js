const vscode = require("vscode");
const net = require("net");
const fs = require("fs");
const path = require("path");
const crypto = require("crypto");
const { spawn } = require("child_process");
const {
  OP,
  MAX_PACKET_BYTES,
  buildFramedPacket,
  encodeBufferUpdatePayload,
  encodeSwitchTargetPayload,
  forwardWebviewCommand,
  terminateChildProcessTree,
} = require("./panel_protocol");
const {
  normalizeFsPath,
  toCompilerPosition,
  createSelectionDispatcher,
  createEchoGuard,
  createSourceHighlighter,
} = require("./source_sync");
const { createHtmlxDefinitionProvider } = require("./definition_provider");
const { LSP_TRIGGER_CHARS, createKruiLspClient } = require("./lsp_client");

const MANUAL_CLOSE_COOLDOWN_MS = 800;
let activeSession = null;
let lspClient = null;
let lastClosedTargetPath = "";
let suppressAutoOpenUntil = 0;

function isLanguageServerEnabled() {
  return Boolean(vscode.workspace.getConfiguration("krui").get("enableLanguageServer", true));
}

function isAutoOpenEnabled() {
  return Boolean(vscode.workspace.getConfiguration("krui").get("autoOpenPreview", true));
}

async function setAutoOpenEnabled(enabled) {
  const cfg = vscode.workspace.getConfiguration("krui");
  const inspected = cfg.inspect("autoOpenPreview");
  const target =
    inspected && inspected.workspaceValue !== undefined
      ? vscode.ConfigurationTarget.Workspace
      : vscode.ConfigurationTarget.Global;
  await cfg.update("autoOpenPreview", Boolean(enabled), target);
}

function findOpenTextDocument(filePath) {
  const target = normalizeFsPath(filePath);
  return (
    vscode.workspace.textDocuments.find(
      (d) => d.uri.scheme === "file" && normalizeFsPath(d.fileName) === target
    ) || null
  );
}

function shouldSuppressAutoOpen(filePath, explicit) {
  if (explicit || Date.now() >= suppressAutoOpenUntil) return false;
  return normalizeFsPath(filePath) === lastClosedTargetPath;
}

function resolvePreviewTargetPath(rawPath) {
  if (!rawPath) return "";
  if (rawPath.endsWith(".css")) {
    const siblingHtmlx = rawPath.slice(0, -4) + ".htmlx";
    if (fs.existsSync(siblingHtmlx)) return siblingHtmlx;
  }
  return rawPath;
}

function openOrSwitchForTarget(deps, rawTargetPath, editor, opts) {
  const targetPath = resolvePreviewTargetPath(rawTargetPath);
  const explicit = Boolean(opts && opts.explicit);
  const preserveFocus = !opts || opts.preserveFocus !== false;
  if (!targetPath || !isLiveSourceFile(targetPath)) return;
  if (activeSession && activeSession.isExited()) {
    activeSession.dispose({ suppressAutoReopen: false });
    activeSession = null;
  }
  if (activeSession) {
    const canSwitch = targetPath.endsWith(".htmlx") && (!activeSession.isPinned() || explicit);
    if (canSwitch && normalizeFsPath(activeSession.targetPath) !== normalizeFsPath(targetPath)) {
      const doc = (editor && editor.document) || findOpenTextDocument(targetPath);
      const dirtyText = doc && doc.isDirty ? doc.getText() : null;
      const cursorPos = editor ? toCompilerPosition(editor.selection.active) : null;
      activeSession.switchTarget(targetPath, dirtyText, cursorPos);
    }
    if (explicit) activeSession.panel.reveal(vscode.ViewColumn.Beside, preserveFocus);
    return;
  }
  if (!explicit && (!isAutoOpenEnabled() || shouldSuppressAutoOpen(targetPath, false))) return;
  if (!explicit && !targetPath.endsWith(".htmlx")) return;
  activeSession = createPreviewSession(
    deps.context,
    deps.diagnostics,
    deps.output,
    deps.highlighter,
    deps.selectionDispatcher,
    targetPath,
    preserveFocus
  );
}

function handleActiveEditorFocus(deps, echoGuard, selectionDispatcher, editor) {
  if (!editor || editor.document.uri.scheme !== "file") return;
  const fileName = editor.document.fileName;
  if (!fileName.endsWith(".htmlx")) return;
  if (
    activeSession &&
    !activeSession.isExited() &&
    normalizeFsPath(fileName) === normalizeFsPath(activeSession.targetPath)
  ) {
    const { line, column } = toCompilerPosition(editor.selection.active);
    if (!echoGuard.shouldIgnoreEditorEvent(fileName, line, column)) {
      selectionDispatcher.clearDedupe();
      selectionDispatcher.trigger({ file: fileName, line, column });
    }
    return;
  }
  openOrSwitchForTarget(deps, fileName, editor, { explicit: false, preserveFocus: true });
}

function isRangeSelection(sel) {
  if (!sel) return false;
  if (typeof sel.isEmpty === "boolean") return !sel.isEmpty;
  if (sel.anchor && sel.active) {
    return sel.anchor.line !== sel.active.line || sel.anchor.character !== sel.active.character;
  }
  return false;
}

function registerEditorSubscriptions(deps, echoGuard) {
  const { context, selectionDispatcher, highlighter } = deps;
  const openSub = vscode.workspace.onDidOpenTextDocument((doc) => {
    if (lspClient && isLanguageServerEnabled()) {
      lspClient.ensureStartedForDoc(doc);
      lspClient.openDocument(doc);
    }
  });
  const changeSub = vscode.workspace.onDidChangeTextDocument((e) => {
    if (activeSession && e.document.uri.scheme === "file" && isLiveSourceFile(e.document.fileName)) {
      activeSession.sendBufferUpdate(e.document.fileName, e.document.getText());
    }
    if (lspClient && isLanguageServerEnabled()) {
      lspClient.queueChangeDocument(e.document);
    }
  });
  const saveSub = vscode.workspace.onDidSaveTextDocument((doc) => {
    if (lspClient && isLanguageServerEnabled()) {
      lspClient.saveDocument(doc);
    }
    if (!activeSession || doc.uri.scheme !== "file") return;
    if (isLiveSourceFile(doc.fileName)) {
      activeSession.sendBufferUpdate(doc.fileName, doc.getText());
      activeSession.sendBufferSaved(doc.fileName);
    } else if (doc.fileName.endsWith(".rs")) {
      activeSession.sendBufferSaved(doc.fileName);
    }
  });
  const closeSub = vscode.workspace.onDidCloseTextDocument((doc) => {
    if (lspClient && isLanguageServerEnabled()) {
      lspClient.closeDocument(doc);
    }
  });
  const selSub = vscode.window.onDidChangeTextEditorSelection((e) => {
    const editor = e.textEditor;
    if (!activeSession || activeSession.isExited() || !editor || editor.document.uri.scheme !== "file") return;
    if (editor !== vscode.window.activeTextEditor) return;
    if (!editor.document.fileName.endsWith(".htmlx")) return;
    const { line, column } = toCompilerPosition(editor.selection.active);
    if (echoGuard.shouldIgnoreEditorEvent(editor.document.fileName, line, column)) return;
    highlighter.clear();
    if (isRangeSelection(editor.selection)) return;
    selectionDispatcher.trigger({ file: editor.document.fileName, line, column });
  });
  const editorSub = vscode.window.onDidChangeActiveTextEditor((ed) => {
    handleActiveEditorFocus(deps, echoGuard, selectionDispatcher, ed);
  });
  const visibleSub = vscode.window.onDidChangeVisibleTextEditors((editors) => {
    if (vscode.window.activeTextEditor) return;
    if (!activeSession || activeSession.isExited() || activeSession.isPinned()) return;
    const htmlxEds = editors.filter(
      (ed) => ed.document && ed.document.uri.scheme === "file" && ed.document.fileName.endsWith(".htmlx")
    );
    if (htmlxEds.length === 1) {
      openOrSwitchForTarget(deps, htmlxEds[0].document.fileName, htmlxEds[0], {
        explicit: false,
        preserveFocus: true,
      });
    }
  });
  const cfgSub = vscode.workspace.onDidChangeConfiguration((e) => {
    if (e.affectsConfiguration("krui.autoOpenPreview") && activeSession && !activeSession.isExited()) {
      activeSession.postTargetState();
    }
    if (e.affectsConfiguration("krui.enableLanguageServer") && lspClient) {
      if (isLanguageServerEnabled()) {
        const ed = vscode.window.activeTextEditor;
        if (ed && ed.document.uri.scheme === "file") lspClient.ensureStartedForDoc(ed.document);
      } else {
        lspClient.dispose();
        lspClient = createKruiLspClient({
          vscode,
          output: deps.output,
          diagnostics: deps.lspDiagnostics,
          buildCliCommand,
          findWorkspaceRoot,
        });
      }
    }
  });
  const fallbackDef = createHtmlxDefinitionProvider(vscode, findWorkspaceRoot);
  const defSub = vscode.languages.registerDefinitionProvider(
    { language: "htmlx" },
    {
      async provideDefinition(doc, pos, token) {
        if (lspClient && lspClient.isRunning()) {
          const lspLoc = await lspClient.provideDefinition(doc, pos);
          if (lspLoc) return lspLoc;
        }
        return fallbackDef.provideDefinition(doc, pos, token);
      },
    }
  );
  const selector = { language: "htmlx", scheme: "file" };
  const compSub = vscode.languages.registerCompletionItemProvider(
    selector,
    {
      provideCompletionItems(doc, pos) {
        if (!lspClient || !lspClient.isRunning()) return [];
        return lspClient.provideCompletionItems(doc, pos);
      },
    },
    ...LSP_TRIGGER_CHARS
  );
  const hoverSub = vscode.languages.registerHoverProvider(selector, {
    provideHover(doc, pos) {
      if (!lspClient || !lspClient.isRunning()) return null;
      return lspClient.provideHover(doc, pos);
    },
  });
  const actionSub = vscode.languages.registerCodeActionsProvider(selector, {
    provideCodeActions(doc, range) {
      if (!lspClient || !lspClient.isRunning()) return [];
      return lspClient.provideCodeActions(doc, range);
    },
  });
  context.subscriptions.push(
    openSub,
    changeSub,
    saveSub,
    closeSub,
    selSub,
    editorSub,
    visibleSub,
    cfgSub,
    defSub,
    compSub,
    hoverSub,
    actionSub
  );
}

function activate(context) {
  const diagnostics = vscode.languages.createDiagnosticCollection("krui");
  const lspDiagnostics = vscode.languages.createDiagnosticCollection("krui-lsp");
  const output = vscode.window.createOutputChannel("KRui Live Preview");
  const echoGuard = createEchoGuard(180);
  const highlighter = createSourceHighlighter(vscode, echoGuard, output);
  const selectionDispatcher = createSelectionDispatcher((pos) => {
    if (activeSession && !activeSession.isExited()) {
      activeSession.sendSelectAtSource(pos.file, pos.line, pos.column);
    }
  }, 16);
  lspClient = createKruiLspClient({
    vscode,
    output,
    diagnostics: lspDiagnostics,
    buildCliCommand,
    findWorkspaceRoot,
  });
  const deps = { context, diagnostics, lspDiagnostics, output, highlighter, selectionDispatcher, lspClient };
  context.subscriptions.push(diagnostics, lspDiagnostics, output, highlighter, selectionDispatcher, lspClient);

  const openCmd = vscode.commands.registerCommand("krui.openLivePreview", (uriArg) => {
    const editor = vscode.window.activeTextEditor;
    const targetPath =
      uriArg && typeof uriArg.fsPath === "string"
        ? uriArg.fsPath
        : editor && editor.document.uri.scheme === "file"
          ? editor.document.fileName
          : "";
    if (!targetPath) {
      vscode.window.showWarningMessage("Open an .htmlx file first to launch KRui Live Preview.");
      return;
    }
    if (!isLiveSourceFile(targetPath)) {
      vscode.window.showWarningMessage("KRui Live Preview supports .htmlx and .css files.");
      return;
    }
    const matchingEditor =
      editor && normalizeFsPath(editor.document.fileName) === normalizeFsPath(targetPath)
        ? editor
        : null;
    openOrSwitchForTarget(deps, targetPath, matchingEditor, { explicit: true, preserveFocus: true });
  });

  const toggleAutoCmd = vscode.commands.registerCommand("krui.toggleAutoOpenPreview", async () => {
    const next = !isAutoOpenEnabled();
    await setAutoOpenEnabled(next);
    if (activeSession && !activeSession.isExited()) activeSession.postTargetState();
    vscode.window.setStatusBarMessage(`KRui Auto-Open Preview: ${next ? "ON" : "OFF"}`, 2500);
  });

  const restartLspCmd = vscode.commands.registerCommand("krui.restartLanguageServer", async () => {
    if (!lspClient) return;
    const ed = vscode.window.activeTextEditor;
    const rootHint =
      ed && ed.document.uri.scheme === "file" ? findWorkspaceRoot(ed.document.fileName) : "";
    await lspClient.restart(rootHint);
    vscode.window.setStatusBarMessage("KRui Language Server restarted", 2500);
  });

  const insertWidgetCmd = vscode.commands.registerCommand("krui.insertWidget", async () => {
    const ed = vscode.window.activeTextEditor;
    if (!ed || ed.document.uri.scheme !== "file" || !lspClient) {
      vscode.window.showWarningMessage("Open an .htmlx file with KRui LSP active to insert a widget.");
      return;
    }
    const items = await lspClient.fetchWidgetCatalog(ed.document.fileName);
    if (!Array.isArray(items) || items.length === 0) {
      vscode.window.showInformationMessage("No KRui widgets found in workspace catalog.");
      return;
    }
    const picks = items.map((w) => ({
      label: `<${w.tag}>`,
      description: `${w.structName} · ${w.group}`,
      detail: (w.props || []).map((p) => (p.staticStr ? `${p.name}="..."` : `${p.name}={...}`)).join("  "),
      scaffold: w.scaffold || `<${w.tag} />`,
    }));
    const chosen = await vscode.window.showQuickPick(picks, {
      placeHolder: "Select a KRui widget to insert",
      matchOnDescription: true,
      matchOnDetail: true,
    });
    if (chosen) {
      await ed.insertSnippet(new vscode.SnippetString(chosen.scaffold));
    }
  });

  context.subscriptions.push(openCmd, toggleAutoCmd, restartLspCmd, insertWidgetCmd);
  registerEditorSubscriptions(deps, echoGuard);

  const initialEditor = vscode.window.activeTextEditor;
  if (initialEditor && initialEditor.document.uri.scheme === "file") {
    if (isLanguageServerEnabled()) {
      lspClient.ensureStartedForDoc(initialEditor.document);
    }
    openOrSwitchForTarget(deps, initialEditor.document.fileName, initialEditor, {
      explicit: false,
      preserveFocus: true,
    });
  }
}

function deactivate() {
  if (lspClient) {
    lspClient.dispose();
    lspClient = null;
  }
  if (activeSession) {
    activeSession.dispose();
    activeSession = null;
  }
}

function isLiveSourceFile(filePath) {
  return filePath.endsWith(".htmlx") || filePath.endsWith(".css");
}

function findWorkspaceRoot(filePath) {
  let dir = path.dirname(filePath);
  for (let i = 0; i < 12; i++) {
    if (fs.existsSync(path.join(dir, "crates", "cli", "Cargo.toml"))) {
      return dir;
    }
    const parent = path.dirname(dir);
    if (parent === dir) break;
    dir = parent;
  }
  const folder = vscode.workspace.getWorkspaceFolder(vscode.Uri.file(filePath));
  if (folder && fs.existsSync(path.join(folder.uri.fsPath, "Cargo.toml"))) {
    return folder.uri.fsPath;
  }
  return folder ? folder.uri.fsPath : path.dirname(filePath);
}

function buildCliCommand(workspaceRoot, serveArgs) {
  const config = vscode.workspace.getConfiguration("krui");
  const cliPath = String(config.get("cliPath") || "").trim();
  if (cliPath.length > 0) {
    return { cmd: cliPath, args: serveArgs };
  }
  const binName = process.platform === "win32" ? "krui.exe" : "krui";
  const releaseBin = path.join(workspaceRoot, "target", "release", binName);
  if (fs.existsSync(releaseBin)) {
    return { cmd: releaseBin, args: serveArgs };
  }
  const debugBin = path.join(workspaceRoot, "target", "debug", binName);
  if (fs.existsSync(debugBin)) {
    return { cmd: debugBin, args: serveArgs };
  }
  const hasWorkspaceCli = fs.existsSync(path.join(workspaceRoot, "crates", "cli", "Cargo.toml"));
  if (hasWorkspaceCli) {
    return { cmd: "cargo", args: ["run", "-q", "-p", "krui-cli", "--", ...serveArgs] };
  }
  return { cmd: "krui", args: serveArgs };
}

function createWebviewPanel(context, targetPath, defaultTheme, defaultFrame, preserveFocus) {
  const panel = vscode.window.createWebviewPanel(
    "kruiLivePreview",
    `KRui Preview: ${path.basename(targetPath)}`,
    { viewColumn: vscode.ViewColumn.Beside, preserveFocus: preserveFocus !== false },
    {
      enableScripts: true,
      retainContextWhenHidden: true,
      localResourceRoots: [vscode.Uri.file(path.join(context.extensionPath, "media"))],
    }
  );
  panel.webview.html = renderWebviewHtml(context, panel.webview, defaultTheme, defaultFrame);
  return panel;
}

function attachChildStreams(ctx) {
  let stdoutBuf = "";
  let stderrTail = "";
  ctx.child.stdout.on("data", (chunk) => {
    const text = chunk.toString("utf8");
    ctx.output.append(text);
    stdoutBuf += text;
    const lines = stdoutBuf.split(/\r?\n/);
    stdoutBuf = lines.pop() || "";
    for (const line of lines) {
      const m = line.match(/PANEL_ADDR=([^\s]+)/);
      if (m) connectBridgeSocket(ctx, m[1]);
    }
  });
  ctx.child.stderr.on("data", (chunk) => {
    const text = chunk.toString("utf8");
    ctx.output.append(text);
    stderrTail = (stderrTail + text).slice(-4000);
  });
  ctx.child.on("error", (err) => {
    ctx.childExited = true;
    ctx.output.appendLine(`[spawn error] ${err.message}`);
    ctx.postToWebview({
      kind: "compileError",
      file: ctx.targetPath,
      line: 1,
      column: 1,
      message: `Failed to start krui CLI: ${err.message}`,
    });
  });
  ctx.child.on("exit", (code) => {
    ctx.childExited = true;
    ctx.output.appendLine(`[exit] krui serve exited with code ${code}`);
    if (!ctx.disposed && code !== 0) {
      ctx.postToWebview({
        kind: "compileError",
        file: ctx.targetPath,
        line: 1,
        column: 1,
        message: stderrTail.trim() || `krui serve exited with code ${code}`,
      });
    }
  });
}

function handleServerJson(ctx, msg) {
  if (msg.kind === "compileError") {
    if (!(lspClient && lspClient.isRunning())) {
      const absFile = ctx.resolveDocPath(msg.file);
      const line = Math.max(0, Number(msg.line || 1) - 1);
      const col = Math.max(0, Number(msg.column || 1) - 1);
      const range = new vscode.Range(line, col, line, col + 20);
      ctx.diagnostics.set(vscode.Uri.file(absFile), [
        new vscode.Diagnostic(
          range,
          String(msg.message || "Compile error"),
          vscode.DiagnosticSeverity.Error
        ),
      ]);
    }
    ctx.postToWebview(msg);
    return;
  }
  if (msg.kind === "compileOk") {
    ctx.diagnostics.clear();
    ctx.postToWebview(msg);
    return;
  }
  if (msg.kind === "jumpToSource") {
    ctx.selectionDispatcher.clearDedupe();
    ctx.highlighter.revealAndHighlight(ctx.resolveDocPath(msg.file), msg, false);
    return;
  }
  ctx.postToWebview(msg);
}

function drainIncomingFrames(ctx, sock) {
  while (ctx.rxBuf.length >= 4) {
    const bodyLen = ctx.rxBuf.readUInt32LE(0);
    if (bodyLen < 1 || bodyLen > MAX_PACKET_BYTES) {
      ctx.output.appendLine(`[panel] invalid frame length ${bodyLen}, closing`);
      sock.destroy();
      return;
    }
    if (ctx.rxBuf.length < 4 + bodyLen) break;
    const opcode = ctx.rxBuf[4];
    const payload = ctx.rxBuf.subarray(5, 4 + bodyLen);
    ctx.rxBuf = ctx.rxBuf.subarray(4 + bodyLen);
    if (opcode === 0x01) {
      ctx.postToWebview({ type: "krfr", data: new Uint8Array(payload) });
    } else if (opcode === 0x02) {
      try {
        handleServerJson(ctx, JSON.parse(payload.toString("utf8")));
      } catch (err) {
        ctx.output.appendLine(`[panel] JSON parse error: ${err}`);
      }
    }
  }
}

function connectBridgeSocket(ctx, hostPort) {
  if (ctx.disposed || ctx.socket) return;
  const lastColon = hostPort.lastIndexOf(":");
  const host = lastColon > 0 ? hostPort.slice(0, lastColon) : "127.0.0.1";
  const port = Number(lastColon > 0 ? hostPort.slice(lastColon + 1) : hostPort);
  if (!Number.isFinite(port) || port <= 0) return;

  ctx.output.appendLine(`[panel] connecting to ${host}:${port}`);
  const sock = net.createConnection({ host, port });
  sock.setNoDelay(true);
  ctx.socket = sock;

  sock.on("connect", () => {
    try {
      if (ctx.defaultTheme && ctx.defaultTheme !== "system") {
        ctx.sendPacket(OP.SET_COLOR_SCHEME, Buffer.from(ctx.defaultTheme, "utf8"));
      }
      for (const doc of vscode.workspace.textDocuments) {
        if (doc.uri.scheme === "file" && doc.isDirty && isLiveSourceFile(doc.fileName)) {
          ctx.sendBufferUpdate(doc.fileName, doc.getText());
        }
      }
      if (normalizeFsPath(ctx.targetPath) !== normalizeFsPath(ctx.initialTargetPath)) {
        ctx.sendPacket(OP.SWITCH_TARGET, encodeSwitchTargetPayload(ctx.targetPath));
        ctx.postTargetState();
      }
      ctx.sendPacket(
        OP.STUDIO_JSON,
        Buffer.from(JSON.stringify({ cmd: "setPickMode", enabled: true }), "utf8")
      );
      ctx.sendPacket(OP.STUDIO_JSON, Buffer.from(JSON.stringify({ cmd: "requestSync" }), "utf8"));
      const active = vscode.window.activeTextEditor;
      if (
        active &&
        active.document.uri.scheme === "file" &&
        normalizeFsPath(active.document.fileName) === normalizeFsPath(ctx.targetPath)
      ) {
        const { line, column } = toCompilerPosition(active.selection.active);
        ctx.selectionDispatcher.clearDedupe();
        ctx.sendSelectAtSource(active.document.fileName, line, column);
      }
    } catch (err) {
      const detail = err && err.stack ? err.stack : String(err);
      ctx.output.appendLine(`[panel] connect handshake error: ${detail}`);
      ctx.postToWebview({
        kind: "compileError",
        file: ctx.targetPath,
        line: 1,
        column: 1,
        message: `Live preview handshake failed: ${err && err.message ? err.message : String(err)}`,
      });
    }
  });
  sock.on("data", (chunk) => {
    ctx.rxBuf = Buffer.concat([ctx.rxBuf, chunk]);
    drainIncomingFrames(ctx, sock);
  });
  sock.on("error", (err) => {
    ctx.output.appendLine(`[panel] socket error: ${err.message}`);
  });
}

function createPreviewSession(
  context,
  diagnostics,
  output,
  highlighter,
  selectionDispatcher,
  targetPath,
  preserveFocus
) {
  const workspaceRoot = findWorkspaceRoot(targetPath);
  const config = vscode.workspace.getConfiguration("krui");
  const defaultTheme = String(config.get("defaultColorScheme") || "system");
  const defaultFrame = String(config.get("defaultDeviceFrame") || "none");
  const defaultUiTheme = String(config.get("defaultTheme") || "auto");
  const previewStylesheets = config.get("previewStylesheets");
  const panel = createWebviewPanel(context, targetPath, defaultTheme, defaultFrame, preserveFocus);

  const relWatch = path.relative(workspaceRoot, targetPath);
  const watchArg = relWatch && !relWatch.startsWith("..") ? relWatch : targetPath;
  const serveArgs = ["serve", "--panel", "--studio", "--port", "0", "--watch", watchArg];
  if (defaultFrame && defaultFrame !== "none") serveArgs.push("--frame", defaultFrame);
  if (defaultUiTheme && defaultUiTheme !== "auto") serveArgs.push("--theme", defaultUiTheme);
  if (Array.isArray(previewStylesheets)) {
    for (const rawCss of previewStylesheets) {
      const trimmed = String(rawCss || "").trim();
      if (!trimmed) continue;
      const resolvedCss = path.isAbsolute(trimmed)
        ? trimmed
        : path.join(workspaceRoot, trimmed);
      if (fs.existsSync(resolvedCss)) {
        serveArgs.push("--css", resolvedCss);
      }
    }
  }
  const { cmd, args } = buildCliCommand(workspaceRoot, serveArgs);
  output.appendLine(`[spawn] (${workspaceRoot}) ${cmd} ${args.join(" ")}`);

  const child = spawn(cmd, args, { cwd: workspaceRoot, shell: false, windowsHide: true });
  const deps = { panel, diagnostics, output, highlighter, selectionDispatcher };
  const ctx = buildSessionContext(deps, workspaceRoot, targetPath, defaultTheme, child);
  attachChildStreams(ctx);
  attachWebviewBridge(ctx);
  panel.onDidDispose(() => ctx.dispose({ suppressAutoReopen: true }));

  return {
    get targetPath() {
      return ctx.targetPath;
    },
    panel,
    isExited: () => ctx.childExited,
    isPinned: () => ctx.pinned,
    switchTarget: ctx.switchTarget,
    postTargetState: ctx.postTargetState,
    sendBufferUpdate: ctx.sendBufferUpdate,
    sendBufferSaved: ctx.sendBufferSaved,
    sendSelectAtSource: ctx.sendSelectAtSource,
    dispose: ctx.dispose,
  };
}

function buildSessionContext(deps, workspaceRoot, targetPath, defaultTheme, child) {
  const { panel, diagnostics, output, highlighter, selectionDispatcher } = deps;
  const ctx = {
    deps,
    panel,
    diagnostics,
    output,
    highlighter,
    selectionDispatcher,
    workspaceRoot,
    initialTargetPath: targetPath,
    targetPath,
    pinned: false,
    defaultTheme,
    child,
    childExited: false,
    disposed: false,
    webviewReady: false,
    pendingToWebview: [],
    socket: null,
    rxBuf: Buffer.alloc(0),
    postToWebview(payload) {
      if (ctx.disposed) return;
      if (!ctx.webviewReady) {
        ctx.pendingToWebview.push(payload);
        if (ctx.pendingToWebview.length > 64) ctx.pendingToWebview.shift();
        return;
      }
      panel.webview.postMessage(payload);
    },
    sendPacket(opcode, body) {
      if (!ctx.socket || ctx.socket.destroyed || !ctx.socket.writable) return;
      ctx.socket.write(buildFramedPacket(opcode, body));
    },
    resolveDocPath(fileStr) {
      if (!fileStr) return ctx.targetPath;
      return path.isAbsolute(fileStr) ? fileStr : path.join(workspaceRoot, fileStr);
    },
    postTargetState() {
      ctx.postToWebview({
        type: "targetChanged",
        path: ctx.targetPath,
        fileName: path.basename(ctx.targetPath),
        pinned: ctx.pinned,
        autoOpen: isAutoOpenEnabled(),
      });
    },
    switchTarget(newTargetPath, initialText, cursorPos) {
      if (ctx.disposed || ctx.childExited) return;
      if (normalizeFsPath(ctx.targetPath) === normalizeFsPath(newTargetPath)) return;
      ctx.targetPath = newTargetPath;
      ctx.panel.title = `KRui: ${path.basename(newTargetPath)}`;
      ctx.diagnostics.clear();
      ctx.highlighter.clear();
      ctx.selectionDispatcher.clearDedupe();
      if (typeof initialText === "string") {
        ctx.sendBufferUpdate(newTargetPath, initialText);
      }
      ctx.sendPacket(OP.SWITCH_TARGET, encodeSwitchTargetPayload(newTargetPath));
      ctx.postTargetState();
      const savedMode =
        ctx.deps &&
        ctx.deps.context &&
        ctx.deps.context.workspaceState &&
        ctx.deps.context.workspaceState.get(`krui.wbMode.${normalizeFsPath(newTargetPath)}`);
      if (typeof savedMode === "string" && savedMode) {
        ctx.sendPacket(
          OP.STUDIO_JSON,
          Buffer.from(JSON.stringify({ cmd: "setWorkbenchMode", mode: savedMode }), "utf8")
        );
      }
      if (cursorPos) {
        ctx.sendSelectAtSource(newTargetPath, cursorPos.line, cursorPos.column);
      }
    },
    sendBufferUpdate(filePath, content) {
      if (!ctx.disposed) ctx.sendPacket(OP.BUFFER_UPDATE, encodeBufferUpdatePayload(filePath, content));
    },
    sendBufferSaved(filePath) {
      if (!ctx.disposed) ctx.sendPacket(OP.BUFFER_SAVED, Buffer.from(filePath, "utf8"));
    },
    sendSelectAtSource(filePath, line, column) {
      if (!ctx.disposed) {
        ctx.sendPacket(
          OP.STUDIO_JSON,
          Buffer.from(
            JSON.stringify({ cmd: "selectAtSource", file: filePath || "", line, column }),
            "utf8"
          )
        );
      }
    },
    dispose: (opts) => disposeSession(ctx, opts),
  };
  return ctx;
}

function attachWebviewBridge(ctx) {
  ctx.panel.webview.onDidReceiveMessage((msg) => {
    if (!msg || typeof msg !== "object") return;
    if (msg.type === "webviewReady") {
      ctx.webviewReady = true;
      for (const item of ctx.pendingToWebview) {
        ctx.panel.webview.postMessage(item);
      }
      ctx.pendingToWebview = [];
      ctx.postTargetState();
      const savedMode =
        ctx.deps &&
        ctx.deps.context &&
        ctx.deps.context.workspaceState &&
        ctx.deps.context.workspaceState.get(`krui.wbMode.${normalizeFsPath(ctx.targetPath)}`);
      if (typeof savedMode === "string" && savedMode) {
        ctx.sendPacket(
          OP.STUDIO_JSON,
          Buffer.from(JSON.stringify({ cmd: "setWorkbenchMode", mode: savedMode }), "utf8")
        );
      }
      return;
    }
    if (msg.type === "setPinned") {
      ctx.pinned = Boolean(msg.pinned);
      ctx.postTargetState();
      return;
    }
    if (msg.type === "setAutoOpen") {
      setAutoOpenEnabled(Boolean(msg.enabled)).then(() => ctx.postTargetState());
      return;
    }
    if (msg.type === "jumpToSource") {
      ctx.selectionDispatcher.clearDedupe();
      ctx.highlighter.revealAndHighlight(ctx.resolveDocPath(msg.file), msg, false);
      return;
    }
    if (msg.type === "syncSource") {
      const resolved = ctx.resolveDocPath(msg.file);
      if (normalizeFsPath(resolved) !== normalizeFsPath(ctx.targetPath)) {
        return;
      }
      ctx.selectionDispatcher.clearDedupe();
      ctx.highlighter.revealAndHighlight(
        resolved,
        msg,
        msg.preserveFocus !== false
      );
      return;
    }
    if (msg.type === "copyUsage" && typeof msg.text === "string") {
      vscode.env.clipboard.writeText(msg.text).then(() => {
        vscode.window.setStatusBarMessage("Copied widget usage snippet", 2000);
      });
      return;
    }
    if (msg.type === "insertSnippet" && typeof msg.text === "string") {
      const ed = vscode.window.visibleTextEditors.find(
        (e) => e.document && e.document.fileName.toLowerCase().endsWith(".htmlx")
      );
      if (ed) {
        ed.insertSnippet(new vscode.SnippetString(msg.text));
      } else {
        vscode.env.clipboard.writeText(msg.text);
        vscode.window.setStatusBarMessage("No .htmlx editor visible; copied snippet instead", 2500);
      }
      return;
    }
    if (msg.type === "previewFile" && typeof msg.file === "string" && msg.file) {
      openOrSwitchForTarget(ctx.deps, msg.file, null, { explicit: true, preserveFocus: true });
      return;
    }
    if (msg.type === "requestWidgetCatalog" && ctx.deps && ctx.deps.lspClient) {
      ctx.deps.lspClient.fetchWidgetCatalog(ctx.targetPath).then((items) => {
        ctx.panel.webview.postMessage({ type: "widgetCatalog", items });
      });
      return;
    }
    if (
      msg.type === "studioCmd" &&
      msg.payload &&
      msg.payload.cmd === "setWorkbenchMode" &&
      ctx.deps &&
      ctx.deps.context &&
      ctx.deps.context.workspaceState
    ) {
      ctx.deps.context.workspaceState.update(`krui.wbMode.${normalizeFsPath(ctx.targetPath)}`, msg.payload.mode);
    }
    forwardWebviewCommand(msg, ctx.sendPacket);
  });
}

function disposeSession(ctx, opts) {
  if (ctx.disposed) return;
  ctx.disposed = true;
  if (!opts || opts.suppressAutoReopen !== false) {
    lastClosedTargetPath = normalizeFsPath(ctx.targetPath);
    suppressAutoOpenUntil = Date.now() + MANUAL_CLOSE_COOLDOWN_MS;
  }
  ctx.diagnostics.clear();
  ctx.highlighter.clear();
  ctx.selectionDispatcher.dispose();
  const sock = ctx.socket;
  if (sock && !sock.destroyed) {
    try {
      ctx.sendPacket(OP.SHUTDOWN, null);
      sock.end();
    } catch (_) {}
  }
  const killTimer = setTimeout(() => {
    if (sock && !sock.destroyed) {
      try {
        sock.destroy();
      } catch (_) {}
    }
    terminateChildProcessTree(ctx.child);
  }, 600);
  if (killTimer.unref) killTimer.unref();
  try {
    ctx.panel.dispose();
  } catch (_) {}
  if (activeSession && activeSession.targetPath === ctx.targetPath) {
    activeSession = null;
  }
}

function renderWebviewHtml(context, webview, initialTheme, initialFrame) {
  const mediaRoot = path.join(context.extensionPath, "media");
  const htmlPath = path.join(mediaRoot, "webview.html");
  const cssUri = webview.asWebviewUri(vscode.Uri.file(path.join(mediaRoot, "webview.css")));
  const cameraJsUri = webview.asWebviewUri(vscode.Uri.file(path.join(mediaRoot, "viewport_camera.js")));
  const studioJsUri = webview.asWebviewUri(vscode.Uri.file(path.join(mediaRoot, "webview_studio.js")));
  const jsUri = webview.asWebviewUri(vscode.Uri.file(path.join(mediaRoot, "webview.js")));
  const nonce = crypto.randomBytes(16).toString("hex");
  return fs
    .readFileSync(htmlPath, "utf8")
    .replaceAll("{{cspSource}}", webview.cspSource)
    .replaceAll("{{nonce}}", nonce)
    .replaceAll("{{cssUri}}", String(cssUri))
    .replaceAll("{{cameraJsUri}}", String(cameraJsUri))
    .replaceAll("{{studioJsUri}}", String(studioJsUri))
    .replaceAll("{{jsUri}}", String(jsUri))
    .replaceAll("{{initialTheme}}", escapeHtmlAttr(initialTheme))
    .replaceAll("{{initialFrame}}", escapeHtmlAttr(initialFrame));
}

function escapeHtmlAttr(str) {
  return String(str).replace(/[^a-zA-Z0-9_-]/g, "");
}

module.exports = { activate, deactivate };
