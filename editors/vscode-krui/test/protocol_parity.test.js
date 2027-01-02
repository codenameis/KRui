const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const net = require("node:net");
const Module = require("node:module");
const { EventEmitter } = require("node:events");
const { PassThrough } = require("node:stream");
const vm = require("node:vm");
const cp = require("node:child_process");
const { OP, buildFramedPacket, encodeWebviewCommand, encodeSwitchTargetPayload } = require("../src/panel_protocol");
const {
  normalizeFsPath,
  toCompilerPosition,
  toEditorRangeCoords,
  createSelectionDispatcher,
  createEchoGuard,
  createSourceHighlighter,
} = require("../src/source_sync");
const {
  extractTagAtPosition,
  extractEventHandlerAtPosition,
  resolveCustomTagDefinition,
  resolveEventHandlerDefinition,
} = require("../src/definition_provider");
const { computeDesiredRenderScale } = require("../media/viewport_camera");

test("VS Code OP constants match Rust panel_codec.rs OP_CMD_* 1-to-1", () => {
  const codecPath = path.resolve(__dirname, "../../../crates/cli/src/panel_codec.rs");
  const codecSrc = fs.readFileSync(codecPath, "utf8");
  const rustOps = {};
  const re = /pub const OP_CMD_([A-Z0-9_]+):\s*u8\s*=\s*0x([0-9a-fA-F]+);/g;
  let match;
  while ((match = re.exec(codecSrc)) !== null) {
    rustOps[match[1]] = Number.parseInt(match[2], 16);
  }
  assert.ok(Object.keys(rustOps).length >= 16, "expected OP_CMD_* constants in panel_codec.rs");
  assert.deepStrictEqual(OP, rustOps);
  assert.strictEqual(OP.SET_COLOR_SCHEME, 0x0b);
  assert.strictEqual(OP.STUDIO_JSON, 0x12);
  assert.strictEqual(OP.SWITCH_TARGET, 0x13);
});

test("encodeSwitchTargetPayload and switchTarget command encode OP.SWITCH_TARGET (0x13)", () => {
  const raw = encodeSwitchTargetPayload("apps/showcase/views/components/ComponentsPage.krui");
  assert.strictEqual(raw.toString("utf8"), "apps/showcase/views/components/ComponentsPage.krui");
  const pkt = encodeWebviewCommand({
    type: "switchTarget",
    path: "crates/ui/components/actions.krui",
  });
  assert.ok(pkt);
  assert.strictEqual(pkt.opcode, OP.SWITCH_TARGET);
  assert.strictEqual(pkt.body.toString("utf8"), "crates/ui/components/actions.krui");
});

test("encodeWebviewCommand encodes setTheme studioCmd onto OP.STUDIO_JSON (0x12)", () => {
  const pkt = encodeWebviewCommand({
    type: "studioCmd",
    payload: { cmd: "setTheme", slug: "liquid-glass" },
  });
  assert.ok(pkt);
  assert.strictEqual(pkt.opcode, OP.STUDIO_JSON);
  assert.deepStrictEqual(JSON.parse(pkt.body.toString("utf8")), {
    cmd: "setTheme",
    slug: "liquid-glass",
  });
});

test("webview.html uses pure-CSS System/Light/Dark scheme options and Studio UI", () => {
  const htmlPath = path.resolve(__dirname, "../media/webview.html");
  const html = fs.readFileSync(htmlPath, "utf8");
  for (const expected of [
    'value="system"',
    'value="light"',
    'value="dark"',
    'id="preset-select"',
    'value="panel-fit"',
    'value="hmi-800x480"',
    'value="hmi-1024x600"',
    'value="desktop-1280x800"',
    'value="desktop-1920x1080"',
    'id="ui-theme-select"',
    'value="auto"',
    'value="material3-expressive"',
    'value="tailwind"',
    'value="liquid-glass"',
    'id="studio-drawer"',
    'id="btn-mode-design"',
    'id="btn-mode-run"',
    'id="target-file-pill"',
    'id="btn-auto"',
    'id="btn-pin"',
    'id="btn-zoom-fit"',
    'nonce="{{nonce}}" src="{{cameraJsUri}}"',
    'nonce="{{nonce}}" src="{{studioJsUri}}"',
  ]) {
    assert.ok(html.includes(expected), `missing ${expected} in webview.html`);
  }
  const schemeSelectMatch = /<select id="theme-select"[\s\S]*?<\/select>/.exec(html);
  assert.ok(schemeSelectMatch, "expected #theme-select in webview.html");
  for (const legacy of ['value="fluent"', 'value="liquid-glass"', 'value="cosmic"']) {
    assert.ok(!schemeSelectMatch[0].includes(legacy), `legacy scheme option ${legacy} must stay removed`);
  }
});

