// Draws the Line drawing box (js/line-*.js) from what the app gave it for a
// recording (record.cjs keeps every call), without the app:
//   node render.cjs still OUT.png JOB.json    |   node render.cjs video OUT.mp4 JOB.json
// JOB: { cells: [{ clip, style, w, h, name, t, off }], cols, names, says, scale, t, t0, t1, gain }.
// `says` is [[from, text], ...]: a line over the picture that says what is heard.
// JS is another folder of scripts, such as an older version's, and DATA has rec/ and wav/.
const { chromium } = require('playwright');
const fs = require('fs'), os = require('os'), { spawnSync } = require('child_process');
const JS = process.env.JS || __dirname + '/../../../js', DATA = process.env.DATA || os.homedir() + '/.cache/oversample-research/line-particles';
async function open(b, cells) {
  const p = await b.newPage({ viewport: { width: 1600, height: 1000 } }); p.on('pageerror', e => console.log('ERR', String(e.stack).slice(0, 600)));
  await p.setContent(`<body style="margin:0;background:#101010;font-family:sans-serif">${cells.map((c, i) => `<div id="c${i}" style="width:${c.w}px;height:${c.h}px;background:#101010"></div>`).join('')}</body>`);
  // In the order of index.html. An older version has fewer files.
  for (const [, f] of fs.readFileSync(__dirname + '/../../../index.html', 'utf8').matchAll(/src="js\/(line-[a-z]+\.js)"/g)) if (fs.existsSync(`${JS}/${f}`)) await p.addScriptTag({ path: `${JS}/${f}` });
  for (const [i, c] of cells.entries()) {
    const d = fs.readFileSync(`${DATA}/rec/${c.clip}.json`, 'utf8');
    await p.evaluate(([i, d]) => {
      const k = JSON.parse(d), el = document.getElementById('c' + i), L = window.oversampleLineDrawing, f = (a) => Float32Array.from(a, (x) => x === null ? NaN : x);
      L.start(el, 'k' + i, ...k.start); for (const [n, x] of k.sound) L.sound(el, n, f(x)); for (const [n, w] of k.readings) L.readings(el, n, f(w)); for (const [m, [a, x]] of k.layers) L.layers(el, m, f(a), f(x));
    }, [i, d]);
  }
  return p;
}
const shot = (p, cells, t, scale) => p.evaluate(([cells, t, scale]) => cells.map((c, i) => {
  const L = window.oversampleLineDrawing, el = document.getElementById('c' + i);
  const s = performance.now(), cv = L.picture(el, c.t ?? t, c.style, scale, c.off), o = document.createElement('canvas'); o.width = cv.width; o.height = cv.height; const g = o.getContext('2d'); g.fillStyle = '#101010'; g.fillRect(0, 0, o.width, o.height); g.drawImage(cv, 0, 0); g.getImageData(0, 0, 1, 1);
  return [o.toDataURL('image/png'), performance.now() - s];
}), [cells, t, scale]);
(async () => {
  const [mode, out, spec] = process.argv.slice(2), job = JSON.parse(fs.readFileSync(spec, 'utf8')), b = await chromium.launch();
  const cells = job.cells, cols = job.cols, p = await open(b, cells), sheet = await b.newPage(), { w, h } = cells[0], pad = 8, top = job.names ? 26 : 0, k = job.scale || 1, head = job.says ? 30 : 0;
  await sheet.setContent('<body style="margin:0"><canvas id="s"></canvas></body>');
  const W = Math.ceil(cols * (w + pad) + pad), rows = Math.ceil(cells.length / cols), H = Math.ceil(rows * (h + pad + top) + pad + head), even = (x) => x + (x & 1);
  const put = async (t) => { const im = await shot(p, cells, t, k); const said = (job.says || []).filter((x) => x[0] <= t).pop()?.[1] || ''; await sheet.evaluate(async ([im, cells, cols, w, h, pad, top, W, H, k, head, said]) => {
    const c = document.getElementById('s'); if (c.width !== W * k) { c.width = W * k; c.height = H * k; } const g = c.getContext('2d'); g.setTransform(k, 0, 0, k, 0, 0); g.fillStyle = '#2a2d36'; g.fillRect(0, 0, W, H);
    if (said) { g.fillStyle = '#ffd98a'; g.font = '600 17px sans-serif'; g.textAlign = 'center'; g.fillText(said, W / 2, 24); g.textAlign = 'left'; }
    for (const [i, [u]] of im.entries()) { const e = new Image(); e.src = u; await e.decode(); const x = pad + (i % cols) * (w + pad), y = pad + head + Math.floor(i / cols) * (h + pad + top); if (top) { g.fillStyle = '#e8e9ee'; g.font = '600 14px sans-serif'; g.fillText(cells[i].name || '', x + 2, y + 17); } g.drawImage(e, x, y + top, w, h); }
  }, [im, cells, cols, w, h, pad, top, even(W), even(H), k, head, said]); return im.map((x) => x[1]); };
  if (mode === 'still') { console.log((await put(job.t)).map((x) => x.toFixed(0)).join(' '), 'ms'); await sheet.locator('#s').screenshot({ path: out }).catch(() => {}); fs.writeFileSync(out, Buffer.from((await sheet.evaluate(() => document.getElementById('s').toDataURL('image/png'))).split(',')[1], 'base64')); }
  else {
    const dir = out + '.frames'; fs.rmSync(dir, { recursive: true, force: true }); fs.mkdirSync(dir); const fps = 30; let n = 0;
    
    for (let i = 0; i < (job.t1 - job.t0) * fps; i++, n++) { await put(job.t0 + i / fps); fs.writeFileSync(`${dir}/${String(n).padStart(5, '0')}.jpg`, Buffer.from((await sheet.evaluate(() => document.getElementById('s').toDataURL('image/jpeg', 0.93))).split(',')[1], 'base64')); }
    const r = spawnSync('ffmpeg', ['-v', 'error', '-y', '-framerate', String(fps), '-i', dir + '/%05d.jpg', '-ss', String(job.t0), '-t', String(job.t1 - job.t0), '-i', `${DATA}/wav/${cells[0].clip}.wav`, '-c:v', 'libx264', '-crf', '20', '-pix_fmt', 'yuv420p', '-af', job.gain ? `volume=${job.gain}dB` : 'anull', '-c:a', 'aac', '-b:a', '160k', '-shortest', out]); console.log(r.stderr.toString() || out); fs.rmSync(dir, { recursive: true });
  }
  await b.close();
})();
