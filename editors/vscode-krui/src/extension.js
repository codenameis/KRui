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
const { checkDedicatedPreviewGroup, resolveRevealColumn } = require("./panel_layout");

const MANUAL_CLOSE_COOLDOWN_MS = 800;
const FOLLOW_SWITCH_DEBOUNCE_MS = 180;
const INITIAL_AUTO_OPEN_DELAY_MS = 80;
const OVERLAY_STATE_KEY = "krui.overlayEnabled";
const CANVAS_BG_STATE_KEY = "krui.canvasBackground";
const LAST_TARGET_STATE_KEY = "krui.lastPreviewTarget";
const LAST_PINNED_STATE_KEY = "krui.lastPreviewPinned";
let activeSession = null;
let lspClient = null;
let statusBarItem = null;
let followSwitchTimer = null;
let initialAutoOpenTimer = null;
let serializerRestored = false;
let lastClosedTargetPath = "";
let suppressAutoOpenUntil = 0;
let lastCodeViewColumn = null;

function clearInitialAutoOpenTimer() {
  if (initialAutoOpenTimer !== null) {
    clearTimeout(initialAutoOpenTimer);
    initialAutoOpenTimer = null;
  }
}

function clearFollowSwitchTimer() {
  if (followSwitchTimer !== null) {
    clearTimeout(followSwitchTimer);
    followSwitchTimer = null;
  }
}

function getFollowMode() {
  const raw = String(vscode.workspace.getConfiguration("krui").get("followActiveEditor", "smart") || "smart");
  return raw === "always" || raw === "manual" ? raw : "smart";
}

function getStoredOverlayEnabled(context) {
  const ws = context && context.workspaceState;
  if (!ws || typeof ws.get !== "function") return true;
  const saved = ws.get(OVERLAY_STATE_KEY);
  return typeof saved === "boolean" ? saved : true;
}

function getStoredCanvasBg(context) {
  const ws = context && context.workspaceState;
  if (ws && typeof ws.get === "function") {
    const saved = ws.get(CANVAS_BG_STATE_KEY);
    if (typeof saved === "string" && saved.trim().length > 0) {
      return saved.trim().toLowerCase();
    }
  }
  const cfg = String(vscode.workspace.getConfiguration("krui").get("defaultCanvasBackground") || "checker").trim().toLowerCase();
  return cfg || "checker";
}

function persistPreviewState(context, targetPath, pinned) {
  const ws = context && context.workspaceState;
  if (!ws || typeof ws.update !== "function") return;
  if (targetPath) ws.update(LAST_TARGET_STATE_KEY, targetPath);
  if (typeof pinned === "boolean") ws.update(LAST_PINNED_STATE_KEY, pinned);
}

function updateStatusBar(editor) {
  if (!statusBarItem) return;
  const ed = editor !== undefined ? editor : vscode.window.activeTextEditor;
  const rawPath = ed && ed.document && ed.document.uri && ed.document.uri.scheme === "file" ? ed.document.fileName : "";
  const resolved = resolvePreviewTargetPath(rawPath);
  const hasTarget = Boolean(resolved && resolved.toLowerCase().endsWith(".htmlx"));
  if (activeSession && !activeSession.isExited()) {
    statusBarItem.text = `$(eye) KRui: ${path.basename(activeSession.targetPath)}`;
    statusBarItem.tooltip = `Show KRui Live Preview (${activeSession.targetPath})`;
    statusBarItem.show();
  } else if (hasTarget) {
    statusBarItem.text = "$(open-preview) KRui";
    statusBarItem.tooltip = `Open KRui Live Preview (${path.basename(resolved)})`;
    statusBarItem.show();
  } else {
    statusBarItem.hide();
  }
}

function isLanguageServerEnabled() {
  return Boolean(vscode.workspace.getConfiguration("krui").get("enableLanguageServer", true));
}

function isAutoOpenEnabled() {
  return Boolean(vscode.workspace.getConfiguration("krui").get("autoOpenPreview", true));
}

function isLockPreviewGroupEnabled() {
  return Boolean(vscode.workspace.getConfiguration("krui").get("lockPreviewGroup", true));
}

function trackCodeEditorColumn(editor) {
  if (
    !editor ||
    !editor.document ||
    !editor.document.uri ||
    editor.document.uri.scheme !== "file" ||
    typeof editor.viewColumn !== "number" ||
    editor.viewColumn < 1
  ) {
    return;
  }
  const previewCol = activeSession && !activeSession.isExited() ? activeSession.panel.viewColumn : null;
  if (typeof previewCol !== "number" || editor.viewColumn !== previewCol) {
    lastCodeViewColumn = editor.viewColumn;
  }
}

