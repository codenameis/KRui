"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { EventEmitter } = require("node:events");
const { PassThrough } = require("node:stream");
const {
  encodeLspFrame,
  createLspFrameDecoder,
  pathToFileUri,
  fileUriToPath,
  createKruiLspClient,
} = require("../src/lsp_client");

test("LSP Content-Length decoder handles split chunks, coalesced frames, and Korean UTF-8 bytes", () => {
  const received = [];
  const errors = [];
  const decoder = createLspFrameDecoder(
    (msg) => received.push(msg),
    (err) => errors.push(err)
  );
  const f1 = encodeLspFrame({ jsonrpc: "2.0", id: 1, result: { text: "안녕하세요 KRui!" } });
  const f2 = encodeLspFrame({ jsonrpc: "2.0", method: "textDocument/publishDiagnostics", params: { diagnostics: [] } });
  const combined = Buffer.concat([f1, f2]);

  decoder(combined.subarray(0, 7));
  decoder(combined.subarray(7, f1.length + 5));
  decoder(combined.subarray(f1.length + 5));

  assert.strictEqual(errors.length, 0);
  assert.strictEqual(received.length, 2);
  assert.strictEqual(received[0].result.text, "안녕하세요 KRui!");
  assert.strictEqual(received[1].method, "textDocument/publishDiagnostics");
});

test("pathToFileUri and fileUriToPath round-trip paths with spaces", () => {
  const sample = process.platform === "win32" ? "D:\\My Project\\views\\main_page.htmlx" : "/tmp/my project/views/main_page.htmlx";
  const uri = pathToFileUri(sample);
  assert.ok(uri.startsWith("file://"));
  assert.ok(uri.includes("%20"));
  assert.strictEqual(fileUriToPath(uri), sample);
});

