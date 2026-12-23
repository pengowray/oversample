// The piano keys at the bottom of explore.html: the song or one of its notes at
// the pitch of a key, from the mouse, fingers, the computer's keyboard or MIDI.
// MIDI knobs move the page's sliders.
//
//   Keyboard({song, notes, heard, audio, turn}) with
//   song()     the settings of the song now
//   notes(z)   the notes that start and end within its 3 s
//   heard(z)   its kinds of note
//   audio()    the AudioContext, running
//   turn(e, v) moves the slider e to v (0 to 1), false if it is off
(function (root) {
  const RATE = Synth.RATE, A4 = Math.log2(440), $ = id => document.getElementById(id);
  const LETTERS = ['KeyA', 'KeyW', 'KeyS', 'KeyE', 'KeyD', 'KeyF', 'KeyT', 'KeyG', 'KeyY', 'KeyH', 'KeyU', 'KeyJ', 'KeyK', 'KeyO', 'KeyL', 'KeyP', 'Semicolon'];
  const NAMES = ['C', 'C♯', 'D', 'D♯', 'E', 'F', 'F♯', 'G', 'G♯', 'A', 'A♯', 'B'];
  // Keys have the numbers of MIDI: 60 is C4, 69 is A4 (440 Hz).
  const nameOf = n => NAMES[n % 12] + (Math.floor(n / 12) - 1), black = n => NAMES[n % 12].length > 1;
  const rms = x => Math.sqrt(x.reduce((s, v) => s + v * v, 0) / x.length);

  const fill = (e, html) => { if (e.shown !== html) e.innerHTML = e.shown = html; };

  root.Keyboard = ({ song, notes, heard, audio, turn }) => {
    // ---- what a key plays
    // part: the whole song, or its low, middle or high kind of note.
    let part = 'song', kept = null, synth = null;
    const parts = z => heard(z).map(kind => ({ kind, pitch: Synth.pitch(z, kind) })).sort((a, b) => a.pitch - b.pitch);
    // The notes that follow each other while a key is held, each with the time
    // until the next one starts. own: the pitch at which the first is in the song.
    function plan() {
      const z = song();
      synth ??= Synth(Synth.unpack(NOISE));
      if (kept?.z === z && kept.part === part) return kept;
      const all = notes(z), kinds = parts(z), at = { low: 0, middle: kinds.length === 3 ? 1 : -1, high: kinds.length - 1 }[part];
      const kind = kinds.length > 1 ? kinds[at]?.kind : undefined;
      let list = all.filter(n => n.kind === kind).map(n => ({ ...n, wait: n.length + n.gap }));
      if (!list.length) list = all.map((n, i) => ({ ...n, wait: i + 1 < all.length ? all[i + 1].start - n.start : n.length + n.gap + 0.01 * 120 ** Synth.sig(z[74]) }));
      if (!list.length) list = [{ kind: heard(z)[0], start: 0, length: 0.3, wait: 0.6 }];
      const loudest = Math.max(...[...new Set(list.map(n => n.kind))].map(k => rms(synth.note(z, k, list.find(n => n.kind === k).length, 0, 0))));
      return kept = { z, part, list, kinds, own: Synth.pitch(z, list[0].kind), gain: 0.16 / Math.max(1e-4, loudest), ...synth.manner(z) };
    }

    // ---- sound
    let out = null, room = null, bend = 0;
    const held = new Map(), sources = new Set();
    // The echo: noise that dies away, as in synth.js. A new length gets a new
    // one, and the old one goes on until it is silent.
    function echo(x, long) {
      long = Math.round(long * 20) / 20 || 0.05;
      if (room?.long === long) return room;
      const old = room, n = Math.ceil(1.4 * long * x.sampleRate), b = x.createBuffer(1, n, x.sampleRate), d = b.getChannelData(0);
      let s = 0;
      for (let i = 0; i < n; i++) { d[i] = (Math.random() + Math.random() + Math.random() - 1.5) * Math.exp(-6.9 * i / x.sampleRate / long); s += d[i] * d[i]; }
      for (let i = 0; i < n; i++) d[i] /= Math.sqrt(s);
      const node = x.createConvolver(), wet = x.createGain();
      node.normalize = false;
      node.buffer = b;
      node.connect(wet).connect(out);
      if (old) setTimeout(() => old.wet.disconnect(), 4000);
      return room = { long, node, wet };
    }
    function output(x) {
      if (out) return;
      // Many keys at once stay below the loudest level. The gain also takes back what
      // the compressor adds to quiet sound.
      const limit = x.createDynamicsCompressor(), level = x.createGain();
      limit.threshold.value = -6;
      limit.knee.value = 0;
      limit.ratio.value = 20;
      limit.attack.value = 0.002;
      limit.release.value = 0.1;
      level.gain.value = 0.55;
      limit.connect(level).connect(x.destination);
      out = limit;
    }
    // The next note of a held key.
    function next(k, x) {
      const p = plan(), e = p.list[k.i++ % p.list.length], higher = A4 + (k.n - 69) / 12 - p.own;
      k.at = Math.max(k.at, x.currentTime + 0.005);
      const r = echo(x, p.long);
      r.wet.gain.setTargetAtTime(p.echo, x.currentTime, 0.02);
      for (const { up, late, a } of p.voices) {
        const s = synth.note(p.z, e.kind, e.length, higher + up, e.start), b = x.createBuffer(1, s.length, RATE), source = x.createBufferSource(), g = x.createGain();
        b.copyToChannel(s, 0);
        source.buffer = b;
        source.detune?.setValueAtTime(bend * 100, 0);
        g.gain.value = p.gain * k.loud * a;
        source.connect(g).connect(out);
        g.connect(r.node);
        const one = { source, at: k.at, key: k }; // at: when the note begins, also for a late voice
        source.start(k.at + late / RATE);
        sources.add(one);
        source.onended = () => sources.delete(one);
      }
      k.at += e.wait;
    }
    let clock = 0;
    function tick() {
      const x = audio();
      for (const k of held.values()) while (k.at < x.currentTime + 0.1) next(k, x);
      if (!held.size) { clearInterval(clock); clock = 0; }
    }
    // The key sounds as long as it is held, and at least for one whole note.
    function press(id, n, loud = 0.8) {
      release(id, true);
      const x = audio(), k = { n, loud, i: 0, at: 0, pedal: false };
      output(x);
      held.set(id, k);
      next(k, x);
      clock ||= setInterval(tick, 20);
      light();
    }
    function release(id, now = false) {
      const k = held.get(id);
      if (!k) return;
      if (pedal && !now) { k.pedal = true; return; }
      held.delete(id);
      const t = audio().currentTime;
      for (const s of sources) if (s.key === k && s.at > t + 0.01 && k.i > 1) s.source.stop();
      light();
    }
    const quiet = () => { pedal = false; for (const id of [...held.keys()]) release(id, true); };

    // ---- the keys on the screen
    let open = false, shift = 0, keys = 0, low = 0, base = 60;
    // `base` is the C at or below the song's own pitch, or an octave that was
    // chosen from there. It is under the letter A and the middle C of MIDI.
    function place() {
      const own = Math.round(69 + 12 * (plan().own - A4)), wide = innerWidth >= 1000 ? 37 : innerWidth >= 560 ? 25 : 13;
      const top = 133 - wide, home = 12 * Math.floor(own / 12), before = wide > 25 ? 12 : 0;
      const fit = s => Math.min(top - top % 12, Math.max(24, home + 12 * s - before));
      while (shift && fit(shift) === fit(shift - Math.sign(shift))) shift -= Math.sign(shift);
      const from = fit(shift);
      base = home + 12 * shift;
      $('lower').ariaDisabled = String(fit(shift - 1) === from);
      $('higher').ariaDisabled = String(fit(shift + 1) === from);
      if (from !== low || wide !== keys) { low = from; keys = wide; build(); }
      for (const e of $('piano').children) e.classList.toggle('own', +e.dataset.n === own);
      light();
    }
    function build() {
      const whites = Array.from({ length: keys }, (_, i) => low + i).filter(n => !black(n)), w = 100 / whites.length;
      let i = 0;
      $('piano').innerHTML = Array.from({ length: keys }, (_, j) => {
        const n = low + j, b = black(n), letter = '<kbd></kbd>';
        return `<div data-n="${n}" class="${b ? 'black' : 'white'}" style="left:${b ? (i - 0.31) * w : i++ * w}%;width:${b ? 0.62 * w : w}%">${letter}${n % 12 ? '' : `<span>${nameOf(n)}</span>`}</div>`;
      }).join('');
      $('range').textContent = `${nameOf(low)} to ${nameOf(low + keys - 1)}`;
    }
    function light() {
      if (!open) return;
      const on = new Set([...held.values()].map(k => k.n));
      for (const e of $('piano').children) {
        const n = +e.dataset.n, l = LETTERS[n - base];
        e.classList.toggle('on', on.has(n));
        e.firstChild.textContent = l ? l === 'Semicolon' ? ';' : l[3] : '';
      }
    }
    const PARTS = { 1: [], 2: ['song', 'low', 'high'], 3: ['song', 'low', 'middle', 'high'] }, WORDS = { song: '<span class="wide">Whole song</span><span class="thin">Song</span>', ...Object.fromEntries(['Low', 'Middle', 'High'].map(w => [w.toLowerCase(), w + '<span class="wide"> note</span>'])) };
    // The song has changed.
    function update() {
      if (!open) return;
      const n = plan().kinds.length, have = PARTS[n];
      if (part !== 'song' && n > 1 && !have.includes(part)) part = 'high';
      fill($('part'), have.map(p => `<button data-part="${p}" aria-pressed="${p === part}">${WORDS[p]}</button>`).join(''));
      $('partrow').style.visibility = n > 1 ? '' : 'hidden';
      place();
    }
    $('part').onclick = e => { const b = e.target.closest('button'); if (b) { part = b.dataset.part; update(); $('part').querySelector('[aria-pressed=true]').focus(); } };
    const octave = d => { if ($(d < 0 ? 'lower' : 'higher').ariaDisabled !== 'true') { shift += d; place(); } };
    $('lower').onclick = () => octave(-1);
    $('higher').onclick = () => octave(1);

    // The mouse and fingers. A finger that glides plays each key it comes to.
    const under = e => { const k = document.elementFromPoint(e.clientX, e.clientY)?.closest?.('#piano [data-n]'); return k ? +k.dataset.n : null; };
    const fingers = new Map();
    $('piano').addEventListener('pointerdown', e => {
      const n = under(e);
      if (n === null || e.button) return;
      e.preventDefault();
      $('piano').setPointerCapture(e.pointerId);
      fingers.set(e.pointerId, n);
      press('p' + e.pointerId, n);
    });
    $('piano').addEventListener('pointermove', e => {
      if (!fingers.has(e.pointerId)) return;
      const n = under(e);
      if (n === fingers.get(e.pointerId)) return;
      fingers.set(e.pointerId, n);
      if (n === null) release('p' + e.pointerId); else press('p' + e.pointerId, n);
    });
    for (const what of ['pointerup', 'pointercancel']) $('piano').addEventListener(what, e => { fingers.delete(e.pointerId); release('p' + e.pointerId); });

    // The computer's keyboard: the two rows that begin with A and W.
    addEventListener('keydown', e => {
      if (!open || e.ctrlKey || e.altKey || e.metaKey || e.target.matches?.('input[type=text],select')) return;
      if (e.key === 'Escape' && asking) { asking = false; say(); return; }
      const i = LETTERS.indexOf(e.code), o = { KeyZ: -1, KeyX: 1 }[e.code];
      if (i < 0 && !o) return;
      e.preventDefault();
      if (e.repeat) return;
      if (o) octave(o); else press(e.code, base + i);
    });
    addEventListener('keyup', e => release(e.code));
    addEventListener('blur', quiet);
    addEventListener('resize', () => { if (open) { place(); measure(); } });

    // ---- MIDI
    // knobs: the slider (its aria-label) for each knob, by channel and number.
    let midi = null, pedal = false, last = null, asking = false, blocked = false, knobs = {};
    const store = { get: () => { try { return JSON.parse(localStorage.getItem('dream-keys')) || {}; } catch { return {}; } }, set: () => { try { localStorage.setItem('dream-keys', JSON.stringify({ open, knobs })); } catch { /* not kept */ } } };
    const sliders = [...document.querySelectorAll('input[type=range]')], slider = name => sliders.find(e => e.ariaLabel === name);
    const number = id => id.split(':')[1];
    function tags() {
      document.querySelectorAll('.knob').forEach(e => e.remove());
      for (const [id, name] of Object.entries(knobs)) {
        const e = slider(name), label = e?.closest('.row')?.querySelector('span');
        label?.insertAdjacentHTML('beforeend', `<small class="knob">knob ${number(id)}</small>`);
      }
    }
    // What the page says about MIDI, and the buttons that go with it.
    function say() {
      const e = last && slider(knobs[last]), inputs = midi ? [...midi.inputs.values()].filter(i => i.state === 'connected' && !/^midi through/i.test(i.name)) : [];
      const [text, ...buttons] = blocked ? [blocked]
        : !midi ? ['', ['connect', 'Connect MIDI']]
        : asking ? [`Click the slider for knob ${number(last)}`, ...(e ? [['remove', 'Remove']] : []), ['cancel', 'Cancel']]
        : e ? [`Knob ${number(last)}: ${e.ariaLabel}${e.disabled ? ' (off)' : ''}`, ['assign', 'Change']]
        : last ? [`Knob ${number(last)} has no slider`, ['assign', 'Choose slider']]
        : [inputs.length ? 'MIDI: ' + inputs.map(i => i.name).join(', ') : 'No MIDI device found'];
      const m = $('midi').firstElementChild;
      if (m.textContent !== text) m.textContent = m.title = text;
      fill($('midi').lastElementChild, buttons.map(([k, t]) => `<button data-midi="${k}">${t}</button>`).join(''));
      document.body.classList.toggle('asking', asking);
    }
    function message({ data: [status, a, b] }) {
      const what = status & 0xf0, channel = status & 15, id = `m${channel}:${a}`;
      if (what === 0x90 && b) press(id, base + a - 60, (b / 127) ** 1.4);
      else if (what === 0x80 || what === 0x90) release(id);
      else if (what === 0xe0) { bend = ((b << 7 | a) - 8192) / 8192 * 2; for (const s of sources) s.source.detune?.setValueAtTime(bend * 100, 0); }
      else if (what === 0xb0 && a === 64) { pedal = b >= 64; if (!pedal) for (const [id, k] of [...held]) if (k.pedal) release(id); }
      else if (what === 0xb0 && a >= 120) quiet();
      else if (what === 0xb0) {
        last = `${channel}:${a}`;
        const e = slider(knobs[last]);
        if (e && !asking) turn(e, b / 127);
        say();
      }
    }
    async function connect() {
      const local = /(^|\.)localhost$|^127\.|^\[::1\]$|^$/.test(location.hostname);
      try {
        midi = await navigator.requestMIDIAccess();
        const listen = () => { for (const i of midi.inputs.values()) i.onmidimessage = message; say(); };
        midi.onstatechange = listen;
        listen();
      } catch {
        blocked = !local ? 'MIDI is not available on this website' : navigator.requestMIDIAccess ? 'The browser did not allow MIDI' : 'This browser has no MIDI';
        say();
      }
    }
    $('midi').onclick = e => {
      const b = e.target.closest('button')?.dataset.midi;
      if (b === 'connect') connect();
      if (b === 'assign' || b === 'cancel') asking = b === 'assign';
      if (b === 'remove') { delete knobs[last]; asking = false; tags(); store.set(); }
      if (b) say();
    };
    // While a slider is chosen for a knob, a click on a row does not move its
    // slider (the style sheet turns that off).
    function choose(e) {
      const s = asking && e.target.closest?.('.row')?.querySelector('input[type=range]');
      if (!s) return;
      e.preventDefault();
      e.stopPropagation();
      for (const id in knobs) if (knobs[id] === s.ariaLabel) delete knobs[id];
      knobs[last] = s.ariaLabel;
      asking = false;
      tags();
      store.set();
      say();
    }
    document.addEventListener('click', choose, true);
    document.addEventListener('keydown', e => { if (e.key === 'Enter' || e.key === ' ') choose(e); }, true);

    // ---- opening and closing
    // The page leaves room for the keys.
    const measure = () => document.documentElement.style.setProperty('--dock', open ? $('dock').offsetHeight + 'px' : '0px');
    async function show(on) {
      open = on;
      $('dock').hidden = !on;
      document.body.classList.toggle('docked', on);
      $('keys').setAttribute('aria-pressed', String(on));
      if (on) { update(); say(); } else { quiet(); asking = false; }
      measure();
      store.set();
      // The browser asks only once whether the page may use MIDI.
      if (on && !midi && !blocked) {
        const may = await navigator.permissions?.query({ name: 'midi' }).catch(() => null);
        if (may?.state === 'granted') connect();
        else if (may?.state === 'denied' || !navigator.requestMIDIAccess) connect();
      }
    }
    $('keys').onclick = () => show(!open);
    $('shut').onclick = () => { show(false); $('keys').focus(); };
    ({ knobs = {} } = store.get());
    tags();
    if (store.get().open) show(true);
    return { update, busy: () => held.size > 0, press, release, message, get held() { return held; }, get sources() { return sources; }, get base() { return base; }, plan };
  };
})(globalThis);
