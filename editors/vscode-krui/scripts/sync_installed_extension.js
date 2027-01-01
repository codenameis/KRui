#!/usr/bin/env node
"use strict";

const fs = require("fs");
const os = require("os");
const path = require("path");

const EXTENSION_ROOT = path.resolve(__dirname, "..");
const EXTENSION_DIR_PREFIX = "krui.vscode-krui";
const SYNC_FILES = ["package.json", "language-configuration.json", "README.md"];
const SYNC_DIRS = ["src", "media", "syntaxes", "snippets"];

function discoverInstalledExtensionDirs(homeDir) {
  const roots = [
    path.join(homeDir, ".vscode", "extensions"),
    path.join(homeDir, ".vscode-insiders", "extensions"),
    path.join(homeDir, ".antigravity-ide", "extensions"),
    path.join(homeDir, ".cursor", "extensions"),
  ];
  const found = [];
  for (const root of roots) {
    if (!fs.existsSync(root)) continue;
    for (const entry of fs.readdirSync(root, { withFileTypes: true })) {
      if (entry.isDirectory() && entry.name.startsWith(EXTENSION_DIR_PREFIX)) {
        found.push(path.join(root, entry.name));
      }
    }
  }
  return found;
}

function syncExtensionDir(sourceRoot, targetDir) {
  for (const relFile of SYNC_FILES) {
    const src = path.join(sourceRoot, relFile);
    if (fs.existsSync(src)) {
      fs.copyFileSync(src, path.join(targetDir, relFile));
    }
  }
  for (const relDir of SYNC_DIRS) {
    const srcDir = path.join(sourceRoot, relDir);
    const dstDir = path.join(targetDir, relDir);
    if (!fs.existsSync(srcDir)) continue;
    fs.rmSync(dstDir, { recursive: true, force: true });
    fs.cpSync(srcDir, dstDir, { recursive: true, force: true });
  }
}

function main() {
  const targets = discoverInstalledExtensionDirs(os.homedir());
  if (targets.length === 0) {
    console.log("No installed krui.vscode-krui-* extension folders found.");
    return;
  }
  for (const dir of targets) {
    syncExtensionDir(EXTENSION_ROOT, dir);
    console.log(`Synced vscode-krui -> ${dir}`);
  }
}

if (require.main === module) {
  main();
}

module.exports = { discoverInstalledExtensionDirs, syncExtensionDir };
