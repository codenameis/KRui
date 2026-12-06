const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { OP, encodeWebviewCommand, encodeSwitchTargetPayload } = require("../src/panel_protocol");
const {
  normalizeFsPath,
  toCompilerPosition,
  toEditorRangeCoords,
  createSelectionDispatcher,
  createEchoGuard,
} = require("../src/source_sync");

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
  const raw = encodeSwitchTargetPayload("apps/showcase/views/components/GalleryHome.krui");
  assert.strictEqual(raw.toString("utf8"), "apps/showcase/views/components/GalleryHome.krui");
  const pkt = encodeWebviewCommand({
    type: "switchTarget",
    path: "crates/ui/components/actions.krui",
  });
  assert.ok(pkt);
  assert.strictEqual(pkt.opcode, OP.SWITCH_TARGET);
  assert.strictEqual(pkt.body.toString("utf8"), "crates/ui/components/actions.krui");
});

test("encodeWebviewCommand encodes studioCmd onto OP.STUDIO_JSON (0x12)", () => {
  const pkt = encodeWebviewCommand({
    type: "studioCmd",
    payload: { cmd: "setPreset", slug: "hmi-800x480" },
  });
  assert.ok(pkt);
  assert.strictEqual(pkt.opcode, OP.STUDIO_JSON);
  assert.deepStrictEqual(JSON.parse(pkt.body.toString("utf8")), {
    cmd: "setPreset",
    slug: "hmi-800x480",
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
    'id="studio-drawer"',
    'id="btn-mode-design"',
    'id="btn-mode-run"',
    'id="target-file-pill"',
    'id="btn-pin"',
    'nonce="{{nonce}}" src="{{studioJsUri}}"',
  ]) {
    assert.ok(html.includes(expected), `missing ${expected} in webview.html`);
  }
  for (const legacy of ['value="fluent"', 'value="liquid-glass"', 'value="cosmic"']) {
    assert.ok(!html.includes(legacy), `legacy option ${legacy} must stay removed`);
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
