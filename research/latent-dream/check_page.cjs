// Tests the slider page (page/explore.html) in a browser: the sound, Undo, the
// blend, the keyboard, the piano keys with MIDI, the saved files, and that no
// slider moves on the screen while it is used.
// Needs both data files (build_explore.py, build_species.py) and the
// repository's Playwright.
//
//   node check_page.cjs [folder for screenshots] [one part, such as piano]
const { chromium } = require('../../node_modules/playwright');
const fs = require('fs'), http = require('http'), path = require('path');
const PAGE = path.join(__dirname, 'page'), shots = process.argv[2];
const TYPES = { '.html': 'text/html', '.js': 'text/javascript' };
let failed = 0;
const ok = (name, good, note = '') => { if (!good) failed++; console.log(good ? 'ok  ' : 'FAIL', name, note); };

// Runs in the page before its own scripts: a list of all sounds that were
// started, a count of the songs asked for, and a recording of what is heard.
const spy = () => {
  const T = window.T = { sounds: [], jobs: 0, rec: [], recording: false };
  const S = AudioBufferSourceNode.prototype, start = S.start, stop = S.stop, connect = AudioNode.prototype.connect, post = Worker.prototype.postMessage;
  S.start = function (at, from) { T.sounds.push(this.log = { at, from, stop: null }); return start.call(this, at, from); };
  S.stop = function (at) { this.log.stop = at; return stop.call(this, at); };
  Worker.prototype.postMessage = function (job) { T.jobs++; return post.call(this, job); };
  AudioNode.prototype.connect = function (to, ...more) {
    if (to instanceof AudioDestinationNode && !(this instanceof ScriptProcessorNode)) {
      const x = this.context;
      if (!x.tap) {
        x.tap = x.createScriptProcessor(4096, 1, 1);
        x.tap.onaudioprocess = e => { if (T.recording) T.rec.push([e.playbackTime, e.inputBuffer.getChannelData(0).slice()]); };
        connect.call(x.tap, x.destination);
      }
      connect.call(this, x.tap);
    }
    return connect.call(this, to, ...more);
  };
};

// A MIDI device in place of the browser's: midi(145, 60, 100) sends a message.
const device = () => {
  const input = { name: 'Test device', state: 'connected' };
  navigator.requestMIDIAccess = async () => ({ inputs: new Map([['1', input]]) });
  window.midi = (...data) => input.onmidimessage({ data });
};

async function open(browser, width, height, touch = false, before = null) {
  const c = await browser.newContext({ viewport: { width, height }, hasTouch: touch, isMobile: touch }), p = await c.newPage();
  p.errors = [];
  p.on('pageerror', e => p.errors.push(e.message));
  p.on('console', m => m.type() === 'error' && p.errors.push(m.text()));
  await p.addInitScript(spy);
  if (before) await p.addInitScript(before);
  await p.goto(p.url_ = `http://127.0.0.1:${server.address().port}/explore.html`);
  await p.waitForFunction(() => window.explorer?.local && document.querySelectorAll('#tiles canvas').length === 8);
  p.state = () => p.evaluate(() => {
    const s = explorer.state, $ = q => document.querySelector(q);
    return { z: s.z.join(), name: $('#start').value, blend: +$('#blend').value, other: $('#with').value, off: $('#blend').disabled, about: $('#sure').innerText.trim(), undo: $('#back').ariaDisabled !== 'true', live: !!explorer.sound.live, local: [...document.querySelectorAll('[data-local]')].map(e => +e.value), playing: T.sounds.filter(r => r.stop === null).length };
  });
  p.pick = async (field, name) => {
    await p.click(field);
    await p.keyboard.type(name);
    await p.keyboard.press('Enter');
    await p.waitForTimeout(400);
  };
  // Drags the slider through some places (0 to 1) and gives its height on the
  // screen at each.
  p.drag = async (slider, places, look = () => null) => {
    const e = p.locator(slider).first(), b = await e.boundingBox(), y = b.y + b.height / 2, seen = [];
    for (const [k, v] of places.entries()) {
      await p.mouse.move(b.x + 8 + v * (b.width - 16), y);
      if (!k) await p.mouse.down();
      await p.waitForTimeout(90);
      seen.push(Math.round((await e.boundingBox()).y - b.y));
      await look();
    }
    await p.mouse.up();
    await p.waitForTimeout(150);
    return seen;
  };
  return p;
}

