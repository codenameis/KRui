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

test("webview_studio onArtboardSizeChanged stays quiescent when logical dims are unchanged", () => {
  const vm = require("vm");
  const camSrc = fs.readFileSync(path.resolve(__dirname, "../media/viewport_camera.js"), "utf8");
  const studioSrc = fs.readFileSync(path.resolve(__dirname, "../media/webview_studio.js"), "utf8");
  const mkEl = () => ({
    style: {},
    value: "",
    textContent: "",
    hidden: false,
    clientWidth: 800,
    clientHeight: 600,
    dataset: {},
    classList: { toggle: () => {}, add: () => {}, remove: () => {} },
    addEventListener: () => {},
    appendChild: () => {},
    querySelector: () => null,
    getBoundingClientRect: () => ({ left: 0, top: 0, width: 800, height: 600 }),
  });
  const elsById = {};
  const sandbox = {
    console,
    Math,
    Number,
    String,
    Boolean,
    Array,
    Object,
    JSON,
    setTimeout: (fn) => {
      fn();
      return 1;
    },
    clearTimeout: () => {},
    devicePixelRatio: 1,
    document: {
      getElementById: (id) => (elsById[id] = elsById[id] || mkEl()),
      querySelectorAll: () => [],
      createElement: mkEl,
    },
  };
  sandbox.window = sandbox;
  vm.createContext(sandbox);
  vm.runInContext(camSrc, sandbox);
  vm.runInContext(studioSrc, sandbox);

  const scaleCmds = [];
  const post = (type, extra) => {
    if (type === "studioCmd" && extra && extra.payload && extra.payload.cmd === "setRenderScale") {
      scaleCmds.push(extra.payload.scale);
    }
  };
  const studio = sandbox.__KRUI_STUDIO__.create(post, () => {});
  const syncMsg = {
    artboard: { width: 294, height: 120, renderScale: 2.0 },
    workbench: { isStandalone: true, mode: "fit", componentTag: "lg-color-well", hosts: [] },
    resolvedTheme: "liquid-glass",
    theme: "auto",
  };
  studio.sync(syncMsg);
  studio.onArtboardSizeChanged(294, 120);
  scaleCmds.length = 0;

  for (let i = 0; i < 6; i++) {
    studio.onArtboardSizeChanged(294, 120);
    studio.sync(syncMsg);
  }
  assert.deepStrictEqual(scaleCmds, [], "steady-state stateSync + studioSync must not oscillate setRenderScale");
  assert.ok(studioSrc.includes("if (changed && state.cam.fitMode) fitCameraToStage"));
});

