"use strict";

const fs = require("fs");
const path = require("path");
const { normalizeFsPath } = require("./source_sync");

const MAX_PARENT_WALK = 6;

function offsetToLineChar(text, offset) {
  let line = 0;
  let lastNl = -1;
  for (let i = 0; i < offset && i < text.length; i++) {
    if (text.charCodeAt(i) === 10) {
      line += 1;
      lastNl = i;
    }
  }
  return { line, character: Math.max(0, offset - lastNl - 1) };
}

function kebabToSnake(kebab) {
  return String(kebab || "").replaceAll("-", "_");
}

function kebabToPascal(kebab) {
  return String(kebab || "")
    .split("-")
    .filter(Boolean)
    .map((part) => part[0].toUpperCase() + part.slice(1))
    .join("");
}

function stripControlPrefix(snake) {
  for (const prefix of ["ui_", "m3_", "tw_", "lg_"]) {
    if (snake.startsWith(prefix)) return snake.slice(prefix.length);
  }
  return snake;
}

function extractTagAtPosition(lineText, character) {
  if (typeof lineText !== "string") return null;
  const re = /<\/?\s*([A-Za-z][A-Za-z0-9_-]*)/g;
  let m;
  while ((m = re.exec(lineText)) !== null) {
    const nameEnd = m.index + m[0].length;
    const nameStart = nameEnd - m[1].length;
    if (character >= m.index && character <= nameEnd) {
      return { name: m[1], startChar: nameStart, endChar: nameEnd };
    }
  }
  return null;
}

function extractEventHandlerAtPosition(lineText, character) {
  if (typeof lineText !== "string") return null;
  const re = /@[a-z][a-z0-9_-]*(?:\.(?:stop|prevent))*\s*=\s*["']([A-Za-z_][A-Za-z0-9_]*)(?:\([^"']*\))?["']/gi;
  let m;
  while ((m = re.exec(lineText)) !== null) {
    const end = m.index + m[0].length;
    if (character >= m.index && character <= end) {
      return m[1];
    }
  }
  return null;
}

function parseRustUseImports(rsText) {
  const imports = new Map();
  let buf = "";
  let inUse = false;
  for (const line of String(rsText || "").split(/\r?\n/)) {
    const t = line.trim();
    if (t.startsWith("use ") || t.startsWith("pub use ")) {
      inUse = true;
      buf = "";
    }
    if (!inUse) continue;
    buf += " " + t;
    if (!buf.includes(";")) continue;
    inUse = false;
    const body = buf
      .trim()
      .replace(/^pub\s+/, "")
      .replace(/^use\s+/, "")
      .replace(/;$/, "")
      .trim();
    const open = body.indexOf("{");
    const close = body.lastIndexOf("}");
    if (open >= 0 && close > open) {
      const prefix = body.slice(0, open).trim().replace(/::$/, "");
      for (const raw of body.slice(open + 1, close).split(",")) {
        const clean = raw.trim();
        if (/^[A-Z]/.test(clean)) imports.set(clean, `${prefix}::${clean}`);
      }
    } else {
      const last = body.split("::").pop().trim();
      if (/^[A-Z]/.test(last)) imports.set(last, body);
    }
  }
  return imports;
}

function defaultReadFileText(filePath) {
  try {
    if (!fs.existsSync(filePath) || !fs.statSync(filePath).isFile()) return null;
    return fs.readFileSync(filePath, "utf8");
  } catch (_) {
    return null;
  }
}

function findEnclosingCrateRoot(dir, workspaceRoot, readFileFn) {
  let cur = dir;
  const normWs = workspaceRoot ? normalizeFsPath(workspaceRoot) : "";
  for (let i = 0; i < MAX_PARENT_WALK; i++) {
    if (typeof readFileFn(path.join(cur, "Cargo.toml")) === "string") return cur;
    if (normWs && normalizeFsPath(cur) === normWs) break;
    const parent = path.dirname(cur);
    if (parent === cur) break;
    cur = parent;
  }
  return null;
}

function resolveFromUsePath(importPath, docPath, workspaceRoot, readFileFn) {
  const segs = importPath.split("::").map((s) => s.trim()).filter(Boolean);
  if (segs.length < 2) return null;
  const modName = segs[segs.length - 2];
  const structName = segs[segs.length - 1];
  const group = segs[0] === "krui_widgets" && segs.length >= 3 ? segs[1]
    : segs[0] === "krui" && segs[1] === "widgets" && segs.length >= 4 ? segs[2]
    : null;
  if (group && workspaceRoot) {
    const stripped = stripControlPrefix(kebabToSnake(structName.replace(/([a-z0-9])([A-Z])/g, "$1-$2").toLowerCase()));
    for (const stem of [modName, stripped]) {
      const cand = path.join(workspaceRoot, "crates", "widgets", "src", group, `${stem}.htmlx`);
      if (typeof readFileFn(cand) === "string") return { file: cand, line: 0, character: 0 };
    }
  }
  if (segs[0] === "crate") {
    const crateRoot = findEnclosingCrateRoot(path.dirname(docPath), workspaceRoot, readFileFn);
    if (crateRoot) {
      const rel = path.join(crateRoot, "src", ...segs.slice(1, -1)) + ".htmlx";
      if (typeof readFileFn(rel) === "string") return { file: rel, line: 0, character: 0 };
    }
  }
  return null;
}