const server = http.createServer((q, a) => {
  const f = path.join(PAGE, path.normalize(new URL(q.url, 'http://x').pathname));
  fs.readFile(f, (e, d) => { a.writeHead(e ? 404 : 200, { 'content-type': TYPES[path.extname(f)] || 'application/octet-stream' }); a.end(d); });
});

async function states(browser) {
  const p = await open(browser, 1440, 900), first = await p.state();
  ok('starts with a species and its scores', first.about.includes('How sure each model is that it hears ' + first.name), first.about.split('\n').join(' | '));
  await p.pick('#start', 'australian magpie');
  const magpie = await p.state();
  ok('a species plays when it is picked', magpie.name === 'Australian Magpie' && magpie.live);
  await p.pick('#with', 'snowy owl');
  const half = await p.state();
  ok('a blend starts at 50%', half.blend === 50 && half.other === 'Snowy Owl' && half.z !== magpie.z, half.about);
  await p.click('#back');
  let s = await p.state();
  ok('Undo removes the blend and keeps the species', s.z === magpie.z && s.name === magpie.name && s.off && !s.other);
  await p.pick('#with', 'snowy owl');
  await p.drag('#blend', [0.6, 0.8]);
  const blend = await p.state();
  await p.drag('[data-knob="5"]', [0.2, 0.7]);
  s = await p.state();
  ok('a blend that is changed says what it was', s.about.startsWith(`Changed from Australian Magpie with ${blend.blend}% Snowy Owl`) && s.off, s.about);
  await p.click('#back');
  s = await p.state();
  ok('Undo brings the blend back', s.z === blend.z && s.blend === blend.blend && s.other === 'Snowy Owl' && !s.off);
  await p.click('#unblend');
  s = await p.state();
  ok('the blend can be removed', s.z === magpie.z && s.about === magpie.about && !s.other && s.off);

  // Local sliders.
  await p.waitForTimeout(300);
  await p.drag('[data-local="0"]', [0.6, 0.9]);
  s = await p.state();
  ok('a local slider keeps its place', s.local[0] > 0.7 && s.about.startsWith('Changed from Australian Magpie.'), s.local[0]);
  await p.click('[data-tile="3"]');
  await p.waitForTimeout(300);
  s = await p.state();
  ok('after a variation the local sliders start again', s.local.every(v => !v));
  await p.click('#back');
  await p.waitForTimeout(300);
  await p.click('#zero');
  s = await p.state();
  ok('Reset gives the species back', s.z === magpie.z && s.about === magpie.about);

  // The sliders of the notes: one that was moved stays where it is when another
  // moves. Only a click changes the checkbox.
  const at = q => p.evaluate(q => { const e = document.querySelector(q); return +e.value; }, q), keep = () => p.evaluate(() => document.querySelector('#keep').checked);
  const slid = [];
  for (const [k, name] of ['blue jay', 'snowy owl', 'tomtit', 'redwing', 'eurasian wren', 'tawny owl'].entries()) {
    await p.pick('#start', name);
    const [a, b] = [[7, 9], [9, 10], [11, 7]][k % 3];
    await p.drag(`[data-knob="${a}"]`, [0.5, 0.95]);
    const set = await at(`[data-knob="${a}"]`);
    await p.drag(`[data-knob="${b}"]`, [0.4, 0.6]);
    slid.push(Math.abs(await at(`[data-knob="${a}"]`) - set));
  }
  ok('a note slider stays when another moves', Math.max(...slid) < 0.02, 'moved by at most ' + Math.max(...slid).toFixed(3));
  await p.drag('[data-knob="0"]', [0.5, 1]);
  const voices = !(await keep());
  await p.click('#keep');
  await p.click('#dice');
  ok('only a click changes the checkbox', voices && await keep());
  await p.click('#keep');

  // The place's sliders, also those that pick songs of no species.
  const names = new Set();
  await p.drag('[data-axis="0"]', Array.from({ length: 24 }, (_, i) => 0.05 + i * 0.038), async () => names.add(JSON.stringify((({ name, about }) => [name, about.split('\n')[0]])(await p.state()))));
  const all = [...names].map(JSON.parse), nameless = all.filter(v => v[0].startsWith('Unnamed song'));
  ok('a place slider goes through songs', all.length > 4, all.map(v => v[0]).join(', '));
  ok('a song of no species says so', nameless.every(v => v[1].startsWith('Not made for a species')), nameless.length + ' of them');
  for (let k = 0; k < 200 && (await p.state()).undo; k++) await p.click('#back');
  s = await p.state();
  ok('Undo goes all the way back', s.z === first.z && s.about === first.about && !s.off === !first.off);
  ok('no errors', !p.errors.length, p.errors.join('; '));
  await p.context().close();
}