test("resolvePreviewTargetPath groups sibling .css and .rs files and package.json wires serializer + overlay toggle", () => {
  const os = require("os");
  const pkg = JSON.parse(fs.readFileSync(path.resolve(__dirname, "../package.json"), "utf8"));
  assert.ok(pkg.activationEvents.includes("onWebviewPanel:kruiLivePreview"));
  assert.ok(pkg.activationEvents.includes("workspaceContains:**/*.htmlx"));
  assert.ok(pkg.contributes.commands.some((c) => c.command === "krui.toggleDesignOverlay"));
  assert.strictEqual(pkg.contributes.configuration.properties["krui.followActiveEditor"].default, "smart");

  const origLoad = Module._load;
  Module._load = function (request, parent, isMain) {
    if (request === "vscode") return { workspace: { getConfiguration: () => ({ get: () => "" }) } };
    return origLoad.call(this, request, parent, isMain);
  };
  const extPath = require.resolve("../src/extension.js");
  delete require.cache[extPath];
  const { resolvePreviewTargetPath, isSameComponentSibling } = require("../src/extension.js");
  Module._load = origLoad;

  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "krui-sibling-"));
  try {
    const htmlx = path.join(tmp, "card.htmlx");
    const css = path.join(tmp, "card.css");
    const rs = path.join(tmp, "card.rs");
    const loneRs = path.join(tmp, "helper.rs");
    fs.writeFileSync(htmlx, "<div/>");
    fs.writeFileSync(css, ".a{}");
    fs.writeFileSync(rs, "pub struct Card;");
    fs.writeFileSync(loneRs, "pub fn foo() {}");

    assert.strictEqual(resolvePreviewTargetPath(css), htmlx);
    assert.strictEqual(resolvePreviewTargetPath(rs), htmlx);
    assert.strictEqual(resolvePreviewTargetPath(loneRs), loneRs);
    assert.strictEqual(isSameComponentSibling(css, htmlx), true);
    assert.strictEqual(isSameComponentSibling(rs, htmlx), true);
    assert.strictEqual(isSameComponentSibling(loneRs, htmlx), false);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test("webview.js guides overlay defaults ON, suppresses hoverAt when OFF or Run mode, and decodes KRFR before resize", () => {
  const webviewPath = path.resolve(__dirname, "../media/webview.js");
  const webviewSrc = fs.readFileSync(webviewPath, "utf8");
  const winListeners = {};
  const elsById = {};
  const sent = [];
  const ops = [];

  function makeEl(id) {
    const ls = {};
    const classes = new Set(id === "ov-guides" ? ["active"] : []);
    let _w = 1;
    let _h = 1;
    return {
      id,
      style: {},
      tagName: id === "krui-canvas" ? "CANVAS" : "DIV",
      get width() { return _w; },
      set width(v) { ops.push(["setWidth", v]); _w = v; },
      get height() { return _h; },
      set height(v) { _h = v; },
      clientWidth: 640,
      clientHeight: 480,
      value: "",
      classList: {
        add: (c) => classes.add(c),
        remove: (c) => classes.delete(c),
        contains: (c) => classes.has(c),
        toggle: (c, force) => {
          const next = force === undefined ? !classes.has(c) : Boolean(force);
          if (next) classes.add(c);
          else classes.delete(c);
          return next;
        },
      },
      addEventListener: (ev, cb) => { (ls[ev] = ls[ev] || []).push(cb); },
      dispatch: (ev, payload) => (ls[ev] || []).forEach((cb) => cb(payload || {})),
      getContext: () => ({
        createImageData: (w, h) => ({ data: new Uint8ClampedArray(w * h * 4) }),
        putImageData: (img) => { ops.push(["put", img.data[0], img.data[1], img.data[2], img.data[3]]); },
      }),
      getBoundingClientRect: () => ({ left: 0, top: 0, width: 640, height: 480 }),
      setPointerCapture: () => {},
      hasPointerCapture: () => false,
      releasePointerCapture: () => {},
      focus: () => {},
      blur: () => {},
    };
  }

  const sandbox = {
    acquireVsCodeApi: () => ({ postMessage: (m) => sent.push(m), setState: () => {} }),
    TextEncoder,
    Uint8Array,
    Uint8ClampedArray,
    DataView,
    ArrayBuffer,
    document: {
      activeElement: null,
      body: makeEl("body"),
      hasFocus: () => true,
      getElementById: (id) => (elsById[id] = elsById[id] || makeEl(id)),
    },
    window: {
      __KRUI_INIT__: { theme: "system", deviceFrame: "none" },
      addEventListener: (ev, cb) => { (winListeners[ev] = winListeners[ev] || []).push(cb); },
    },
    ResizeObserver: class { observe() {} },
    performance: { now: (() => { let t = 100; return () => (t += 50); })() },
    setTimeout,
    clearTimeout,
  };
  sandbox.window.window = sandbox.window;
  vm.runInNewContext(webviewSrc, sandbox, { filename: webviewPath });

  const stageEl = elsById["stage"];
  const canvasEl = elsById["krui-canvas"];
  const ovGuidesEl = elsById["ov-guides"];
  const btnRunEl = elsById["btn-mode-run"];
  const btnDesignEl = elsById["btn-mode-design"];
  const emitMsg = (data) => (winListeners.message || []).forEach((cb) => cb({ data }));
  const emitMove = () => stageEl.dispatch("pointermove", { target: canvasEl, clientX: 20, clientY: 20, buttons: 0 });

  assert.strictEqual(stageEl.classList.contains("guides-on"), true);
  assert.strictEqual(ovGuidesEl.classList.contains("active"), true);

  // Run mode hides guides-on and suppresses hoverAt without altering user overlay preference.
  btnRunEl.dispatch("click");
  assert.strictEqual(stageEl.classList.contains("guides-on"), false);
  const sentBeforeRunMove = sent.length;
  emitMove();
  assert.strictEqual(sent.slice(sentBeforeRunMove).some((m) => m.type === "studioCmd" && m.payload.cmd === "hoverAt"), false);
  btnDesignEl.dispatch("click");
  assert.strictEqual(stageEl.classList.contains("guides-on"), true);

  // Clicking Overlay button turns guides off, emits setOverlay(guides, false), and suppresses hoverAt.
  ovGuidesEl.dispatch("click");
  assert.strictEqual(stageEl.classList.contains("guides-on"), false);
  assert.ok(sent.some((m) => m.type === "setOverlay" && m.slug === "guides" && m.enabled === false));
  const sentBeforeOffMove = sent.length;
  emitMove();
  assert.strictEqual(sent.slice(sentBeforeOffMove).length, 0);

  // Truncated KRFR stream must be ignored instead of painting stale pixels.
  const trunc = Buffer.alloc(17);
  trunc.write("KRFR", 0, "ascii");
  trunc.writeUInt32LE(1, 4);
  trunc.writeUInt16LE(2, 8);
  trunc.writeUInt16LE(2, 10);
  trunc[12] = 0; // only 1 pixel instead of 4
  trunc[13] = 99; trunc[14] = 99; trunc[15] = 99; trunc[16] = 255;
  emitMsg({ type: "krfr", data: new Uint8Array(trunc) });
  assert.strictEqual(ops.length, 0, "truncated KRFR must not resize or paint");

  // Full 2x2 KRFR decodes, then resizes and blits in order.
  const krfr = Buffer.alloc(17);
  krfr.write("KRFR", 0, "ascii");
  krfr.writeUInt32LE(2, 4);
  krfr.writeUInt16LE(2, 8);
  krfr.writeUInt16LE(2, 10);
  krfr[12] = 3; // 4 pixels
  krfr[13] = 12;
  krfr[14] = 34;
  krfr[15] = 56;
  krfr[16] = 255;
  emitMsg({ type: "krfr", data: new Uint8Array(krfr) });
  assert.deepStrictEqual(ops, [["setWidth", 2], ["put", 12, 34, 56, 255]]);
});

test("webview_studio auto-collapses drawer in narrow split pane and respects user toggle", () => {
  const camSrc = fs.readFileSync(path.resolve(__dirname, "../media/viewport_camera.js"), "utf8");
  const studioSrc = fs.readFileSync(path.resolve(__dirname, "../media/webview_studio.js"), "utf8");
  const mkEl = () => {
    const classes = new Set();
    const listeners = {};
    return {
      style: {},
      value: "",
      textContent: "",
      hidden: false,
      clientWidth: 420,
      clientHeight: 500,
      dataset: {},
      classList: {
        add: (c) => classes.add(c),
        remove: (c) => classes.delete(c),
        contains: (c) => classes.has(c),
        toggle: (c, force) => {
          const next = force === undefined ? !classes.has(c) : Boolean(force);
          if (next) classes.add(c);
          else classes.delete(c);
          return next;
        },
      },
      addEventListener: (ev, cb) => { (listeners[ev] = listeners[ev] || []).push(cb); },
      dispatch: (ev) => (listeners[ev] || []).forEach((cb) => cb()),
      appendChild: () => {},
      querySelector: () => null,
      getBoundingClientRect: () => ({ left: 0, top: 0, width: 420, height: 500 }),
    };
  };
  const elsById = {};
  const sandbox = {
    console,
    Math,
    Number,
    String,
    Boolean,
    Array,
    Object,
    JSON,
    innerWidth: 640,
    setTimeout: () => 1,
    clearTimeout: () => {},
    devicePixelRatio: 1,
    document: {
      getElementById: (id) => (elsById[id] = elsById[id] || mkEl()),
      querySelectorAll: () => [],
      createElement: mkEl,
    },
  };
  sandbox.window = sandbox;
  vm.createContext(sandbox);
  vm.runInContext(camSrc, sandbox);
  vm.runInContext(studioSrc, sandbox);

  const studio = sandbox.__KRUI_STUDIO__.create(() => {}, () => {});
  assert.strictEqual(elsById["studio-drawer"].classList.contains("collapsed"), true);
  elsById["btn-studio"].dispatch("click");
  assert.strictEqual(elsById["studio-drawer"].classList.contains("collapsed"), false);
  studio.onStageResized();
  assert.strictEqual(
    elsById["studio-drawer"].classList.contains("collapsed"),
    false,
    "user explicit drawer toggle must survive subsequent resizes"
  );
});

test("extension.js registers WebviewPanelSerializer, debounces rapid switches, and skips sibling reloads", async (t) => {
  const extPath = path.resolve(__dirname, "../src/extension.js");
  const repoRoot = path.resolve(__dirname, "../../..");
  const firstFile = path.join(repoRoot, "apps", "showcase", "src", "ui", "pages", "common_page.htmlx");
  const siblingRs = path.join(repoRoot, "apps", "showcase", "src", "ui", "pages", "common_page.rs");
  const midFile = path.join(repoRoot, "apps", "showcase", "src", "ui", "pages", "tailwind_page.htmlx");
  const finalFile = path.join(repoRoot, "apps", "showcase", "src", "ui", "pages", "main_page.htmlx");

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
    sock.write(buildFramedPacket(0x02, Buffer.from(JSON.stringify({ kind: "stateSync", seq: 1, width: 320, height: 240, backend: "Test", nodeCount: 1, relayoutPasses: 1, reloadCount: 0 }), "utf8")));
  });
  await new Promise((resolve) => srv.listen(0, "127.0.0.1", resolve));
  const { port } = srv.address();

  const env = createFakeVscodeEnv(firstFile);
  let registeredSerializer = null;
  let themeChangedCb = null;
  const wsMap = new Map();
  env.mockVscode.window.activeColorTheme = { kind: 2 };
  env.mockVscode.window.onDidChangeActiveColorTheme = (cb) => {
    themeChangedCb = cb;
    return { dispose: () => {} };
  };
  env.mockVscode.window.registerWebviewPanelSerializer = (viewType, serializer) => {
    if (viewType === "kruiLivePreview") registeredSerializer = serializer;
    return { dispose: () => {} };
  };
  env.mockVscode.window.createStatusBarItem = () => ({ text: "", tooltip: "", command: "", show: () => {}, hide: () => {}, dispose: () => {} });
  env.mockVscode.StatusBarAlignment = { Right: 2 };

  const origLoad = Module._load;
  const origSpawn = cp.spawn;
  const spawnedChildren = [];
  Module._load = function (request, parent, isMain) {
    if (request === "vscode") return env.mockVscode;
    return origLoad.apply(this, arguments);
  };
  cp.spawn = function mockSpawn() {
    const child = new EventEmitter();
    child.stdout = new PassThrough();
    child.stderr = new PassThrough();
    child.exitCode = null;
    child.killed = false;
    child.pid = 999998;
    child.kill = () => { child.exitCode = 0; child.killed = true; child.emit("exit", 0); };
    spawnedChildren.push(child);
    queueMicrotask(() => child.stdout.write(`[krui serve] PANEL_ADDR=127.0.0.1:${port}\n`));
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
  ext.activate({
    extensionPath: path.resolve(__dirname, ".."),
    workspaceState: { get: (k) => wsMap.get(k), update: async (k, v) => { wsMap.set(k, v); } },
    subscriptions: { push: () => {} },
  });

  assert.ok(registeredSerializer, "WebviewPanelSerializer must be registered for kruiLivePreview");
  await waitForCondition(() => rxPackets.some((p) => p.op === OP.SET_OVERLAY), 1500, "initial guides SET_OVERLAY");
  const initialOv = rxPackets.find((p) => p.op === OP.SET_OVERLAY);
  assert.strictEqual(initialOv.body[0], 1);
  assert.strictEqual(initialOv.body.subarray(1).toString("utf8"), "guides");

  // Initial activeColorTheme (Dark=2) and live flip (Light=1) emit setSystemColorScheme over TCP.
  const schemePkts = () => rxPackets
    .filter((p) => p.op === OP.STUDIO_JSON)
    .map((p) => JSON.parse(p.body.toString("utf8")))
    .filter((j) => j.cmd === "setSystemColorScheme")
    .map((j) => j.dark);
  await waitForCondition(() => schemePkts().length >= 1, 1500, "initial setSystemColorScheme");
  assert.deepStrictEqual(schemePkts(), [true]);
  assert.ok(themeChangedCb, "extension must subscribe to onDidChangeActiveColorTheme");
  themeChangedCb({ kind: 1 });
  await waitForCondition(() => schemePkts().length >= 2, 1500, "flipped setSystemColorScheme");
  assert.deepStrictEqual(schemePkts(), [true, false]);

  // Sibling .rs switch emits zero OP.SWITCH_TARGET packets.
  const switchesBefore = rxPackets.filter((p) => p.op === OP.SWITCH_TARGET).length;
  env.triggerActiveEditorChange(env.makeEditor(siblingRs, 0, 0));
  await new Promise((r) => setTimeout(r, 240));
  assert.strictEqual(rxPackets.filter((p) => p.op === OP.SWITCH_TARGET).length, switchesBefore);

  // Rapid tab cycling coalesces to final target only (1 OP.SWITCH_TARGET).
  env.triggerActiveEditorChange(env.makeEditor(midFile, 0, 0));
  await new Promise((r) => setTimeout(r, 30));
  env.triggerActiveEditorChange(env.makeEditor(finalFile, 0, 0));
  await waitForCondition(
    () => rxPackets.filter((p) => p.op === OP.SWITCH_TARGET).length === switchesBefore + 1,
    1500,
    "single debounced SWITCH_TARGET"
  );
  const switches = rxPackets.filter((p) => p.op === OP.SWITCH_TARGET);
  assert.strictEqual(switches[switches.length - 1].body.toString("utf8"), finalFile);

  // Command palette toggle flips guides overlay OFF and persists in workspaceState.
  await env.commands["krui.toggleDesignOverlay"]();
  assert.strictEqual(wsMap.get("krui.overlayEnabled"), false);
  await waitForCondition(
    () => {
      const ovPkts = rxPackets.filter((p) => p.op === OP.SET_OVERLAY);
      return ovPkts.length > 0 && ovPkts[ovPkts.length - 1].body[0] === 0;
    },
    1500,
    "SET_OVERLAY guides off packet"
  );
  const ovPkts = rxPackets.filter((p) => p.op === OP.SET_OVERLAY);
  assert.strictEqual(ovPkts[ovPkts.length - 1].body[0], 0);

  // Serializer disposes non-file target cleanly and restores valid file without double spawn.
  let disposedBad = false;
  await registeredSerializer.deserializeWebviewPanel(
    { title: "", webview: {}, onDidDispose: () => {}, dispose: () => { disposedBad = true; } },
    { targetPath: path.dirname(firstFile) }
  );
  assert.strictEqual(disposedBad, true);

  const spawnsBeforeRestore = spawnedChildren.length;
  let restoredHtml = "";
  const restoredPanel = {
    title: "",
    webview: {
      set html(v) { restoredHtml = v; },
      get html() { return restoredHtml; },
      options: {},
      cspSource: "vscode-webview://test",
      asWebviewUri: (u) => u,
      postMessage: () => {},
      onDidReceiveMessage: () => ({ dispose: () => {} }),
    },
    reveal: () => {},
    onDidDispose: () => ({ dispose: () => {} }),
    dispose: () => {},
  };
  await registeredSerializer.deserializeWebviewPanel(restoredPanel, { targetPath: firstFile });
  assert.strictEqual(spawnedChildren.length, spawnsBeforeRestore + 1);
  assert.ok(restoredHtml.includes("krui-canvas"));
});

