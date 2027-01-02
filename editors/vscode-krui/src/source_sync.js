"use strict";

const { resolveTargetCodeViewColumn } = require("./panel_layout");

function normalizeFsPath(rawPath) {
  if (!rawPath) return "";
  let clean = String(rawPath).trim().replaceAll("\\", "/");
  if (/^\/\/\?\/UNC\//i.test(clean)) {
    clean = "//" + clean.slice(8);
  } else if (/^\/\/\?\//.test(clean)) {
    clean = clean.slice(4);
  }
  if (process.platform === "win32" || /^[A-Za-z]:\//.test(clean)) {
    return clean.toLowerCase();
  }
  return clean;
}

function toEditorFsPath(rawPath) {
  if (!rawPath) return "";
  let clean = String(rawPath).trim();
  if (/^(\\\\|\/\/)\?\\UNC\\/i.test(clean) || /^\/\/\?\/UNC\//i.test(clean)) {
    return "\\\\" + clean.slice(8).replaceAll("/", "\\");
  }
  if (/^(\\\\|\/\/)\?[\\/]/i.test(clean)) {
    return clean.slice(4);
  }
  return clean;
}

function toCompilerPosition(pos) {
  const line = pos && Number.isFinite(pos.line) ? Math.max(1, Math.trunc(pos.line) + 1) : 1;
  const column =
    pos && Number.isFinite(pos.character) ? Math.max(1, Math.trunc(pos.character) + 1) : 1;
  return { line, column };
}

function toEditorRangeCoords(span) {
  const startLine = Math.max(0, Number((span && span.line) || 1) - 1);
  const startChar = Math.max(0, Number((span && span.column) || 1) - 1);
  const rawEndLine = Number((span && span.endLine) || 0);
  const rawEndCol = Number((span && span.endColumn) || 0);
  const hasEnd = rawEndLine > 0 && (rawEndLine > startLine + 1 || (rawEndLine === startLine + 1 && rawEndCol > startChar + 1));
  return {
    startLine,
    startChar,
    endLine: hasEnd ? rawEndLine - 1 : startLine,
    endChar: hasEnd ? Math.max(0, rawEndCol - 1) : startChar,
    hasEnd,
  };
}

function createSelectionDispatcher(onEmit, throttleMs = 16) {
  let lastSentAt = 0;
  let timer = null;
  let pending = null;
  let lastKey = "";

  function makeKey(p) {
    return `${normalizeFsPath(p.file)}:${p.line}:${p.column}`;
  }

  function flush(payload) {
    lastSentAt = Date.now();
    lastKey = makeKey(payload);
    onEmit(payload);
  }

  function trigger(payload) {
    if (!payload || !payload.line) return;
    const key = makeKey(payload);
    if (key === lastKey && !pending) return;
    const elapsed = Date.now() - lastSentAt;
    if (timer === null && elapsed >= throttleMs) {
      flush(payload);
      return;
    }
    pending = payload;
    if (timer === null) {
      const waitMs = Math.max(1, throttleMs - elapsed);
      timer = setTimeout(() => {
        timer = null;
        const next = pending;
        pending = null;
        if (next && makeKey(next) !== lastKey) {
          flush(next);
        }
      }, waitMs);
      if (timer.unref) timer.unref();
    }
  }

  function clearDedupe() {
    lastKey = "";
  }

  function dispose() {
    if (timer !== null) {
      clearTimeout(timer);
      timer = null;
    }
    pending = null;
    lastKey = "";
    lastSentAt = 0;
  }

  return { trigger, clearDedupe, dispose };
}

function createEchoGuard(windowMs = 180) {
  let entry = null;

  function markFromCanvas(file, line, column) {
    entry = {
      file: normalizeFsPath(file),
      line: Number(line || 1),
      column: Number(column || 1),
      expiresAt: Date.now() + windowMs,
    };
  }

  function shouldIgnoreEditorEvent(file, line, column) {
    if (!entry) return false;
    if (Date.now() > entry.expiresAt) {
      entry = null;
      return false;
    }
    if (
      entry.file === normalizeFsPath(file) &&
      entry.line === Number(line || 1) &&
      entry.column === Number(column || 1)
    ) {
      entry = null;
      return true;
    }
    return false;
  }

  function clear() {
    entry = null;
  }

  return { markFromCanvas, shouldIgnoreEditorEvent, clear };
}