async function keyboard(browser) {
  const p = await open(browser, 1440, 900), first = await p.state();
  await p.focus('[data-axis="0"]');
  let n = 0;
  while ((await p.state()).z === first.z && n < 200) { await p.keyboard.press('ArrowLeft'); await p.waitForTimeout(30); n++; }
  let s = await p.state();
  await p.evaluate(() => document.querySelector('#back').click());
  const t = await p.state();
  ok('arrow keys on a place slider can be undone', s.undo && t.z === first.z, `song changed after ${n} presses`);
  await p.waitForTimeout(400);
  await p.focus('[data-local="0"]');
  for (let i = 0; i < 15; i++) { await p.keyboard.press('ArrowRight'); await p.waitForTimeout(120); }
  s = await p.state();
  ok('arrow keys move a local slider', Math.abs(s.local[0] - 0.15) < 0.011, s.local[0]);
  await p.focus('[data-knob="7"]');
  await p.waitForTimeout(500);
  const before = await p.evaluate(() => T.jobs);
  await p.keyboard.down('ArrowRight');
  for (let i = 0; i < 40; i++) { await p.keyboard.down('ArrowRight'); await p.waitForTimeout(33); }
  await p.keyboard.up('ArrowRight');
  await p.waitForTimeout(1500);
  const jobs = await p.evaluate(() => T.jobs) - before;
  // Each press asks for one song at most, and the variations are drawn once or twice.
  ok('a held key does not pile up variations', jobs < 41 + 24, `${jobs} songs for 41 presses`);
  ok('no errors with the keyboard', !p.errors.length, p.errors.join('; '));
  await p.context().close();
}

