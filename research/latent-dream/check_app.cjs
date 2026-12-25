// Tests the app's "BirdNET dream" files (synths/dream, made by build_app.py) in a
// browser: the smaller noise, the worker, and the slider page in a dialog of a small
// host page. Needs the repository's Playwright. The first part also needs the data
// files of page/, which are not in git.
//
//   node check_app.cjs [folder for screenshots] [one part, such as worker]
const { chromium } = require('../../node_modules/playwright');
const fs = require('fs'), http = require('http'), path = require('path');
const ROOT = path.join(__dirname, '../..'), DREAM = path.join(ROOT, 'synths/dream'), PAGE = path.join(__dirname, 'page'), shots = process.argv[2];
const LABELS = path.join(ROOT, 'research/birdnet-v3-bench/birdnet-v3-labels.tsv');
const TYPES = { '.html': 'text/html', '.js': 'text/javascript' };
let failed = 0;
const ok = (name, good, note = '') => { if (!good) failed++; console.log(good ? 'ok  ' : 'FAIL', name, note); };

// The files as they are in the app, at / and at /oversample/. gone: a file that is
// missing. asked: the addresses that were asked for.
let gone = null, asked = [];
const HOST = `<!DOCTYPE html><html><meta name="viewport" content="width=device-width, initial-scale=1"><body style="margin:0;background:#555"><iframe style="position:fixed;inset:0;width:100%;height:100%;border:0"></iframe><script>
const log=[],frame=document.querySelector('iframe');
addEventListener('message',e=>{if(e.source!==frame.contentWindow)return;const {wav,...m}=e.data;if(wav)m.wav=Array.from(new Uint8Array(wav));log.push({...m,origin:e.origin})});
frame.src='synths/dream/index.html?embed=1&v=1'+(location.search?'&'+location.search.slice(1):'');
</script></body></html>`;
const server = http.createServer((q, a) => {
  const url = new URL(q.url, 'http://x'), p = url.pathname.replace(/^\/oversample\//, '/').slice(1);
  asked.push(q.url);
  const f = p === 'host.html' ? null : p === 'birdnet-v3-labels.tsv' ? LABELS : p.startsWith('synths/dream/') ? path.join(DREAM, path.basename(p)) : p.startsWith('page/') ? path.join(PAGE, path.basename(p)) : '-';
  const d = p === gone ? null : f === null ? HOST : fs.existsSync(f) ? fs.readFileSync(f) : null;
  a.writeHead(d ? 200 : 404, { 'content-type': TYPES[path.extname(p)] || 'application/octet-stream', 'cache-control': url.searchParams.has('v') ? 'max-age=3600' : 'no-cache' });
  a.end(d);
});
const base = () => `http://127.0.0.1:${server.address().port}`;

// { rate, seconds, peak, bits, comment, samples, guano, settings } of a WAV file.
function wavOf(bytes) {
  const b = Buffer.from(bytes), n = b.readUInt32LE(40), at = 44 + n, x = Array.from({ length: n / 2 }, (_, i) => b.readInt16LE(44 + i * 2));
  const g = at + 8 + b.readUInt32LE(at + 4), text = b.toString('latin1', g, g + 4) === 'guan' ? b.toString('utf8', g + 8, g + 8 + b.readUInt32LE(g + 4)) : '';
  const guano = Object.fromEntries(text.split('\n').map(l => [l.slice(0, l.indexOf(':')), l.slice(l.indexOf(':') + 1)])), settings = JSON.parse(guano['Oversample|Synth|Settings'] || 'null');
  return { guano, settings, good: b.toString('latin1', 0, 4) === 'RIFF' && b.readUInt32LE(4) === b.length - 8 && b.readUInt16LE(20) === 1 && b.readUInt16LE(22) === 1, rate: b.readUInt32LE(24), bits: b.readUInt16LE(34), samples: x, seconds: n / 2 / b.readUInt32LE(24), peak: 20 * Math.log10(x.reduce((m, v) => Math.max(m, Math.abs(v)), 0) / 32768), comment: b.toString('utf8', at + 20, at + 19 + b.readUInt32LE(at + 16)) };
}
const NOTE = 'Synthetic sound (not a recording).', IMITATES = 'Oversample|Synth|Imitates';
// Everywhere but in Imitates and Settings, a file must say that it is synthetic, and must
// not have the scientific name.
const marked = (w, name, latin) => w.guano.Note === NOTE && w.comment === 'Synthetic sound (not a recording), made by BirdNET dream.' && w.guano['Oversample|Synth|Name'] === 'BirdNET dream' && w.settings.synth === 'birdnet-dream' && w.settings.settings.length === 80 && / \(synthetic\)\.wav$/.test(name) && !Object.keys(w.guano).some(k => /^species/i.test(k)) && (!latin || ![name, w.comment, w.guano.Note].some(t => t.includes(latin)));

// The app's data against the data files of the public page.
async function data() {
  const { Synth } = require('./page/synth.js'), get = (f, name) => new Function(fs.readFileSync(f, 'utf8') + `;return ${name}`)();
  const full = Synth.unpack(get(path.join(PAGE, 'noise.js'), 'NOISE')), small = Synth.unpack(get(path.join(DREAM, 'noise.js'), 'NOISE'));
  const off = Object.keys(full).map(k => { let e = 0, s = 0; full[k].forEach((v, i) => { e += (v - small[k][i]) ** 2; s += v * v; }); return `${k} ${(10 * Math.log10(e / s)).toFixed(1)} dB`; });
  ok('the smaller noise is like the full one', off.every(t => parseFloat(t.split(' ')[1]) < -30) && Object.values(small).every(v => v.length === 96000), 'difference: ' + off.join(', '));
  const S = get(path.join(PAGE, 'species-data.js'), 'SPECIES'), b = fs.readFileSync(path.join(DREAM, 'songs.bin')), n = b.readUInt32LE(4), z = Buffer.from(S.z, 'base64'), v3 = Buffer.from(S.v3, 'base64');
  ok('songs.bin has the songs and scores of the page', n === S.known && b.subarray(12, 12 + n * 80).equals(z.subarray(0, n * 80)) && b.subarray(12 + n * 80).equals(v3.subarray(0, n)), `${n} songs`);
  // names.bin, read as the app reads it.
  const f = fs.readFileSync(path.join(DREAM, 'names.bin')), m = f.readUInt32LE(4), hashes = Array.from({ length: m }, (_, i) => f.readUInt32LE(8 + i * 4));
  const find = name => { let h = 0x811c9dc5; for (const v of Buffer.from(name.toLowerCase())) h = Math.imul(h ^ v, 0x01000193) >>> 0; const i = hashes.indexOf(h); return i < 0 ? null : [f.readUInt16LE(8 + m * 4 + i * 2), f[8 + m * 6 + i]]; };
  const labels = fs.readFileSync(LABELS, 'utf8').trimEnd().split('\n').map(l => l.split('\t')), row = name => labels.findIndex(l => l[1] === name);
  ok('names.bin is sorted and has the length it says', f.toString('latin1', 0, 4) === 'DRN1' && f.length === 8 + m * 7 && hashes.every((h, i) => !i || h > hashes[i - 1]), `${m} names`);
  const wrong = labels.filter((l, i) => i % 7 === 0 && l[3] !== undefined && / /.test(l[1]) && !['Power tool', 'Motor vehicle', 'Vehicle horn'].includes(l[1]) && (find(l[1])?.[0] !== i || find(l[1])[1] !== v3[i]));
  ok('names.bin finds the species of the labels', !wrong.length, wrong.slice(0, 5).map(l => l[1]).join());
  const old = [['Accipiter cooperii', 'Astur cooperii'], ['Sylvia communis', 'Curruca communis'], ['Troglodytes troglodytes', 'Nannus troglodytes'], ...fs.readFileSync(path.join(__dirname, 'same-species.tsv'), 'utf8').trim().split('\n').map(l => l.split('\t')).filter(l => /^[A-Z][a-z]+ [a-z]+$/.test(l[0]) && l[1].split(' ').length === 2)];
  const lost = old.filter(([a, b]) => find(a)?.[0] !== row(b));
  ok('names.bin finds species under an older name', !lost.length, `${old.length} names${lost.length ? '; not ' + lost.join('; ') : ''}`);
  ok('names.bin has no kinds of sound and no other species', !find('Power tool') && !find('Pipistrellus pipistrellus'));
}

// 20 songs of the worker: 10 strong and 10 weak ones, spread over the list.
async function worker(browser) {
  const p = await (await browser.newContext()).newPage(), b = fs.readFileSync(path.join(DREAM, 'songs.bin')), n = b.readUInt32LE(4), v3 = b.subarray(12 + n * 80);
  await p.goto(`${base()}/host.html`);
  const pick = good => { const r = [...v3.keys()].filter(i => good(v3[i])); return Array.from({ length: 10 }, (_, i) => r[Math.floor((i + 0.5) * r.length / 10)]); };
  const run = row => p.evaluate(row => new Promise((done, bad) => {
    const t = performance.now(), w = new Worker('synths/dream/worker.js?v=1');
    w.onerror = e => bad(Error(e.message));
    w.onmessage = e => { w.terminate(); done({ ms: performance.now() - t, error: e.data.error, name: e.data.fileName, wav: e.data.wav && Array.from(new Uint8Array(e.data.wav)) }); };
    w.postMessage({ row });
  }), row);
  const rows = [...pick(v => v >= 50), ...pick(v => v < 50)], files = new Map(), names = new Map(), ms = [];
  for (const i of rows) { const r = await run(i); ms.push(r.ms); files.set(i, r.wav); names.set(i, r.name); }
  const all = [...files.values()].map(wavOf), long = all.map(w => w.seconds);
  ok('20 songs are 32 kHz, 16 bit, mono, 3 to 6 s', all.every(w => w.good && w.rate === 32000 && w.bits === 16 && w.seconds >= 3 && w.seconds <= 6), `${Math.min(...long).toFixed(2)} to ${Math.max(...long).toFixed(2)} s`);
  ok('their peak is -1 dB', all.every(w => Math.abs(w.peak + 1.01) < 0.02), `${Math.min(...all.map(w => w.peak)).toFixed(2)} to ${Math.max(...all.map(w => w.peak)).toFixed(2)} dB`);
  ok('the echo dies away before the file ends', all.every(w => w.seconds === 3 || w.seconds === 6 || w.samples.slice(-320).every(v => Math.abs(v) < 330)), `${long.filter(v => v > 3).length} are longer than 3 s`);
  const labels = fs.readFileSync(LABELS, 'utf8').trimEnd().split('\n').map(l => l.split('\t'));
  ok('they say what they are', all.every((w, k) => { const i = rows[k], [, latin, name] = labels[i]; return marked(w, names.get(i), latin) && w.guano[IMITATES] === (latin === name ? name : `${name} (${latin})`) && w.settings.song === i && w.settings.birdnet_v3_percent === v3[i] && w.settings.oversample_version === '1' && /^[0-9a-f]{8}$/.test(w.settings.synth_build); }), `${names.get(rows[0])}; ${all[0].guano[IMITATES]}`);
  const again = await p.evaluate(async z => {
    for (const f of ['synth', 'noise']) await new Promise(r => { const s = document.createElement('script'); s.src = `synths/dream/${f}.js`; s.onload = r; document.head.append(s); });
    const x = (0, eval)('Synth(Synth.unpack(NOISE))').play(z, new Float32Array(Synth.WIN)), peak = x.reduce((m, v) => Math.max(m, Math.abs(v)), 0);
    return Array.from(x, v => v / peak);
  }, all[0].settings.settings);
  const top = all[0].samples.slice(0, again.length).reduce((m, v) => Math.max(m, Math.abs(v)), 0);
  ok('the settings in the file give the same sound', again.every((v, i) => Math.abs(v * top - all[0].samples[i]) <= 1));
  const warm = ms.slice(1).sort((a, b) => a - b);
  console.log(`     worker: first ${ms[0].toFixed(0)} ms, then ${warm[0].toFixed(0)} to ${warm[18].toFixed(0)} ms, median ${warm[9].toFixed(0)} ms`);
  ok('a wrong row gives an error', (await run(60000)).error === 'no song in row 60000');
  // The same songs from the page.
  await p.goto(`${base()}/host.html?row=${rows[0]}`);
  const page = await frameOf(p), other = [];
  for (const i of rows) {
    const w = await page.evaluate(async i => { explorer.startFrom(i); const { data, file } = await explorer.wavFile(); return { file, data: Array.from(data) }; }, i);
    if (w.file !== names.get(i) || Buffer.compare(Buffer.from(w.data), Buffer.from(files.get(i)))) other.push(i);
  }
  ok('the worker and the page make the same files', !other.length, other.join());
  gone = 'synths/dream/songs.bin';
  const q = await (await browser.newContext()).newPage();
  await q.goto(`${base()}/host.html`);
  const e = await q.evaluate(() => new Promise(done => { const w = new Worker('synths/dream/worker.js'); w.onmessage = e => done(e.data); w.postMessage({ row: 5 }); }));
  gone = null;
  ok('a missing file gives an error', e.error === 'HTTP 404 for songs.bin', e.error);
  await q.context().close();
  await p.context().close();
}

async function frameOf(p) {
  await p.waitForFunction(() => log.some(m => m.type === 'ready'), null, { timeout: 60000 });
  return p.frames()[1];
}
async function open(browser, query, { width = 1100, height = 760, sub = '', touch = false } = {}) {
  const c = await browser.newContext({ viewport: { width, height }, hasTouch: touch, isMobile: touch }), p = await c.newPage();
  p.errors = [];
  p.on('pageerror', e => p.errors.push(e.message));
  p.on('console', m => m.type() === 'error' && p.errors.push(m.text()));
  await p.goto(`${base()}${sub}/host.html?${query}`);
  p.inside = await frameOf(p);
  p.log = () => p.evaluate(() => log.map(({ wav, ...m }) => ({ ...m, bytes: wav?.length })));
  p.load = async () => {
    const n = await p.evaluate(() => log.length);
    await p.inside.click('#save');
    await p.waitForFunction(n => log.length > n, n);
    return p.evaluate(n => log[n], n);
  };
  p.name = () => p.inside.inputValue('#start');
  p.pick = async (field, name) => { await p.inside.click(field); await p.keyboard.type(name); await p.keyboard.press('Enter'); await p.waitForTimeout(400); };
  return p;
}
const drag = async (p, slider, to) => {
  const e = p.inside.locator(slider);
  await e.scrollIntoViewIfNeeded();
  const b = await e.boundingBox(), y = b.y + b.height / 2;
  await p.mouse.move(b.x + b.width / 2, y);
  await p.mouse.down();
  await p.mouse.move(b.x + 8 + to * (b.width - 16), y, { steps: 5 });
  await p.mouse.up();
  await p.waitForTimeout(300);
};

// The page in the app's dialog.
async function embed(browser) {
  asked = [];
  const p = await open(browser, 'species=Turdus%20merula&row=99999');
  ok('the species of the address is chosen by its name', await p.name() === 'Common Blackbird', await p.name());
  const first = await p.log();
  ok('loading, then ready are sent once', first.map(m => m.type).join() === 'loading,ready' && first.every(m => m.app === 'oversample-synth' && m.origin === base()), JSON.stringify(first));
  const plain = asked.filter(u => /dream\/|labels/.test(u) && !/\?.*v=/.test(u));
  ok('every file has a version in its address', !plain.length, plain.join());
  let m = await p.load(), w = wavOf(m.wav);
  ok('Load sends an unchanged song', m.type === 'load' && /^Common Blackbird, BirdNET dream \d+ \(synthetic\)\.wav$/.test(m.name) && w.good && marked(w, m.name, 'Turdus merula') && w.guano[IMITATES] === 'Common Blackbird (Turdus merula)', `${m.name}, ${w.seconds.toFixed(2)} s`);
  const song = m.name, way = async () => [await p.inside.isVisible('#reset'), await p.inside.isVisible('#first')].join();
  ok('no way back is shown for the first song', await way() === 'false,false');
  ok('Load can be pressed again', (await p.load()).name === m.name);
  await drag(p, '[data-knob="7"]', 0.9);
  m = await p.load(); w = wavOf(m.wav);
  const one = m.name;
  ok('a changed song has a code in its name', /^Common Blackbird, BirdNET dream changed [0-9a-z]{5} \(synthetic\)\.wav$/.test(one) && marked(w, one, 'Turdus merula') && !w.guano[IMITATES] && w.settings.changed_from === 'Common Blackbird', `${one}; changed from ${w.settings.changed_from}`);
  ok('a changed song has Reset song', await way() === 'true,false');
  await drag(p, '[data-knob="7"]', 0.2);
  m = await p.load();
  ok('another change has another code', m.name !== one && / changed [0-9a-z]{5} \(synthetic\)\.wav$/.test(m.name), m.name);
  await p.inside.click('#back');
  await p.waitForTimeout(300);
  ok('Undo brings back the name too', (await p.load()).name === one);
  await p.inside.click('#reset');
  await p.waitForTimeout(300);
  ok('Reset song gives the unchanged song', (await p.load()).name === song && await way() === 'false,false');
  await p.pick('#start', 'blue jay');
  await p.pick('#with', 'snowy owl');
  m = await p.load(); w = wavOf(m.wav);
  ok('a blend has both names', /^Blue Jay with Snowy Owl, BirdNET dream changed [0-9a-z]{5} \(synthetic\)\.wav$/.test(m.name) && w.settings.changed_from === 'Blue Jay with 50% Snowy Owl', `${m.name}; changed from ${w.settings.changed_from}`);
  ok('a blend has both ways back', await way() === 'true,true');
  await p.inside.click('#unblend');
  await p.waitForTimeout(300);
  ok('without the blend it is the unchanged song', /^Blue Jay, BirdNET dream \d+ \(synthetic\)\.wav$/.test((await p.load()).name));
  await p.inside.click('[data-tile="4"]');
  await p.waitForTimeout(300);
  m = await p.load();
  ok('a variation has a code', /^Blue Jay, BirdNET dream changed [0-9a-z]{5} \(synthetic\)\.wav$/.test(m.name), m.name);
  await drag(p, '[data-axis="1"]', 0.9);
  m = await p.load();
  ok('a slider of the latent space picks another song', !m.name.startsWith('Blue Jay'), m.name);
  await p.pick('#start', 'far from every recording');
  m = await p.load();
  ok('a latent place says so', / \(latent place\), BirdNET dream \(synthetic\)\.wav$/.test(m.name) && wavOf(m.wav).settings.latent_place === await p.name() && !wavOf(m.wav).guano[IMITATES], m.name);
  await p.inside.click('#dice');
  await p.waitForTimeout(300);
  ok('Random picks a species', !!await p.name(), await p.name());
  const back = await p.inside.innerText('#first');
  await p.inside.click('#first');
  await p.waitForTimeout(300);
  ok('one press goes back to the species of the address', back === 'Back to Common Blackbird' && (await p.load()).name === song && await way() === 'false,false', back);

  // Escape goes to the dialog only if nothing in the page is open.
  const closes = async () => (await p.log()).filter(m => m.type === 'close').length;
  await p.inside.click('#start');
  await p.keyboard.press('Escape');
  await p.waitForTimeout(100);
  const list = [await closes(), await p.inside.isHidden('#list')];
  await p.inside.click('#keys');
  await p.keyboard.press('KeyA');
  await p.keyboard.press('Escape');
  await p.waitForTimeout(100);
  const dock = [await closes(), await p.inside.isHidden('#dock')];
  await p.keyboard.press('Escape');
  await p.waitForTimeout(100);
  ok('Escape closes the list, then the piano keys, then the dialog', `${list} ${dock} ${await closes()}` === '0,true 0,true 1', `${list} ${dock} ${await closes()}`);
  ok('no errors in the dialog', !p.errors.length, p.errors.join('; '));
  await p.context().close();

  // Other ways to name the species, and a website where the app is in a folder.
  for (const [query, want, sub] of [['species=Turdus%20merula&row=9', 'Emerald-chinned Hummingbird,9', '/oversample'], ['species=Accipiter%20cooperii', "Cooper's Hawk", '/oversample'], ['species=Nothing%20known', 'Blue Jay', ''], ['', 'Blue Jay', '']]) {
    const q = await open(browser, query, { sub }), row = await q.inside.evaluate(() => explorer.state.chosen);
    ok(`?${query}${sub && ' in ' + sub}`, want.endsWith(',9') ? row === 9 : (await q.name()) === want, `${await q.name()}, row ${row}`);
    ok('no errors', !q.errors.length, q.errors.join('; '));
    await q.context().close();
  }

  const e = await open(browser, 'species=Fringilla%20coelebs&name=Chaffinch');
  const own = (await e.load()).name;
  await e.pick('#start', 'blue jay');
  ok("the app's name for the species is in the file name", /^Chaffinch, BirdNET dream \d+ \(synthetic\)\.wav$/.test(own) && /^Blue Jay, /.test((await e.load()).name), own);
  await e.context().close();

  // The library's English name for one species can be the label's for another, and a label
  // and a latent place can have one name.
  const t = await open(browser, 'species=Anaxyrus%20debilis&name=Green%20Toad'), names = [(await t.load()).name];
  for (const i of await t.inside.evaluate(() => ['Green Toad', 'Music'].flatMap(n => Array.from({ length: explorer.ALL }, (_, i) => i).filter(i => explorer.nameOf(i) === n)))) {
    await t.inside.evaluate(i => explorer.startFrom(i), i);
    names.push((await t.load()).name);
  }
  ok('songs with the same name have different file names', names.length === 4 && new Set(names).size === 4, names.join('; '));
  await t.context().close();

  // While the files arrive, and without one of them.
  const c = await browser.newContext({ viewport: { width: 375, height: 740 } }), q = await c.newPage();
  let go;
  const held = new Promise(r => { go = r; });
  await q.route('**/page.bin*', async r => { await held; await r.continue(); });
  await q.goto(`${base()}/host.html`);
  const inside = () => q.frames()[1];
  await q.waitForTimeout(1200);
  const text = await inside().innerText('#wait');
  if (shots) await q.screenshot({ path: path.join(shots, 'loading.png') });
  ok('the page says that it loads', /^Loading \d+%$/.test(text) && !await inside().isVisible('main'), text);
  go();
  await frameOf(q);
  ok('then it shows the sliders', await inside().isVisible('main') && !await inside().isVisible('#wait'));
  await q.unroute('**/page.bin*');
  gone = 'synths/dream/page.bin';
  await c.clearCookies();
  const c2 = await browser.newContext({ viewport: { width: 375, height: 740 } }), r = await c2.newPage();
  await r.goto(`${base()}/host.html`);
  await r.frames()[1].waitForSelector('#wait button');
  const said = await r.frames()[1].innerText('#wait');
  if (shots) await r.screenshot({ path: path.join(shots, 'error.png') });
  await r.keyboard.press('Escape');
  await r.waitForTimeout(100);
  const closed = await r.evaluate(() => log.map(m => m.type).join());
  gone = null;
  await r.frames()[1].click('#wait button');
  await frameOf(r);
  ok('a missing file gives an error with Retry, which works', said.startsWith('Couldn’t load the sounds (HTTP 404 for page.bin).') && closed === 'loading,close', `${said.split('\n')[0]} ${closed}`);
  await c2.close();
  await c.close();
}

// Pictures, and what the design check of the owner's skill looks for.
async function layout(browser) {
  const audit = path.join(require('os').homedir(), '.claude/skills/ui-design/scripts/ui-audit.js');
  for (const [width, height, touch] of [[375, 740, true], [768, 900, true], [1100, 760, false]]) {
    const p = await open(browser, 'species=Cyanocitta%20cristata', { width, height, touch }), f = p.inside;
    await p.waitForTimeout(1500);
    const shot = async n => { if (shots) await p.screenshot({ path: path.join(shots, `${width}-${n}.png`) }); };
    ok(`the page is not wider than ${width} px`, await f.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    ok(`Load is in view at ${width} px`, await f.evaluate(() => { const r = document.querySelector('#save').getBoundingClientRect(); return r.top >= 0 && r.bottom <= innerHeight && r.right <= innerWidth; }));
    await shot('start');
    if (fs.existsSync(audit)) {
      const r = await f.evaluate(fs.readFileSync(audit, 'utf8'));
      if (shots) fs.writeFileSync(path.join(shots, `${width}-audit.json`), JSON.stringify(r, null, 1));
    }
    await p.pick('#with', 'snowy owl');
    await shot('blend');
    if (await f.evaluate(() => !!explorer.sound.live)) await f.click('#play');
    await f.click('#start');
    await p.keyboard.type('magpie');
    await p.waitForTimeout(200);
    await shot('list');
    await p.keyboard.press('Escape');
    await f.evaluate(() => { document.querySelector('details').open = true; document.querySelector('#place').scrollIntoView(); });
    await shot('place');
    await f.evaluate(() => { document.querySelector('#synth').scrollIntoView(); });
    await shot('synth');
    await f.evaluate(() => { document.querySelector('details').open = false; scrollTo(0, 0); });
    await f.click('#keys');
    await p.waitForTimeout(300);
    await shot('keys');
    ok(`no errors at ${width} px`, !p.errors.length, p.errors.join('; '));
    await p.context().close();
  }
}

server.listen(0, '127.0.0.1', async () => {
  const browser = await chromium.launch({ args: ['--autoplay-policy=no-user-gesture-required'] });
  if (shots) fs.mkdirSync(shots, { recursive: true });
  const parts = { data, worker, embed, layout }, only = process.argv[3];
  for (const part of only ? [parts[only]] : Object.values(parts)) {
    try { await part(browser); } catch (e) { ok(part.name, false, e.message.split('\n')[0]); }
  }
  await browser.close();
  server.close();
  console.log(failed ? failed + ' failed' : 'all ok');
  process.exit(failed ? 1 : 0);
});