test("webview_studio re-fits camera when Fit/Matrix maxZoom changes even with identical dims", () => {
  const camSrc = fs.readFileSync(path.resolve(__dirname, "../media/viewport_camera.js"), "utf8");
  const studioSrc = fs.readFileSync(path.resolve(__dirname, "../media/webview_studio.js"), "utf8");
  const mkEl = () => ({
    style: {},
    value: "",
    textContent: "",
    hidden: false,
    clientWidth: 800,
    clientHeight: 600,
    dataset: {},
    classList: { toggle: () => {}, add: () => {}, remove: () => {} },
    addEventListener: () => {},
    appendChild: () => {},
    querySelector: () => null,
    getBoundingClientRect: () => ({ left: 0, top: 0, width: 800, height: 600 }),
  });
  const elsById = {};
  const sandbox = {
    console, Math, Number, String, Boolean, Array, Object, JSON,
    setTimeout: (fn) => { fn(); return 1; },
    clearTimeout: () => {},
    devicePixelRatio: 1,
    document: { getElementById: (id) => (elsById[id] = elsById[id] || mkEl()), querySelectorAll: () => [], createElement: mkEl },
  };
  sandbox.window = sandbox;
  vm.createContext(sandbox);
  vm.runInContext(camSrc, sandbox);
  vm.runInContext(studioSrc, sandbox);

  const studio = sandbox.__KRUI_STUDIO__.create(() => {}, () => {});
  assert.ok(elsById["krui-canvas"].style.width, "initial logical canvas CSS width must be set immediately");
  studio.onArtboardSizeChanged(294, 120);
  assert.strictEqual(studio.getZoom(), 1.0);
  studio.sync({
    artboard: { width: 294, height: 120, renderScale: 2.0 },
    workbench: { isStandalone: true, mode: "fit", componentTag: "lg-color-well", hosts: [] },
    resolvedTheme: "liquid-glass",
    theme: "auto",
  });
  assert.strictEqual(studio.getZoom(), 1.0, "standalone Fit must keep natural 1.0x scale instead of forcing 2.0x");
  studio.sync({
    artboard: { width: 294, height: 120, renderScale: 1.0 },
    workbench: { isStandalone: true, mode: "matrix", componentTag: "lg-color-well", hosts: [] },
    resolvedTheme: "liquid-glass",
    theme: "auto",
  });
  assert.strictEqual(studio.getZoom(), 1.0, "matrix mode keeps 1.0x fit zoom cap");
});

