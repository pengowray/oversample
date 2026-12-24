// What the app gives the Line drawing box for a recording: every call, kept for replaying. record.cjs DIST OUT FILE...
const { chromium } = require('playwright');
const http = require('http'), fs = require('fs'), path = require('path'), os = require('os');
const D = process.argv[2], OUT = process.argv[3];
const MODEL = os.homedir() + '/.cache/oversample-research/birdnet-v3/zenodo/BirdNET+_V3.0_Global_12K_FP16_pruned.onnx';
const T = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };
(async () => {
  const s = http.createServer((q, r) => { let f = path.join(D, decodeURIComponent(new URL(q.url, 'http://x').pathname)); if (f.endsWith('/')) f += 'index.html'; fs.readFile(f, (e, b) => { r.writeHead(e ? 404 : 200, { 'content-type': T[path.extname(f)] ?? 'application/octet-stream' }); r.end(b); }); }).listen(0, '127.0.0.1');
  await new Promise(r => s.on('listening', r)); const url = `http://127.0.0.1:${s.address().port}/`;
  const b = await chromium.launch({ args: ['--autoplay-policy=no-user-gesture-required'] });
  for (const f of process.argv.slice(4)) {
    const n = path.basename(f).split('.')[0], c = await b.newContext({ viewport: { width: 1440, height: 900 } }), p = await c.newPage();
    p.on('pageerror', e => console.log('PAGE ERROR', String(e).slice(0, 200)));
    await p.route(u => !['localhost', '127.0.0.1'].includes(u.hostname), r => r.request().url().includes('.onnx') ? r.fulfill({ path: MODEL, headers: { 'access-control-allow-origin': '*' } }) : r.abort());
    await p.addInitScript(() => {
      localStorage.setItem('oversample_pip_drawing', 'true');
      const K = window.__kept = { start: null, sound: new Map(), readings: new Map(), layers: new Map() }; let real;
      Object.defineProperty(window, 'oversampleLineDrawing', { configurable: true, get: () => real, set(o) {
        const was = { ...o };
        o.start = (el, ...a) => { K.start = a.slice(1); K.sound.clear(); K.readings.clear(); K.layers.clear(); return was.start(el, ...a); };
        o.sound = (el, i, x) => { K.sound.set(i, Array.from(x, (v) => Math.round(v * 1e5) / 1e5)); return was.sound(el, i, x); };
        o.readings = (el, first, w) => { K.readings.set(first, Array.from(w)); K.order = (K.order || []); K.order.push([first, Array.from(w)]); return was.readings(el, first, w); };
        o.layers = (el, m, a, x) => { K.layers.set(m, [Array.from(a), Array.from(x)]); return was.layers(el, m, a, x); };
        real = o;
      } });
    });
    await p.goto(url); await p.locator('.app').first().waitFor({ timeout: 90000 });
    await p.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(f);
    await p.locator('.main-view .chart-stage > canvas').first().waitFor({ timeout: 90000 });
    const box = p.locator('.pip-box[data-pip="drawing"]'); await box.waitFor({ timeout: 60000 });
    const dl = box.getByRole('button', { name: /Download/ }); await dl.waitFor({ timeout: 25000 }).then(() => dl.click()).catch(() => {});
    await box.locator('.pip-text').filter({ hasText: /Sounds like|Below|No sound/ }).waitFor({ timeout: 180000 });
    const count = () => p.evaluate(() => { const K = window.__kept; return [K.start, K.sound.size, K.readings.size, K.layers.size, Math.max(...K.layers.keys())]; });
    for (let go = 0; go < 4; go++) { // Home, then play: a slow computer misses readings the first time.
      await p.keyboard.press('Home'); await p.waitForTimeout(500); await p.keyboard.press('Space'); await p.waitForTimeout(13500); await p.keyboard.press('Space'); await p.waitForTimeout(1500);
      const k = await count(); console.log(n, JSON.stringify(k)); if (k[3] >= 36) break;
    }
    const got = await p.evaluate(() => { const K = window.__kept; return JSON.stringify({ start: K.start, sound: [...K.sound], readings: K.order, layers: [...K.layers] }, (k, v) => Number.isNaN(v) ? null : v); });
    fs.writeFileSync(`${OUT}/${n}.json`, got); console.log(n, (got.length / 1e6).toFixed(1), 'MB'); await c.close();
  }
  await b.close(); s.close();
})().catch(e => { console.log('FAILED', String(e.stack || e).slice(0, 900)); process.exit(1); });
