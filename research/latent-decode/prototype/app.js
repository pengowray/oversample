{
  const { REGIONS, AXES, fromRegions, fromAxes, clamp, lerp, smooth } = Shapes;
  const $ = (id) => document.getElementById(id);
  const GROUND = "#0a0a0a";
  let look = "rings", drive = "regions", clip = null, at = 0, playing = false, held = null, pins = AXES.map(() => null);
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

  const bars = [], ranges = [];
  function draw() {
    const [g, W, H] = fit($("view"));
    g.fillStyle = GROUND; g.fillRect(0, 0, W, H);
    if (!clip?.sound) return;
    Draw[look](g, W, H, clip, at, style, cache, GROUND);
    if (cache.size > 400) cache = new Map();
    drawStrip();
    const w = between(clip.w, at), p = between(clip.axes, at);
    bars.forEach((b, i) => (b.style.transform = `scaleX(${w[i]})`));
    ranges.forEach((r, i) => { if (pins[i] === null) r.value = p[i]; });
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
    $("clip").textContent = c.name;
    if (!c.sound) {
      const bytes = await (await fetch(`clips/${c.id}.mp3`)).arrayBuffer();
      c.buffer = await new OfflineAudioContext(1, 1, 32000).decodeAudioData(bytes);
      c.sound = Sound.measure(c.buffer.getChannelData(0), c.buffer.sampleRate);
    }
    if (clip !== c) return;
    makeStrip(); redo(); if (go) play();
  }

  function frame() {
    if (playing) { at = clamp(ctx.currentTime - (ctx.outputLatency || 0) - startedAt, 0, clip.seconds - 0.001); dirty = true; }
    if (dirty) { dirty = false; draw(); }
    requestAnimationFrame(frame);
  }

  // Controls
  const press = (box, v) => [...box.querySelectorAll("button")].forEach((b) => b.setAttribute("aria-pressed", b.dataset.v === v));
  function sync() {
    press($("looks"), look); press($("drives"), drive);
    $("regs").hidden = drive !== "regions"; $("regs").style.display = drive === "regions" ? "" : "none"; $("axes").hidden = drive !== "axes";
    $("sideName").textContent = drive === "axes" ? "Axes now" : held === null ? "Regions now" : `Drawing held on ${REGIONS[held].name}`;
    [...$("axes").children].forEach((d, i) => d.classList.toggle("held", pins[i] !== null));
    [...$("regs").children].forEach((b, i) => b.setAttribute("aria-pressed", i === held));
    $("free").hidden = drive === "regions" ? held === null : pins.every((p) => p === null);
    redo();
  }
  $("looks").onclick = (e) => { if (e.target.dataset.v) { look = e.target.dataset.v; sync(); } };
  $("drives").onclick = (e) => { if (e.target.dataset.v) { drive = e.target.dataset.v; sync(); } };
  $("free").onclick = () => { held = null; pins = pins.map(() => null); sync(); };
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
  AXES.forEach((a, i) => {
    const d = document.createElement("div"); d.className = "axis";
    d.innerHTML = `<div><label for="ax${i}">${a.low}</label><span>${a.high}</span></div><input id="ax${i}" type="range" min="0" max="1" step="0.001" title="Drag to hold this axis"><div class="ends"><span>${a.lowDrawn}</span><b>Held</b><span>${a.highDrawn}</span></div>`;
    const r = d.querySelector("input"); r.oninput = () => { pins[i] = +r.value; sync(); }; $("axes").append(d); ranges.push(r);
  });
  // Each region's own drawing, with a plain loud sound.
  function tiles() {
    document.querySelectorAll(".reg canvas").forEach((c, i) => {
      const [g, W, H] = fit(c), w = REGIONS.map((_, k) => +(k === i)), st = fromRegions(w), a = { loud: 0.75, pitch: 0.5 };
      g.clearRect(0, 0, W, H); g.translate(W / 2, H / 2); g.lineJoin = "round"; g.strokeStyle = `rgb(${st.rgb})`;
      g.lineWidth = Math.max(0.9, st.width * 0.55); if (st.dots > 0.5) { g.setLineDash([0.3, 3.2]); g.lineCap = "round"; }
      for (let s = 0; s < st.strands; s++) { g.beginPath(); for (let k = 0; k <= 400; k++) { const u = k / 400, r = 14.5 * (1 + 0.42 * st.f(u, s, 5, 0.4, a)), q = 2 * Math.PI * u + Math.PI / 2; g.lineTo(Math.cos(q) * r, Math.sin(q) * r); } g.stroke(); }
      g.setLineDash([]);
    });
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
  sync(); tiles(); choose(3, 6); frame();
  // For checking the drawings at fixed times.
  window.__proto = { draw, seek, choose, set: (l, d) => { look = l; drive = d; sync(); } };
}