async function sound(browser) {
  const p = await open(browser, 1440, 900);
  // The level in steps of 5 ms from the recording, beside the time in the song.
  const levels = () => p.evaluate(() => {
    const { t0, ctx } = explorer.sound, n = Math.round(ctx.sampleRate / 200), out = [];
    for (const [at, x] of T.rec) for (let i = 0; i + n <= x.length; i += n) { let s = 0; for (let k = i; k < i + n; k++) s += x[k] * x[k]; out.push([at + i / ctx.sampleRate - t0, Math.sqrt(s / n)]); }
    return out;
  });
  const db = v => 20 * Math.log10(v + 1e-6);
  // The song with the most echo at its end among some.
  const loud = await p.evaluate(() => {
    const synth = Synth(Synth.unpack(NOISE)), r = [];
    for (let i = 0; i < 11000; i += 91) { const x = synth.play(explorer.song(i).z), e = (a, b) => { let s = 0; for (let k = a; k < b; k++) s += x[k] * x[k]; return Math.sqrt(s / (b - a)); }; r.push([e(95000, 96000), e(0, 320), i]); }
    return r.filter(v => v[1] < 0.1).sort((a, b) => b[0] - a[0])[0][2];
  });
  await p.evaluate(i => { T.recording = true; explorer.startFrom(i); }, loud);
  await p.waitForTimeout(5000);
  let l = await levels();
  // The recording lags behind the clock, so the first silence after 2.9 s counts.
  const near = l.filter(v => v[0] > 2.8 && v[0] < 3.3).map(v => db(v[1])), fall = near.slice(2).map((v, i) => v - near[i]);
  ok('the end of a round runs on into the next', Math.min(...fall) > -25, `largest fall in 10 ms ${Math.min(...fall).toFixed(0)} dB, song ${loud}`);
  // Without Loop: nothing after the end, for a song that is loud at its start and
  // up to its end.
  const quick = await p.evaluate(() => {
    const synth = Synth(Synth.unpack(NOISE)), r = [];
    for (let i = 0; i < 11000; i += 91) { const x = synth.play(explorer.song(i).z); const e = (a, b) => { let s = 0; for (let k = a; k < b; k++) s += x[k] * x[k]; return s; }; r.push([Math.min(e(0, 1280), e(94000, 95360)), i]); }
    return r.sort((a, b) => b[0] - a[0])[0][1];
  });
  await p.evaluate(() => { document.querySelector('#play').click(); document.querySelector('#repeat').click(); });
  await p.waitForTimeout(800);
  // A busy computer loses blocks of the recording: then once more.
  for (let n = 0; n < 5; n++) {
    await p.evaluate(i => { T.rec = []; explorer.startFrom(i); }, quick);
    await p.waitForFunction(() => explorer.sound.live);
    await p.waitForFunction(() => !explorer.sound.live);
    await p.waitForTimeout(500);
    if (await p.evaluate(() => { const a = T.rec[0], b = T.rec[T.rec.length - 1]; return Math.abs((b[0] - a[0]) * explorer.sound.ctx.sampleRate / a[1].length + 1 - T.rec.length) < 0.5; })) break;
  }
  l = await levels();
  // Counted in samples, because the times of the recording are rough.
  const on = l.map(v => db(v[1]) > -100), long = (on.lastIndexOf(true) - on.indexOf(true) + 1) * 5;
  ok('without Loop the song stops at its end', long > 2900 && long <= 3015, `song ${quick}, ${long} ms`);
  // Quick use of everything.
  const r = await p.evaluate(async () => {
    let s = 12345;
    const rnd = () => (s = (s * 1103515245 + 12345) % 2147483648) / 2147483648, $ = q => document.querySelector(q), sleep = ms => new Promise(r => setTimeout(r, ms)), any = q => { const e = document.querySelectorAll(q); return e[rnd() * e.length | 0]; };
    const slide = async e => {
      e.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
      for (let i = 0; i < 1 + rnd() * 5; i++) { e.value = +e.min + (e.max - e.min) * rnd(); e.dispatchEvent(new Event('input', { bubbles: true })); await sleep(rnd() * 60); }
      e.dispatchEvent(new PointerEvent('pointerup', { bubbles: true }));
      if (rnd() < 0.85) e.dispatchEvent(new Event('change', { bubbles: true }));
      await sleep(0);
    };
    const acts = [() => $('#play').click(), () => $('#back').click(), () => $('#dice').click(), () => $('#more').click(), () => any('[data-tile]').click(), () => $('#zero').click(), () => $('#repeat').click(), () => slide(any('[data-axis]')), () => slide(any('[data-knob]')), () => slide(any('[data-local]')), async () => { explorer.blendWith(rnd() * 500 | 0); await slide($('#blend')); }, () => explorer.blendWith(null)];
    const bad = [];
    for (let i = 0; i < 200; i++) {
      const k = rnd() * acts.length | 0;
      await acts[k]();
      if (rnd() < 0.4) await sleep(rnd() * 250);
      const n = T.sounds.filter(r => r.stop === null).length, live = explorer.sound.live ? 1 : 0;
      if (n !== live || ($('#play').textContent === 'Stop') !== !!live) bad.push([i, k, n, live]);
    }
    await sleep(1500);
    if ($('#play').textContent === 'Stop') $('#play').click();
    const n = T.sounds.length;
    await sleep(1000);
    let worst = 0;
    for (let i = 1; i < T.sounds.length; i++) { const a = T.sounds[i - 1], b = T.sounds[i]; if (a.stop - b.at > 0.1 && b.from) { const d = Math.abs((a.from + b.at - a.at) % 3 - b.from % 3); worst = Math.max(worst, Math.min(d, 3 - d)); } }
    return { bad, sounds: n, after: T.sounds.length - n, worst };
  });
  ok('one sound at a time in 200 quick actions', !r.bad.length && !r.after, `${r.sounds} sounds; ${JSON.stringify(r.bad.slice(0, 5))}`);
  ok('new versions start at the same point', r.worst < 1e-3, (r.worst * 1000).toFixed(3) + ' ms');
  ok('no errors with the sound', !p.errors.length, p.errors.join('; '));
  await p.context().close();
}