test("webview.html includes canvas background controls, floating HUD badge, and removes drag handles", () => {
  const html = fs.readFileSync(path.resolve(__dirname, "../media/webview.html"), "utf8");
  for (const expected of [
    'id="canvas-bg-select"',
    'id="canvas-bg-color"',
    'id="inspector-badge"',
    'class="boot-hidden"',
    'canvasBg: "{{initialCanvasBg}}"',
  ]) {
    assert.ok(html.includes(expected), `missing ${expected} in webview.html`);
  }
  for (const removed of ['id="resize-right"', 'id="resize-bottom"', 'id="resize-corner"']) {
    assert.ok(!html.includes(removed), `drag handle ${removed} must be removed from webview.html`);
  }
  const pkt = encodeWebviewCommand({
    type: "studioCmd",
    payload: { cmd: "setCanvasBg", bg: "#123456" },
  });
  assert.ok(pkt);
  assert.strictEqual(pkt.opcode, OP.STUDIO_JSON);
  assert.deepStrictEqual(JSON.parse(pkt.body.toString("utf8")), {
    cmd: "setCanvasBg",
    bg: "#123456",
  });
});

test("webview.js unpremultiplies translucent KRFR runs and manages floating inspector badge", () => {
  const webviewPath = path.resolve(__dirname, "../media/webview.js");
  const webviewSrc = fs.readFileSync(webviewPath, "utf8");
  const camSrc = fs.readFileSync(path.resolve(__dirname, "../media/viewport_camera.js"), "utf8");
  const studioSrc = fs.readFileSync(path.resolve(__dirname, "../media/webview_studio.js"), "utf8");
  const winListeners = {};
  const elsById = {};
  let lastPut = null;
  function makeEl(id) {
    const ls = {};
    const classes = new Set(id === "ov-guides" ? ["active"] : id === "artboard-frame" ? ["boot-hidden"] : []);
    let _w = 1;
    let _h = 1;
    return {
      id,
      style: {},
      hidden: id === "inspector-badge",
      textContent: "",
      tagName: id === "krui-canvas" ? "CANVAS" : "DIV",
      get width() { return _w; },
      set width(v) { _w = v; },
      get height() { return _h; },
      set height(v) { _h = v; },
      clientWidth: 800,
      clientHeight: 600,
      value: id === "canvas-bg-color" ? "#242936" : "checker",
      dataset: {},
      classList: {
        add: (c) => classes.add(c),
        remove: (c) => classes.delete(c),
        contains: (c) => classes.has(c),
        toggle: (c, force) => {
          const next = force === undefined ? !classes.has(c) : Boolean(force);
          if (next) classes.add(c);
          else classes.delete(c);
          return next;
        },
      },
      addEventListener: (ev, cb) => { (ls[ev] = ls[ev] || []).push(cb); },
      dispatch: (ev, payload) => (ls[ev] || []).forEach((cb) => cb(payload || {})),
      appendChild: () => {},
      querySelector: () => null,
      getContext: () => ({
        createImageData: (w, h) => ({ data: new Uint8ClampedArray(w * h * 4) }),
        putImageData: (img) => { lastPut = Array.from(img.data.slice(0, 4)); },
      }),
      getBoundingClientRect: () => ({ left: 0, top: 0, width: 800, height: 600 }),
      setPointerCapture: () => {},
      hasPointerCapture: () => false,
      releasePointerCapture: () => {},
      focus: () => {},
      blur: () => {},
    };
  }
  const sandbox = {
    acquireVsCodeApi: () => ({ postMessage: () => {}, setState: () => {} }),
    TextEncoder, Uint8Array, Uint8ClampedArray, DataView, ArrayBuffer,
    Math, Number, String, Boolean, Array, Object, JSON,
    document: {
      activeElement: null,
      body: makeEl("body"),
      hasFocus: () => true,
      getElementById: (id) => (elsById[id] = elsById[id] || makeEl(id)),
      querySelectorAll: () => [],
      createElement: (tag) => makeEl(tag),
    },
    ResizeObserver: class { observe() {} },
    performance: { now: () => 100 },
    devicePixelRatio: 1,
    setTimeout: () => 1,
    clearTimeout: () => {},
    addEventListener: (ev, cb) => { (winListeners[ev] = winListeners[ev] || []).push(cb); },
    __KRUI_INIT__: { theme: "dark", deviceFrame: "none", canvasBg: "checker" },
  };
  sandbox.window = sandbox;
  vm.createContext(sandbox);
  vm.runInContext(camSrc, sandbox);
  vm.runInContext(studioSrc, sandbox);
  vm.runInContext(webviewSrc, sandbox);

  const emitMsg = (data) => (winListeners.message || []).forEach((cb) => cb({ data }));
  // Boot gate keeps #artboard-frame hidden until studioSync + matching KRFR arrive.
  const krfr = Buffer.alloc(17);
  krfr.write("KRFR", 0, "ascii");
  krfr.writeUInt32LE(1, 4);
  krfr.writeUInt16LE(1, 8);
  krfr.writeUInt16LE(1, 10);
  krfr[12] = 0;
  // premultiplied RGBA (128, 0, 0, 128) -> straight RGBA (255, 0, 0, 128)
  krfr[13] = 128; krfr[14] = 0; krfr[15] = 0; krfr[16] = 128;
  emitMsg({ type: "krfr", data: new Uint8Array(krfr) });
  assert.deepStrictEqual(lastPut, [255, 0, 0, 128], "KRFR translucent pixel must be unpremultiplied");
  assert.strictEqual(elsById["artboard-frame"].classList.contains("boot-hidden"), true, "must stay hidden before studioSync");

  emitMsg({
    kind: "studioSync",
    artboard: { preset: "custom-1x1", width: 1, height: 1, renderScale: 1.0 },
    canvasBackground: "checker",
    resolvedTheme: "liquid-glass",
    effectiveColorScheme: "dark",
    theme: "auto",
    selected: { tag: "button", component: "ui-checkbox-field", boxModel: { border: [10, 40, 76, 32] } },
    workbench: { isStandalone: true, mode: "fit", componentTag: "ui-checkbox-field", hosts: [] },
  });
  emitMsg({ type: "krfr", data: new Uint8Array(krfr) });
  assert.strictEqual(elsById["artboard-frame"].classList.contains("boot-hidden"), false, "must reveal on matching KRFR");
  assert.strictEqual(elsById["inspector-badge"].hidden, false);
  assert.strictEqual(elsById["inspector-badge"].textContent, "<button> 76×32");
  assert.strictEqual(elsById["krui-canvas"].classList.contains("bg-checker"), true);
  assert.strictEqual(elsById["krui-canvas"].classList.contains("bg-theme-lg"), true);
  assert.strictEqual(elsById["krui-canvas"].classList.contains("scheme-dark"), true);
  assert.strictEqual(webviewSrc.includes("resolveSchemeIsDark"), false, "webview must rely on studioSync.effectiveColorScheme");
});

