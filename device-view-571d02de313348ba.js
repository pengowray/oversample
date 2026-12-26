// Draws the recorders and microphones of js/device-models-*.js: solid parts in
// their own colours, with a line along every edge, on a clear background.
//
//   oversampleDevices.has(id)               whether there is a drawing
//   oversampleDevices.hasMic(id)            whether its microphone can be marked:
//                                           the drawing says where it is, in `mic`
//                                           or `mics` ([x, y, z, radius] in mm)
//   oversampleDevices.mount(host, id, mark) draws it in `host`, an element that
//                                           holds one canvas. The host gets the
//                                           device's shape, as large as its CSS
//                                           max-width and max-height (in px)
//                                           allow. Dragging or the left and right
//                                           arrow keys turn the device, and it
//                                           turns back when let go. A drag is not
//                                           a click. With `mark`, a ring and a
//                                           label show where its microphone is
//   oversampleDevices.unmount(host)
//   oversampleDevices.paint(canvas, id, view) one still picture that fills the
//                                           canvas; view is { yaw, pitch } in
//                                           degrees
//
// A device keeps its size while it turns. The canvas grows past the host's edges
// for as long as the device is turned, over whatever is beside it.
//
// One WebGL canvas draws for all of them and is copied to each 2D canvas, so
// any number can be on the page. Without WebGL 2 the canvas is hidden.
//
// Edges come from the picture itself: the first pass writes each pixel's
// colour, normal, part number and depth, and the second draws a line where
// neighbours differ. It works at three times the final size and is averaged
// down, which smooths the lines.
(function () {
  const SCALE = 3; // drawing pixels per canvas pixel, each way
  const MAX_SIDE = 2600; // drawing pixels: a large picture gets a smaller SCALE
  const DISTANCE = 5; // from the camera to the device's middle, in device radii
  const FILL = 0.94; // how much of the picture the device fills
  const TURN = 0.6; // degrees turned per pixel dragged
  const KEY_TURN = 15; // degrees turned per arrow key
  const PITCH_LIMIT = 80;
  const SETTLE_MS = 450;
  const DRAG_PX = 4; // a shorter move of the pointer is a click
  const RAD = Math.PI / 180;
  const FLOATS = 13; // position 3, normal 3, colour 3, part, material, uv 2

  const SOLID_VS = `#version 300 es
  uniform mat4 mvp; uniform mat3 turn;
  layout(location=0) in vec3 pos; layout(location=1) in vec3 nor; layout(location=2) in vec3 col;
  layout(location=3) in vec2 aux; layout(location=4) in vec2 uv;
  out vec3 n; out vec3 c; flat out float part; flat out float mat; out vec2 st;
  void main() { n = turn * nor; c = col; part = aux.x; mat = aux.y; st = uv; gl_Position = mvp * vec4(pos, 1.); }`;
  const SOLID_FS = `#version 300 es
  precision highp float;
  uniform bool glassPass;
  in vec3 n; in vec3 c; flat in float part; flat in float mat; in vec2 st;
  layout(location=0) out vec4 outCol; layout(location=1) out vec4 outNor;
  float hash(vec2 p) { return fract(sin(dot(p, vec2(12.9898, 78.233))) * 43758.5453); }
  void main() {
    vec3 N = normalize(n);
    if (!gl_FrontFacing) N = -N;
    int m = int(mat + .5);
    if (glassPass != (m == 6)) discard;
    // Main light from in front and above, a weak one from the right.
    float key = max(0., dot(N, normalize(vec3(-.12, .50, .86))));
    float side = max(0., dot(N, normalize(vec3(.95, .1, .2))));
    float sky = .5 + .5 * N.y;
    float light = .30 + .72 * key + .06 * side + .10 * sky;
    vec3 k = c;
    if (m == 1) {
      // Metal: bands of light and dark that follow the surface's direction.
      float r = reflect(vec3(0., 0., -1.), N).y;
      float band = .55 + .5 * smoothstep(-.25, .45, r) - .35 * smoothstep(.6, .95, r) + .15 * smoothstep(-.5, -.95, r);
      light = mix(light, band * 1.12, .65);
    } else if (m == 2) light = .72 + .36 * key;
    else if (m == 3) light = 1.;
    else if (m == 4) {
      vec2 g = abs(fract(st * mat2(.7, .7, -.7, .7) / 1.5) - .5);
      vec2 w = fwidth(st) * .8 + .02;
      float wires = max(smoothstep(.32 - w.x, .32 + w.x, g.x), smoothstep(.32 - w.y, .32 + w.y, g.y));
      k *= mix(.55, 1.15, wires);
    } else if (m == 5) k *= .8 + .4 * hash(floor(st * 1.6));
    vec3 lit = k * light;
    // A soft highlight on plastic.
    float shine = pow(max(0., dot(N, normalize(vec3(-.3, .45, 1.)))), 24.);
    if (m == 0) lit += .10 * shine;
    if (m == 1) lit += .18 * shine;
    if (m == 6) {
      float rim = 1. - abs(N.z);
      // Two slanting streaks of light, as clear plastic is usually drawn.
      float slant = dot(st, vec2(.77, -.64));
      float streak = smoothstep(-150., -146., slant) - smoothstep(-104., -100., slant) + smoothstep(-88., -84., slant) - smoothstep(-76., -72., slant);
      outCol = vec4(c * (.75 + .3 * key), .16 + .4 * rim * rim * rim + .13 * streak);
      outNor = vec4(0.);
      return;
    }
    // Printing has a negative part number, and alpha .5 says so to the next pass.
    outCol = vec4(min(lit, 1.), part < 0. ? .5 : 1.);
    outNor = vec4(N * .5 + .5, abs(part) / 255.);
  }`;
  const FULL_VS = `#version 300 es
  void main() { vec2 p = vec2(gl_VertexID & 1, gl_VertexID >> 1) * 4. - 1.; gl_Position = vec4(p, 0., 1.); }`;
  const LINE_FS = `#version 300 es
  precision highp float;
  uniform sampler2D col, nor, depth; uniform float reach, zNear, zFar; uniform bool glassOnly;
  out vec4 o;
  float dist(ivec2 p) { float z = texelFetch(depth, p, 0).r * 2. - 1.; return 2. * zNear * zFar / (zFar + zNear - z * (zFar - zNear)); }
  // Light lines on dark parts, dark lines on light ones.
  vec3 lineFor(vec3 c, bool outside) {
    float l = dot(c, vec3(.3, .59, .11));
    vec3 pale = mix(c, vec3(.80, .83, .87), outside ? .78 : .42), dark = c * .34;
    return outside ? pale : mix(pale, dark, smoothstep(.26, .40, l));
  }
  void main() {
    ivec2 p = ivec2(gl_FragCoord.xy), size = textureSize(col, 0);
    vec4 c0 = texelFetch(col, p, 0), n0 = texelFetch(nor, p, 0);
    float d0 = dist(p), z0 = texelFetch(depth, p, 0).r;
    bool solid0 = n0.a > 0.;
    float hit = 0., nearest = 1e9; vec3 from = c0.rgb; bool outside = false;
    for (int i = 0; i < 8; i++) {
      float a = float(i) * .7853982;
      ivec2 step = ivec2(round(vec2(cos(a), sin(a)) * reach));
      ivec2 q = clamp(p + step, ivec2(0), size - 1), r = clamp(p - step, ivec2(0), size - 1);
      vec4 n1 = texelFetch(nor, q, 0);
      bool solid1 = n1.a > 0.;
      if (!solid0 && !solid1) continue;
      bool edge = false;
      if (solid0 != solid1) { edge = true; outside = true; }
      else if (abs(n0.a - n1.a) > .001 && c0.a > .9 && texelFetch(col, q, 0).a > .9) edge = true;
      else {
        vec3 A = normalize(n0.xyz * 2. - 1.), B = normalize(n1.xyz * 2. - 1.);
        if (dot(A, B) < .74) edge = true;
        // A step in depth: a flat face changes evenly from pixel to pixel.
        float z1 = texelFetch(depth, q, 0).r, z2 = texelFetch(depth, r, 0).r;
        float bendMm = abs(z1 + z2 - 2. * z0) * d0 * d0 * (zFar - zNear) / (zNear * zFar);
        if (texelFetch(nor, r, 0).a > 0. && bendMm > .011 * d0) edge = true;
      }
      if (edge) {
        hit += 1.;
        float d1 = solid1 ? dist(q) : 1e8, mine = solid0 ? d0 : 1e8;
        if (min(d1, mine) < nearest) { nearest = min(d1, mine); from = d1 < mine ? texelFetch(col, q, 0).rgb : c0.rgb; }
      }
    }
    vec4 base = solid0 ? vec4(c0.rgb, 1.) : vec4(0.);
    if (hit > 0.) base = vec4(lineFor(from, outside), 1.);
    o = base;
  }`;
  const SHRINK_FS = `#version 300 es
  precision highp float;
  uniform sampler2D src; uniform int n; out vec4 o;
  void main() {
    ivec2 p = ivec2(gl_FragCoord.xy) * n; vec4 s = vec4(0.);
    for (int y = 0; y < n; y++) for (int x = 0; x < n; x++) s += texelFetch(src, p + ivec2(x, y), 0);
    o = s / float(n * n);
  }`;

  let G = null; // the shared WebGL state, or false when there is none
  function setup() {
    if (G !== null) return G;
    const canvas = document.createElement("canvas");
    const gl = canvas.getContext("webgl2", { alpha: true, premultipliedAlpha: true, antialias: false });
    if (!gl) return (G = false);
    const program = (vs, fs) => {
      const p = gl.createProgram();
      for (const [type, src] of [[gl.VERTEX_SHADER, vs], [gl.FRAGMENT_SHADER, fs]]) {
        const s = gl.createShader(type);
        gl.shaderSource(s, src); gl.compileShader(s);
        if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) console.error("device drawing:", gl.getShaderInfoLog(s));
        gl.attachShader(p, s);
      }
      gl.linkProgram(p);
      return new Proxy({}, { get: (_, name) => (name === "program" ? p : gl.getUniformLocation(p, name)) });
    };
    G = { canvas, gl, solid: program(SOLID_VS, SOLID_FS), line: program(FULL_VS, LINE_FS), shrink: program(FULL_VS, SHRINK_FS), empty: gl.createVertexArray(), models: new Map(), w: 0, h: 0 };
    canvas.addEventListener("webglcontextlost", (e) => { e.preventDefault(); G = null; });
    return G;
  }
  // The textures each pass draws into, at w x h drawing pixels.
  function targets(g, w, h) {
    if (g.w === w && g.h === h) return;
    const { gl } = g;
    for (const t of ["col", "nor", "depth", "lines"]) if (g[t]) gl.deleteTexture(g[t]);
    for (const f of ["first", "second"]) if (g[f]) gl.deleteFramebuffer(g[f]);
    const tex = (inner, format, type) => {
      const t = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, t);
      gl.texImage2D(gl.TEXTURE_2D, 0, inner, w, h, 0, format, type, null);
      for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, gl.NEAREST], [gl.TEXTURE_MAG_FILTER, gl.NEAREST], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]]) gl.texParameteri(gl.TEXTURE_2D, k, v);
      return t;
    };
    g.col = tex(gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE);
    g.nor = tex(gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE);
    g.depth = tex(gl.DEPTH_COMPONENT24, gl.DEPTH_COMPONENT, gl.UNSIGNED_INT);
    g.lines = tex(gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE);
    g.first = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, g.first);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, g.col, 0);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT1, gl.TEXTURE_2D, g.nor, 0);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.TEXTURE_2D, g.depth, 0);
    gl.drawBuffers([gl.COLOR_ATTACHMENT0, gl.COLOR_ATTACHMENT1]);
    g.second = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, g.second);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, g.lines, 0);
    g.w = w; g.h = h;
  }
  function model(g, id) {
    let m = g.models.get(id);
    if (m) return m;
    const def = window.oversampleDeviceModels[id];
    if (!def) return null;
    const { gl } = g, device = new window.oversampleDeviceKit.Device();
    def.build(device);
    const data = device.bake(), [lo, hi] = device.bounds();
    const vao = gl.createVertexArray();
    gl.bindVertexArray(vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
    [[0, 3, 0], [1, 3, 3], [2, 3, 6], [3, 2, 9], [4, 2, 11]].forEach(([loc, size, at]) => {
      gl.enableVertexAttribArray(loc);
      gl.vertexAttribPointer(loc, size, gl.FLOAT, false, FLOATS * 4, at * 4);
    });
    const middle = lo.map((v, k) => (v + hi[k]) / 2), points = [];
    for (let i = 0; i < data.length; i += FLOATS * 7) points.push([data[i] - middle[0], data[i + 1] - middle[1], data[i + 2] - middle[2]]);
    m = { vao, count: data.length / FLOATS, middle, points, radius: Math.max(...points.map((p) => Math.hypot(...p))) * 1.02, glass: device.parts.some((p) => p.mat === 6), view: { yaw: 25, pitch: 14, ...def.view }, bounds: [lo, hi] };
    g.models.set(id, m);
    return m;
  }
  // The rotation for a view, as rows. Positive yaw shows the left side (-x), positive
  // pitch the top. `roll` leans the picture.
  function rotation({ yaw, pitch, roll = 0 }) {
    const [cy, sy, cp, sp, cr, sr] = [Math.cos(yaw * RAD), Math.sin(yaw * RAD), Math.cos(pitch * RAD), Math.sin(pitch * RAD), Math.cos(roll * RAD), Math.sin(roll * RAD)];
    const a = [[cy, 0, sy], [0, 1, 0], [-sy, 0, cy]], b = [[1, 0, 0], [0, cp, -sp], [0, sp, cp]], c = [[cr, -sr, 0], [sr, cr, 0], [0, 0, 1]];
    const mul = (p, q) => p.map((r) => [0, 1, 2].map((j) => r[0] * q[0][j] + r[1] * q[1][j] + r[2] * q[2][j]));
    return mul(c, mul(b, a));
  }
  // The part of the picture the device takes up in this view: its middle and its
  // width and height, as seen from DISTANCE and divided by the depth.
  function extent(m, view) {
    const R = rotation(view), far = m.radius * DISTANCE;
    let [x0, x1, y0, y1] = [1e9, -1e9, 1e9, -1e9];
    for (const p of m.points) {
      const [x, y, z] = R.map((r) => r[0] * p[0] + r[1] * p[1] + r[2] * p[2]), sx = x / (far - z), sy = y / (far - z);
      if (sx < x0) x0 = sx; if (sx > x1) x1 = sx; if (sy < y0) y0 = sy; if (sy > y1) y1 = sy;
    }
    return { x: (x0 + x1) / 2, y: (y0 + y1) / 2, w: x1 - x0, h: y1 - y0 };
  }
  // Pixels per unit of `extent`, to fill W x H.
  const zoomFor = (e, W, H) => FILL * Math.min(W / e.w, H / e.h);
  // Draws at W x H, with the point `at` of the picture in the middle.
  function render(g, m, view, W, H, zoom, at) {
    const { gl } = g, n = Math.max(1, Math.min(SCALE, Math.floor(MAX_SIDE / Math.max(W, H)))), w = W * n, h = H * n;
    if (g.canvas.width < W || g.canvas.height < H) { g.canvas.width = Math.max(W, g.canvas.width); g.canvas.height = Math.max(H, g.canvas.height); }
    targets(g, w, h);
    const R = rotation(view), far = m.radius * DISTANCE, zn = far - m.radius, zf = far + m.radius;
    const T = [0, 1, 2].map((i) => -(R[i][0] * m.middle[0] + R[i][1] * m.middle[1] + R[i][2] * m.middle[2]));
    T[2] -= far;
    const px = (2 * zoom) / W, py = (2 * zoom) / H, mvp = [];
    for (let j = 0; j < 4; j++) {
      const c = j < 3 ? [R[0][j], R[1][j], R[2][j], 0] : [...T, 1];
      mvp.push(px * (c[0] + at.x * c[2]), py * (c[1] + at.y * c[2]), ((zf + zn) * c[2] + 2 * zf * zn * c[3]) / (zn - zf), -c[2]);
    }
    gl.bindFramebuffer(gl.FRAMEBUFFER, g.first);
    gl.viewport(0, 0, w, h);
    gl.clearColor(0, 0, 0, 0); gl.clearDepth(1);
    gl.enable(gl.DEPTH_TEST); gl.depthMask(true); gl.disable(gl.BLEND); gl.disable(gl.CULL_FACE);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    const solid = (glass) => {
      gl.useProgram(g.solid.program);
      gl.uniformMatrix4fv(g.solid.mvp, false, mvp);
      gl.uniformMatrix3fv(g.solid.turn, false, [R[0][0], R[1][0], R[2][0], R[0][1], R[1][1], R[2][1], R[0][2], R[1][2], R[2][2]]);
      gl.uniform1i(g.solid.glassPass, glass);
      gl.bindVertexArray(m.vao);
      gl.drawArrays(gl.TRIANGLES, 0, m.count);
    };
    solid(false);
    gl.bindFramebuffer(gl.FRAMEBUFFER, g.second);
    gl.disable(gl.DEPTH_TEST);
    gl.useProgram(g.line.program);
    ["col", "nor", "depth"].forEach((t, i) => { gl.activeTexture(gl.TEXTURE0 + i); gl.bindTexture(gl.TEXTURE_2D, g[t]); gl.uniform1i(g.line[t], i); });
    const dpr = Math.max(1, Math.min(2, window.devicePixelRatio || 1));
    gl.uniform1f(g.line.reach, Math.max(1, 0.5 * n * dpr * (view.line || 1)));
    gl.uniform1f(g.line.zNear, zn); gl.uniform1f(g.line.zFar, zf);
    gl.bindVertexArray(g.empty);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    if (m.glass) {
      // Clear plastic goes over the lines, hidden where a solid part is nearer.
      gl.activeTexture(gl.TEXTURE2); gl.bindTexture(gl.TEXTURE_2D, null);
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.TEXTURE_2D, g.depth, 0);
      gl.enable(gl.DEPTH_TEST); gl.depthMask(false);
      gl.enable(gl.BLEND); gl.blendFuncSeparate(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA, gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
      solid(true);
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.TEXTURE_2D, null, 0);
      gl.disable(gl.BLEND); gl.disable(gl.DEPTH_TEST); gl.depthMask(true);
    }
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.viewport(0, 0, W, H);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.useProgram(g.shrink.program);
    gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, g.lines);
    gl.uniform1i(g.shrink.src, 0); gl.uniform1i(g.shrink.n, n);
    gl.bindVertexArray(g.empty);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }
  function copy(g, canvas) {
    const { width: W, height: H } = canvas, ctx = canvas.getContext("2d");
    ctx.clearRect(0, 0, W, H);
    ctx.drawImage(g.canvas, 0, g.canvas.height - H, W, H, 0, 0, W, H);
  }
  function paint(canvas, id, view) {
    const g = setup(), m = g && model(g, id);
    if (!m) { canvas.style.display = "none"; return false; }
    const { width: W, height: H } = canvas, turned = { ...m.view, ...view }, now = extent(m, turned);
    render(g, m, turned, W, H, Math.min(zoomFor(now, W, H), zoomFor(extent(m, m.view), W, H)), now);
    copy(g, canvas);
    return true;
  }

  // Rings around the microphones of `m`, added to `host`, and one label. Returns a
  // function that moves them to where the microphones are when the device is turned
  // to `view`, and one that takes them away. `size` and `at` are as in mount().
  const RING_LEAST = 9, LABEL_GAP = 5; // CSS pixels
  function markMics(host, canvas, id, m) {
    const { mic, mics = [mic] } = window.oversampleDeviceModels[id];
    const add = (name, text = "") => { const el = document.createElement("div"); el.className = name; el.textContent = text; host.append(el); return el; };
    const rings = mics.map(() => add("device-mic-ring")), label = add("device-mic-label", mics.length > 1 || !mic ? "Microphones" : "Microphone");
    const places = (view, size, at) => {
      const R = rotation(view), far = m.radius * DISTANCE;
      return mics.map(([x, y, z, r]) => {
        const p = [x, y, z].map((v, k) => v - m.middle[k]), [a, b, c] = R.map((q) => q[0] * p[0] + q[1] * p[1] + q[2] * p[2]);
        return { x: size.W / 2 + (a / (far - c) - at.x) * size.zoom, y: size.H / 2 - (b / (far - c) - at.y) * size.zoom, r: Math.max(RING_LEAST, (r * size.zoom) / (far - c)) };
      });
    };
    // Where the label goes, measured from the first ring: of the places beside, above
    // and below the rings that are inside the figure, the one that covers the least
    // of the device. It stays there while the device turns.
    let offset = null, placedAt = 0; // the figure's width at rest when it was placed
    const placeLabel = (now, size) => {
      const w = label.offsetWidth, h = label.offsetHeight, area = host.parentElement.getBoundingClientRect(), box = host.getBoundingClientRect();
      const least = (k, s) => Math.min(...now.map((q) => q[k] + s * q.r)), most = (k) => Math.max(...now.map((q) => q[k] + q.r));
      const [x0, x1, y0, y1] = [least("x", -1), most("x"), least("y", -1), most("y")], left = area.left - box.left, right = area.right - box.left, top = area.top - box.top;
      const across = Math.max(left, Math.min(right - w, (x0 + x1 - w) / 2)), beside = (y0 + y1 - h) / 2;
      const spots = [[x1 + LABEL_GAP, beside], [x0 - LABEL_GAP - w, beside], [across, y0 - 2 - h], [across, y1 + 2]].filter(([x, y]) => x >= left && x + w <= right && y >= top && y + h <= size.H);
      const scale = canvas.width / size.W, { data } = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height);
      const covered = ([left, top]) => {
        let n = 0;
        for (let y = Math.max(0, top); y < top + h; y += 2) for (let x = Math.max(0, left); x < Math.min(size.W, left + w); x += 2) if (data[4 * (Math.floor(y * scale) * canvas.width + Math.floor(x * scale)) + 3]) n++;
        return n;
      };
      const best = spots.map((s) => [covered(s), s]).sort((a, b) => a[0] - b[0])[0]?.[1] ?? [across, y0 - 2 - h];
      offset = [best[0] - now[0].x, best[1] - now[0].y];
    };
    return {
      move(view, size, at, rests) {
        const now = places(view, size, at);
        now.forEach(({ x, y, r }, i) => Object.assign(rings[i].style, { left: x - r + "px", top: y - r + "px", width: 2 * r + "px", height: 2 * r + "px" }));
        if (!offset || (rests && placedAt !== size.W)) { placeLabel(now, size); placedAt = rests ? size.W : 0; }
        if (offset) Object.assign(label.style, { left: now[0].x + offset[0] + "px", top: now[0].y + offset[1] + "px" });
      },
      remove() { for (const el of [...rings, label]) el.remove(); },
    };
  }

  const live = new Map();
  // How each drawing was turned at its last unmount, by place and device. The Info
  // panel builds its contents again when anything about the open files changes. That
  // unmounts each drawing and mounts it again at once, in the same element or a
  // new one, and a drag or a turn made with the keys goes on from here.
  const left = new Map(), FOLLOWS_MS = 500;
  function mount(host, id, mark = false) {
    unmount(host);
    const g = setup(), m = g && model(g, id);
    if (!m) { host.style.display = "none"; return false; }
    const canvas = host.querySelector("canvas"), rest = m.view, now = { ...rest }, at = extent(m, rest);
    Object.assign(canvas.style, { position: "absolute", pointerEvents: "none" });
    const place = `${host.className} ${id}`, was = left.get(place);
    left.delete(place);
    const resumes = was && performance.now() - was.at < FOLLOWS_MS;
    if (resumes) Object.assign(now, was.now);
    let drag = null, settle = null, frame = 0, moved = false, size = null;
    const marks = mark && hasMic(id) ? markMics(host, canvas, id, m) : null;
    // The host's size, in CSS pixels, and how far the device can reach past its
    // edges when turned.
    const measure = () => {
      const css = getComputedStyle(host), maxW = parseFloat(css.maxWidth), maxH = parseFloat(css.maxHeight);
      const W = Math.round(Math.min(maxW, (maxH * at.w) / at.h)), H = Math.round(Math.min(maxH, (maxW * at.h) / at.w));
      const zoom = zoomFor(at, W, H), reach = zoom / Math.sqrt(DISTANCE ** 2 - 1);
      const past = (half, middle) => Math.max(0, Math.ceil(Math.abs(middle) * zoom + reach - half) + 2);
      size = { W, H, zoom, pastX: past(W / 2, at.x), pastY: past(H / 2, at.y) };
      host.style.width = W + "px"; host.style.height = H + "px";
    };
    const draw = () => {
      const turned = now.yaw !== rest.yaw || now.pitch !== rest.pitch, x = turned ? size.pastX : 0, y = turned ? size.pastY : 0;
      const w = size.W + 2 * x, h = size.H + 2 * y, dpr = Math.min(3, window.devicePixelRatio || 1), W = Math.round(w * dpr), H = Math.round(h * dpr);
      if (canvas.width !== W || canvas.height !== H) { canvas.width = W; canvas.height = H; }
      Object.assign(canvas.style, { left: -x + "px", top: -y + "px", width: w + "px", height: h + "px" });
      host.toggleAttribute("data-turned", turned);
      const g = setup(), m = g && model(g, id);
      if (!m) return;
      render(g, m, now, W, H, size.zoom * dpr, at);
      copy(g, canvas);
      marks?.move(now, size, at, !turned);
    };
    const tick = (t) => {
      frame = 0;
      if (settle) {
        settle.start ??= t;
        const u = Math.min(1, (t - settle.start) / SETTLE_MS), e = 1 - (1 - u) ** 3;
        now.yaw = settle.yaw + (rest.yaw - settle.yaw) * e;
        now.pitch = settle.pitch + (rest.pitch - settle.pitch) * e;
        if (u < 1) ask(); else { settle = null; Object.assign(now, rest); }
      }
      draw();
    };
    const ask = () => { frame ||= requestAnimationFrame(tick); };
    // Turns back the short way round.
    const back = () => {
      if (drag) return;
      now.yaw = rest.yaw + ((((now.yaw - rest.yaw + 180) % 360) + 360) % 360) - 180;
      if (now.yaw === rest.yaw && now.pitch === rest.pitch) return;
      settle = { yaw: now.yaw, pitch: now.pitch };
      ask();
    };
    const on = {
      pointerdown(e) {
        if (e.pointerType === "mouse" && e.button !== 0) return;
        host.setPointerCapture(e.pointerId);
        settle = null; moved = false;
        drag = { id: e.pointerId, x: e.clientX, y: e.clientY, yaw: now.yaw, pitch: now.pitch };
      },
      pointermove(e) {
        if (drag?.id !== e.pointerId) return;
        const x = e.clientX - drag.x, y = e.clientY - drag.y;
        if (!moved && Math.hypot(x, y) < DRAG_PX) return;
        moved = true;
        now.yaw = drag.yaw + x * TURN;
        now.pitch = Math.max(-PITCH_LIMIT, Math.min(PITCH_LIMIT, drag.pitch + y * TURN));
        ask();
      },
      // Also after a touch turned into a page scroll, or a lost capture. The
      // click that ends a drag comes straight after.
      lostpointercapture(e) {
        if (drag?.id !== e.pointerId) return;
        drag = null; back();
        setTimeout(() => { moved = false; });
      },
      click(e) { if (moved) { e.preventDefault(); e.stopImmediatePropagation(); } },
      keydown(e) {
        const step = { ArrowLeft: -KEY_TURN, ArrowRight: KEY_TURN }[e.key];
        if (!step || drag) return;
        // The app's own arrow keys would move the spectrogram.
        e.preventDefault(); e.stopPropagation();
        settle = null; now.yaw += step; ask();
      },
      blur: back,
    };
    for (const [k, f] of Object.entries(on)) host.addEventListener(k, f, k === "click");
    const resized = () => { measure(); ask(); };
    window.addEventListener("resize", resized);
    // At once, so a rebuilt panel does not blink.
    measure(); draw();
    if (resumes) {
      if (was.focused) host.focus({ preventScroll: true });
      if (was.drag) {
        // Fails when the button or finger was lifted in the meantime.
        try { host.setPointerCapture(was.drag.id); } catch { /* the pointer is gone */ }
        if (host.hasPointerCapture(was.drag.id)) { drag = was.drag; moved = was.moved; }
      }
      if (!drag && !was.keyed) back();
    }
    live.set(host, () => {
      const focused = document.activeElement === host;
      left.set(place, { now, drag, moved, focused, keyed: focused && !settle, at: performance.now() });
      for (const [k, f] of Object.entries(on)) host.removeEventListener(k, f, k === "click");
      window.removeEventListener("resize", resized); cancelAnimationFrame(frame);
      marks?.remove();
    });
    return true;
  }
  function hasMic(id) {
    const def = window.oversampleDeviceModels[id];
    return !!(def?.mic || def?.mics) && !!setup();
  }
  function unmount(host) { live.get(host)?.(); live.delete(host); }

  window.oversampleDevices = {
    has: (id) => !!window.oversampleDeviceModels[id],
    hasMic, mount, unmount, paint,
    // For the checks in research/device-drawings.
    info(id) { const g = setup(), m = g && model(g, id); return m && { bounds: m.bounds, triangles: m.count / 3 }; },
  };
})();