test("encodeWebviewCommand encodes selectAtSource onto OP.STUDIO_JSON", () => {
  const pkt = encodeWebviewCommand({
    type: "studioCmd",
    payload: { cmd: "selectAtSource", file: "C:\\proj\\App.krui", line: 4, column: 11 },
  });
  assert.ok(pkt);
  assert.strictEqual(pkt.opcode, OP.STUDIO_JSON);
  assert.deepStrictEqual(JSON.parse(pkt.body.toString("utf8")), {
    cmd: "selectAtSource",
    file: "C:\\proj\\App.krui",
    line: 4,
    column: 11,
  });
});

test("UTF-16 Korean coordinate conversion round-trips cleanly between VS Code and compiler", () => {
  const srcLine = "  <button id=\"save\">저장하기</button>";
  const colOfBtn = srcLine.indexOf("저장하기");
  const compilerPos = toCompilerPosition({ line: 2, character: colOfBtn });
  assert.deepStrictEqual(compilerPos, { line: 3, column: colOfBtn + 1 });

  const editorCoords = toEditorRangeCoords({
    line: 3,
    column: srcLine.indexOf("<button") + 1,
    endLine: 3,
    endColumn: srcLine.length + 1,
  });
  assert.strictEqual(editorCoords.startLine, 2);
  assert.strictEqual(editorCoords.startChar, 2);
  assert.strictEqual(editorCoords.endLine, 2);
  assert.strictEqual(editorCoords.endChar, srcLine.length);
  assert.strictEqual(editorCoords.hasEnd, true);
});

test("normalizeFsPath strips Windows verbatim prefixes and normalizes slashes and casing", () => {
  assert.strictEqual(
    normalizeFsPath("\\\\?\\C:\\Users\\Dev\\Project\\App.krui"),
    "c:/users/dev/project/app.krui"
  );
  assert.strictEqual(
    normalizeFsPath("//?/c:/Users/Dev/Project/App.krui"),
    "c:/users/dev/project/app.krui"
  );
});

test("createSelectionDispatcher emits first click at 0ms and coalesces burst within throttle window", async () => {
  const emitted = [];
  const dispatcher = createSelectionDispatcher((p) => emitted.push(p), 20);
  dispatcher.trigger({ file: "app.krui", line: 1, column: 2 });
  assert.strictEqual(emitted.length, 1);
  assert.deepStrictEqual(emitted[0], { file: "app.krui", line: 1, column: 2 });

  dispatcher.trigger({ file: "app.krui", line: 2, column: 3 });
  dispatcher.trigger({ file: "app.krui", line: 4, column: 5 });
  assert.strictEqual(emitted.length, 1);

  await new Promise((r) => setTimeout(r, 40));
  assert.strictEqual(emitted.length, 2);
  assert.deepStrictEqual(emitted[1], { file: "app.krui", line: 4, column: 5 });
  dispatcher.dispose();
});

test("createEchoGuard blocks only matching canvas echo within TTL and permits edits elsewhere", () => {
  const guard = createEchoGuard(150);
  guard.markFromCanvas("C:\\Repo\\App.krui", 7, 5);
  assert.strictEqual(guard.shouldIgnoreEditorEvent("c:/repo/app.krui", 7, 5), true);
  assert.strictEqual(guard.shouldIgnoreEditorEvent("c:/repo/app.krui", 7, 5), false);

  guard.markFromCanvas("C:\\Repo\\App.krui", 7, 5);
  assert.strictEqual(guard.shouldIgnoreEditorEvent("c:/repo/app.krui", 8, 1), false);
});

test("viewport_camera zoomAtPoint keeps cursor pivot artboard coordinates invariant", () => {
  const camLib = require("../media/viewport_camera");
  const start = { zoom: 1.0, panX: 40, panY: 25, fitMode: false };
  const pivotX = 310;
  const pivotY = 215;
  const artBeforeX = (pivotX - start.panX) / start.zoom;
  const artBeforeY = (pivotY - start.panY) / start.zoom;
  const zoomed = camLib.zoomAtPoint(start, pivotX, pivotY, 1.75);
  const artAfterX = (pivotX - zoomed.panX) / zoomed.zoom;
  const artAfterY = (pivotY - zoomed.panY) / zoomed.zoom;
  assert.ok(Math.abs(artAfterX - artBeforeX) < 1e-6);
  assert.ok(Math.abs(artAfterY - artBeforeY) < 1e-6);
  assert.strictEqual(zoomed.fitMode, false);

  assert.ok(camLib.wheelDeltaToZoomFactor(-120, 0) > 1.0);
  assert.ok(camLib.wheelDeltaToZoomFactor(120, 0) < 1.0);

  const fitted = camLib.computeFitCamera(600, 400, 1280, 800);
  assert.strictEqual(fitted.fitMode, true);
  assert.ok(fitted.zoom <= 1.0 && fitted.zoom > 0.4);

  const zoomedWidget = camLib.computeFitCamera(800, 600, 220, 120, 24, 2.0);
  assert.strictEqual(zoomedWidget.fitMode, true);
  assert.strictEqual(zoomedWidget.zoom, 2.0);
});