test("webview detects vscode-dark body class and emits setSystemColorScheme on change", () => {
  const camSrc = fs.readFileSync(path.resolve(__dirname, "../media/viewport_camera.js"), "utf8");
  const studioSrc = fs.readFileSync(path.resolve(__dirname, "../media/webview_studio.js"), "utf8");
  const webviewSrc = fs.readFileSync(path.resolve(__dirname, "../media/webview.js"), "utf8");
  const posted = [];
  const elsById = {};
  let observerCb = null;
  function makeEl(id) {
    const classes = new Set();
    return {
      id,
      value: "",
      textContent: "",
      hidden: false,
      style: {},
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        toggle: (c, f) => (f === undefined ? (classes.has(c) ? classes.delete(c) : classes.add(c)) : f ? classes.add(c) : classes.delete(c)),
        contains: (c) => classes.has(c),
      },
      addEventListener: () => {},
      querySelector: () => null,
      querySelectorAll: () => [],
      appendChild: () => {},
      getContext: () => ({ createImageData: (w, h) => ({ data: new Uint8ClampedArray(w * h * 4) }), putImageData: () => {} }),
      getBoundingClientRect: () => ({ left: 0, top: 0, width: 400, height: 300 }),
      setAttribute: () => {},
      focus: () => {},
      blur: () => {},
    };
  }
  const body = makeEl("body");
  body.classList.add("vscode-dark");
  const sandbox = {
    acquireVsCodeApi: () => ({ postMessage: (m) => posted.push(m), setState: () => {} }),
    TextEncoder, Uint8Array, Uint8ClampedArray, DataView, ArrayBuffer,
    Math, Number, String, Boolean, Array, Object, JSON,
    MutationObserver: class {
      constructor(cb) { observerCb = cb; }
      observe() {}
    },
    document: {
      activeElement: null,
      body,
      hasFocus: () => true,
      getElementById: (id) => (elsById[id] = elsById[id] || makeEl(id)),
      querySelectorAll: () => [],
      createElement: (tag) => makeEl(tag),
    },
    ResizeObserver: class { observe() {} },
    performance: { now: () => 100 },
    devicePixelRatio: 1,
    setTimeout: () => 1,
    clearTimeout: () => {},
    addEventListener: () => {},
    __KRUI_INIT__: { theme: "system", deviceFrame: "none", canvasBg: "checker" },
  };
  sandbox.window = sandbox;
  vm.createContext(sandbox);
  vm.runInContext(camSrc, sandbox);
  vm.runInContext(studioSrc, sandbox);
  vm.runInContext(webviewSrc, sandbox);

  const schemeCmds = () => posted.filter((m) => m && m.type === "studioCmd" && m.payload && m.payload.cmd === "setSystemColorScheme");
  assert.deepStrictEqual(schemeCmds().map((m) => m.payload.dark), [true]);

  body.classList.remove("vscode-dark");
  observerCb();
  assert.deepStrictEqual(schemeCmds().map((m) => m.payload.dark), [true, false]);
});

