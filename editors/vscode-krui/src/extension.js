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

let activeSession = null;

function activate(context) {
  const diagnostics = vscode.languages.createDiagnosticCollection("krui");
  const output = vscode.window.createOutputChannel("KRui Live Preview");
  const echoGuard = createEchoGuard(180);
  const highlighter = createSourceHighlighter(vscode, echoGuard, output);
  const selectionDispatcher = createSelectionDispatcher((pos) => {
    if (activeSession && !activeSession.isExited()) {
      activeSession.sendSelectAtSource(pos.file, pos.line, pos.column);
    }
  }, 16);
  context.subscriptions.push(diagnostics, output, highlighter, selectionDispatcher);

  const openCmd = vscode.commands.registerCommand("krui.openLivePreview", () => {
    const editor = vscode.window.activeTextEditor;
    if (!editor) {
      vscode.window.showWarningMessage("Open a .krui file first to launch KRui Live Preview.");
      return;
    }
    const targetPath = editor.document.fileName;
    if (!isLiveSourceFile(targetPath)) {
      vscode.window.showWarningMessage("KRui Live Preview supports .krui and .css files.");
      return;
    }
    if (activeSession && !activeSession.isExited()) {
      if (
        targetPath.endsWith(".krui") &&
        normalizeFsPath(activeSession.targetPath) !== normalizeFsPath(targetPath)
      ) {
        activeSession.switchTarget(
          targetPath,
          editor.document.isDirty ? editor.document.getText() : null,
          toCompilerPosition(editor.selection.active)
        );
      }
      activeSession.panel.reveal(vscode.ViewColumn.Beside, true);
      return;
    }
    activeSession = createPreviewSession(
      context,
      diagnostics,
      output,
      highlighter,
      selectionDispatcher,
      targetPath
    );
  });

  const changeSub = vscode.workspace.onDidChangeTextDocument((e) => {
    if (!activeSession || e.document.uri.scheme !== "file") return;
    if (isLiveSourceFile(e.document.fileName)) {
      activeSession.sendBufferUpdate(e.document.fileName, e.document.getText());
    }
  });

  const saveSub = vscode.workspace.onDidSaveTextDocument((doc) => {
    if (!activeSession || doc.uri.scheme !== "file") return;
    if (isLiveSourceFile(doc.fileName)) {
      activeSession.sendBufferUpdate(doc.fileName, doc.getText());
      activeSession.sendBufferSaved(doc.fileName);
    }
  });

  const selSub = vscode.window.onDidChangeTextEditorSelection((e) => {
    if (!activeSession || activeSession.isExited()) return;
    const editor = e.textEditor;
    if (!editor || editor.document.uri.scheme !== "file") return;
    if (!editor.document.fileName.endsWith(".krui")) return;
    const { line, column } = toCompilerPosition(editor.selection.active);
    if (echoGuard.shouldIgnoreEditorEvent(editor.document.fileName, line, column)) return;
    selectionDispatcher.trigger({ file: editor.document.fileName, line, column });
  });

  const editorSub = vscode.window.onDidChangeActiveTextEditor((editor) => {
    if (!activeSession || activeSession.isExited()) return;
    if (!editor || editor.document.uri.scheme !== "file") return;
    const fileName = editor.document.fileName;
    if (!fileName.endsWith(".krui")) return;
    if (
      !activeSession.isPinned() &&
      normalizeFsPath(fileName) !== normalizeFsPath(activeSession.targetPath)
    ) {
      activeSession.switchTarget(
        fileName,
        editor.document.isDirty ? editor.document.getText() : null,
        toCompilerPosition(editor.selection.active)
      );
      return;
    }
    const { line, column } = toCompilerPosition(editor.selection.active);
    if (echoGuard.shouldIgnoreEditorEvent(fileName, line, column)) return;
    selectionDispatcher.trigger({ file: fileName, line, column });
  });

  context.subscriptions.push(openCmd, changeSub, saveSub, selSub, editorSub);
}

function deactivate() {
  if (activeSession) {
    activeSession.dispose();
    activeSession = null;
  }
}