// The piano keys, MIDI and the saved files.
async function piano(browser) {
  const p = await open(browser, 1440, 900, false, device), sleep = ms => p.waitForTimeout(ms);
  const starts = () => p.evaluate(() => T.sounds.map(s => s.at)), look = () => p.evaluate(() => ({ held: [...explorer.keyboard.held.values()].map(k => k.n), live: !!explorer.sound.live, base: explorer.keyboard.base, voices: explorer.keyboard.plan().voices.length, midi: document.querySelector('#midi').innerText.replace(/\s+/g, ' ').trim() }));
  await p.keyboard.press('KeyA');
  ok('letters play nothing while the keys are closed', !(await starts()).length);
  await p.click('#keys');
  await p.evaluate(() => explorer.keyboard.plan());
  let k = await look();
  await p.keyboard.press('KeyA');
  await sleep(1500);
  ok('a short press plays one note', (await starts()).length === k.voices && !(await look()).held.length, `${(await starts()).length} sounds, ${k.voices} voices`);

  // A held key plays the notes of the song in their times.
  const plan = await p.evaluate(() => { T.sounds.length = 0; return explorer.keyboard.plan().list.map(n => n.wait); });
  await p.keyboard.down('KeyG');
  await sleep(2500);
  k = await look();
  await p.keyboard.up('KeyG');
  await sleep(50);
  const at = [...new Set((await starts()).map(v => +v.toFixed(3)))].sort((a, b) => a - b), n = (await starts()).length;
  const first = (await starts()).filter((_, i) => i % k.voices === 0), late = first.slice(1).map((v, i) => Math.abs(v - first[i] - plan[i % plan.length]));
  ok('a held key plays the song in time', k.held[0] === k.base + 7 && first.length > 3 && Math.max(...late) < 0.01, `${first.length} notes, at most ${(Math.max(...late) * 1000).toFixed(1)} ms off`);
  await sleep(800);
  ok('it stops when the key is let go', (await starts()).length === n && at.length > 1);

  // Sliders while a key is held: the song itself does not start, and the notes change.
  await p.click('[data-part=high]');
  await p.keyboard.down('KeyD');
  await p.drag('[data-knob="9"]', [0.5, 0.9]);
  const l = await p.evaluate(() => explorer.keyboard.plan().list[0].length);
  await p.drag('[data-knob="9"]', [0.8, 0.2]);
  k = await look();
  ok('a slider changes the notes and does not start the song', !k.live && k.held.length === 1 && await p.evaluate(() => explorer.keyboard.plan().list[0].length) < l);
  await p.keyboard.up('KeyD');
  await p.fill('#start', 'dawn');
  await p.keyboard.press('KeyD');
  ok('letters in the search field play nothing', !(await look()).held.length);
  await p.keyboard.press('Escape');
  await p.evaluate(() => document.activeElement.blur());

  // Many keys at once are not louder than the loudest level.
  const loud = await p.evaluate(async () => {
    T.rec = []; T.recording = true;
    for (let i = 0; i < 10; i++) explorer.keyboard.press('x' + i, explorer.keyboard.base + i * 2, 1);
    await new Promise(r => setTimeout(r, 1500));
    for (let i = 0; i < 10; i++) explorer.keyboard.release('x' + i);
    await new Promise(r => setTimeout(r, 1500));
    T.recording = false;
    return T.rec.reduce((m, [, x]) => x.reduce((m, v) => Math.max(m, Math.abs(v)), m), 0);
  });
  ok('ten keys at once do not clip', loud > 0.05 && loud < 1, loud.toFixed(2));

  // The mouse glides over the keys.
  const box = await p.locator('#piano').boundingBox(), y = box.y + box.height - 10;
  await p.mouse.move(box.x + box.width * 0.4, y);
  await p.mouse.down();
  const one = (await look()).held;
  await p.mouse.move(box.x + box.width * 0.6, y, { steps: 6 });
  const two = (await look()).held;
  await p.mouse.up();
  ok('the mouse plays keys and glides', one.length === 1 && two.length === 1 && two[0] > one[0] && !(await look()).held.length, `${one} to ${two}`);

  // MIDI: notes, the pedal, and a knob.
  await p.click('[data-midi=connect]');
  await sleep(100);
  ok('the MIDI device is named', (await look()).midi === 'MIDI: Test device', (await look()).midi);
  await p.evaluate(() => midi(0x90, 64, 100));
  const on = (await look()).held;
  await p.evaluate(() => midi(0xb0, 64, 127) || midi(0x80, 64, 0));
  const pedal = (await look()).held;
  await p.evaluate(() => midi(0xb0, 64, 0));
  ok('MIDI notes and the pedal', on[0] === (await look()).base + 4 && pedal.length === 1 && !(await look()).held.length);
  for (let i = 0; i < 300 && (await p.state()).undo; i++) await p.click('#back');
  if ((await look()).live) await p.click('#play');
  await p.evaluate(() => midi(0xb0, 21, 5));
  const unknown = (await look()).midi;
  await p.click('[data-midi=assign]');
  const was = await p.evaluate(() => document.querySelector('[data-knob="7"]').value);
  await p.click('[data-knob="7"]', { force: true, position: { x: 30, y: 5 } }).catch(() => {});
  const chosen = (await look()).midi, same = was === await p.evaluate(() => document.querySelector('[data-knob="7"]').value);
  ok('a knob gets the slider that is clicked, which does not move', unknown === 'Knob 21 has no slider Choose slider' && chosen === 'Knob 21: Pitch Change' && same, [unknown, chosen, same].join('; '));
  const before = await p.state();
  await p.evaluate(async () => { for (let v = 0; v < 128; v += 3) { midi(0xb0, 21, v); await new Promise(r => setTimeout(r, 10)); } });
  await sleep(500);
  const turned = +await p.evaluate(() => document.querySelector('[data-knob="7"]').value);
  await p.click('#back');
  let s = await p.state();
  ok('a knob moves its slider, one step of Undo', turned > 0.97 && s.z === before.z && !s.undo, turned);
  await p.reload();
  await p.waitForFunction(() => window.explorer?.local);
  ok('the knob is kept', await p.evaluate(() => document.querySelector('[data-knob="7"]').closest('.row').innerText.includes('knob 21')));

  // Files.
  await p.pick('#start', 'tomtit');
  const [d] = await Promise.all([p.waitForEvent('download'), p.click('#save')]), wav = fs.readFileSync(await d.path());
  const size = wav.readUInt32LE(40), peak = Array.from({ length: size / 2 }, (_, i) => Math.abs(wav.readInt16LE(44 + i * 2))).reduce((a, b) => Math.max(a, b));
  ok('Save WAV saves the song', d.suggestedFilename() === 'Tomtit synthetic.wav' && wav.toString('latin1', 0, 4) === 'RIFF' && wav.readUInt32LE(4) === wav.length - 8 && wav.readUInt32LE(24) === 32000 && size >= 192000 && Math.abs(peak - 29163) < 3 && wav.includes('Synthetic song'), `${d.suggestedFilename()}, ${(size / 64000).toFixed(2)} s`);
  ok('no errors with the keys', !p.errors.length, p.errors.join('; '));
  await p.context().close();

  // On claude.ai: a zip, and no MIDI.
  const q = await open(browser, 1440, 900, false, () => {
    window.claude = { use: async () => ({ save: async f => { window.saved = f; } }) };
    navigator.requestMIDIAccess = async () => { throw new DOMException('', 'SecurityError'); };
  });
  await q.click('#keys');
  await q.click('#save');
  await q.waitForFunction(() => window.saved);
  const zip = Buffer.from(await q.evaluate(() => Array.from(saved.data))), file = path.join(require('os').tmpdir(), 'check-page.zip');
  fs.writeFileSync(file, zip);
  const list = require('child_process').execFileSync('python3', ['-c', 'import sys,zipfile;z=zipfile.ZipFile(sys.argv[1]);print(z.testzip(),z.namelist(),len(z.read(z.namelist()[0])))', file]).toString().trim();
  fs.unlinkSync(file);
  ok('a zip where WAV files are not saved', /^None \['.* synthetic\.wav'\] \d{6}$/.test(list) && (await q.evaluate(() => saved.filename)).endsWith(' synthetic.zip'), list);
  await q.click('[data-midi=connect]').catch(() => {});
  ok('the page says that there is no MIDI', (await q.evaluate(() => document.querySelector('#midi').innerText)).length > 10, await q.evaluate(() => document.querySelector('#midi').innerText));
  await q.context().close();
}