test("panel_layout policy protects dedicated preview groups and avoids Group 3 splits", async () => {
  const {
    checkDedicatedPreviewGroup,
    resolveRevealColumn,
    resolveTargetCodeViewColumn,
  } = require("../src/panel_layout");

  const pkg = JSON.parse(fs.readFileSync(path.resolve(__dirname, "../package.json"), "utf8"));
  assert.strictEqual(pkg.contributes.configuration.properties["krui.lockPreviewGroup"].default, true);

  assert.strictEqual(checkDedicatedPreviewGroup(null, 2), "shared_or_invalid");
  assert.strictEqual(checkDedicatedPreviewGroup({ all: [] }, 0), "shared_or_invalid");
  assert.strictEqual(
    checkDedicatedPreviewGroup(
      { activeTabGroup: { viewColumn: 2 }, all: [{ viewColumn: 2, tabs: [{}, {}] }] },
      2
    ),
    "shared_or_invalid"
  );
  assert.strictEqual(
    checkDedicatedPreviewGroup(
      { activeTabGroup: { viewColumn: 1 }, all: [{ viewColumn: 2, tabs: [{}] }] },
      2
    ),
    "stale_active_group"
  );
  assert.strictEqual(
    checkDedicatedPreviewGroup(
      { activeTabGroup: { viewColumn: 2 }, all: [{ viewColumn: 2, tabs: [{}] }] },
      2
    ),
    "ready"
  );

  const ViewColumn = { One: 1, Two: 2, Beside: -2 };
  assert.strictEqual(resolveRevealColumn(2, 1, false, false, ViewColumn.Beside), 2);
  assert.strictEqual(resolveRevealColumn(2, 1, true, false, ViewColumn.Beside), null);
  assert.strictEqual(resolveRevealColumn(2, 2, false, false, ViewColumn.Beside), null);
  assert.strictEqual(resolveRevealColumn(2, 1, false, true, ViewColumn.Beside), 2);
  assert.strictEqual(resolveRevealColumn(2, 2, true, true, ViewColumn.Beside), ViewColumn.Beside);
  assert.strictEqual(resolveRevealColumn(null, 1, false, true, ViewColumn.Beside), ViewColumn.Beside);

  assert.strictEqual(
    resolveTargetCodeViewColumn([], "c:/app/a.htmlx", normalizeFsPath, 1, null, ViewColumn),
    ViewColumn.Two
  );
  assert.strictEqual(
    resolveTargetCodeViewColumn(
      [{ document: { fileName: "c:/app/a.htmlx" }, viewColumn: 1 }],
      "c:/app/a.htmlx",
      normalizeFsPath,
      1,
      3,
      ViewColumn
    ),
    3
  );
  assert.strictEqual(
    resolveTargetCodeViewColumn(
      [
        { document: { fileName: "c:/app/a.htmlx" }, viewColumn: 1 },
        { document: { fileName: "c:/app/b.rs" }, viewColumn: 2 },
      ],
      "c:/app/a.htmlx",
      normalizeFsPath,
      1,
      3,
      ViewColumn
    ),
    3
  );
  assert.strictEqual(
    resolveTargetCodeViewColumn(
      [
        { document: { fileName: "c:/app/a.htmlx" }, viewColumn: 1 },
        { document: { fileName: "c:/app/a.htmlx" }, viewColumn: 2 },
      ],
      "c:/app/a.htmlx",
      normalizeFsPath,
      1,
      3,
      ViewColumn
    ),
    2
  );
  assert.strictEqual(
    resolveTargetCodeViewColumn(
      [{ document: { fileName: "c:/app/b.rs" }, viewColumn: 2 }],
      "c:/app/a.htmlx",
      normalizeFsPath,
      1,
      null,
      ViewColumn
    ),
    2
  );

  const shownCalls = [];
  const doc = {
    fileName: "c:/app/a.htmlx",
    lineCount: 1,
    lineAt: () => ({ text: "<div/>", range: { end: { line: 0, character: 6, isBeforeOrEqual: () => false } } }),
  };
  const ed = { document: doc, selection: null, setDecorations: () => {}, revealRange: () => {} };
  const api = {
    window: {
      visibleTextEditors: [{ document: { fileName: "c:/app/a.htmlx" }, viewColumn: 1 }],
      createTextEditorDecorationType: () => ({ dispose: () => {} }),
      showTextDocument: async (_doc, opts) => {
        shownCalls.push(opts);
        return ed;
      },
      showErrorMessage: () => {},
    },
    workspace: { openTextDocument: async () => doc },
    Uri: { file: (p) => ({ fsPath: p }) },
    ViewColumn,
    Position: class { constructor(l, c) { this.l = l; this.c = c; } isBeforeOrEqual() { return false; } },
    Range: class { constructor(a, b) { this.a = a; this.b = b; } },
    Selection: class { constructor(a, b) { this.a = a; this.b = b; } },
    TextEditorRevealType: { InCenterIfOutsideViewport: 1 },
  };
  const hl = createSourceHighlighter(api, createEchoGuard(), null, () => ({
    previewViewColumn: 1,
    lastCodeViewColumn: null,
  }));
  await hl.revealAndHighlight("c:/app/a.htmlx", { line: 1, column: 1 }, false);
  assert.strictEqual(shownCalls.length, 1);
  assert.strictEqual(shownCalls[0].viewColumn, ViewColumn.Two);
});

