import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { chromium } from './node_modules/playwright/index.mjs';

const pkgDir = path.resolve('target/wasm-pkg');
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
  await page.goto(`http://127.0.0.1:${port}/`, { waitUntil: 'load' });
  await page.waitForFunction(() => globalThis.__kruiReady === true, { timeout: 10000 });
  await page.waitForSelector('.sparkline-canvas', { timeout: 5000 });

  const layout = await page.evaluate(() => {
    const pick = (sel) => {
      const el = document.querySelector(sel);
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return { w: r.width, h: r.height, x: r.x, y: r.y, contain: getComputedStyle(el).contain };
    };
    return {
      page: pick('.page'),
      requestBtn: pick('.request-btn'),
      canvas: pick('.sparkline-canvas'),
      console: pick('.console'),
    };
  });
  const ok =
    errors.length === 0 &&
    layout.page?.w > 0 &&
    layout.requestBtn?.h > 0 &&
    layout.canvas?.h >= 70 &&
    layout.canvas?.contain === 'strict' &&
    layout.console?.w > 0;
  console.log(JSON.stringify({ status: ok ? 'PASS' : 'FAIL', layout, errors }, null, 2));
  if (!ok) process.exitCode = 1;
} finally {
  await browser.close();
  server.close();
}