test("package.json enables krui.autoOpenPreview by default with explorer menu", () => {
  const pkgPath = path.resolve(__dirname, "../package.json");
  const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
  assert.strictEqual(pkg.contributes.configuration.properties["krui.autoOpenPreview"].default, true);
  assert.ok(Array.isArray(pkg.contributes.menus["explorer/context"]));
});

function collectHelperMethodCalls(src, identifier) {
  const re = new RegExp(`\\b${identifier}\\.([A-Za-z0-9_]+)\\s*\\(`, "g");
  const names = new Set();
  let m;
  while ((m = re.exec(src)) !== null) {
    names.add(m[1]);
  }
  return [...names];
}

test("extension.js only calls exported methods on selectionDispatcher and echoGuard", () => {
  const extSrc = fs.readFileSync(path.resolve(__dirname, "../src/extension.js"), "utf8");
  const dispatcher = createSelectionDispatcher(() => {});
  const guard = createEchoGuard();
  try {
    const dispatcherCalls = collectHelperMethodCalls(extSrc, "selectionDispatcher");
    const guardCalls = collectHelperMethodCalls(extSrc, "echoGuard");
    assert.ok(dispatcherCalls.length >= 2, "expected selectionDispatcher method calls in extension.js");
    assert.ok(guardCalls.length >= 1, "expected echoGuard method calls in extension.js");
    for (const method of dispatcherCalls) {
      assert.strictEqual(
        typeof dispatcher[method],
        "function",
        `selectionDispatcher.${method} is missing from source_sync.js`
      );
    }
    for (const method of guardCalls) {
      assert.strictEqual(
        typeof guard[method],
        "function",
        `echoGuard.${method} is missing from source_sync.js`
      );
    }
  } finally {
    dispatcher.dispose();
  }
});

function buildSampleKrfrPacket() {
  const buf = Buffer.alloc(17);
  buf.write("KRFR", 0, "ascii");
  buf.writeUInt32LE(1, 4);
  buf.writeUInt16LE(1, 8);
  buf.writeUInt16LE(1, 10);
  buf[12] = 0;
  buf[13] = 255;
  buf[14] = 0;
  buf[15] = 0;
  buf[16] = 255;
  return buildFramedPacket(0x01, buf);
}

function createWindowMock(firstFile, state) {
  let selectionListener = null;
  let activeEditorListener = null;
  let webviewMsgListener = null;
  let panelDisposeListener = null;
  const makeEditor = (fileName, line = 0, character = 0) => ({
    document: {
      uri: { scheme: "file", fsPath: fileName, toString: () => `file://${fileName}` },
      fileName,
      isDirty: false,
      getText: () => "",
    },
    selection: { active: { line, character } },
    viewColumn: 1,
  });
  const windowObj = {
    activeTextEditor: makeEditor(firstFile, 1, 2),
    visibleTextEditors: [],
    createOutputChannel: () => ({ append: () => {}, appendLine: (l) => state.outputLines.push(l), dispose: () => {} }),
    showWarningMessage: () => {},
    showErrorMessage: () => {},
    setStatusBarMessage: () => {},
    createTextEditorDecorationType: () => ({ dispose: () => {} }),
    onDidChangeTextEditorSelection: (cb) => { selectionListener = cb; return { dispose: () => {} }; },
    onDidChangeActiveTextEditor: (cb) => { activeEditorListener = cb; return { dispose: () => {} }; },
    onDidChangeVisibleTextEditors: () => ({ dispose: () => {} }),
    createWebviewPanel: () => {
      const panel = {
        title: "KRui Live Preview",
        webview: {
          html: "",
          cspSource: "vscode-webview://test",
          asWebviewUri: (u) => u,
          postMessage: (m) => state.postedToWebview.push(m),
          onDidReceiveMessage: (cb) => { webviewMsgListener = cb; return { dispose: () => {} }; },
        },
        reveal: () => {},
        onDidDispose: (cb) => { panelDisposeListener = cb; return { dispose: () => {} }; },
        dispose: () => {
          if (panelDisposeListener) {
            const fn = panelDisposeListener;
            panelDisposeListener = null;
            fn();
          }
        },
      };
      queueMicrotask(() => { if (webviewMsgListener) webviewMsgListener({ type: "webviewReady" }); });
      return panel;
    },
  };
  return {
    windowObj,
    makeEditor,
    emitSelection: (ed) => { if (selectionListener) selectionListener({ textEditor: ed }); },
    emitWebviewMessage: (msg) => { if (webviewMsgListener) webviewMsgListener(msg); },
    triggerActiveEditorChange: (ed) => { windowObj.activeTextEditor = ed; if (activeEditorListener) activeEditorListener(ed); },
  };
}