test("extension.js auto-locks dedicated preview group on focus and recovers hidden preview cleanly", async (t) => {
  const extPath = path.resolve(__dirname, "../src/extension.js");
  const repoRoot = path.resolve(__dirname, "../../..");
  const firstFile = path.join(repoRoot, "apps", "showcase", "src", "ui", "pages", "main_page.htmlx");
  const secondFile = path.join(repoRoot, "apps", "showcase", "src", "ui", "pages", "common_page.htmlx");

  const executedCommands = [];
  const revealCalls = [];
  const registeredCommands = {};
  let activeEditorListener = null;
  let viewStateListener = null;
  let panelDisposeListener = null;
  let panel = null;

  const tabGroups = {
    activeTabGroup: { viewColumn: 1 },
    all: [
      { viewColumn: 1, tabs: [{}] },
      { viewColumn: 2, tabs: [{}] },
    ],
  };

  const makeEditor = (fileName, viewColumn = 1) => ({
    document: {
      uri: { scheme: "file", fsPath: fileName, toString: () => `file://${fileName}` },
      fileName,
      isDirty: false,
      getText: () => "",
    },
    selection: { active: { line: 0, character: 0 } },
    viewColumn,
  });

  const mockVscode = {
    workspace: {
      textDocuments: [],
      getConfiguration: () => ({
        get: (k, d) => {
          if (k === "autoOpenPreview") return true;
          if (k === "enableLanguageServer") return false;
          if (k === "lockPreviewGroup") return true;
          if (k === "followActiveEditor") return "always";
          return d;
        },
        inspect: () => ({}),
        update: async () => {},
      }),
      openTextDocument: async (u) => ({
        fileName: u.fsPath,
        lineCount: 1,
        lineAt: () => ({ text: "", range: { end: { line: 0, character: 0 } } }),
      }),
      onDidOpenTextDocument: () => ({ dispose: () => {} }),
      onDidChangeTextDocument: () => ({ dispose: () => {} }),
      onDidSaveTextDocument: () => ({ dispose: () => {} }),
      onDidCloseTextDocument: () => ({ dispose: () => {} }),
      onDidChangeConfiguration: () => ({ dispose: () => {} }),
      getWorkspaceFolder: (u) => ({ uri: { fsPath: path.dirname(u.fsPath) } }),
    },
    languages: {
      createDiagnosticCollection: () => ({ set: () => {}, clear: () => {}, dispose: () => {} }),
      registerDefinitionProvider: () => ({ dispose: () => {} }),
      registerCompletionItemProvider: () => ({ dispose: () => {} }),
      registerHoverProvider: () => ({ dispose: () => {} }),
      registerCodeActionsProvider: () => ({ dispose: () => {} }),
    },
    window: {
      activeTextEditor: makeEditor(firstFile, 1),
      visibleTextEditors: [],
      tabGroups,
      createOutputChannel: () => ({ append: () => {}, appendLine: () => {}, dispose: () => {} }),
      showWarningMessage: () => {},
      showErrorMessage: () => {},
      setStatusBarMessage: () => {},
      createTextEditorDecorationType: () => ({ dispose: () => {} }),
      onDidChangeTextEditorSelection: () => ({ dispose: () => {} }),
      onDidChangeActiveTextEditor: (cb) => {
        activeEditorListener = cb;
        return { dispose: () => {} };
      },
      onDidChangeVisibleTextEditors: () => ({ dispose: () => {} }),
      createWebviewPanel: () => {
        panel = {
          title: "KRui Live Preview",
          viewColumn: 2,
          active: false,
          visible: false,
          webview: {
            html: "",
            cspSource: "vscode-webview://test",
            asWebviewUri: (u) => u,
            postMessage: () => {},
            onDidReceiveMessage: () => ({ dispose: () => {} }),
          },
          reveal: (col, preserveFocus) => {
            revealCalls.push({ col, preserveFocus });
          },
          onDidChangeViewState: (cb) => {
            viewStateListener = cb;
            return { dispose: () => {} };
          },
          onDidDispose: (cb) => {
            panelDisposeListener = cb;
            return { dispose: () => {} };
          },
          dispose: () => {
            if (panelDisposeListener) {
              const fn = panelDisposeListener;
              panelDisposeListener = null;
              fn();
            }
          },
        };
        return panel;
      },
    },
    commands: {
      registerCommand: (id, cb) => {
        registeredCommands[id] = cb;
        return { dispose: () => {} };
      },
      executeCommand: async (id) => {
        executedCommands.push(id);
      },
    },
    Uri: { file: (fsPath) => ({ scheme: "file", fsPath, toString: () => `file://${fsPath}` }) },
    ViewColumn: { One: 1, Two: 2, Beside: -2 },
    ConfigurationTarget: { Global: 1, Workspace: 2 },
    DiagnosticSeverity: { Error: 0 },
    Position: class Position { constructor(line, character) { this.line = line; this.character = character; } isBeforeOrEqual() { return false; } },
    Range: class Range { constructor(a, b) { this.start = a; this.end = b; } },
    Selection: class Selection { constructor(a, b) { this.anchor = a; this.active = b; } },
    TextEditorRevealType: { InCenterIfOutsideViewport: 1 },
  };

  const origLoad = Module._load;
  const origSpawn = cp.spawn;
  const spawnedChildren = [];
  Module._load = function patchedLoad(request) {
    if (request === "vscode") return mockVscode;
    return origLoad.apply(this, arguments);
  };
  cp.spawn = function mockSpawn() {
    const child = new EventEmitter();
    child.stdout = new PassThrough();
    child.stderr = new PassThrough();
    child.exitCode = null;
    child.killed = false;
    child.pid = 999998;
    child.kill = () => {
      child.exitCode = 0;
      child.killed = true;
      child.emit("exit", 0);
    };
    spawnedChildren.push(child);
    return child;
  };

  let ext = null;
  t.after(() => {
    try {
      if (ext && typeof ext.deactivate === "function") ext.deactivate();
    } finally {
      Module._load = origLoad;
      cp.spawn = origSpawn;
      delete require.cache[extPath];
      for (const ch of spawnedChildren) {
        if (ch.exitCode === null) ch.kill();
      }
    }
  });

  delete require.cache[extPath];
  ext = require(extPath);
  ext.activate({
    extensionPath: path.resolve(__dirname, ".."),
    subscriptions: { push: () => {} },
  });

  await waitForCondition(() => panel !== null && viewStateListener !== null, 1500, "preview panel creation");
  await new Promise((r) => setTimeout(r, 20));
  assert.deepStrictEqual(executedCommands, [], "unfocused preview must not lock editor group");

  // Focusing dedicated 1-tab group locks it exactly once (even if activeTabGroup lags by one tick).
  panel.active = true;
  panel.visible = true;
  tabGroups.activeTabGroup = { viewColumn: 1 };
  viewStateListener({ webviewPanel: panel });
  tabGroups.activeTabGroup = { viewColumn: 2 };
  await new Promise((r) => setTimeout(r, 20));
  assert.deepStrictEqual(executedCommands, ["workbench.action.lockEditorGroup"]);

  // Repeated activation on same column must respect manual unlock (no re-lock).
  viewStateListener({ webviewPanel: panel });
  await new Promise((r) => setTimeout(r, 20));
  assert.strictEqual(executedCommands.length, 1);

  // Moving to shared 2-tab group resets autoLockedColumn but must not lock shared group.
  panel.viewColumn = 3;
  tabGroups.activeTabGroup = { viewColumn: 3 };
  tabGroups.all.push({ viewColumn: 3, tabs: [{}, {}] });
  viewStateListener({ webviewPanel: panel });
  await new Promise((r) => setTimeout(r, 20));
  assert.strictEqual(executedCommands.length, 1);

  // Once column 3 has only the preview tab, focus locks it once.
  tabGroups.all[2].tabs = [{}];
  viewStateListener({ webviewPanel: panel });
  await new Promise((r) => setTimeout(r, 20));
  assert.strictEqual(executedCommands.length, 2);

  // Hidden preview in column 2 reveals in-place on auto-follow switch from column 1.
  panel.viewColumn = 2;
  panel.active = false;
  panel.visible = false;
  const secondEd = makeEditor(secondFile, 1);
  mockVscode.window.activeTextEditor = secondEd;
  activeEditorListener(secondEd);
  assert.deepStrictEqual(revealCalls, [{ col: 2, preserveFocus: true }]);

  // Explicit show command reveals in-place when active editor is in column 1, and splits beside only when sharing column 2.
  registeredCommands["krui.showOrOpenLivePreview"]();
  assert.deepStrictEqual(revealCalls.at(-1), { col: 2, preserveFocus: true });

  mockVscode.window.activeTextEditor = makeEditor(secondFile, 2);
  registeredCommands["krui.showOrOpenLivePreview"]();
  assert.deepStrictEqual(revealCalls.at(-1), { col: mockVscode.ViewColumn.Beside, preserveFocus: true });

  // Deactivating/disposing must never invoke unlockEditorGroup.
  ext.deactivate();
  ext = null;
  assert.strictEqual(executedCommands.includes("workbench.action.unlockEditorGroup"), false);
});
