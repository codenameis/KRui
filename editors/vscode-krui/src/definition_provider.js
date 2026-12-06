"use strict";

const fs = require("fs");
const path = require("path");
const { normalizeFsPath } = require("./source_sync");

const MAX_PARENT_WALK = 6;
const MAX_KIT_DEPTH = 4;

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

function extractTagAtPosition(lineText, character) {
  if (typeof lineText !== "string") return null;
  const re = /<\/?\s*([A-Za-z_][A-Za-z0-9_-]*)/g;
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

function extractLinkHrefAtPosition(lineText, character) {
  if (typeof lineText !== "string") return null;
  const tagRe = /<link\b[^>]*>/gi;
  let tm;
  while ((tm = tagRe.exec(lineText)) !== null) {
    if (character < tm.index || character > tm.index + tm[0].length) continue;
    const hrefMatch = /\bhref\s*=\s*["']([^"']+)["']/i.exec(tm[0]);
    if (!hrefMatch) continue;
    const valOffsetInMatch = hrefMatch[0].indexOf(hrefMatch[1]);
    const startChar = tm.index + hrefMatch.index + valOffsetInMatch;
    return { href: hrefMatch[1], startChar, endChar: startChar + hrefMatch[1].length };
  }
  return null;
}

function extractKitHrefs(text) {
  const out = [];
  const tagRe = /<link\b[^>]*>/gi;
  let tm;
  while ((tm = tagRe.exec(text)) !== null) {
    if (!/\brel\s*=\s*["']krui-kit["']/i.test(tm[0])) continue;
    const hrefMatch = /\bhref\s*=\s*["']([^"']+)["']/i.exec(tm[0]);
    if (hrefMatch) out.push(hrefMatch[1]);
  }
  return out;
}

function findInlineComponentDef(filePath, text, componentName) {
  const re = /<component\b[^>]*\bname\s*=\s*["']([^"']+)["'][^>]*>/g;
  let m;
  while ((m = re.exec(text)) !== null) {
    if (m[1] === componentName) {
      const pos = offsetToLineChar(text, m.index);
      return { file: filePath, line: pos.line, character: pos.character };
    }
  }
  return null;
}

function resolveHrefTarget(fromFile, href, workspaceRoot) {
  if (!href || typeof href !== "string") return null;
  const trimmed = href.trim();
  if (trimmed.startsWith("pkg://krui-ui/")) {
    const rest = trimmed.slice("pkg://krui-ui/".length);
    return workspaceRoot ? path.join(workspaceRoot, "crates", "ui", rest) : null;
  }
  if (/^[a-z]+:\/\//i.test(trimmed)) return null;
  return path.resolve(path.dirname(fromFile), trimmed);
}

function findExternalComponentFile(docPath, componentName, workspaceRoot, readFileFn) {
  let dir = path.dirname(docPath);
  const normRoot = workspaceRoot ? normalizeFsPath(workspaceRoot) : "";
  for (let i = 0; i < MAX_PARENT_WALK; i++) {
    const candidates = [
      path.join(dir, `${componentName}.krui`),
      path.join(dir, "components", `${componentName}.krui`),
      path.join(dir, "icons", `${componentName}.krui`),
      path.join(dir, "pages", `${componentName}.krui`),
    ];
    for (const candidate of candidates) {
      if (normalizeFsPath(candidate) === normalizeFsPath(docPath)) continue;
      const text = readFileFn(candidate);
      if (typeof text === "string") {
        return findInlineComponentDef(candidate, text, componentName) || {
          file: candidate,
          line: 0,
          character: 0,
        };
      }
    }
    if (normRoot && normalizeFsPath(dir) === normRoot) break;
    const parent = path.dirname(dir);
    if (parent === dir) break;
    dir = parent;
  }
  return null;
}

function searchKitsForComponent(docPath, docText, componentName, workspaceRoot, readFileFn) {
  const queue = [];
  const visited = new Set([normalizeFsPath(docPath)]);
  for (const href of extractKitHrefs(docText)) {
    const resolved = resolveHrefTarget(docPath, href, workspaceRoot);
    if (resolved) queue.push({ file: resolved, depth: 0 });
  }
  if (workspaceRoot) {
    queue.push({ file: path.join(workspaceRoot, "crates", "ui", "kit.krui"), depth: 0 });
  }
  while (queue.length > 0) {
    const { file, depth } = queue.shift();
    const key = normalizeFsPath(file);
    if (visited.has(key)) continue;
    visited.add(key);
    const text = readFileFn(file);
    if (typeof text !== "string") continue;
    const def = findInlineComponentDef(file, text, componentName);
    if (def) return def;
    if (depth + 1 >= MAX_KIT_DEPTH) continue;
    for (const subHref of extractKitHrefs(text)) {
      const subFile = resolveHrefTarget(file, subHref, workspaceRoot);
      if (subFile) queue.push({ file: subFile, depth: depth + 1 });
    }
  }
  return null;
}

function defaultReadFileText(filePath) {
  try {
    if (!fs.existsSync(filePath) || !fs.statSync(filePath).isFile()) return null;
    return fs.readFileSync(filePath, "utf8");
  } catch (_) {
    return null;
  }
}

function resolveComponentDefinition(docPath, docText, tagName, workspaceRoot, readFileFn = defaultReadFileText) {
  if (!tagName || !/^[A-Z]/.test(tagName)) return null;
  const inlineDef = findInlineComponentDef(docPath, docText, tagName);
  if (inlineDef) return inlineDef;
  const external = findExternalComponentFile(docPath, tagName, workspaceRoot, readFileFn);
  if (external) return external;
  return searchKitsForComponent(docPath, docText, tagName, workspaceRoot, readFileFn);
}

function resolveLinkHref(docPath, href, workspaceRoot, readFileFn = defaultReadFileText) {
  const target = resolveHrefTarget(docPath, href, workspaceRoot);
  if (!target) return null;
  return typeof readFileFn(target) === "string" ? { file: target, line: 0, character: 0 } : null;
}

function createKruiDefinitionProvider(vscodeApi, findWorkspaceRootFn) {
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
      const workspaceRoot = findWorkspaceRootFn(document.fileName);
      const linkRef = extractLinkHrefAtPosition(lineText, position.character);
      if (linkRef) {
        const hit = resolveLinkHref(document.fileName, linkRef.href, workspaceRoot, readWithOpenDocs);
        if (hit) {
          return new vscodeApi.Location(vscodeApi.Uri.file(hit.file), new vscodeApi.Position(hit.line, hit.character));
        }
      }
      const tag = extractTagAtPosition(lineText, position.character);
      if (!tag) return null;
      const def = resolveComponentDefinition(
        document.fileName,
        document.getText(),
        tag.name,
        workspaceRoot,
        readWithOpenDocs
      );
      if (!def) return null;
      return new vscodeApi.Location(vscodeApi.Uri.file(def.file), new vscodeApi.Position(def.line, def.character));
    },
  };
}

module.exports = {
  extractTagAtPosition,
  extractLinkHrefAtPosition,
  extractKitHrefs,
  resolveHrefTarget,
  resolveComponentDefinition,
  resolveLinkHref,
  createKruiDefinitionProvider,
};