function maybeLockPreviewGroup(ctx, isRetry) {
  if (!ctx || ctx.disposed || !ctx.panel || !isLockPreviewGroupEnabled() || !ctx.panel.active) {
    return;
  }
  const col = ctx.panel.viewColumn;
  if (typeof col !== "number" || col < 1 || ctx.autoLockedColumn === col) {
    return;
  }
  const status = checkDedicatedPreviewGroup(vscode.window && vscode.window.tabGroups, col);
  if (status === "stale_active_group") {
    if (!isRetry) {
      queueMicrotask(() => maybeLockPreviewGroup(ctx, true));
    }
    return;
  }
  if (status !== "ready") {
    return;
  }
  if (!vscode.commands || typeof vscode.commands.executeCommand !== "function") {
    return;
  }
  ctx.autoLockedColumn = col;
  Promise.resolve(vscode.commands.executeCommand("workbench.action.lockEditorGroup")).catch((err) => {
    ctx.autoLockedColumn = null;
    ctx.output.appendLine(`[panel] lockEditorGroup failed: ${err && err.message ? err.message : String(err)}`);
  });
}

function revealPreviewPanel(session, activeEditor, opts) {
  if (!session || !session.panel || typeof session.panel.reveal !== "function") {
    return;
  }
  const activeCol = activeEditor && typeof activeEditor.viewColumn === "number" ? activeEditor.viewColumn : null;
  const targetCol = resolveRevealColumn(
    session.panel.viewColumn,
    activeCol,
    session.panel.visible,
    Boolean(opts && opts.explicit),
    vscode.ViewColumn.Beside
  );
  if (targetCol !== null) {
    session.panel.reveal(targetCol, !opts || opts.preserveFocus !== false);
  }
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
  const lower = rawPath.toLowerCase();
  if (lower.endsWith(".css")) {
    const siblingHtmlx = rawPath.slice(0, -4) + ".htmlx";
    if (fs.existsSync(siblingHtmlx)) return siblingHtmlx;
  } else if (lower.endsWith(".rs")) {
    const siblingHtmlx = rawPath.slice(0, -3) + ".htmlx";
    if (fs.existsSync(siblingHtmlx)) return siblingHtmlx;
  }
  return rawPath;
}

function isSameComponentSibling(filePath, targetPath) {
  if (!filePath || !targetPath) return false;
  const resolved = resolvePreviewTargetPath(filePath);
  return normalizeFsPath(resolved) === normalizeFsPath(targetPath);
}

function openOrSwitchForTarget(deps, rawTargetPath, editor, opts) {
  const targetPath = resolvePreviewTargetPath(rawTargetPath);
  const explicit = Boolean(opts && opts.explicit);
  const preserveFocus = !opts || opts.preserveFocus !== false;
  if (!targetPath || (!isLiveSourceFile(targetPath) && !targetPath.toLowerCase().endsWith(".htmlx"))) return;
  if (activeSession && activeSession.isExited()) {
    activeSession.dispose({ suppressAutoReopen: false });
    activeSession = null;
  }
  if (activeSession) {
    const followMode = getFollowMode();
    if (!explicit && followMode === "manual") {
      updateStatusBar(editor);
      return;
    }
    const canSwitch = targetPath.toLowerCase().endsWith(".htmlx") && (!activeSession.isPinned() || explicit);
    if (canSwitch && normalizeFsPath(activeSession.targetPath) !== normalizeFsPath(targetPath)) {
      const doc = (editor && editor.document) || findOpenTextDocument(targetPath);
      const dirtyText = doc && doc.isDirty ? doc.getText() : null;
      const cursorPos = editor && editor.document.fileName.toLowerCase().endsWith(".htmlx")
        ? toCompilerPosition(editor.selection.active)
        : null;
      activeSession.switchTarget(targetPath, dirtyText, cursorPos);
    }
    revealPreviewPanel(activeSession, editor || vscode.window.activeTextEditor, { explicit, preserveFocus });
    updateStatusBar(editor);
    return;
  }
  if (!explicit && (getFollowMode() === "manual" || !isAutoOpenEnabled() || shouldSuppressAutoOpen(targetPath, false))) {
    updateStatusBar(editor);
    return;
  }
  if (!explicit && !targetPath.toLowerCase().endsWith(".htmlx")) return;
  activeSession = createPreviewSession(deps, targetPath, preserveFocus);
  updateStatusBar(editor);
}