function createFakeVscodeEnv(firstFile) {
  const state = { postedToWebview: [], outputLines: [], openedDocs: [], commands: {}, providers: [] };
  const win = createWindowMock(firstFile, state);
  const mockVscode = {
    workspace: {
      textDocuments: [],
      getConfiguration: () => ({
        get: (k, d) =>
          k === "autoOpenPreview" ? true : k === "enableLanguageServer" ? false : d,
        inspect: () => ({}),
        update: async () => {},
      }),
      openTextDocument: async (u) => {
        state.openedDocs.push(u.fsPath);
        return { fileName: u.fsPath, lineCount: 1, lineAt: () => ({ text: "", range: { end: { line: 0, character: 0 } } }) };
      },
      onDidOpenTextDocument: () => ({ dispose: () => {} }),
      onDidChangeTextDocument: () => ({ dispose: () => {} }),
      onDidSaveTextDocument: () => ({ dispose: () => {} }),
      onDidCloseTextDocument: () => ({ dispose: () => {} }),
      onDidChangeConfiguration: () => ({ dispose: () => {} }),
      getWorkspaceFolder: (u) => ({ uri: { fsPath: path.dirname(u.fsPath) } }),
    },
    languages: {
      createDiagnosticCollection: () => ({ set: () => {}, clear: () => {}, dispose: () => {} }),
      registerDefinitionProvider: (sel, provider) => {
        state.providers.push({ sel, provider });
        return { dispose: () => {} };
      },
      registerCompletionItemProvider: () => ({ dispose: () => {} }),
      registerHoverProvider: () => ({ dispose: () => {} }),
      registerCodeActionsProvider: () => ({ dispose: () => {} }),
    },
    window: win.windowObj,
    commands: { registerCommand: (id, cb) => { state.commands[id] = cb; return { dispose: () => {} }; } },
    Uri: { file: (fsPath) => ({ scheme: "file", fsPath, toString: () => `file://${fsPath}` }) },
    ViewColumn: { One: 1, Beside: -2 },
    ConfigurationTarget: { Global: 1, Workspace: 2 },
    DiagnosticSeverity: { Error: 0 },
    Location: class Location { constructor(uri, rangeOrPos) { this.uri = uri; this.range = rangeOrPos; } },
    Position: class Position { constructor(line, character) { this.line = line; this.character = character; } isBeforeOrEqual() { return false; } },
    Range: class Range { constructor(a, b) { this.start = a; this.end = b; } },
    Selection: class Selection { constructor(a, b) { this.anchor = a; this.active = b; } },
    Diagnostic: class Diagnostic { constructor(range, message, severity) { this.range = range; this.message = message; this.severity = severity; } },
    TextEditorRevealType: { InCenterIfOutsideViewport: 1 },
  };
  return { mockVscode, ...state, ...win };
}

function waitForCondition(predicate, timeoutMs, label) {
  const deadline = Date.now() + timeoutMs;
  return new Promise((resolve, reject) => {
    const tick = () => {
      if (predicate()) return resolve();
      if (Date.now() >= deadline) return reject(new Error(`Timed out waiting for ${label}`));
      setTimeout(tick, 10);
    };
    tick();
  });
}

