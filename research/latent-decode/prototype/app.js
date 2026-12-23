{
  const { REGIONS, MARKS, AXES, fromRegions, fromAxes, clamp, lerp, smooth } = Shapes;
  const $ = (id) => document.getElementById(id);
  const GROUND = "#0a0a0a";
  let look = "rings", drive = "regions", list = "regs", clip = null, at = 0, playing = false, held = null, pins = AXES.map(() => null);
  let ctx = null, node = null, startedAt = 0, cache = new Map(), dirty = true;

  // Readings between moments: each moment's reading is at its middle.
  const between = (rows, t) => {
    const k = clamp(t * 3 - 0.5, 0, rows.length - 1), i = Math.floor(k), f = smooth(k - i), a = rows[i], b = rows[Math.min(rows.length - 1, i + 1)];
    return a.map((v, j) => lerp(v, b[j], f));
  };
  const weights = (t) => (held === null ? between(clip.w, t) : REGIONS.map((_, i) => +(i === held)));
  const axisValues = (t) => between(clip.axes, t).slice(0, 6).map((v, i) => pins[i] ?? v);
  const style = (t) => (drive === "regions" ? fromRegions(weights(t)) : fromAxes(axisValues(t)));
  const redo = () => { cache = new Map(); dirty = true; };

  // The app's own drawing script draws "10 regions". It gets the clip as the app
  // sends it: pieces of 0.1 s, silence after the end, and 58 values a moment.
  const Lines = window.oversampleLineDrawing, RATE = 32000, PIECE = RATE / 10, IDS = window.oversampleLineMarks.MARKS.map((m) => m.id);
  for (const c of TRACKS) c.marks = c.marks.map((m) => IDS.map((id) => m[id] ?? 0));
  // The marks held on the drawing, at most the 2 that it can show at once.
  let added = [];
  function sendSound(el, key, x) {
    Lines.start(el, key, RATE);
    for (let p = 0; p * PIECE < x.length + 12 * PIECE; p++) { const y = new Float32Array(PIECE); y.set(x.subarray(p * PIECE, (p + 1) * PIECE)); Lines.sound(el, p, y); }
  }
  const values = (w, details, marks, only) => [...(only === null ? w : w.map((_, i) => +(i === only))), ...details, ...marks];
  const marksAt = (i) => (added.length ? IDS.map((_, k) => +added.includes(k)) : held === null ? clip.marks[i] : IDS.map(() => 0));
  const sendReadings = () => clip?.sound && Lines.readings($("lines"), 0, Float32Array.from(clip.w.flatMap((w, i) => values(w, clip.details[i], marksAt(i), held))));

  const fit = (c) => {
    const r = Math.min(2, devicePixelRatio || 1), w = c.clientWidth, h = c.clientHeight;
    if (c.width !== Math.round(w * r) || c.height !== Math.round(h * r)) { c.width = Math.round(w * r); c.height = Math.round(h * r); }
    const g = c.getContext("2d"); g.setTransform(r, 0, 0, r, 0, 0); return [g, w, h];
  };

  const strongest = (w) => REGIONS[w.indexOf(Math.max(...w))];

  // The strip: the clip's spectrum, and under it the colour of the strongest region
  // of each moment (or the colour the axes give).
  let stripPic = null;
  function makeStrip() {
    const S = clip.sound, c = document.createElement("canvas"); c.width = S.n; c.height = S.BINS;
    const g = c.getContext("2d"), im = g.createImageData(S.n, S.BINS);
    for (let k = 0; k < S.n; k++) for (let b = 0; b < S.BINS; b++) { const v = 225 * S.spec[k * S.BINS + b] ** 1.5 + 10, i = 4 * ((S.BINS - 1 - b) * S.n + k); im.data[i] = im.data[i + 1] = im.data[i + 2] = v; im.data[i + 3] = 255; }
    g.putImageData(im, 0, 0); stripPic = c;
  }
  function drawStrip() {
    const [g, W, H] = fit($("strip")), band = 14, T = clip.seconds;
    g.fillStyle = GROUND; g.fillRect(0, 0, W, H);
    if (stripPic) g.drawImage(stripPic, 0, 0, W, H - band - 2);
    clip.w.forEach((w, i) => { g.fillStyle = drive === "regions" ? strongest(w).colour : `rgb(${fromAxes(clip.axes[i]).rgb})`; g.fillRect((W * i) / 3 / T, H - band, W / 3 / T + 0.5, band); });
    const x = (W * at) / T; g.fillStyle = "#fff"; g.fillRect(x - 1, 0, 2, H);
  }

  // BirdNET's top 3 at any confidence. The right species often scores very low and a
  // wrong one high, so none is hidden: those under LOW are grey and say "low".
  const LOW = 0.25;
  let shown = null;
  function showMatches(top) {
    if (top === shown) return;
    shown = top;
    [...$("matches").children].forEach((row, i) => {
      const [name, conf] = top[i], low = conf < LOW, [num, bar, tag, text] = row.children;
      row.classList.toggle("low", low);
      num.textContent = conf < 0.01 ? "<0.01" : conf.toFixed(2); bar.firstChild.style.width = `${conf * 100}%`; text.textContent = name; tag.textContent = low ? "low" : "";
    });
  }

  const bars = [], ranges = [], markBars = [];
  function draw() {
    if (drive === "axes") {
      const [g, W, H] = fit($("view"));
      g.fillStyle = GROUND; g.fillRect(0, 0, W, H);
      if (clip?.sound) Draw[look](g, W, H, clip, at, style, cache, GROUND);
      if (cache.size > 400) cache = new Map();
    }
    if (!clip?.sound) return;
    drawStrip();
    const w = between(clip.w, at), p = between(clip.axes, at);
    bars.forEach((b, i) => (b.style.transform = `scaleX(${w[i]})`));
    const m = between(clip.marks, at);
    markBars.forEach((b, i) => (b.style.transform = `scaleX(${clamp(m[i])})`));
    ranges.forEach((r, i) => { if (pins[i] === null) r.value = p[i]; });
    // As under the drawing in the app: the uncommon sound that is furthest out, or the regions.
    const top = m.indexOf(Math.max(...m)), order = w.map((_, i) => i).sort((a, b) => w[b] - w[a]);
    const says = m[top] >= 0.3 ? MARKS[top][0] : w[order[1]] >= 0.25 ? `${REGIONS[order[0]].name}; ${REGIONS[order[1]].name.toLowerCase()}` : REGIONS[order[0]].name;
    if ($("clip").lastChild.textContent !== says) $("clip").lastChild.textContent = says;
    showMatches(clip.matches.reduce((a, c) => (Math.abs(c[0] - at) < Math.abs(a[0] - at) ? c : a))[1]);
    $("strip").setAttribute("aria-valuenow", at.toFixed(1));
  }

  function stop() { if (node) { node.onended = null; node.stop(); node = null; } playing = false; $("play").textContent = "Play"; }
  function play() {
    ctx ??= new AudioContext(); ctx.resume();
    if (at >= clip.seconds - 0.05) at = 0;
    node = new AudioBufferSourceNode(ctx, { buffer: clip.buffer }); node.connect(ctx.destination);
    node.start(0, at); startedAt = ctx.currentTime - at; playing = true; $("play").textContent = "Pause";
    node.onended = () => { node = null; choose((TRACKS.indexOf(clip) + 1) % TRACKS.length, 0, true); };
  }
  function seek(t) { const was = playing; if (was) stop(); at = clamp(t, 0, clip.seconds - 0.01); if (was) play(); dirty = true; }

  async function choose(i, t = 0, go = false) {
    stop(); const c = TRACKS[i]; clip = c; at = t; stripPic = null;
    [...$("clips").children].forEach((b, k) => b.setAttribute("aria-pressed", k === i));
    $("clip").innerHTML = "<div></div><span></span>"; $("clip").firstChild.textContent = c.name;
    if (!c.sound) {
      const bytes = await (await fetch(`clips/${c.id}.mp3`)).arrayBuffer();
      c.buffer = await new OfflineAudioContext(1, 1, 32000).decodeAudioData(bytes);
      c.sound = Sound.measure(c.buffer.getChannelData(0), c.buffer.sampleRate);
    }
    if (clip !== c) return;
    sendSound($("lines"), c.id, c.buffer.getChannelData(0)); sendReadings();
    makeStrip(); redo(); if (go) play();
  }

  function frame() {
    if (playing) { at = clamp(ctx.currentTime - (ctx.outputLatency || 0) - startedAt, 0, clip.seconds - 0.001); dirty = true; }
    if (dirty) { dirty = false; draw(); }
    if (drive === "regions" && clip?.sound) Lines.frame($("lines"), at, look);
    requestAnimationFrame(frame);
  }

  // Controls
  const press = (box, v) => [...box.querySelectorAll("button")].forEach((b) => b.setAttribute("aria-pressed", b.dataset.v === v));
  function sync() {
    press($("looks"), look); press($("drives"), drive);
    $("regs").hidden = drive !== "regions" || list !== "regs"; $("marks").hidden = drive !== "regions" || list !== "marks"; $("axes").hidden = drive !== "axes";
    [...$("sideHead").children].forEach((b) => { if (b.dataset.v) { b.hidden = drive !== "regions"; b.setAttribute("aria-pressed", b.dataset.v === list); } });
    $("lines").hidden = drive !== "regions"; $("view").hidden = drive === "regions"; sendReadings();
    [...$("axes").children].forEach((d, i) => d.classList.toggle("held", pins[i] !== null));
    [...$("regs").children].forEach((b, i) => b.setAttribute("aria-pressed", i === held));
    [...$("marks").children].forEach((b, i) => b.setAttribute("aria-pressed", added.includes(i)));
    $("free").hidden = drive === "regions" ? held === null && !added.length : pins.every((p) => p === null);
    redo();
  }
  $("looks").onclick = (e) => { if (e.target.dataset.v) { look = e.target.dataset.v; sync(); } };
  $("drives").onclick = (e) => { if (e.target.dataset.v) { drive = e.target.dataset.v; sync(); } };
  $("sideHead").onclick = (e) => { if (e.target.dataset.v) { list = e.target.dataset.v; sync(); } };
  $("free").onclick = () => { held = null; added = []; pins = pins.map(() => null); sync(); };
  $("play").onclick = () => { if (!clip?.sound) return; playing ? stop() : play(); dirty = true; };
  const strip = $("strip"), toTime = (e) => { const r = strip.getBoundingClientRect(); return ((e.clientX - r.left) / r.width) * clip.seconds; };
  strip.onpointerdown = (e) => { strip.setPointerCapture(e.pointerId); seek(toTime(e)); };
  strip.onpointermove = (e) => {
    if (e.buttons) seek(toTime(e));
    if (!clip) return;
    const t = clamp(toTime(e), 0, clip.seconds - 0.01), w = clip.w[Math.min(clip.w.length - 1, Math.floor(t * 3))];
    strip.title = `${t.toFixed(1)} s${drive === "regions" ? `: ${strongest(w).name}` : ""}`;
  };
  strip.onkeydown = (e) => { const d = { ArrowLeft: -1 / 3, ArrowRight: 1 / 3 }[e.key]; if (d) { e.preventDefault(); seek(at + d); } };
  addEventListener("keydown", (e) => { if (e.key === " " && !/BUTTON|INPUT/.test(e.target.tagName)) { e.preventDefault(); $("play").click(); } });
  new ResizeObserver(() => (dirty = true)).observe($("view"));

  TRACKS.forEach((c, i) => { const b = document.createElement("button"); b.textContent = c.name; b.onclick = () => choose(i, 0, true); $("clips").append(b); });
  REGIONS.forEach((r, i) => {
    const b = document.createElement("button"); b.className = "reg"; b.title = `Hold the drawing on ${r.name}`;
    b.innerHTML = `<canvas></canvas><span>${r.name}<span class="meter"><i style="background:${r.colour}"></i></span></span>`;
    b.onclick = () => { held = held === i ? null : i; sync(); };
    $("regs").append(b); bars.push(b.querySelector("i"));
  });
  // The uncommon sounds. shapes.webp has a picture of each, in the same order.
  MARKS.forEach(([name, drawn], i) => {
    const pic = `<i class="pic" style="background-position:${(i % 7) * (100 / 6)}% ${Math.floor(i / 7) * (100 / 3)}%"></i>`;
    const b = document.createElement("button"); b.className = "mark"; b.title = `Add this shape: ${drawn}`;
    b.innerHTML = `${pic}<span>${name}<span class="meter"><i></i></span></span>`;
    b.onclick = () => { added = added.includes(i) ? added.filter((k) => k !== i) : [...added, i].slice(-2); sync(); };
    $("marks").append(b); markBars.push(b.querySelector(".meter i"));
    const d = document.createElement("div"); d.innerHTML = `${pic}<b>${name}</b><span>${drawn[0].toUpperCase()}${drawn.slice(1)}</span>`; $("shapes").append(d);
  });
  AXES.forEach((a, i) => {
    const d = document.createElement("div"); d.className = "axis";
    d.innerHTML = `<div><label for="ax${i}">${a.low}</label><span>${a.high}</span></div><input id="ax${i}" type="range" min="0" max="1" step="0.001" title="Drag to hold this axis"><div class="ends"><span>${a.lowDrawn}</span><b>Held</b><span>${a.highDrawn}</span></div>`;
    const r = d.querySelector("input"); r.oninput = () => { pins[i] = +r.value; sync(); }; $("axes").append(d); ranges.push(r);
  });
  // Each region's own drawing, of a made-up sound of its kind.
  function tiles() {
    const TAU = 2 * Math.PI, noise = (i) => frac(Math.sin(i * 127.1) * 43758.5453) * 2 - 1, frac = (x) => x - Math.floor(x);
    const every = (t, gap, long) => Math.exp(-(t % gap) / long), tone = (t, f) => Math.sin(TAU * f * t), low = (t) => tone(t, 130) + 0.8 * tone(t, 270) + 0.5 * tone(t, 610);
    const SOUNDS = {
      insects: (t) => tone(t, 5200) * Math.max(0.05, Math.sin(TAU * 12 * t)), music: (t) => [262, 330, 392, 524, 784].reduce((a, f, i) => a + tone(t, f) / (1 + i), 0) / 2,
      rain: (t, i) => 0.03 * noise(i) + noise(i) * every(t + 0.013, 0.041, 0.002) * frac(Math.floor((t + 0.013) / 0.041) * 0.618), rumble: (t) => low(t) / 2,
      clicks: (t, i) => 0.01 * noise(i) + noise(i) * every(t, 0.055, 0.003) * frac(0.3 + Math.floor(t / 0.055) * 0.618), motors: (t, i) => (low(t) + 0.4 * noise(i)) * every(t, 1 / 36, 0.006),
      dawn: (t) => tone(t, 2600 + 500 * Math.sin(TAU * 9 * t)) * Math.max(0, Math.sin(TAU * 6 * t)) + tone(t, 5200) * Math.max(0, Math.sin(TAU * 9 * t + 2)), calls: (t) => tone(t, 700 + 1500 * t) * Math.max(0, Math.sin(TAU * 4 * (t - 0.05))),
      crowd: (t, i) => low(t) * (0.5 + 0.5 * Math.sin(TAU * 7 * t)) + 0.4 * noise(i) * Math.max(0, Math.sin(TAU * 11 * t + 1)), quiet: (t, i) => 0.02 * noise(i),
    };
    const el = document.createElement("div"); el.style.cssText = "position:absolute;left:-999px;width:160px;height:160px"; document.body.append(el);
    document.querySelectorAll(".reg canvas").forEach((c, k) => {
      const [g, W, H] = fit(c), r = c.width / W, wide = 96;
      sendSound(el, k, Float32Array.from({ length: RATE / 2 }, (_, i) => 0.4 * SOUNDS[REGIONS[k].id](i / RATE, i)));
      Lines.readings(el, 0, Float32Array.from([0, 1, 2].flatMap(() => values(REGIONS, Array(22).fill(0), IDS.map(() => 0), k))));
      // In the first third of a second there are no older rings.
      const scale = (r * W) / wide * 2, from = ((160 - wide) / 2) * scale, top = (160 - (wide * H) / W) / 2 * scale;
      g.clearRect(0, 0, W, H); g.drawImage(Lines.picture(el, 0.32, "rings", scale), from, top, wide * scale, ((wide * H) / W) * scale, 0, 0, W, H);
    });
    Lines.dispose(el); el.remove();
  }
  // From batchi/research/latent-decode/alter.txt, last table, last column.
  const MOVES = [["12 dB louder", 0], ["12 dB quieter", 0], ["1.5 times faster", 0.48], ["1.5 times slower", 0.64], ["Echo of 1.2 s", 0.59], ["Played backwards", 0.82], ["Half an octave higher", 0.88], ["Half an octave lower", 0.93], ["Noise as loud as the sound", 1.03], ["A different recording", 2.02]];
  $("moves").innerHTML = MOVES.map(([n, v]) => `<div class="row"><b>${n}</b><i style="width:${(v / 2.02) * 100}%"></i><span>${v.toFixed(2)}\u00a0SD</span></div>`).join("");
  $("words").innerHTML = REGIONS.map((r) => `<tr><td style="--c:${r.colour}">${r.name}</td><td>${r.typical}</td><td>${r.drawn}</td></tr>`).join("");
  for (const c of TRACKS) {
    const li = document.createElement("li"), a = document.createElement("a"), m = /licenses\/([a-z-]+)\/([\d.]+)/.exec(c.licence);
    a.href = c.url; a.textContent = `${c.name}, ${c.source}`; li.append(a, `, ${c.by}, ${m ? `CC ${m[1].toUpperCase()} ${m[2]}`.replaceAll(" ", "\u00a0").replaceAll("-", "\u2011") : c.licence}`); $("credits").append(li);
  }
  $("matches").innerHTML = '<div class="match"><span></span><i><b></b></i><em></em><span></span></div>'.repeat(3);
  sync(); tiles(); choose(TRACKS.findIndex((c) => c.id === "cricket"), 6); frame();
  // For checking the drawings at fixed times.
  window.__proto = { draw, seek, choose, set: (l, d) => { look = l; drive = d; sync(); } };
}