function isLiveSourceFile(filePath) {
  return filePath.endsWith(".krui") || filePath.endsWith(".css");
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

function createWebviewPanel(context, targetPath, defaultTheme, defaultFrame) {
  const panel = vscode.window.createWebviewPanel(
    "kruiLivePreview",
    `KRui Preview: ${path.basename(targetPath)}`,
    vscode.ViewColumn.Beside,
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
    if (ctx.defaultTheme && ctx.defaultTheme !== "system") {
      ctx.sendPacket(OP.SET_COLOR_SCHEME, Buffer.from(ctx.defaultTheme, "utf8"));
    }
    for (const doc of vscode.workspace.textDocuments) {
      if (doc.uri.scheme === "file" && doc.isDirty && isLiveSourceFile(doc.fileName)) {
        ctx.sendBufferUpdate(doc.fileName, doc.getText());
      }
    }
    ctx.sendPacket(
      OP.STUDIO_JSON,
      Buffer.from(JSON.stringify({ cmd: "setPickMode", enabled: true }), "utf8")
    );
    ctx.sendPacket(OP.STUDIO_JSON, Buffer.from(JSON.stringify({ cmd: "requestSync" }), "utf8"));
    const active = vscode.window.activeTextEditor;
    if (active && active.document.uri.scheme === "file" && active.document.fileName.endsWith(".krui")) {
      const { line, column } = toCompilerPosition(active.selection.active);
      ctx.selectionDispatcher.reset();
      ctx.sendSelectAtSource(active.document.fileName, line, column);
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

function createPreviewSession(context, diagnostics, output, highlighter, selectionDispatcher, targetPath) {
  const workspaceRoot = findWorkspaceRoot(targetPath);
  const config = vscode.workspace.getConfiguration("krui");
  const defaultTheme = String(config.get("defaultColorScheme") || "system");
  const defaultFrame = String(config.get("defaultDeviceFrame") || "none");
  const panel = createWebviewPanel(context, targetPath, defaultTheme, defaultFrame);

  const relWatch = path.relative(workspaceRoot, targetPath);
  const watchArg = relWatch && !relWatch.startsWith("..") ? relWatch : targetPath;
  const serveArgs = ["serve", "--panel", "--studio", "--port", "0", "--watch", watchArg];
  if (defaultFrame && defaultFrame !== "none") serveArgs.push("--frame", defaultFrame);
  const { cmd, args } = buildCliCommand(workspaceRoot, serveArgs);
  output.appendLine(`[spawn] (${workspaceRoot}) ${cmd} ${args.join(" ")}`);

  const child = spawn(cmd, args, { cwd: workspaceRoot, shell: false, windowsHide: true });
  const deps = { panel, diagnostics, output, highlighter, selectionDispatcher };
  const ctx = buildSessionContext(deps, workspaceRoot, targetPath, defaultTheme, child);
  attachChildStreams(ctx);
  attachWebviewBridge(ctx);
  panel.onDidDispose(() => ctx.dispose());

  return {
    get targetPath() {
      return ctx.targetPath;
    },
    panel,
    isExited: () => ctx.childExited,
    isPinned: () => ctx.pinned,
    switchTarget: ctx.switchTarget,
    sendBufferUpdate: ctx.sendBufferUpdate,
    sendBufferSaved: ctx.sendBufferSaved,
    sendSelectAtSource: ctx.sendSelectAtSource,
    dispose: ctx.dispose,
  };
}

function buildSessionContext(deps, workspaceRoot, targetPath, defaultTheme, child) {
  const { panel, diagnostics, output, highlighter, selectionDispatcher } = deps;
  const ctx = {
    panel,
    diagnostics,
    output,
    highlighter,
    selectionDispatcher,
    workspaceRoot,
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
      if (cursorPos) {
        ctx.selectionDispatcher.reset();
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
    dispose: () => disposeSession(ctx),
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
      return;
    }
    if (msg.type === "setPinned") {
      ctx.pinned = Boolean(msg.pinned);
      ctx.postTargetState();
      return;
    }
    if (msg.type === "jumpToSource") {
      ctx.selectionDispatcher.clearDedupe();
      ctx.highlighter.revealAndHighlight(ctx.resolveDocPath(msg.file), msg, false);
      return;
    }
    if (msg.type === "syncSource") {
      ctx.selectionDispatcher.clearDedupe();
      ctx.highlighter.revealAndHighlight(
        ctx.resolveDocPath(msg.file),
        msg,
        msg.preserveFocus !== false
      );
      return;
    }
    forwardWebviewCommand(msg, ctx.sendPacket);
  });
}

function disposeSession(ctx) {
  if (ctx.disposed) return;
  ctx.disposed = true;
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
  const studioJsUri = webview.asWebviewUri(vscode.Uri.file(path.join(mediaRoot, "webview_studio.js")));
  const jsUri = webview.asWebviewUri(vscode.Uri.file(path.join(mediaRoot, "webview.js")));
  const nonce = crypto.randomBytes(16).toString("hex");
  return fs
    .readFileSync(htmlPath, "utf8")
    .replaceAll("{{cspSource}}", webview.cspSource)
    .replaceAll("{{nonce}}", nonce)
    .replaceAll("{{cssUri}}", String(cssUri))
    .replaceAll("{{studioJsUri}}", String(studioJsUri))
    .replaceAll("{{jsUri}}", String(jsUri))
    .replaceAll("{{initialTheme}}", escapeHtmlAttr(initialTheme))
    .replaceAll("{{initialFrame}}", escapeHtmlAttr(initialFrame));
}

function escapeHtmlAttr(str) {
  return String(str).replace(/[^a-zA-Z0-9_-]/g, "");
}

module.exports = { activate, deactivate };