function scheduleFollowSwitch(deps, targetPath, editor) {
  clearFollowSwitchTimer();
  const followMode = getFollowMode();
  if (followMode === "manual") return;
  if (followMode === "always" || !activeSession || activeSession.isExited()) {
    openOrSwitchForTarget(deps, targetPath, editor, { explicit: false, preserveFocus: true });
    return;
  }
  followSwitchTimer = setTimeout(() => {
    followSwitchTimer = null;
    const currentEd = vscode.window.activeTextEditor;
    if (!currentEd) {
      const visible = Array.isArray(vscode.window.visibleTextEditors) ? vscode.window.visibleTextEditors : [];
      const stillVisible = visible.some(
        (ed) => ed && ed.document && ed.document.uri && ed.document.uri.scheme === "file"
          && normalizeFsPath(resolvePreviewTargetPath(ed.document.fileName)) === normalizeFsPath(targetPath)
      );
      if (!stillVisible) return;
    } else if (currentEd.document.uri.scheme === "file") {
      const currentPath = resolvePreviewTargetPath(currentEd.document.fileName);
      if (normalizeFsPath(currentPath) !== normalizeFsPath(targetPath)) return;
    } else {
      return;
    }
    openOrSwitchForTarget(deps, targetPath, currentEd || editor, { explicit: false, preserveFocus: true });
  }, FOLLOW_SWITCH_DEBOUNCE_MS);
  if (followSwitchTimer.unref) followSwitchTimer.unref();
}

