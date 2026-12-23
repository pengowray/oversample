// Writes js/device-font.js: the letters used on the drawings, as outlines.
//   node font.mjs <folder with opentype.js in node_modules> <OpenSans-Bold.ttf>
import { createRequire } from "node:module";
import { readFileSync, writeFileSync } from "node:fs";
const [, , modules, font] = process.argv;
const opentype = createRequire(modules + "/package.json")("opentype.js");
const buf = readFileSync(font);
const f = opentype.parse(buf.buffer.slice(buf.byteOffset, buf.byteOffset + buf.byteLength));
const EM = 128, k = EM / f.unitsPerEm;
const CHARS = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-+:/.&_<>";
const area = (r) => { let s = 0; for (let i = 0, j = r.length - 2; i < r.length; j = i, i += 2) s += (r[j] - r[i]) * (r[j + 1] + r[i + 1]); return s / 2; };
const inside = (x, y, r) => { let c = false; for (let i = 0, j = r.length - 2; i < r.length; j = i, i += 2) if (r[i + 1] > y !== r[j + 1] > y && x < ((r[j] - r[i]) * (y - r[i + 1])) / (r[j + 1] - r[i + 1]) + r[i]) c = !c; return c; };
const glyphs = {};
for (const ch of CHARS) {
  const g = f.charToGlyph(ch), rings = [];
  let ring = null, px = 0, py = 0;
  const put = (x, y) => { const a = Math.round(x * k), b = Math.round(y * k); if (ring.length < 2 || ring[ring.length - 2] !== a || ring[ring.length - 1] !== b) ring.push(a, b); };
  for (const c of g.path.commands) {
    if (c.type === "M") { ring = []; rings.push(ring); put(c.x, c.y); }
    else if (c.type === "L") put(c.x, c.y);
    else if (c.type === "Q") for (const t of [0.5, 1]) put((1 - t) ** 2 * px + 2 * t * (1 - t) * c.x1 + t * t * c.x, (1 - t) ** 2 * py + 2 * t * (1 - t) * c.y1 + t * t * c.y);
    else if (c.type === "C") for (const t of [0.33, 0.67, 1]) { const u = 1 - t; put(u ** 3 * px + 3 * u * u * t * c.x1 + 3 * u * t * t * c.x2 + t ** 3 * c.x, u ** 3 * py + 3 * u * u * t * c.y1 + 3 * u * t * t * c.y2 + t ** 3 * c.y); }
    if (c.type !== "Z") { px = c.x; py = c.y; }
  }
  for (const r of rings) if (r.length > 2 && r[0] === r[r.length - 2] && r[1] === r[r.length - 1]) r.length -= 2;
  // Outer rings run one way round and holes the other.
  const sign = Math.sign(area(rings.reduce((a, b) => (Math.abs(area(a)) > Math.abs(area(b)) ? a : b))));
  const shapes = rings.filter((r) => Math.sign(area(r)) === sign).map((r) => [r]);
  for (const h of rings.filter((r) => Math.sign(area(r)) !== sign)) (shapes.find((s) => inside(h[0], h[1], s[0])) || shapes[0]).push(h);
  glyphs[ch] = { width: Math.round(g.advanceWidth * k), shapes };
}
const capital = Math.max(...glyphs.H.shapes[0][0].filter((_, i) => i % 2));
writeFileSync(new URL("../../js/device-font.js", import.meta.url),
  `// Letters for the drawings of recorders, as outlines. Written by\n// research/device-drawings/font.mjs from Open Sans Bold (Apache License 2.0).\nwindow.oversampleDeviceFont = ${JSON.stringify({ capital, space: Math.round(f.charToGlyph(" ").advanceWidth * k), glyphs })};\n`);