function resolveCustomTagDefinition(docPath, tagName, workspaceRoot, readFileFn = defaultReadFileText) {
  if (!tagName || !/^[a-z][a-z0-9]*-[a-z0-9-]+$/.test(tagName)) return null;
  const snake = kebabToSnake(tagName);
  const pascal = kebabToPascal(tagName);
  const siblingRs = docPath.replace(/\.htmlx$/i, ".rs");
  const rsText = readFileFn(siblingRs);
  if (typeof rsText === "string") {
    const imports = parseRustUseImports(rsText);
    const imp = imports.get(pascal);
    if (imp) {
      const hit = resolveFromUsePath(imp, docPath, workspaceRoot, readFileFn);
      if (hit) return hit;
    }
  }

  let dir = path.dirname(docPath);
  const normRoot = workspaceRoot ? normalizeFsPath(workspaceRoot) : "";
  for (let i = 0; i < MAX_PARENT_WALK; i++) {
    const candidates = [
      path.join(dir, `${snake}.htmlx`),
      path.join(dir, "components", `${snake}.htmlx`),
      path.join(dir, "pages", `${snake}.htmlx`),
      path.join(dir, "widgets", `${snake}.htmlx`),
    ];
    for (const cand of candidates) {
      if (normalizeFsPath(cand) === normalizeFsPath(docPath)) continue;
      if (typeof readFileFn(cand) === "string") return { file: cand, line: 0, character: 0 };
    }
    if (normRoot && normalizeFsPath(dir) === normRoot) break;
    const parent = path.dirname(dir);
    if (parent === dir) break;
    dir = parent;
  }

  if (workspaceRoot) {
    const stripped = stripControlPrefix(snake);
    for (const group of ["standard", "material3", "tailwind", "liquid_glass"]) {
      for (const stem of [stripped, snake]) {
        const cand = path.join(workspaceRoot, "crates", "widgets", "src", group, `${stem}.htmlx`);
        if (typeof readFileFn(cand) === "string") return { file: cand, line: 0, character: 0 };
      }
    }
  }
  return null;
}

function resolveEventHandlerDefinition(docPath, handlerName, readFileFn = defaultReadFileText) {
  if (!handlerName || !docPath.endsWith(".htmlx")) return null;
  const siblingRs = docPath.replace(/\.htmlx$/i, ".rs");
  const rsText = readFileFn(siblingRs);
  if (typeof rsText !== "string") return null;
  const re = new RegExp(`\\bfn\\s+${handlerName}\\b`);
  const match = re.exec(rsText);
  if (!match) return null;
  const pos = offsetToLineChar(rsText, match.index);
  return { file: siblingRs, line: pos.line, character: pos.character };
}

function createHtmlxDefinitionProvider(vscodeApi, findWorkspaceRootFn) {
  const readWithOpenDocs = (filePath) => {
    const targetNorm = normalizeFsPath(filePath);
    const docs = vscodeApi.workspace && Array.isArray(vscodeApi.workspace.textDocuments)
      ? vscodeApi.workspace.textDocuments
      : [];
    const openDoc = docs.find((d) => d.uri.scheme === "file" && normalizeFsPath(d.fileName) === targetNorm);
    return openDoc ? openDoc.getText() : defaultReadFileText(filePath);
  };
  return {
    provideDefinition(document, position) {
      if (!document || document.uri.scheme !== "file") return null;
      const lineText = document.lineAt(position.line).text;
      const handler = extractEventHandlerAtPosition(lineText, position.character);
      if (handler) {
        const hit = resolveEventHandlerDefinition(document.fileName, handler, readWithOpenDocs);
        if (hit) {
          return new vscodeApi.Location(vscodeApi.Uri.file(hit.file), new vscodeApi.Position(hit.line, hit.character));
        }
      }
      const tag = extractTagAtPosition(lineText, position.character);
      if (!tag) return null;
      const workspaceRoot = findWorkspaceRootFn(document.fileName);
      const def = resolveCustomTagDefinition(document.fileName, tag.name, workspaceRoot, readWithOpenDocs);
      if (!def) return null;
      return new vscodeApi.Location(vscodeApi.Uri.file(def.file), new vscodeApi.Position(def.line, def.character));
    },
  };
}

module.exports = {
  extractTagAtPosition,
  extractEventHandlerAtPosition,
  resolveCustomTagDefinition,
  resolveEventHandlerDefinition,
  createHtmlxDefinitionProvider,
};