function createSourceHighlighter(vscodeApi, echoGuard, output, getColumnContext) {
  const decoration = vscodeApi.window.createTextEditorDecorationType({
    backgroundColor: "rgba(56, 189, 248, 0.10)",
    border: "1px solid rgba(56, 189, 248, 0.55)",
    borderRadius: "2px",
    isWholeLine: false,
  });
  let lastEditor = null;

  function clear() {
    if (lastEditor) {
      const visible =
        vscodeApi.window && Array.isArray(vscodeApi.window.visibleTextEditors)
          ? vscodeApi.window.visibleTextEditors
          : [];
      if (visible.includes(lastEditor)) {
        try {
          lastEditor.setDecorations(decoration, []);
        } catch (_) {}
      }
      lastEditor = null;
    }
  }

  async function revealAndHighlight(filePath, span, preserveFocus) {
    try {
      const targetFs = toEditorFsPath(filePath);
      const uri = vscodeApi.Uri.file(targetFs);
      const doc = await vscodeApi.workspace.openTextDocument(uri);
      const colCtx = typeof getColumnContext === "function" ? getColumnContext() || {} : {};
      const viewColumn = resolveTargetCodeViewColumn(
        vscodeApi.window.visibleTextEditors,
        targetFs,
        normalizeFsPath,
        colCtx.previewViewColumn,
        colCtx.lastCodeViewColumn,
        vscodeApi.ViewColumn
      );
      const editor = await vscodeApi.window.showTextDocument(doc, {
        viewColumn,
        preserveFocus: Boolean(preserveFocus),
      });
      const coords = toEditorRangeCoords(span);
      const safeStartLine = Math.min(coords.startLine, Math.max(0, doc.lineCount - 1));
      const startLineLen = doc.lineAt(safeStartLine).text.length;
      const safeStartChar = Math.min(coords.startChar, startLineLen);
      const startPos = new vscodeApi.Position(safeStartLine, safeStartChar);

      let endPos;
      if (coords.hasEnd) {
        const safeEndLine = Math.min(coords.endLine, Math.max(0, doc.lineCount - 1));
        const endLineLen = doc.lineAt(safeEndLine).text.length;
        endPos = new vscodeApi.Position(safeEndLine, Math.min(coords.endChar, endLineLen));
      } else {
        endPos = doc.lineAt(safeStartLine).range.end;
      }
      if (endPos.isBeforeOrEqual(startPos)) {
        endPos = doc.lineAt(safeStartLine).range.end;
      }
      const range = new vscodeApi.Range(startPos, endPos);

      if (echoGuard) {
        echoGuard.markFromCanvas(doc.fileName, safeStartLine + 1, safeStartChar + 1);
      }
      clear();
      editor.selection = new vscodeApi.Selection(startPos, startPos);
      editor.setDecorations(decoration, [range]);
      lastEditor = editor;
      editor.revealRange(range, vscodeApi.TextEditorRevealType.InCenterIfOutsideViewport);
    } catch (err) {
      if (output) output.appendLine(`[sourceSync] reveal failed for ${filePath}: ${err.message}`);
      if (!preserveFocus) {
        vscodeApi.window.showErrorMessage(`Failed to open ${filePath}: ${err.message}`);
      }
    }
  }

  function dispose() {
    clear();
    decoration.dispose();
  }

  return { revealAndHighlight, clear, dispose };
}

module.exports = {
  normalizeFsPath,
  toEditorFsPath,
  toCompilerPosition,
  toEditorRangeCoords,
  createSelectionDispatcher,
  createEchoGuard,
  createSourceHighlighter,
};