test("createKruiLspClient bridges initialize, diagnostics, completion, hover, definition, codeAction, and dispose", async () => {
  const diagMap = new Map();
  const mockVscode = {
    Uri: { file: (p) => ({ fsPath: p, scheme: "file" }) },
    DiagnosticSeverity: { Error: 0, Warning: 1, Information: 2, Hint: 3 },
    CodeActionKind: { QuickFix: "quickfix" },
    Position: class { constructor(line, character) { this.line = line; this.character = character; } },
    Range: class { constructor(sl, sc, el, ec) { this.start = { line: sl, character: sc }; this.end = { line: el, character: ec }; } },
    Location: class { constructor(uri, pos) { this.uri = uri; this.range = pos; } },
    MarkdownString: class { constructor(value) { this.value = value; } },
    SnippetString: class { constructor(value) { this.value = value; } },
    CompletionItem: class { constructor(label, kind) { this.label = label; this.kind = kind; } },
    Hover: class { constructor(contents, range) { this.contents = contents; this.range = range; } },
    CodeAction: class { constructor(title, kind) { this.title = title; this.kind = kind; } },
    Diagnostic: class { constructor(range, message, severity) { this.range = range; this.message = message; this.severity = severity; } },
    WorkspaceEdit: class {
      constructor() { this.edits = []; }
      replace(uri, range, newText) { this.edits.push({ uri, range, newText }); }
    },
    workspace: { textDocuments: [] },
  };
  const diagnostics = {
    set: (uri, list) => diagMap.set(uri.fsPath, list),
    clear: () => diagMap.clear(),
  };

  let sentMethods = [];
  const spawnImpl = () => {
    const proc = new EventEmitter();
    proc.stdin = new PassThrough();
    proc.stdout = new PassThrough();
    proc.stderr = new PassThrough();
    proc.kill = () => proc.emit("exit", 0);
    const serverDecoder = createLspFrameDecoder((msg) => {
      sentMethods.push(msg.method);
      if (msg.method === "initialize") {
        proc.stdout.write(encodeLspFrame({ jsonrpc: "2.0", id: msg.id, result: { capabilities: {} } }));
      } else if (msg.method === "textDocument/didOpen") {
        proc.stdout.write(encodeLspFrame({
          jsonrpc: "2.0",
          method: "textDocument/publishDiagnostics",
          params: {
            uri: msg.params.textDocument.uri,
            diagnostics: [
              { range: { start: { line: 0, character: 1 }, end: { line: 0, character: 5 } }, severity: 2, source: "krui", code: "unknown-css-class", message: "typo" },
              { range: { start: { line: 0, character: 6 }, end: { line: 0, character: 9 } }, severity: 4, source: "krui", code: "unknown-css-class", message: "hint" },
            ],
          },
        }));
      } else if (msg.method === "textDocument/completion") {
        proc.stdout.write(encodeLspFrame({
          jsonrpc: "2.0",
          id: msg.id,
          result: { items: [{ label: "label", kind: 5, detail: "Prop<String>", insertText: "label", insertTextFormat: 1, sortText: "0_label" }] },
        }));
      } else if (msg.method === "krui/widgetCatalog") {
        proc.stdout.write(encodeLspFrame({
          jsonrpc: "2.0",
          id: msg.id,
          result: [{ tag: "ui-button", structName: "UiButton", group: "Standard", htmlxPath: "/tmp/button.htmlx", props: [], emits: [], scaffold: "<ui-button />" }],
        }));
      } else if (msg.method === "textDocument/hover") {
        proc.stdout.write(encodeLspFrame({
          jsonrpc: "2.0",
          id: msg.id,
          result: { contents: { kind: "markdown", value: "`label: Prop<String>`" } },
        }));
      } else if (msg.method === "textDocument/definition") {
        proc.stdout.write(encodeLspFrame({
          jsonrpc: "2.0",
          id: msg.id,
          result: { uri: pathToFileUri(path.resolve("/tmp/demo.rs")), range: { start: { line: 4, character: 0 }, end: { line: 4, character: 0 } } },
        }));
      } else if (msg.method === "textDocument/codeAction") {
        proc.stdout.write(encodeLspFrame({
          jsonrpc: "2.0",
          id: msg.id,
          result: [{
            title: "Convert to `@click`",
            kind: "quickfix",
            edit: {
              changes: {
                [msg.params.textDocument.uri]: [{ range: { start: { line: 0, character: 8 }, end: { line: 0, character: 15 } }, newText: "@click" }],
              },
            },
          }],
        }));
      }
    });
    proc.stdin.on("data", (chunk) => serverDecoder(chunk));
    return proc;
  };

  const client = createKruiLspClient({
    vscode: mockVscode,
    output: { appendLine: () => {} },
    diagnostics,
    buildCliCommand: (_root, args) => ({ cmd: "krui", args }),
    findWorkspaceRoot: () => path.resolve("/tmp"),
    spawnImpl,
  });

  const docPath = path.resolve("/tmp/demo.htmlx");
  const doc = { uri: { scheme: "file" }, fileName: docPath, version: 1, getText: () => "<div/>" };
  mockVscode.workspace.textDocuments = [doc];

  await client.start(path.resolve("/tmp"));
  assert.strictEqual(client.isRunning(), true);
  await new Promise((r) => setTimeout(r, 20));
  const published = diagMap.get(docPath);
  assert.ok(published && published.length === 2);
  assert.strictEqual(published[0].severity, mockVscode.DiagnosticSeverity.Warning);
  assert.strictEqual(published[1].severity, mockVscode.DiagnosticSeverity.Hint);

  const items = await client.provideCompletionItems(doc, { line: 0, character: 2 });
  assert.strictEqual(items[0].label, "label");
  assert.strictEqual(items[0].sortText, "0_label");

  const catalog = await client.fetchWidgetCatalog(docPath);
  assert.strictEqual(catalog.length, 1);
  assert.strictEqual(catalog[0].tag, "ui-button");
  assert.strictEqual(catalog[0].htmlxPath, "/tmp/button.htmlx");

  const hover = await client.provideHover(doc, { line: 0, character: 2 });
  assert.ok(hover.contents.value.includes("Prop<String>"));

  const def = await client.provideDefinition(doc, { line: 0, character: 2 });
  assert.ok(def.uri.fsPath.endsWith("demo.rs"));

  const actions = await client.provideCodeActions(doc, new mockVscode.Range(0, 8, 0, 15));
  assert.strictEqual(actions[0].title, "Convert to `@click`");
  assert.strictEqual(actions[0].edit.edits[0].newText, "@click");

  client.dispose();
  assert.strictEqual(client.isRunning(), false);
  assert.ok(sentMethods.includes("shutdown"));
  assert.ok(sentMethods.includes("exit"));
});