test("extension.js connects over loopback TCP, delivers stateSync + krfr, and switches target without throwing", async (t) => {
  const extPath = path.resolve(__dirname, "../src/extension.js");
  const repoRoot = path.resolve(__dirname, "../../..");
  const firstFile = path.join(repoRoot, "apps", "showcase", "src", "ui", "pages", "main_page.htmlx");
  const secondFile = path.join(repoRoot, "apps", "showcase", "src", "ui", "pages", "common_page.htmlx");

  const rxPackets = [];
  let serverRxBuf = Buffer.alloc(0);
  let serverSocket = null;
  const srv = net.createServer((sock) => {
    serverSocket = sock;
    sock.setNoDelay(true);
    sock.on("data", (chunk) => {
      serverRxBuf = Buffer.concat([serverRxBuf, chunk]);
      while (serverRxBuf.length >= 4) {
        const bodyLen = serverRxBuf.readUInt32LE(0);
        if (serverRxBuf.length < 4 + bodyLen) break;
        const op = serverRxBuf[4];
        const body = serverRxBuf.subarray(5, 4 + bodyLen);
        serverRxBuf = serverRxBuf.subarray(4 + bodyLen);
        rxPackets.push({ op, body });
      }
    });
    const syncJson = JSON.stringify({
      kind: "stateSync",
      seq: 1,
      width: 320,
      height: 240,
      backend: "Test",
      nodeCount: 1,
      relayoutPasses: 1,
      reloadCount: 0,
    });
    sock.write(buildFramedPacket(0x02, Buffer.from(syncJson, "utf8")));
    sock.write(buildSampleKrfrPacket());
  });

  await new Promise((resolve) => srv.listen(0, "127.0.0.1", resolve));
  const { port } = srv.address();

  const env = createFakeVscodeEnv(firstFile);
  const origLoad = Module._load;
  const origSpawn = cp.spawn;
  const spawnedChildren = [];

  Module._load = function patchedLoad(request, parent, isMain) {
    if (request === "vscode") return env.mockVscode;
    return origLoad.apply(this, arguments);
  };
  cp.spawn = function mockSpawn() {
    const child = new EventEmitter();
    child.stdout = new PassThrough();
    child.stderr = new PassThrough();
    child.exitCode = null;
    child.killed = false;
    child.pid = 999999;
    child.kill = () => {
      child.exitCode = 0;
      child.killed = true;
      child.emit("exit", 0);
    };
    spawnedChildren.push(child);
    queueMicrotask(() => {
      child.stdout.write(`[krui serve] PANEL_ADDR=127.0.0.1:${port}\n`);
    });
    return child;
  };

  let ext = null;
  t.after(async () => {
    try {
      if (ext && typeof ext.deactivate === "function") ext.deactivate();
    } finally {
      Module._load = origLoad;
      cp.spawn = origSpawn;
      delete require.cache[extPath];
      for (const ch of spawnedChildren) {
        if (ch.exitCode === null) ch.kill();
      }
      if (serverSocket && !serverSocket.destroyed) serverSocket.destroy();
      await new Promise((resolve) => srv.close(() => resolve()));
    }
  });

  delete require.cache[extPath];
  ext = require(extPath);
  const subs = [];
  ext.activate({
    extensionPath: path.resolve(__dirname, ".."),
    subscriptions: { push: (...items) => subs.push(...items) },
  });

  await waitForCondition(
    () =>
      env.postedToWebview.some((m) => m && m.kind === "stateSync") &&
      env.postedToWebview.some((m) => m && m.type === "krfr"),
    1500,
    "stateSync and krfr webview messages"
  );

  assert.ok(env.postedToWebview.some((m) => m && m.kind === "stateSync"));
  assert.ok(env.postedToWebview.some((m) => m && m.type === "krfr"));

  env.triggerActiveEditorChange(env.makeEditor(secondFile, 2, 3));
  await waitForCondition(
    () => rxPackets.some((p) => p.op === OP.SWITCH_TARGET),
    1500,
    "OP.SWITCH_TARGET packet after tab switch"
  );
  const switchPkt = rxPackets.find((p) => p.op === OP.SWITCH_TARGET);
  assert.ok(switchPkt);
  assert.strictEqual(switchPkt.body.toString("utf8"), secondFile);

  const sameTargetEd = env.windowObj.activeTextEditor;
  const beforeRefocus = rxPackets.filter((p) => p.op === OP.STUDIO_JSON).length;
  env.triggerActiveEditorChange(sameTargetEd);
  await waitForCondition(
    () => rxPackets.filter((p) => p.op === OP.STUDIO_JSON).length > beforeRefocus,
    1500,
    "refocus on same target re-emits selectAtSource"
  );

  const countBeforeNonActive = rxPackets.length;
  env.emitSelection(env.makeEditor(secondFile, 9, 4));
  await new Promise((r) => setTimeout(r, 30));
  env.windowObj.activeTextEditor = env.makeEditor(firstFile, 0, 0);
  env.emitSelection(env.makeEditor(secondFile, 8, 1));
  await new Promise((r) => setTimeout(r, 30));
  assert.strictEqual(rxPackets.length, countBeforeNonActive, "non-active Peek editor must not trigger sync");

  env.openedDocs.length = 0;
  env.emitWebviewMessage({ type: "syncSource", file: firstFile, line: 2, column: 1, preserveFocus: true });
  await new Promise((r) => setTimeout(r, 20));
  assert.strictEqual(env.openedDocs.length, 0, "cross-file syncSource must never open external file");

  env.emitWebviewMessage({ type: "jumpToSource", file: firstFile, line: 2, column: 1 });
  await waitForCondition(() => env.openedDocs.length === 1, 500, "explicit jumpToSource opens definition");

  const rangeEd = env.makeEditor(secondFile, 2, 10);
  rangeEd.selection = { anchor: { line: 2, character: 3 }, active: { line: 2, character: 10 }, isEmpty: false };
  env.windowObj.activeTextEditor = rangeEd;
  const beforeRangePkts = rxPackets.filter((p) => p.op === OP.STUDIO_JSON).length;
  env.emitSelection(rangeEd);
  await new Promise((r) => setTimeout(r, 35));
  assert.strictEqual(
    rxPackets.filter((p) => p.op === OP.STUDIO_JSON).length,
    beforeRangePkts,
    "drag or Ctrl+Shift+Arrow range selection must not fire selectAtSource storm"
  );
  rangeEd.selection = { anchor: { line: 2, character: 3 }, active: { line: 2, character: 3 }, isEmpty: true };
  env.emitSelection(rangeEd);
  await waitForCondition(
    () => rxPackets.filter((p) => p.op === OP.STUDIO_JSON).length > beforeRangePkts,
    1500,
    "collapsed caret selection resumes selectAtSource"
  );

  assert.strictEqual(env.providers.length, 1, "expected KRui DefinitionProvider registration");
  for (const s of subs) {
    if (s && typeof s.dispose === "function") s.dispose();
  }
});

