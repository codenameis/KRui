#!/usr/bin/env node
"use strict";

const fs = require("fs");
const os = require("os");
const path = require("path");

const EXTENSION_ROOT = path.resolve(__dirname, "..");
const EXTENSION_DIR_RE = /^krui\.vscode-krui-(\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?)$/;
const SYNC_FILES = ["package.json", "language-configuration.json", "README.md"];
const SYNC_DIRS = ["src", "media", "syntaxes", "snippets"];

function discoverInstalledExtensionDirs(homeDir, env = process.env) {
  const roots = [
    path.join(homeDir, ".vscode", "extensions"),
    path.join(homeDir, ".vscode-insiders", "extensions"),
    path.join(homeDir, ".antigravity-ide", "extensions"),
    path.join(homeDir, ".cursor", "extensions"),
  ];
  if (env && env.VSCODE_EXTENSIONS) {
    roots.unshift(env.VSCODE_EXTENSIONS);
  }
  const seen = new Set();
  const found = [];
  for (const root of roots) {
    if (!fs.existsSync(root)) continue;
    for (const entry of fs.readdirSync(root, { withFileTypes: true })) {
      if (!EXTENSION_DIR_RE.test(entry.name)) continue;
      const fullPath = path.join(root, entry.name);
      try {
        if (!fs.statSync(fullPath).isDirectory()) continue;
        const real = fs.realpathSync(fullPath);
        if (seen.has(real)) continue;
        seen.add(real);
        found.push(fullPath);
      } catch (_) {}
    }
  }
  return found;
}

function copyFileAtomic(src, dst) {
  const tmp = `${dst}.tmp-${process.pid}`;
  try {
    fs.copyFileSync(src, tmp);
    fs.renameSync(tmp, dst);
  } catch (err) {
    fs.rmSync(tmp, { force: true });
    throw err;
  }
}

function swapDirAtomic(srcDir, dstDir) {
  const tmpDir = `${dstDir}.tmp-${process.pid}`;
  const bakDir = `${dstDir}.bak-${process.pid}`;
  fs.rmSync(tmpDir, { recursive: true, force: true });
  fs.rmSync(bakDir, { recursive: true, force: true });
  try {
    fs.cpSync(srcDir, tmpDir, { recursive: true, force: true });
  } catch (err) {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    throw err;
  }
  const hadExisting = fs.existsSync(dstDir);
  if (hadExisting) {
    fs.renameSync(dstDir, bakDir);
  }
  try {
    fs.renameSync(tmpDir, dstDir);
  } catch (err) {
    fs.rmSync(tmpDir, { recursive: true, force: true });
    if (hadExisting && fs.existsSync(bakDir) && !fs.existsSync(dstDir)) {
      fs.renameSync(bakDir, dstDir);
    }
    throw err;
  }
  if (hadExisting) {
    try {
      fs.rmSync(bakDir, { recursive: true, force: true });
    } catch (err) {
      console.warn(`Warning: swapped ${dstDir} but could not remove backup ${bakDir}: ${err.message}`);
    }
  }
}

function readPackageVersion(rootDir) {
  try {
    const pkg = JSON.parse(fs.readFileSync(path.join(rootDir, "package.json"), "utf8"));
    return typeof pkg.version === "string" ? pkg.version : null;
  } catch (_) {
    return null;
  }
}

function syncExtensionDir(sourceRoot, targetDir) {
  if (fs.existsSync(targetDir) && fs.realpathSync(sourceRoot) === fs.realpathSync(targetDir)) {
    return { skippedSelf: true, versionMismatch: null };
  }
  fs.mkdirSync(targetDir, { recursive: true });
  for (const relFile of SYNC_FILES) {
    const src = path.join(sourceRoot, relFile);
    const dst = path.join(targetDir, relFile);
    if (fs.existsSync(src)) {
      copyFileAtomic(src, dst);
    } else if (fs.existsSync(dst)) {
      fs.rmSync(dst, { force: true });
    }
  }
  for (const relDir of SYNC_DIRS) {
    const srcDir = path.join(sourceRoot, relDir);
    const dstDir = path.join(targetDir, relDir);
    if (fs.existsSync(srcDir)) {
      swapDirAtomic(srcDir, dstDir);
    } else if (fs.existsSync(dstDir)) {
      fs.rmSync(dstDir, { recursive: true, force: true });
    }
  }
  const srcVer = readPackageVersion(sourceRoot);
  const match = path.basename(targetDir).match(EXTENSION_DIR_RE);
  const dirVer = match ? match[1] : null;
  const versionMismatch =
    srcVer && dirVer && srcVer !== dirVer ? { sourceVersion: srcVer, installedVersion: dirVer } : null;
  return { skippedSelf: false, versionMismatch };
}

function main() {
  const allowEmpty = process.argv.includes("--allow-empty");
  const targets = discoverInstalledExtensionDirs(os.homedir());
  if (targets.length === 0) {
    console.error("No installed krui.vscode-krui-<version> extension folders found.");
    if (!allowEmpty) process.exitCode = 1;
    return;
  }
  for (const dir of targets) {
    const res = syncExtensionDir(EXTENSION_ROOT, dir);
    if (res.skippedSelf) {
      console.log(`Skipped self-linked extension -> ${dir}`);
      continue;
    }
    console.log(`Synced vscode-krui -> ${dir}`);
    if (res.versionMismatch) {
      console.warn(
        `Warning: package.json is ${res.versionMismatch.sourceVersion} but folder is ${res.versionMismatch.installedVersion}; repackage/reinstall VSIX to update IDE registry metadata.`
      );
    }
  }
  console.log("Run 'Developer: Reload Window' in VS Code to load updated extension files.");
}

if (require.main === module) {
  main();
}

module.exports = { discoverInstalledExtensionDirs, syncExtensionDir };