test("package.json and sync script wire snippets and krui.enableLanguageServer", () => {
  const pkg = JSON.parse(fs.readFileSync(path.resolve(__dirname, "../package.json"), "utf8"));
  assert.ok(pkg.contributes.snippets.some((s) => s.language === "htmlx" && s.path === "./snippets/htmlx.json"));
  assert.strictEqual(pkg.contributes.configuration.properties["krui.enableLanguageServer"].default, true);
  assert.ok(pkg.contributes.commands.some((c) => c.command === "krui.restartLanguageServer"));
  const snippets = JSON.parse(fs.readFileSync(path.resolve(__dirname, "../snippets/htmlx.json"), "utf8"));
  assert.ok(snippets["KRui template each"]);
  const syncMod = require("../scripts/sync_installed_extension");
  const os = require("os");
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "krui-sync-test-"));
  try {
    const extRoot = path.join(tmp, "ext-root");
    fs.mkdirSync(path.join(extRoot, "krui.vscode-krui-0.2.0"), { recursive: true });
    fs.mkdirSync(path.join(extRoot, "krui.vscode-krui-0.1.0.bak"), { recursive: true });
    fs.mkdirSync(path.join(extRoot, "krui.vscode-krui-extra"), { recursive: true });
    const found = syncMod.discoverInstalledExtensionDirs(path.join(tmp, "no-home"), {
      VSCODE_EXTENSIONS: extRoot,
    });
    assert.deepStrictEqual(found, [path.join(extRoot, "krui.vscode-krui-0.2.0")]);

    const srcDir = path.join(tmp, "src-ext");
    fs.mkdirSync(path.join(srcDir, "snippets"), { recursive: true });
    fs.writeFileSync(path.join(srcDir, "package.json"), JSON.stringify({ version: "0.2.0" }));
    fs.writeFileSync(path.join(srcDir, "snippets", "htmlx.json"), "{}");
    const dstDir = path.join(extRoot, "krui.vscode-krui-0.2.0");
    const selfRes = syncMod.syncExtensionDir(srcDir, srcDir);
    assert.strictEqual(selfRes.skippedSelf, true);
    const copyRes = syncMod.syncExtensionDir(srcDir, dstDir);
    assert.strictEqual(copyRes.skippedSelf, false);
    assert.strictEqual(copyRes.versionMismatch, null);
    assert.ok(fs.existsSync(path.join(dstDir, "snippets", "htmlx.json")));
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test("buildCliCommand prefers newer binary and honors CARGO_TARGET_DIR", () => {
  const Module = require("module");
  const os = require("os");
  const origLoad = Module._load;
  const mockVscode = {
    workspace: { getConfiguration: () => ({ get: () => "" }) },
  };
  Module._load = function (request, parent, isMain) {
    if (request === "vscode") return mockVscode;
    return origLoad.call(this, request, parent, isMain);
  };
  const extPath = require.resolve("../src/extension.js");
  delete require.cache[extPath];
  const { buildCliCommand } = require("../src/extension.js");
  Module._load = origLoad;

  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "krui-cli-pick-"));
  const prevTargetDir = process.env.CARGO_TARGET_DIR;
  try {
    const binName = process.platform === "win32" ? "krui.exe" : "krui";
    const customTarget = path.join(tmp, "custom-target");
    const dbg = path.join(customTarget, "debug", binName);
    const rel = path.join(customTarget, "release", binName);
    fs.mkdirSync(path.dirname(dbg), { recursive: true });
    fs.mkdirSync(path.dirname(rel), { recursive: true });
    fs.writeFileSync(rel, "old-rel");
    fs.writeFileSync(dbg, "new-dbg");
    const past = new Date(Date.now() - 60_000);
    const now = new Date();
    fs.utimesSync(rel, past, past);
    fs.utimesSync(dbg, now, now);
    process.env.CARGO_TARGET_DIR = customTarget;
    assert.strictEqual(buildCliCommand(tmp, ["lsp"]).cmd, dbg);
    fs.utimesSync(rel, new Date(Date.now() + 60_000), new Date(Date.now() + 60_000));
    assert.strictEqual(buildCliCommand(tmp, ["lsp"]).cmd, rel);
  } finally {
    if (prevTargetDir === undefined) delete process.env.CARGO_TARGET_DIR;
    else process.env.CARGO_TARGET_DIR = prevTargetDir;
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});