test("definition_provider resolves kebab-case .htmlx components and @event handlers in sibling .rs", () => {
  const repoRoot = path.resolve(__dirname, "../../..");
  const commonPage = path.join(repoRoot, "apps", "showcase", "src", "ui", "pages", "common_page.htmlx");
  const mainPage = path.join(repoRoot, "apps", "showcase", "src", "ui", "pages", "main_page.htmlx");
  assert.deepStrictEqual(extractTagAtPosition('<ui-button :label="x">', 4), {
    name: "ui-button",
    startChar: 1,
    endChar: 10,
  });
  assert.strictEqual(resolveCustomTagDefinition(commonPage, "div", repoRoot), null);

  const btnDef = resolveCustomTagDefinition(commonPage, "ui-button", repoRoot);
  assert.ok(btnDef);
  assert.ok(btnDef.file.endsWith(path.join("crates", "widgets", "src", "standard", "button.htmlx")));

  const pageDef = resolveCustomTagDefinition(mainPage, "common-page", repoRoot);
  assert.ok(pageDef);
  assert.ok(pageDef.file.endsWith(path.join("apps", "showcase", "src", "ui", "pages", "common_page.htmlx")));

  const handler = extractEventHandlerAtPosition('<button @click.stop="on_button_press">Go</button>', 22);
  assert.strictEqual(handler, "on_button_press");
  const handlerDef = resolveEventHandlerDefinition(commonPage, handler);
  assert.ok(handlerDef);
  assert.ok(handlerDef.file.endsWith("common_page.rs"));
  assert.ok(handlerDef.line > 10);

  const localBtn = path.join(repoRoot, "apps", "demo", "src", "widgets", "standard", "button.htmlx");
  const builtinBtn = path.join(repoRoot, "crates", "widgets", "src", "standard", "button.htmlx");
  const mkReader = (rsContent) => (p) => {
    const n = p.replace(/\\/g, "/");
    if (n.endsWith("/apps/demo/Cargo.toml")) return '[package]\nname = "demo"\n';
    if (n.endsWith("/apps/demo/src/page.rs")) return rsContent;
    if (n.endsWith("/apps/demo/src/widgets/standard/button.htmlx")) return "<button>local</button>";
    if (n.endsWith("/crates/widgets/src/standard/button.htmlx")) return "<button>builtin</button>";
    return null;
  };
  const demoPage = path.join(repoRoot, "apps", "demo", "src", "page.htmlx");
  assert.strictEqual(
    resolveCustomTagDefinition(demoPage, "custom-button", repoRoot, mkReader("use crate::widgets::standard::button::CustomButton;\n")).file,
    localBtn
  );
  assert.strictEqual(
    resolveCustomTagDefinition(demoPage, "ui-button", repoRoot, mkReader("use krui_widgets::standard::button::UiButton;\n")).file,
    builtinBtn
  );
  assert.strictEqual(
    resolveCustomTagDefinition(demoPage, "ui-button", repoRoot, mkReader("use krui::widgets::standard::button::UiButton;\n")).file,
    builtinBtn
  );
});