function handleActiveEditorFocus(deps, echoGuard, selectionDispatcher, editor) {
  trackCodeEditorColumn(editor);
  updateStatusBar(editor);
  if (!editor || editor.document.uri.scheme !== "file") {
    clearFollowSwitchTimer();
    return;
  }
  const fileName = editor.document.fileName;
  const lower = fileName.toLowerCase();
  if (!lower.endsWith(".htmlx") && !lower.endsWith(".css") && !lower.endsWith(".rs")) {
    clearFollowSwitchTimer();
    return;
  }
  const resolved = resolvePreviewTargetPath(fileName);
  if (!resolved.toLowerCase().endsWith(".htmlx")) {
    clearFollowSwitchTimer();
    return;
  }
  if (
    activeSession &&
    !activeSession.isExited() &&
    isSameComponentSibling(fileName, activeSession.targetPath)
  ) {
    clearFollowSwitchTimer();
    if (lower.endsWith(".htmlx")) {
      const { line, column } = toCompilerPosition(editor.selection.active);
      if (!echoGuard.shouldIgnoreEditorEvent(fileName, line, column)) {
        selectionDispatcher.clearDedupe();
        selectionDispatcher.trigger({ file: fileName, line, column });
      }
    }
    return;
  }
  scheduleFollowSwitch(deps, resolved, editor);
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
    } else if (doc.fileName.toLowerCase().endsWith(".rs")) {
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
    if (e.affectsConfiguration("krui.lockPreviewGroup") && activeSession && !activeSession.isExited()) {
      activeSession.syncLockSetting(isLockPreviewGroupEnabled());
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
  const highlighter = createSourceHighlighter(vscode, echoGuard, output, () => ({
    previewViewColumn: activeSession && !activeSession.isExited() ? activeSession.panel.viewColumn : null,
    lastCodeViewColumn,
  }));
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
  const deps = {
    context,
    diagnostics,
    lspDiagnostics,
    output,
    highlighter,
    selectionDispatcher,
    getLspClient: () => lspClient,
  };
  context.subscriptions.push(diagnostics, lspDiagnostics, output, highlighter, selectionDispatcher, lspClient);

  const openCmd = vscode.commands.registerCommand("krui.openLivePreview", (uriArg) => {
    const editor = vscode.window.activeTextEditor;
    const rawTarget =
      uriArg && typeof uriArg.fsPath === "string"
        ? uriArg.fsPath
        : editor && editor.document.uri.scheme === "file"
          ? editor.document.fileName
          : "";
    if (!rawTarget) {
      vscode.window.showWarningMessage("Open an .htmlx file first to launch KRui Live Preview.");
      return;
    }
    const targetPath = resolvePreviewTargetPath(rawTarget);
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

  const statusBarCmd = vscode.commands.registerCommand("krui.showOrOpenLivePreview", () => {
    if (activeSession && !activeSession.isExited()) {
      revealPreviewPanel(activeSession, vscode.window.activeTextEditor, { explicit: true, preserveFocus: true });
      updateStatusBar();
      return;
    }
    const ed = vscode.window.activeTextEditor;
    if (!ed || ed.document.uri.scheme !== "file") {
      vscode.window.showWarningMessage("Open an .htmlx file first to launch KRui Live Preview.");
      return;
    }
    const resolved = resolvePreviewTargetPath(ed.document.fileName);
    if (!isLiveSourceFile(resolved)) {
      vscode.window.showWarningMessage("KRui Live Preview supports .htmlx, .css, and sibling .rs files.");
      return;
    }
    openOrSwitchForTarget(deps, resolved, ed, { explicit: true, preserveFocus: true });
  });

  const toggleAutoCmd = vscode.commands.registerCommand("krui.toggleAutoOpenPreview", async () => {
    const next = !isAutoOpenEnabled();
    await setAutoOpenEnabled(next);
    if (activeSession && !activeSession.isExited()) activeSession.postTargetState();
    vscode.window.setStatusBarMessage(`KRui Auto-Open Preview: ${next ? "ON" : "OFF"}`, 2500);
  });

  const toggleOverlayCmd = vscode.commands.registerCommand("krui.toggleDesignOverlay", async () => {
    const next = !getStoredOverlayEnabled(context);
    if (context.workspaceState && typeof context.workspaceState.update === "function") {
      await context.workspaceState.update(OVERLAY_STATE_KEY, next);
    }
    if (activeSession && !activeSession.isExited()) {
      activeSession.setOverlay("guides", next);
    }
    vscode.window.setStatusBarMessage(`KRui Design Overlay: ${next ? "ON" : "OFF"}`, 2000);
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

  context.subscriptions.push(openCmd, statusBarCmd, toggleAutoCmd, toggleOverlayCmd, restartLspCmd, insertWidgetCmd);
  if (typeof vscode.window.createStatusBarItem === "function") {
    statusBarItem = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Right, 95);
    statusBarItem.command = "krui.showOrOpenLivePreview";
    context.subscriptions.push(statusBarItem);
  }
  serializerRestored = false;
  if (typeof vscode.window.registerWebviewPanelSerializer === "function") {
    const serializerSub = vscode.window.registerWebviewPanelSerializer("kruiLivePreview", {
      async deserializeWebviewPanel(panel, webviewState) {
        serializerRestored = true;
        clearInitialAutoOpenTimer();
        const fromWebview = webviewState && typeof webviewState.targetPath === "string" ? webviewState.targetPath : "";
        const ws = context.workspaceState;
        const fromWs = ws && typeof ws.get === "function" ? String(ws.get(LAST_TARGET_STATE_KEY) || "") : "";
        const savedPinned = ws && typeof ws.get === "function" ? Boolean(ws.get(LAST_PINNED_STATE_KEY)) : false;
        const candidate = fromWebview || fromWs;
        let isValidFile = false;
        if (candidate && candidate.toLowerCase().endsWith(".htmlx")) {
          try {
            isValidFile = fs.statSync(candidate).isFile();
          } catch (_) {
            isValidFile = false;
          }
        }
        if (!isValidFile) {
          panel.dispose();
          return;
        }
        if (activeSession) {
          activeSession.dispose({ suppressAutoReopen: false });
          activeSession = null;
        }
        activeSession = createPreviewSession(deps, candidate, true, panel, savedPinned);
        updateStatusBar();
      },
    });
    context.subscriptions.push(serializerSub);
  }
  registerEditorSubscriptions(deps, echoGuard);

  const initialEditor = vscode.window.activeTextEditor;
  trackCodeEditorColumn(initialEditor);
  updateStatusBar(initialEditor);
  if (initialEditor && initialEditor.document.uri.scheme === "file") {
    if (isLanguageServerEnabled()) {
      lspClient.ensureStartedForDoc(initialEditor.document);
    }
    const resolvedInitial = resolvePreviewTargetPath(initialEditor.document.fileName);
    if (resolvedInitial.toLowerCase().endsWith(".htmlx")) {
      // [Domain Why]: Defer initial auto-open briefly so VS Code's WebviewPanelSerializer wins on restore.
      initialAutoOpenTimer = setTimeout(() => {
        initialAutoOpenTimer = null;
        if (serializerRestored || activeSession) return;
        openOrSwitchForTarget(deps, resolvedInitial, initialEditor, {
          explicit: false,
          preserveFocus: true,
        });
      }, INITIAL_AUTO_OPEN_DELAY_MS);
      if (initialAutoOpenTimer.unref) initialAutoOpenTimer.unref();
    }
  }
}

function deactivate() {
  clearInitialAutoOpenTimer();
  clearFollowSwitchTimer();
  lastCodeViewColumn = null;
  if (lspClient) {
    lspClient.dispose();
    lspClient = null;
  }
  if (activeSession) {
    activeSession.dispose();
    activeSession = null;
  }
  if (statusBarItem) {
    statusBarItem.dispose();
    statusBarItem = null;
  }
}

function isLiveSourceFile(filePath) {
  const lower = String(filePath || "").toLowerCase();
  return lower.endsWith(".htmlx") || lower.endsWith(".css");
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

function safeMtimeMs(filePath) {
  try {
    return fs.statSync(filePath).mtimeMs;
  } catch (_) {
    return null;
  }
}

function buildCliCommand(workspaceRoot, serveArgs) {
  const config = vscode.workspace.getConfiguration("krui");
  const cliPath = String(config.get("cliPath") || "").trim();
  if (cliPath.length > 0) {
    return { cmd: cliPath, args: serveArgs };
  }
  const binName = process.platform === "win32" ? "krui.exe" : "krui";
  const envTarget = String(process.env.CARGO_TARGET_DIR || "").trim();
  const targetRoot = envTarget
    ? path.resolve(workspaceRoot, envTarget)
    : path.join(workspaceRoot, "target");
  const releaseBin = path.join(targetRoot, "release", binName);
  const debugBin = path.join(targetRoot, "debug", binName);
  const relMtime = safeMtimeMs(releaseBin);
  const dbgMtime = safeMtimeMs(debugBin);
  if (relMtime !== null && (dbgMtime === null || relMtime >= dbgMtime)) {
    return { cmd: releaseBin, args: serveArgs };
  }
  if (dbgMtime !== null) {
    return { cmd: debugBin, args: serveArgs };
  }
  const hasWorkspaceCli = fs.existsSync(path.join(workspaceRoot, "crates", "cli", "Cargo.toml"));
  if (hasWorkspaceCli) {
    return { cmd: "cargo", args: ["run", "-q", "-p", "krui-cli", "--", ...serveArgs] };
  }
  return { cmd: "krui", args: serveArgs };
}

function createWebviewPanel(context, targetPath, defaultTheme, defaultFrame, defaultCanvasBg, preserveFocus) {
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
  panel.webview.html = renderWebviewHtml(context, panel.webview, defaultTheme, defaultFrame, defaultCanvasBg);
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

function sendInitialMetricsBundle(ctx) {
  if (!ctx.socket || ctx.socket.destroyed || !ctx.socket.writable || !ctx.webviewMetrics || ctx.metricsSent) {
    return;
  }
  ctx.metricsSent = true;
  const packets = [];
  if (ctx.defaultFrame === "none") {
    const rb = Buffer.allocUnsafe(4);
    rb.writeUInt16LE(ctx.webviewMetrics.stageWidth, 0);
    rb.writeUInt16LE(ctx.webviewMetrics.stageHeight, 2);
    packets.push(buildFramedPacket(OP.RESIZE, rb));
  }
  const scale = Math.max(1, Math.min(3, Math.round(ctx.webviewMetrics.dpr * 4) / 4));
  packets.push(buildFramedPacket(OP.STUDIO_JSON, Buffer.from(JSON.stringify({ cmd: "setRenderScale", scale }), "utf8")));
  packets.push(buildFramedPacket(OP.STUDIO_JSON, Buffer.from(JSON.stringify({ cmd: "requestSync" }), "utf8")));
  ctx.socket.write(Buffer.concat(packets));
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
      const packets = [];
      if (ctx.defaultTheme && ctx.defaultTheme !== "system") {
        packets.push(buildFramedPacket(OP.SET_COLOR_SCHEME, Buffer.from(ctx.defaultTheme, "utf8")));
      }
      const guidesBuf = Buffer.allocUnsafe(1 + 6);
      guidesBuf[0] = ctx.overlayEnabled ? 1 : 0;
      guidesBuf.write("guides", 1, "utf8");
      packets.push(buildFramedPacket(OP.SET_OVERLAY, guidesBuf));
      packets.push(
        buildFramedPacket(OP.STUDIO_JSON, Buffer.from(JSON.stringify({ cmd: "setExternalHud", enabled: true }), "utf8"))
      );
      packets.push(
        buildFramedPacket(OP.STUDIO_JSON, Buffer.from(JSON.stringify({ cmd: "setCanvasBg", bg: ctx.canvasBg }), "utf8"))
      );
      if (typeof ctx.lastIdeDark === "boolean") {
        packets.push(
          buildFramedPacket(
            OP.STUDIO_JSON,
            Buffer.from(JSON.stringify({ cmd: "setSystemColorScheme", dark: ctx.lastIdeDark }), "utf8")
          )
        );
      }
      for (const doc of vscode.workspace.textDocuments) {
        if (doc.uri.scheme === "file" && doc.isDirty && isLiveSourceFile(doc.fileName)) {
          packets.push(buildFramedPacket(OP.BUFFER_UPDATE, encodeBufferUpdatePayload(doc.fileName, doc.getText())));
        }
      }
      if (normalizeFsPath(ctx.targetPath) !== normalizeFsPath(ctx.initialTargetPath)) {
        packets.push(buildFramedPacket(OP.SWITCH_TARGET, encodeSwitchTargetPayload(ctx.targetPath)));
        ctx.postTargetState();
      }
      const ws = ctx.deps && ctx.deps.context && ctx.deps.context.workspaceState;
      const savedMode = ws && typeof ws.get === "function"
        ? ws.get(`krui.wbMode.${normalizeFsPath(ctx.targetPath)}`)
        : null;
      if (typeof savedMode === "string" && savedMode) {
        packets.push(
          buildFramedPacket(
            OP.STUDIO_JSON,
            Buffer.from(JSON.stringify({ cmd: "setWorkbenchMode", mode: savedMode }), "utf8")
          )
        );
      }
      if (ctx.webviewMetrics && !ctx.metricsSent) {
        ctx.metricsSent = true;
        if (ctx.defaultFrame === "none") {
          const rb = Buffer.allocUnsafe(4);
          rb.writeUInt16LE(ctx.webviewMetrics.stageWidth, 0);
          rb.writeUInt16LE(ctx.webviewMetrics.stageHeight, 2);
          packets.push(buildFramedPacket(OP.RESIZE, rb));
        }
        const scale = Math.max(1, Math.min(3, Math.round(ctx.webviewMetrics.dpr * 4) / 4));
        packets.push(
          buildFramedPacket(OP.STUDIO_JSON, Buffer.from(JSON.stringify({ cmd: "setRenderScale", scale }), "utf8"))
        );
      }
      packets.push(
        buildFramedPacket(OP.STUDIO_JSON, Buffer.from(JSON.stringify({ cmd: "setPickMode", enabled: true }), "utf8"))
      );
      packets.push(buildFramedPacket(OP.STUDIO_JSON, Buffer.from(JSON.stringify({ cmd: "requestSync" }), "utf8")));
      // [Perf Why]: Flush initial handshake in one write so the server applies all prefs in a single tick.
      sock.write(Buffer.concat(packets));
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

function createPreviewSession(appDeps, targetPath, preserveFocus, existingPanel, initialPinned) {
  const { context, diagnostics, output, highlighter, selectionDispatcher } = appDeps;
  const workspaceRoot = findWorkspaceRoot(targetPath);
  const config = vscode.workspace.getConfiguration("krui");
  const defaultTheme = String(config.get("defaultColorScheme") || "system");
  const defaultFrame = String(config.get("defaultDeviceFrame") || "none");
  const defaultUiTheme = String(config.get("defaultTheme") || "auto");
  const defaultCanvasBg = getStoredCanvasBg(context);
  const previewStylesheets = config.get("previewStylesheets");
  const panel = existingPanel
    ? configureExistingPanel(context, existingPanel, targetPath, defaultTheme, defaultFrame, defaultCanvasBg)
    : createWebviewPanel(context, targetPath, defaultTheme, defaultFrame, defaultCanvasBg, preserveFocus);
  persistPreviewState(context, targetPath, Boolean(initialPinned));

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
  const deps = {
    context,
    panel,
    diagnostics,
    lspDiagnostics: appDeps.lspDiagnostics,
    output,
    highlighter,
    selectionDispatcher,
    defaultFrame,
    defaultCanvasBg,
    getLspClient: appDeps.getLspClient || (() => lspClient),
  };
  const ctx = buildSessionContext(deps, workspaceRoot, targetPath, defaultTheme, child, Boolean(initialPinned));
  attachChildStreams(ctx);
  attachWebviewBridge(ctx);
  if (typeof panel.onDidChangeViewState === "function") {
    ctx.viewStateDisposable = panel.onDidChangeViewState((e) => {
      const wp = e && e.webviewPanel ? e.webviewPanel : panel;
      if (ctx.autoLockedColumn !== null && typeof wp.viewColumn === "number" && wp.viewColumn !== ctx.autoLockedColumn) {
        ctx.autoLockedColumn = null;
      }
      if (wp.active) {
        maybeLockPreviewGroup(ctx, false);
      }
    });
  }
  if (panel.active) {
    queueMicrotask(() => maybeLockPreviewGroup(ctx, false));
  }
  panel.onDidDispose(() => ctx.dispose({ suppressAutoReopen: true }));

  return {
    get targetPath() {
      return ctx.targetPath;
    },
    panel,
    isExited: () => ctx.childExited,
    isPinned: () => ctx.pinned,
    switchTarget: ctx.switchTarget,
    setOverlay: ctx.setOverlay,
    postTargetState: ctx.postTargetState,
    syncLockSetting: ctx.syncLockSetting,
    sendBufferUpdate: ctx.sendBufferUpdate,
    sendBufferSaved: ctx.sendBufferSaved,
    sendSelectAtSource: ctx.sendSelectAtSource,
    dispose: ctx.dispose,
  };
}

function configureExistingPanel(context, panel, targetPath, defaultTheme, defaultFrame, defaultCanvasBg) {
  panel.title = `KRui Preview: ${path.basename(targetPath)}`;
  panel.webview.options = {
    enableScripts: true,
    localResourceRoots: [vscode.Uri.file(path.join(context.extensionPath, "media"))],
  };
  panel.webview.html = renderWebviewHtml(context, panel.webview, defaultTheme, defaultFrame, defaultCanvasBg);
  return panel;
}

function isVscodeColorThemeDark(theme) {
  const t = theme !== undefined
    ? theme
    : (vscode.window && vscode.window.activeColorTheme);
  if (!t || typeof t.kind !== "number") return null;
  // vscode.ColorThemeKind: Light = 1, Dark = 2, HighContrast = 3, HighContrastLight = 4
  return t.kind === 2 || t.kind === 3;
}

function buildSessionContext(deps, workspaceRoot, targetPath, defaultTheme, child, initialPinned) {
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
    pinned: Boolean(initialPinned),
    overlayEnabled: getStoredOverlayEnabled(deps.context),
    canvasBg: deps.defaultCanvasBg || getStoredCanvasBg(deps.context),
    lastIdeDark: isVscodeColorThemeDark(),
    colorThemeDisposable: null,
    autoLockedColumn: null,
    viewStateDisposable: null,
    defaultTheme,
    defaultFrame: deps.defaultFrame || "none",
    webviewMetrics: null,
    metricsSent: false,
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
    sendOverlayPacket(slug, enabled) {
      const slugBuf = Buffer.from(String(slug || ""), "utf8");
      const body = Buffer.allocUnsafe(1 + slugBuf.length);
      body[0] = enabled ? 1 : 0;
      slugBuf.copy(body, 1);
      ctx.sendPacket(OP.SET_OVERLAY, body);
    },
    setOverlay(slug, enabled) {
      if (slug === "guides") ctx.overlayEnabled = Boolean(enabled);
      ctx.sendOverlayPacket(slug, enabled);
      ctx.postToWebview({ type: "overlayToggled", slug, enabled: Boolean(enabled) });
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
        guides: ctx.overlayEnabled,
      });
    },
    switchTarget(newTargetPath, initialText, cursorPos) {
      if (ctx.disposed || ctx.childExited) return;
      if (normalizeFsPath(ctx.targetPath) === normalizeFsPath(newTargetPath)) return;
      ctx.targetPath = newTargetPath;
      ctx.panel.title = `KRui: ${path.basename(newTargetPath)}`;
      persistPreviewState(ctx.deps.context, newTargetPath, ctx.pinned);
      ctx.diagnostics.clear();
      ctx.highlighter.clear();
      ctx.selectionDispatcher.clearDedupe();
      if (typeof initialText === "string") {
        ctx.sendBufferUpdate(newTargetPath, initialText);
      }
      ctx.sendPacket(OP.SWITCH_TARGET, encodeSwitchTargetPayload(newTargetPath));
      ctx.postTargetState();
      updateStatusBar();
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
    syncLockSetting(enabled) {
      if (!enabled) {
        ctx.autoLockedColumn = null;
        return;
      }
      maybeLockPreviewGroup(ctx, false);
    },
    dispose: (opts) => disposeSession(ctx, opts),
  };
  if (vscode.window && typeof vscode.window.onDidChangeActiveColorTheme === "function") {
    ctx.colorThemeDisposable = vscode.window.onDidChangeActiveColorTheme((nextTheme) => {
      const dark = isVscodeColorThemeDark(nextTheme);
      if (typeof dark !== "boolean" || ctx.lastIdeDark === dark) return;
      ctx.lastIdeDark = dark;
      ctx.sendPacket(
        OP.STUDIO_JSON,
        Buffer.from(JSON.stringify({ cmd: "setSystemColorScheme", dark }), "utf8")
      );
    });
  }
  return ctx;
}

function attachWebviewBridge(ctx) {
  ctx.panel.webview.onDidReceiveMessage((msg) => {
    if (!msg || typeof msg !== "object") return;
    if (msg.type === "webviewReady") {
      ctx.webviewReady = true;
      const sw = Number(msg.stageWidth || 0);
      const sh = Number(msg.stageHeight || 0);
      if (Number.isFinite(sw) && sw > 0 && Number.isFinite(sh) && sh > 0) {
        const dpr = Number.isFinite(Number(msg.dpr)) && Number(msg.dpr) > 0 ? Number(msg.dpr) : 1.0;
        ctx.webviewMetrics = {
          dpr,
          stageWidth: Math.max(240, Math.min(1920, Math.floor(sw))),
          stageHeight: Math.max(200, Math.min(1200, Math.floor(sh))),
        };
      }
      for (const item of ctx.pendingToWebview) {
        ctx.panel.webview.postMessage(item);
      }
      ctx.pendingToWebview = [];
      ctx.postTargetState();
      sendInitialMetricsBundle(ctx);
      return;
    }
    if (msg.type === "setPinned") {
      ctx.pinned = Boolean(msg.pinned);
      persistPreviewState(ctx.deps.context, ctx.targetPath, ctx.pinned);
      ctx.postTargetState();
      return;
    }
    if (msg.type === "setOverlay" && msg.slug === "guides") {
      ctx.overlayEnabled = Boolean(msg.enabled);
      if (ctx.deps && ctx.deps.context && ctx.deps.context.workspaceState) {
        ctx.deps.context.workspaceState.update(OVERLAY_STATE_KEY, ctx.overlayEnabled);
      }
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
    if (msg.type === "requestWidgetCatalog") {
      const client = ctx.deps && typeof ctx.deps.getLspClient === "function" ? ctx.deps.getLspClient() : null;
      if (client) {
        client.fetchWidgetCatalog(ctx.targetPath).then((items) => {
          ctx.panel.webview.postMessage({ type: "widgetCatalog", items });
        });
      }
      return;
    }
    if (
      msg.type === "studioCmd" &&
      msg.payload &&
      msg.payload.cmd === "setSystemColorScheme" &&
      typeof msg.payload.dark === "boolean"
    ) {
      ctx.lastIdeDark = msg.payload.dark;
    }
    if (
      msg.type === "studioCmd" &&
      msg.payload &&
      msg.payload.cmd === "setCanvasBg" &&
      typeof msg.payload.bg === "string"
    ) {
      ctx.canvasBg = msg.payload.bg;
      if (ctx.deps && ctx.deps.context && ctx.deps.context.workspaceState) {
        ctx.deps.context.workspaceState.update(CANVAS_BG_STATE_KEY, msg.payload.bg);
      }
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
  clearFollowSwitchTimer();
  if (!opts || opts.suppressAutoReopen !== false) {
    lastClosedTargetPath = normalizeFsPath(ctx.targetPath);
    suppressAutoOpenUntil = Date.now() + MANUAL_CLOSE_COOLDOWN_MS;
  }
  ctx.diagnostics.clear();
  ctx.highlighter.clear();
  ctx.selectionDispatcher.dispose();
  if (ctx.colorThemeDisposable && typeof ctx.colorThemeDisposable.dispose === "function") {
    ctx.colorThemeDisposable.dispose();
    ctx.colorThemeDisposable = null;
  }
  if (ctx.viewStateDisposable && typeof ctx.viewStateDisposable.dispose === "function") {
    ctx.viewStateDisposable.dispose();
    ctx.viewStateDisposable = null;
  }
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
  updateStatusBar();
}

function renderWebviewHtml(context, webview, initialTheme, initialFrame, initialCanvasBg) {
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
    .replaceAll("{{initialFrame}}", escapeHtmlAttr(initialFrame))
    .replaceAll("{{initialCanvasBg}}", escapeHtmlBgAttr(initialCanvasBg || "checker"));
}

function escapeHtmlAttr(str) {
  return String(str).replace(/[^a-zA-Z0-9_-]/g, "");
}

function escapeHtmlBgAttr(str) {
  return String(str).replace(/[^a-zA-Z0-9#_-]/g, "");
}

module.exports = {
  activate,
  deactivate,
  buildCliCommand,
  resolvePreviewTargetPath,
  isSameComponentSibling,
};
