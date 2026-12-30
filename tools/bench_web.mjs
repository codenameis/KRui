import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import { chromium } from './node_modules/playwright/index.mjs';

const pkgDir = path.resolve('target/wasm-pkg');
const rawWasmPath = path.resolve('target/wasm32-unknown-unknown/wasm-release/krui-showcase-wasm.wasm');
const chromePath = [
  'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
  'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe',
].find((p) => fs.existsSync(p));

if (!chromePath) {
  console.error('DEGRADED (tool missing): Chrome/Edge executable not found');
  process.exit(1);
}

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.wasm': 'application/wasm',
  '.css': 'text/css; charset=utf-8',
};

const html = `<!doctype html><html><head><meta charset="utf-8"></head><body>
<div id="krui-root"></div>
<script type="module">
let canvasCalls = 0;
let canvasExecWrapped = false;
globalThis.__kruiCanvasCalls = () => canvasCalls;
globalThis.__kruiResetCanvasCalls = () => { canvasCalls = 0; };
const OrigFunction = globalThis.Function;
globalThis.Function = function (...args) {
  const fn = new OrigFunction(...args);
  if (args.length >= 2 && String(args[0]).startsWith('ctx,mem,opPtr')) {
    canvasExecWrapped = true;
    return function (...callArgs) {
      canvasCalls++;
      return fn.apply(this, callArgs);
    };
  }
  return fn;
};
globalThis.Function.prototype = OrigFunction.prototype;
globalThis.__kruiIsWrapped = () => canvasExecWrapped;
import init from '/krui-showcase-wasm.js';
await init();
globalThis.__kruiReady = true;
</script></body></html>`;

const server = http.createServer((req, res) => {
  const urlPath = (req.url || '/').split('?')[0];
  if (urlPath === '/favicon.ico') {
    res.writeHead(204);
    res.end();
    return;
  }
  if (urlPath === '/' || urlPath === '/index.html') {
    res.writeHead(200, { 'Content-Type': MIME['.html'] });
    res.end(html);
    return;
  }
  const filePath = path.join(pkgDir, urlPath.replace(/^\/+/, ''));
  if (!filePath.startsWith(pkgDir) || !fs.existsSync(filePath)) {
    res.writeHead(404);
    res.end('Not found');
    return;
  }
  const ext = path.extname(filePath);
  res.writeHead(200, { 'Content-Type': MIME[ext] || 'application/octet-stream' });
  fs.createReadStream(filePath).pipe(res);
});

await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const port = server.address().port;
const browser = await chromium.launch({ executablePath: chromePath, headless: true });

try {
  const page = await browser.newPage({ viewport: { width: 1024, height: 768 } });
  const errors = [];
  page.on('pageerror', (e) => errors.push(`pageerror: ${e.message}`));
  page.on('console', (msg) => {
    if (msg.type() === 'error') errors.push(`console.error: ${msg.text()}`);
  });
  await page.goto(`http://127.0.0.1:${port}/`, { waitUntil: 'load' });
  await page.waitForFunction(() => globalThis.__kruiReady === true, { timeout: 10000 });
  await page.waitForSelector('.request-btn', { timeout: 5000 });
  await page.waitForSelector('.sparkline-btn', { timeout: 5000 });

  const countNonZero = () => page.evaluate(() => {
    const c = document.querySelector('.sparkline-canvas');
    if (!c) return 0;
    const ctx = c.getContext('2d');
    if (!ctx) return 0;
    const data = ctx.getImageData(0, 0, c.width, c.height).data;
    let count = 0;
    for (let i = 3; i < data.length; i += 4) if (data[i] > 0) count++;
    return count;
  });
  const initialNonZeroPixels = await countNonZero();

  await page.evaluate(() => {
    globalThis.__kruiResetCanvasCalls();
  });
  await page.click('.sparkline-btn');
  await page.waitForTimeout(150);
  const canvasCalls = await page.evaluate(() => globalThis.__kruiCanvasCalls());
  const wrapped = await page.evaluate(() => globalThis.__kruiIsWrapped());
  const nonZeroPixels = await countNonZero();

  await page.click('.request-btn');
  await page.waitForSelector('.chip', { timeout: 5000 });
  const chipCount = await page.locator('.chip').count();

  const rawBytes = fs.readFileSync(rawWasmPath).length;
  const gzipBytes = zlib.gzipSync(fs.readFileSync(rawWasmPath)).length;
  const pkgWasm = path.join(pkgDir, 'krui-showcase-wasm_bg.wasm');
  const bindgenRaw = fs.existsSync(pkgWasm) ? fs.readFileSync(pkgWasm).length : rawBytes;
  const bindgenGzip = fs.existsSync(pkgWasm) ? zlib.gzipSync(fs.readFileSync(pkgWasm)).length : gzipBytes;

  const ok = errors.length === 0 && rawBytes <= 1231127 && chipCount >= 1 && wrapped && canvasCalls === 1 && initialNonZeroPixels > 0 && nonZeroPixels > 0;
  console.log(JSON.stringify({
    status: ok ? 'PASS' : 'FAIL',
    rawBytes,
    gzipBytes,
    bindgenRaw,
    bindgenGzip,
    wrapped,
    canvasCallsAfterSparklineClick: canvasCalls,
    initialNonZeroPixels,
    nonZeroPixels,
    chipCount,
    errors,
  }, null, 2));
  if (!ok) {
    process.exitCode = 1;
  }
} finally {
  await browser.close();
  server.close();
}