test("createSourceHighlighter skips setDecorations on closed editors and studio JSON exposes callSite fields", async () => {
  let clears = 0;
  const ed = {
    document: {
      fileName: "a.krui",
      lineCount: 1,
      lineAt: () => ({ text: "<div/>", range: { end: { line: 0, character: 6, isBeforeOrEqual: () => false } } }),
    },
    selection: null,
    setDecorations: () => { clears += 1; },
    revealRange: () => {},
  };
  const win = { visibleTextEditors: [ed], createTextEditorDecorationType: () => ({ dispose: () => {} }), showTextDocument: async () => ed, showErrorMessage: () => {} };
  const api = {
    window: win,
    workspace: { openTextDocument: async () => ed.document },
    Uri: { file: (p) => ({ fsPath: p }) },
    ViewColumn: { One: 1 },
    Position: class { constructor(l, c) { this.l = l; this.c = c; } isBeforeOrEqual() { return false; } },
    Range: class { constructor(a, b) { this.a = a; this.b = b; } },
    Selection: class { constructor(a, b) { this.a = a; this.b = b; } },
    TextEditorRevealType: { InCenterIfOutsideViewport: 1 },
  };
  const hl = createSourceHighlighter(api, createEchoGuard(), null);
  await hl.revealAndHighlight("a.krui", { line: 1, column: 1 }, true);
  assert.strictEqual(clears, 1, "initial highlight sets decoration once");
  win.visibleTextEditors = [];
  hl.clear();
  assert.strictEqual(clears, 1, "clear() must not call setDecorations on closed editor");
  await hl.revealAndHighlight("a.krui", { line: 1, column: 1 }, true);
  win.visibleTextEditors = [ed];
  hl.clear();
  assert.strictEqual(clears, 3, "clear() resets decoration when editor remains visible");
  const jsonSrc = fs.readFileSync(path.resolve(__dirname, "../../../crates/cli/src/panel_studio_json.rs"), "utf8");
  const studioJs = fs.readFileSync(path.resolve(__dirname, "../media/webview_studio.js"), "utf8");
  assert.ok(jsonSrc.includes("callSiteFile") && jsonSrc.includes("callSiteLine"));
  assert.ok(studioJs.includes("buildCallSitePayload") && studioJs.includes("jumpToSelectedDefinition"));
});

test("computeDesiredRenderScale scales with zoom*dpr within 3840x2160 physical budget", () => {
  assert.strictEqual(computeDesiredRenderScale(0.5, 1, 1280, 800), 1.0);
  assert.strictEqual(computeDesiredRenderScale(1.0, 1, 1280, 800), 1.0);
  assert.strictEqual(computeDesiredRenderScale(1.0, 2, 1280, 800), 2.0);
  assert.strictEqual(computeDesiredRenderScale(1.6, 1, 1280, 800), 1.75);
  assert.strictEqual(computeDesiredRenderScale(4.0, 1, 1280, 800), 2.84);
  assert.strictEqual(computeDesiredRenderScale(3.0, 1, 1920, 1080), 2.0);
  assert.strictEqual(computeDesiredRenderScale(4.0, 2, 3840, 2160), 1.0);
  assert.strictEqual(computeDesiredRenderScale(Number.NaN, 1, 1280, 800), 1.0);
});

test("Hi-Res canvas logical decoupling, readable source highlight, and renderScale wire keys", () => {
  let capturedDecoStyle = null;
  const ed = {
    document: { fileName: "a.krui", lineCount: 1, lineAt: () => ({ text: "<div/>", range: { end: { line: 0, character: 6, isBeforeOrEqual: () => false } } }) },
    selection: null,
    setDecorations: () => {},
    revealRange: () => {},
  };
  const win = {
    visibleTextEditors: [ed],
    createTextEditorDecorationType: (opts) => {
      capturedDecoStyle = opts;
      return { dispose: () => {} };
    },
    showTextDocument: async () => ed,
    showErrorMessage: () => {},
  };
  const api = {
    window: win,
    workspace: { openTextDocument: async () => ed.document },
    Uri: { file: (p) => ({ fsPath: p }) },
    ViewColumn: { One: 1 },
    Position: class { constructor(l, c) { this.l = l; this.c = c; } isBeforeOrEqual() { return false; } },
    Range: class { constructor(a, b) { this.a = a; this.b = b; } },
    Selection: class { constructor(a, b) { this.a = a; this.b = b; } },
    TextEditorRevealType: { InCenterIfOutsideViewport: 1 },
  };
  createSourceHighlighter(api, createEchoGuard(), null);
  assert.strictEqual(capturedDecoStyle.backgroundColor, "rgba(56, 189, 248, 0.10)");
  assert.strictEqual(capturedDecoStyle.border, "1px solid rgba(56, 189, 248, 0.55)");

  const webviewJs = fs.readFileSync(path.resolve(__dirname, "../media/webview.js"), "utf8");
  const studioJs = fs.readFileSync(path.resolve(__dirname, "../media/webview_studio.js"), "utf8");
  const webviewCss = fs.readFileSync(path.resolve(__dirname, "../media/webview.css"), "utf8");
  const jsonSrc = fs.readFileSync(path.resolve(__dirname, "../../../crates/cli/src/panel_studio_json.rs"), "utf8");

  assert.ok(webviewJs.includes("getLogicalDims") && webviewJs.includes("syncRenderScaleNow"));
  assert.ok(!webviewJs.includes("studio.onArtboardSizeChanged(width, height)"));
  assert.ok(studioJs.includes("syncCanvasLogicalSize") && studioJs.includes('"setRenderScale"'));
  assert.ok(webviewCss.includes("#krui-canvas.pixel-inspect"));
  assert.ok(jsonSrc.includes('"setRenderScale"') && jsonSrc.includes('"renderScale":'));
});