async function layout(browser) {
  for (const [w, h] of [[360, 740], [375, 812], [768, 1024], [1024, 768], [1300, 800], [1440, 900]]) {
    const p = await open(browser, w, h), moved = {};
    const steps = Array.from({ length: 14 }, (_, i) => 0.05 + i * 0.068);
    const go = async (name, slider) => {
      await p.evaluate(q => { const r = document.querySelector(q).getBoundingClientRect(); scrollTo(0, Math.max(0, r.top + scrollY - innerHeight + 60)); }, slider);
      moved[name] = Math.max(...(await p.drag(slider, steps)).map(Math.abs));
    };
    await p.pick('#start', 'magpie goose');
    await go('place', '[data-axis="0"]');
    await p.pick('#start', 'mangrove hummingbird');
    await p.pick('#with', 'snowy owl');
    await go('blend', '#blend');
    await go('place after a blend', '[data-axis="1"]');
    await go('synthesizer', '[data-knob="7"]');
    await go('local', '[data-local="0"]');
    await go('voices', '[data-knob="0"]');
    ok(`no slider moves on the screen at ${w} px`, Object.values(moved).every(v => v < 2), JSON.stringify(moved));
    // Scores that do not fit their fixed height, over many species.
    const cut = await p.evaluate(() => {
      const box = document.querySelector('#sure');
      let over = 0, names = 0, n = 0;
      for (let i = 0; i < explorer.ROWS.length; i += 23) { explorer.startFrom(i); n++; over += box.scrollHeight > box.clientHeight + 1 || [...box.children].some(e => e.scrollHeight > e.clientHeight + 2); names += [...box.querySelectorAll('small')].some(e => e.scrollWidth > e.clientWidth); }
      return [over, names, n];
    });
    ok(`the scores fit at ${w} px`, !cut[0], `${cut[1]} of ${cut[2]} have a best match that is cut off`);
    ok(`the page is not wider than ${w} px`, await p.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    if (shots) {
      const shot = n => p.screenshot({ path: path.join(shots, `${w}-${n}.png`) });
      await p.evaluate(() => { if (explorer.sound.live) document.querySelector('#play').click(); scrollTo(0, 0); });
      await p.pick('#start', 'magpie goose');
      await shot('weak');
      await p.pick('#with', 'snowy owl');
      await shot('blend');
      await p.click('#start');
      await p.keyboard.type('magpie');
      await p.waitForTimeout(200);
      await shot('list');
      await p.keyboard.press('Escape');
      await p.evaluate(() => { document.querySelector('details').open = true; document.querySelector('#place').scrollIntoView(); });
      await p.drag('[data-knob="7"]', [0.3, 0.5]).catch(() => {});
      await shot('place');
    }
    await p.context().close();
  }
}

// A finger that starts on a slider and scrolls the page.
async function touch(browser) {
  const p = await open(browser, 390, 800, true), c = await p.context().newCDPSession(p);
  await p.pick('#with', 'snowy owl');
  const swipe = async q => {
    await p.evaluate(q => document.querySelector(q).scrollIntoView({ block: 'center' }), q);
    const b = await p.locator(q).first().boundingBox(), x = b.x + b.width * 0.8, y = b.y + b.height / 2;
    await c.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
    for (let i = 1; i <= 8; i++) { await c.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x, y: y - i * 14 }] }); await p.waitForTimeout(16); }
    await c.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
    await p.waitForTimeout(400);
  };
  const before = await p.state();
  for (const q of ['#blend', '[data-axis="0"]', '[data-knob="7"]']) {
    await swipe(q);
    const s = await p.state();
    ok(`scrolling from ${q} changes nothing`, s.z === before.z && s.blend === before.blend && s.other === before.other, `${s.blend}% ${s.other}`);
  }
  ok('no errors with a finger', !p.errors.length, p.errors.join('; '));
  await p.context().close();
}

server.listen(0, '127.0.0.1', async () => {
  const browser = await chromium.launch({ args: ['--autoplay-policy=no-user-gesture-required'] });
  const parts = { states, keyboard, sound, piano, touch, layout }, only = process.argv[3];
  for (const part of only ? [parts[only]] : Object.values(parts)) {
    try { await part(browser); } catch (e) { ok(part.name, false, e.message.split('\n')[0]); }
  }
  await browser.close();
  server.close();
  console.log(failed ? failed + ' failed' : 'all ok');
  process.exit(failed ? 1 : 0);
});