test("webview.js never steals focus when unfocused or after window blur", () => {
  const webviewPath = path.resolve(__dirname, "../media/webview.js");
  const webviewSrc = fs.readFileSync(webviewPath, "utf8");
  const winListeners = {};
  const elsById = {};
  const focusCalls = [];
  let docHasFocus = true;

  function makeEl(id) {
    const ls = {};
    return {
      id,
      style: {},
      tagName: id === "krui-canvas" ? "CANVAS" : "DIV",
      clientWidth: 640,
      clientHeight: 480,
      value: "",
      classList: { add: () => {}, remove: () => {}, toggle: () => {} },
      addEventListener: (ev, cb) => { (ls[ev] = ls[ev] || []).push(cb); },
      dispatch: (ev, payload) => (ls[ev] || []).forEach((cb) => cb(payload || {})),
      getContext: () => ({ createImageData: () => ({ data: new Uint8ClampedArray(4) }), putImageData: () => {} }),
      getBoundingClientRect: () => ({ left: 0, top: 0, width: 640, height: 480 }),
      setPointerCapture: () => {},
      hasPointerCapture: () => false,
      releasePointerCapture: () => {},
      focus: () => { focusCalls.push(id); },
      blur: () => {},
    };
  }

  const sandbox = {
    acquireVsCodeApi: () => ({ postMessage: () => {} }),
    TextEncoder,
    document: {
      activeElement: null,
      body: makeEl("body"),
      hasFocus: () => docHasFocus,
      getElementById: (id) => (elsById[id] = elsById[id] || makeEl(id)),
    },
    window: {
      __KRUI_INIT__: { theme: "system", deviceFrame: "none" },
      addEventListener: (ev, cb) => { (winListeners[ev] = winListeners[ev] || []).push(cb); },
    },
    ResizeObserver: class { observe() {} },
    performance,
    setTimeout,
    clearTimeout,
  };
  sandbox.window.window = sandbox.window;
  vm.runInNewContext(webviewSrc, sandbox, { filename: webviewPath });

  const canvasEl = elsById["krui-canvas"];
  const stageEl = elsById["stage"];
  const emitMsg = (data) => (winListeners.message || []).forEach((cb) => cb({ data }));
  const emitBlur = () => (winListeners.blur || []).forEach((cb) => cb({}));

  stageEl.dispatch("pointerdown", { button: 0, target: canvasEl, clientX: 10, clientY: 10, pointerId: 1, preventDefault: () => {} });
  focusCalls.length = 0;

  docHasFocus = false;
  emitMsg({ kind: "stateSync", width: 320, height: 240, imeFocused: false, isPassword: false, frameUs: 50 });
  assert.strictEqual(focusCalls.length, 0, "stateSync must not focus stage while document is unfocused");

  docHasFocus = true;
  emitBlur();
  emitMsg({ kind: "stateSync", width: 320, height: 240, imeFocused: true, isPassword: false, caretRect: [4, 4, 2, 16], frameUs: 50 });
  assert.strictEqual(focusCalls.length, 0, "window blur clears userInteractedCanvas so later stateSync cannot steal focus");

  stageEl.dispatch("pointerdown", { button: 0, target: canvasEl, clientX: 12, clientY: 12, pointerId: 2, preventDefault: () => {} });
  focusCalls.length = 0;
  emitMsg({ kind: "stateSync", width: 320, height: 240, imeFocused: true, isPassword: false, caretRect: [4, 4, 2, 16], frameUs: 50 });
  assert.ok(focusCalls.includes("ime-bridge"), "IME input still focuses ime-bridge when webview has active user click and focus");
});

test("package.json exposes krui.previewStylesheets and webview_studio.js reflects resolvedTheme", () => {
  const pkgPath = path.resolve(__dirname, "../package.json");
  const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
  const prop = pkg.contributes.configuration.properties["krui.previewStylesheets"];
  assert.ok(prop, "krui.previewStylesheets setting must exist");
  assert.strictEqual(prop.type, "array");
  assert.deepStrictEqual(prop.default, []);

  const studioPath = path.resolve(__dirname, "../media/webview_studio.js");
  const studioSrc = fs.readFileSync(studioPath, "utf8");
  assert.ok(studioSrc.includes("msg.resolvedTheme"), "webview_studio.js must display resolvedTheme");
  assert.ok(studioSrc.includes('Auto ('), "webview_studio.js must format Auto (<Theme>) label");

  const extPath = path.resolve(__dirname, "../src/extension.js");
  const extSrc = fs.readFileSync(extPath, "utf8");
  assert.ok(extSrc.includes('previewStylesheets'), "extension.js must read krui.previewStylesheets");
  assert.ok(extSrc.includes('"--css"'), "extension.js must pass --css flags to krui serve");
});
