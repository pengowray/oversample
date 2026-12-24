import { test, expect, type Page } from "@playwright/test";
import * as fs from "node:fs";

/**
 * The scripts of the Line drawing box (js/line-*.js) on their own, sent sound and readings the way
 * src/components/pip/drawing.rs sends them. A moment must have the same
 * picture however the play position came to it, on screen and in a video.
 */

const STYLES = ["rings-traces", "rings", "traces", "strokes", "scope"] as const;
/** Those that draw the regions' shapes and the marks. */
const SHAPED = STYLES.filter((s) => s !== "strokes");
/** `DETAILS` of oversample-ipc/src/moments.rs: 10 regions, 2 traits for each, 2
 * for movement, then the marks. */
const FIRST_MARK = 32, MARKS = 26, VALUES = FIRST_MARK + MARKS;

/** Puts a class `Box` in the page: one drawing, with the app's sending order. */
async function open(page: Page) {
  await page.setContent("<style>div{width:240px;height:160px}canvas{display:block;width:100%;height:100%}</style>");
  for (const [, path] of fs.readFileSync("index.html", "utf8").matchAll(/src="(js\/line-[a-z]+\.js)"/g)) await page.addScriptTag({ path });
  await page.evaluate(({ VALUES, FIRST_MARK }) => {
    // The script draws at most every 30 ms: each `frame` here is 33 ms after
    // the last one.
    let clock = 0;
    performance.now = () => clock;
    const RATE = 32_000, PIECE = 3_200, SECS = 90;
    // Quiet chirps, clicks and a hum for 6 s, then the same 30 dB louder, over and over.
    const at = (i: number) => {
      const t = i / RATE, loud = t % 12 < 6 ? 0.01 : 0.35, u = t % 0.4;
      const chirp = u < 0.08 ? Math.sin(Math.PI * (u / 0.08)) * Math.sin(2 * Math.PI * (3000 * u + 20000 * u * u)) : 0;
      const click = i % 11_200 < 40 ? 1 - (i % 11_200) / 40 : 0;
      return loud * (chirp + 0.8 * click + 0.2 * Math.sin(2 * Math.PI * 220 * t) + 0.05 * Math.sin(i * i));
    };
    // Moves from one region to the next every 2 s, with traits, a place and marks that change.
    const reading = (m: number) => {
      const v = new Array(VALUES).fill(0), r = Math.floor(m / 6) % 10, f = (m % 6) / 6;
      v[r] = 1 - f; v[(r + 1) % 10] = f;
      for (let i = 10; i < FIRST_MARK; i++) v[i] = Math.sin(m * 0.7 + i);
      for (let i = FIRST_MARK; i < VALUES; i++) v[i] = Math.max(0, 1.3 * Math.sin(m * 0.4 + i));
      return v;
    };
    // Strokes and textures of a moment, as oversample-ipc/src/layers.rs has them:
    // a slide that goes on in the next moment, a level line, a click, and every
    // texture somewhere.
    const earlier = (m: number) => {
      const strokes: number[] = [], up = m % 2 ? -0.02 : 0.02;
      for (let i = 0; i < 8; i++) {
        const from = i / 24, mid = 0.4 + (m % 2 ? 0.16 : 0) + up * i;
        strokes.push(from - 0.024, mid - up / 2, from + 0.024, mid + up / 2, 0.5 + 0.06 * i);
        strokes.push(from - 0.024, 0.2, from + 0.024, 0.2, 0.9);
      }
      strokes.push(0.1 + (m % 5) / 25, 0.1, 0.1 + (m % 5) / 25, 0.9, 0.8);
      return [strokes, Array.from({ length: 96 }, (_, i) => 0.5 + 0.5 * Math.sin(m * 1.3 + i * 0.9))];
    };
    const app = (window as any).oversampleLineDrawing;
    class Box {
      el = document.createElement("div");
      pieces: number[] = new Array(160).fill(-1);
      sent = new Set<number>();
      constructor(public style: string, public first = 0, public reads = reading, public sound = at, public layers = earlier) {
        document.body.append(this.el);
        app.start(this.el, 1, RATE, first);
      }
      send(t: number) {
        const now = Math.floor(t * 10), order: number[] = [];
        for (let p = now; p <= now + 12; p++) order.push(p);
        for (let p = Math.max(this.first, now - 90); p < now; p++) order.push(p);
        const missing = (p: number) => this.pieces[p % 160] !== p && p < SECS * 10 + 12;
        const from = order.find(missing);
        for (let p = from ?? 0; from !== undefined && p < from + 10 && missing(p); p++) {
          app.sound(this.el, p, Float32Array.from({ length: PIECE }, (_, i) => (p < SECS * 10 ? this.sound(p * PIECE + i) : 0)));
          this.pieces[p % 160] = p;
        }
        const m = Math.floor(t * 3), a = Math.max(0, m - 13), all: number[] = [];
        for (const k of this.sent) if (k < a || k > m + 2) this.sent.delete(k);
        let fresh = false;
        for (let k = a; k <= m + 2; k++) {
          all.push(...this.reads(k));
          if (!this.sent.has(k)) {
            this.sent.add(k); fresh = true;
            app.layers(this.el, k, ...this.layers(k).map((v) => Float32Array.from(v)));
          }
        }
        if (fresh) app.readings(this.el, a, Float32Array.from(all));
        return from !== undefined;
      }
      frame(t: number) { this.send(t); clock += 33; app.frame(this.el, t, this.style); }
      play(from: number, to: number, step: number) { for (let t = from; t < to; t += step) this.frame(t); }
      pixels() { return this.el.querySelector("canvas")!.getContext("2d")!.getImageData(0, 0, 240, 160).data; }
      /** The moment t after enough frames for all of its sound to be there. */
      rest(t: number) { for (let i = 0; i < 24; i++) this.frame(t); return this.pixels(); }
      video(t: number) { while (this.send(t)); app.picture(this.el, t, this.style, 1); return this.pixels(); }
    }
    (window as any).Box = Box;
    Object.assign(window as any, { reading, layers: earlier });
    (window as any).lit = (a: Uint8ClampedArray) => a.filter((v, i) => i % 4 === 3 && v > 30).length;
    (window as any).coloured = (a: Uint8ClampedArray) => {
      let n = 0;
      for (let i = 0; i < a.length; i += 4) if (a[i + 3] > 60 && Math.max(a[i], a[i + 1], a[i + 2]) - Math.min(a[i], a[i + 1], a[i + 2]) > 60) n++;
      return n;
    };
    (window as any).unlike = (a: Uint8ClampedArray, b: Uint8ClampedArray) => a.reduce((n, v, i) => n + (v !== b[i] ? 1 : 0), 0);
  }, { VALUES, FIRST_MARK });
}

for (const style of STYLES) {
  test(`${style}: a moment has the same picture however it is reached`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(String(e)));
    await open(page);
    const out = await page.evaluate((style) => {
      const { Box, lit, unlike } = window as any;
      return [0.05, 0.9, 7.13, 11.4, 89.98].map((t) => {
        const seek = new Box(style).rest(t);
        const played = new Box(style); played.play(Math.max(0, t - 4), t, 0.05);
        const back = new Box(style); back.play(Math.min(88, t + 1), Math.min(89.9, t + 4), 0.1);
        // The pointer from one place to the next. At the second one the sound
        // of the first seconds is overwritten.
        const hops = new Box(style); for (const at of [t + 2.4, t + 10.4]) hops.rest(Math.min(89.9, at));
        return {
          t,
          drawn: lit(seek) > 50,
          played: unlike(seek, played.rest(t)),
          back: unlike(seek, back.rest(t)),
          hops: unlike(seek, hops.rest(t)),
          video: unlike(seek, new Box(style).video(t)),
        };
      });
    }, style);
    expect(out).toEqual(out.map((o) => ({ t: o.t, drawn: true, played: 0, back: 0, hops: 0, video: 0 })));
    expect(errors).toEqual([]);
  });

  test(`${style}: a reading that changes redraws the lines that use it`, async ({ page }) => {
    await open(page);
    const differ = await page.evaluate((style) => {
      const { Box, reading, layers, unlike } = window as any;
      const box = new Box(style, 0, (m: number) => reading(m + 7), undefined, (m: number) => layers(m + 3));
      box.rest(11.4);
      Object.assign(box, { reads: reading, layers });
      box.sent.clear();
      return unlike(new Box(style).rest(11.4), box.rest(11.4));
    }, style);
    expect(differ).toBe(0);
  });
}

test("the drawing has its colours again after going back from far into a file", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => {
    const { Box, coloured, unlike } = window as any;
    return [8.2, 16, 17].map((t) => {
      const want = new Box("rings").rest(t);
      const box = new Box("rings");
      box.play(0, 80, 0.2);
      return { t, coloured: coloured(want) > 50, differ: unlike(want, box.rest(t)) };
    });
  });
  expect(out).toEqual([8.2, 16, 17].map((t) => ({ t, coloured: true, differ: 0 })));
});

test("live sound whose start is gone is drawn from what there is, and older rings are kept", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => {
    const { Box, coloured, unlike } = window as any;
    // The oldest piece is at 40 s.
    const live = new Box("rings", 400);
    live.play(40.2, 44, 0.05);
    const at44 = live.rest(44);
    const differ = unlike(at44, new Box("rings", 400).rest(44));
    // One more frame makes only the lines of the newest ring, about 15 paths. The
    // ten rings are over 200. Without strokes, so that there are no particles,
    // which move and are made again for each frame.
    const plain = new Box("rings", 400, undefined, undefined, () => [[], new Array(96).fill(0)]);
    plain.rest(44);
    let paths = 0;
    window.Path2D = class extends Path2D { constructor(p?: Path2D | string) { super(p as Path2D); paths++; } };
    plain.frame(44.03);
    return { coloured: coloured(at44) > 50, differ, few: paths > 0 && paths < 40 };
  });
  expect(out).toEqual({ coloured: true, differ: 0, few: true });
});

test("separate calls draw the ring twice, further apart the larger their share", async ({ page }) => {
  await open(page);
  const out = await page.evaluate((VALUES) =>
    [0, 0.05, 0.5, 0.95].map((share) => {
      const v = new Array(VALUES).fill(0);
      v[7] = share;
      v[9] = 1 - share;
      // In the first 1/3 s there are no older rings.
      const a: Uint8ClampedArray = new (window as any).Box("rings", 0, () => v).rest(0.3);
      let [left, right, top, bottom] = [240, 0, 160, 0];
      for (let i = 3; i < a.length; i += 4) {
        // The line, without its glow.
        if (a[i] < 90) continue;
        const [x, y] = [((i - 3) / 4) % 240, Math.floor((i - 3) / 960)];
        [left, right, top, bottom] = [Math.min(left, x), Math.max(right, x), Math.min(top, y), Math.max(bottom, y)];
      }
      return { wide: right - left, high: bottom - top };
    }),
    VALUES,
  );
  const [none, least, half, most] = out;
  // A twentieth is what any moment has of it.
  expect(Math.abs(least.wide - none.wide)).toBeLessThan(3);
  expect(half.wide).toBeGreaterThan(none.wide + 6);
  expect(most.wide).toBeGreaterThan(half.wide + 6);
  expect(most.high).toBeLessThan(none.high + 16);
});

test("rain has a dot around the ring for each drop, at the drop's time", async ({ page }) => {
  await open(page);
  const out = await page.evaluate((VALUES) => {
    // One drop, 0.2 s after the start.
    const drop = (i: number) => 0.0005 * Math.sin(i * i) + (i >= 6_400 && i < 6_440 ? 0.5 * Math.sin(i * i * 0.7) : 0);
    // Without textures, which roughen the ring.
    const plain = () => [[], new Array(96).fill(0)];
    const only = (r: number) => { const v = new Array(VALUES).fill(0); v[r] = 1; return () => v; };
    return [2, 9].map((region) => {
      const box = new (window as any).Box("rings", 0, only(region), drop, plain);
      box.rest(0.3);
      // A drop is noise: without the dots of Tone or noise.
      (window as any).oversampleLineDrawing.picture(box.el, 0.3, "rings", 1, "tone");
      const a: Uint8ClampedArray = box.pixels();
      let [dots, astray] = [0, 0];
      for (let i = 3; i < a.length; i += 4) {
        // The ring's radius is 28 px at most.
        const [x, y] = [(((i - 3) / 4) % 240) - 119.5, Math.floor((i - 3) / 960) - 79.5];
        if (a[i] < 60 || Math.hypot(x, y) < 33) continue;
        dots++;
        // Three fifths of the way round, from the bottom.
        const off = ((Math.atan2(y, x) / (2 * Math.PI) - 0.25 - 0.6 + 2.5) % 1) - 0.5;
        if (Math.abs(off) > 0.08) astray++;
      }
      return { dots: dots > 8, astray };
    });
  }, VALUES);
  expect(out).toEqual([{ dots: true, astray: 0 }, { dots: false, astray: 0 }]);
});

test("each uncommon kind of sound adds a shape of its own, and the two highest are drawn", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(({ VALUES, FIRST_MARK, MARKS, SHAPED }) => {
    const { Box, unlike } = window as any;
    const ids: string[] = (window as any).oversampleLineMarks.MARKS.map((m: { id: string }) => m.id);
    const wrong: string[] = [];
    for (const style of SHAPED) {
      const box = new Box(style);
      const picture = (marks: Record<number, number>) => {
        const v = new Array(VALUES).fill(0);
        v[9] = 1;
        for (const [k, x] of Object.entries(marks)) v[FIRST_MARK + +k] = x;
        box.reads = () => v;
        box.sent.clear();
        // Just after the click at 7.35 s.
        return box.video(7.42);
      };
      const none = picture({}), alone = ids.map((_, k) => picture({ [k]: 1 }));
      alone.forEach((a, k) => { if (unlike(none, a) < 40) wrong.push(`${style}: ${ids[k]} draws nothing`); });
      alone.forEach((a, k) => alone.forEach((b, j) => { if (j < k && unlike(a, b) < 40) wrong.push(`${style}: ${ids[j]} and ${ids[k]} look the same`); }));
      const two = picture({ 3: 1, 16: 0.9 });
      if (unlike(two, alone[3]) < 40 || unlike(two, alone[16]) < 40) wrong.push(`${style}: one of the two is missing`);
      if (unlike(two, picture({ 3: 1, 16: 0.9, 20: 0.7 })) > 0) wrong.push(`${style}: a third shape`);
    }
    return { marks: ids.length === MARKS, wrong };
  }, { VALUES, FIRST_MARK, MARKS, SHAPED });
  expect(out).toEqual({ marks: true, wrong: [] });
});

test("the earlier layers add strokes and textures to every style but Scope", async ({ page }) => {
  await open(page);
  const out = await page.evaluate((STYLES) => {
    const { Box, layers, unlike } = window as any;
    return STYLES.map((style) => {
      const picture = (of: (m: number) => number[][]) => new Box(style, 0, undefined, undefined, of).video(7.42);
      const none = picture(() => [[], new Array(96).fill(0)]);
      const [strokes, textures] = [picture((m) => [layers(m)[0], new Array(96).fill(0)]), picture((m) => [[], layers(m)[1]])];
      return { style, strokes: unlike(none, strokes) > 100, textures: unlike(none, textures) > 100 };
    });
  }, STYLES);
  expect(out).toEqual(STYLES.map((style) => ({ style, strokes: style !== "scope", textures: style !== "scope" })));
});

test("each part of a drawing can be turned off", async ({ page }) => {
  await open(page);
  // As `LinePart::is_in` in src/pip/mod.rs.
  const parts = {
    "rings-traces": ["older", "shapes", "textures", "tone", "notes", "particles", "rain", "split"],
    rings: ["older", "shapes", "textures", "tone", "particles", "rain", "split"],
    traces: ["older", "shapes", "textures", "tone", "notes", "particles", "rain"],
    strokes: ["up", "down", "level", "click", "textures", "particles"],
    scope: ["older", "shapes", "rain", "split"],
  };
  const out = await page.evaluate((parts) => {
    const { Box, lit, unlike } = window as any;
    const L = (window as any).oversampleLineDrawing;
    return Object.entries(parts).map(([style, names]) => {
      // In the first moment there is rain, in the second separate calls.
      const moments = [4.3, 14.3].map((t) => {
        const box = new Box(style), all = box.video(t);
        return { all, without: (off: string) => { L.picture(box.el, t, style, 1, off); return box.pixels(); } };
      });
      return {
        style,
        // Those that change nothing.
        same: names.filter((part) => moments.every(({ all, without }) => unlike(all, without(part)) < 40)),
        // The line itself stays, in all but Strokes.
        empty: moments.map(({ without }) => lit(without(names.join(" "))) < 50),
        back: moments.map(({ all, without }) => unlike(all, without(""))),
      };
    });
  }, parts);
  expect(out).toEqual(Object.keys(parts).map((style) => ({ style, same: [], empty: [style === "strokes", style === "strokes"], back: [0, 0] })));
});

test("the rings swell with 2 to 8 sounds a second", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => {
    const { Box, unlike } = window as any, L = (window as any).oversampleLineDrawing;
    const calm = () => [1, ...new Array(57).fill(0)];
    const none = () => [[], new Array(96).fill(0)];
    // `hz` tones a second of 3 kHz, each half as long as the time to the next.
    const beats = (hz: number) => (i: number) => {
      const t = i / 32_000, u = (t * hz) % 1;
      return (u < 0.5 ? Math.sin(Math.PI * 2 * u) : 0) * 0.3 * Math.sin(2 * Math.PI * 3000 * t) + 0.002 * Math.sin(i * i);
    };
    // How many of the moments of 1 s are drawn otherwise without the swelling.
    const swells = (sound: (i: number) => number) => {
      const box = new Box("rings", 0, calm, sound, none); let n = 0;
      for (let i = 0; i < 20; i++) {
        const t = 7 + i / 20, on = box.video(t); L.picture(box.el, t, "rings", 1, "beats");
        if (unlike(on, box.pixels()) > 100) n++;
      }
      return n;
    };
    return { slow: [2, 4, 7].map((hz) => swells(beats(hz)) > 12), others: [swells(beats(0.7)), swells(beats(10.5)), swells(beats(12)), swells(beats(30)), swells((i) => 0.3 * Math.sin((2 * Math.PI * 3000 * i) / 32_000))] };
  });
  expect(out).toEqual({ slow: [true, true, true], others: [0, 0, 0, 0, 0] });
});

test("a particle's shape follows the sound", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => {
    const { beat, shapeOf, BEAT } = (window as any).oversampleLineParticles;
    const none = { stack: 0, pulses: 0, noise: 0, start: 0 };
    return {
      beats: [12, 30, 80].map((hz) => Math.abs(beat((i: number) => 0.5 + 0.4 * Math.sin(2 * Math.PI * hz * 0.002 * i)).hz / hz - 1) < 0.1),
      steady: beat(() => 0.8).depth,
      length: BEAT * 0.002,
      shapes: [shapeOf(none, 0.95, false), shapeOf(none, 0.2, false), shapeOf(none, 0.95, true), shapeOf({ ...none, stack: 0.6 }, 0.95, false), shapeOf({ ...none, noise: 0.7, start: 0.1 }, 0.2, false)],
    };
  });
  expect(out).toEqual({
    beats: [true, true, true], steady: 0, length: 0.25,
    shapes: ["clean", "plain", "start", "stack", "noise"],
  });
});

test("clicks have particles at the ring and notes on the traces, gone after 1.4 s", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => {
    const { Box } = window as any, nothing = new Array(96).fill(0);
    // The sound of the page's own `at`: a hum at 220 Hz and a click every 0.35 s.
    const click = [[0.05, 0.05, 0.05, 0.95, 1]], note = [[0.03, 0.157, 0.07, 0.157, 1], [0.07, 0.157, 0.11, 0.157, 1]];
    const picture = (style: string, t: number, strokes: number[][]) => new Box(style, 0, undefined, undefined, (m: number) => [m === 21 ? strokes.flat() : [], nothing]).video(t) as Uint8ClampedArray;
    // Of 240 x 160 px, the ring has the top half and the traces the bottom third.
    const differ = (a: Uint8ClampedArray, b: Uint8ClampedArray, from: number, to: number) => { let n = 0; for (let i = from * 960; i < to * 960; i++) if (a[i] !== b[i]) n++; return n > 0; };
    const both = (t: number, strokes: number[][]) => { const a = picture("rings-traces", t, strokes), b = picture("rings-traces", t, []); return [differ(a, b, 0, 80), differ(a, b, 110, 160)]; };
    const rings = (t: number) => { const a = picture("rings", t, note), b = picture("rings", t, []); return differ(a, b, 0, 160); };
    return { clicks: both(7.2, click), notes: both(7.2, note), alone: [7.2, 7.4, 8.6].map(rings) };
  });
  expect(out).toEqual({ clicks: [true, false], notes: [false, true], alone: [true, true, false] });
});

test("the ring is above the middle of the traces, also in a wide box", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => [240, 330, 480].map((width) => {
    const { Box } = window as any, box = new Box("rings-traces");
    box.el.style.width = `${width}px`;
    box.video(7.2);
    const cv = box.el.querySelector("canvas")!, a = cv.getContext("2d")!.getImageData(0, 0, cv.width, cv.height).data;
    // The middle of what is drawn in the upper half, where 0 is the left edge.
    let [n, x] = [0, 0];
    for (let i = 0; i < a.length / 8; i += 1) if (a[4 * i + 3] > 60) { n++; x += (i % cv.width) / cv.width; }
    return { width: cv.width, middle: Math.abs(x / n - 0.5) < 0.05 };
  }));
  expect(out).toEqual([240, 330, 480].map((width) => ({ width, middle: true })));
});

test("no shape flickers during a long steady note", async ({ page }) => {
  await open(page);
  const flickers = await page.evaluate(({ VALUES, FIRST_MARK }) => {
    const { Box } = window as any;
    const ids: string[] = (window as any).oversampleLineMarks.MARKS.map((m: { id: string }) => m.id);
    // A 3 kHz note with weaker tones around it, so that it is wide enough for
    // the saw to have teeth.
    const tones = Array.from({ length: 17 }, (_, k) => 2200 + 100 * k);
    const note = (i: number) => 0.1 * tones.reduce((a, hz) => a + (hz === 3000 ? 1 : 0.3) * Math.sin((2 * Math.PI * hz * i) / 32_000 + hz * hz), 0) + 0.002 * Math.sin(i * i);
    const change = (a: Uint8ClampedArray, b: Uint8ClampedArray) => a.reduce((n, v, i) => n + Math.abs(v - b[i]), 0);
    const out: string[] = [];
    const box = new Box("rings", 0, undefined, note);
    ids.forEach((id, k) => {
      // Only the newest ring has the shape: the ones before it move.
      box.reads = (m: number) => { const v = new Array(VALUES).fill(0); v[9] = 1; v[FIRST_MARK + k] = m < 15 ? 0 : 1; return v; };
      box.sent.clear();
      // A part that turns over with each new 10 ms of sound is back after 20
      // ms. Then pictures 10 ms apart differ about as much as those 20 ms
      // apart: 0.85 to 1 of it, against less than 0.8 for a steady shape.
      const at = Array.from({ length: 8 }, (_, i) => box.video(5.205 + i / 100));
      let [one, two] = [0, 0];
      for (let i = 2; i < at.length; i++) { one += change(at[i], at[i - 1]) + change(at[i - 1], at[i - 2]); two += 2 * change(at[i], at[i - 2]); }
      if (one > 0.83 * two) out.push(`${id} ${(one / two).toFixed(2)}`);
    });
    return out;
  }, { VALUES, FIRST_MARK });
  expect(flickers).toEqual([]);
});

test("a clean tone repeats, noise and rumble do not", async ({ page }) => {
  await open(page);
  const clean = await page.evaluate(() => {
    const { Sound } = (window as any).oversampleLineSound, TAU = 2 * Math.PI;
    let seed = 1;
    const noise = Array.from({ length: 96_000 }, () => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return (2 * seed) / 0x7fffffff - 1; });
    // Noise under about 100 Hz.
    let low = 0;
    const rumble = noise.map((x) => (low += 0.013 * (x - low)));
    const voice = (hz: number) => (t: number) => [1, 2, 3, 4, 5, 6, 7, 8].reduce((a, n) => a + Math.sin(TAU * hz * n * t + n) / n, 0);
    const sounds: Record<string, (t: number, i: number) => number> = {
      tone: (t) => Math.sin(TAU * 440 * t), whistle: (t) => Math.sin(TAU * 7300 * t), low: voice(110), high: voice(220),
      half: (t, i) => Math.sin(TAU * 3000 * t) + 1.22 * noise[i], noise: (_, i) => noise[i], rumble: (_, i) => rumble[i] + 0.0005 * noise[i], silence: () => 0,
    };
    // The mean of 1 s, for each rate that the app sends.
    return [32_000, 44_100, 48_000].map((rate) => Object.fromEntries(Object.entries(sounds).map(([name, f]) => {
      const S = new Sound(rate, 0), n = rate / 10;
      for (let p = 0; p < 20; p++) S.add(p, Float32Array.from({ length: n }, (_, i) => 0.2 * f((p * n + i) / rate, p * n + i)));
      while (!S.measure(1.8));
      let sum = 0; for (let i = 0; i < 100; i++) sum += S.cleanAt(0.7 + i / 100);
      return [name, sum / 100];
    })));
  });
  for (const c of clean) {
    for (const name of ["tone", "whistle", "low", "high"]) expect(c[name], name).toBeGreaterThan(0.95);
    expect(c.half).toBeGreaterThan(0.4);
    expect(c.half).toBeLessThan(0.65);
    for (const name of ["noise", "rumble", "silence"]) expect(c[name], name).toBeLessThan(0.35);
  }
});

test("a ring says the same about a moment from when it is drawn", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => {
    const { Sound, detail } = (window as any).oversampleLineSound;
    // Whistles of 150 ms with quiet hiss between them.
    const RATE = 44_100, S = new Sound(RATE, 0), at = (i: number) => { const u = (i / RATE) % 0.4; return 0.002 * Math.sin(i * i) + (u < 0.15 ? 0.3 * Math.sin((2 * Math.PI * 2500 * i) / RATE) : 0); };
    for (let p = 0; p < 60; p++) S.add(p, Float32Array.from({ length: RATE / 10 }, (_, i) => at((p * RATE) / 10 + i)));
    let rough = 0;
    for (let t = 4; t < 5; t += 1 / 240) {
      while (!S.measure(t));
      S.use(t);
      // The newest sound on the ring: no dust from 6 ms after a whistle starts.
      const D = detail(S, t, "time"), u = (t % 0.4 + 1e-9) % 0.4;
      if (u > 0.008 && u < 0.14) rough = Math.max(rough, D.rough((3 * (t - 0.002)) % 1));
    }
    // Each of the ring's grains is one sample, however its time is worked out.
    let moved = 0;
    for (let i = 0; i < 1440; i++) {
      const seen = new Set<number>();
      for (let t = 4.34; t < 4.66; t += 1 / 60) { const back = ((3 * t - i / 1440) % 1 + 1) % 1, when = t - back / 3; if (Math.abs(when - (4 + i / 1440 / 3 + 1 / 3)) < 0.001) seen.add(S.grainAt(when)); }
      if (seen.size > 1) moved++;
    }
    return { rough, moved };
  });
  expect(out.rough).toBeLessThan(0.1);
  expect(out.moved).toBe(0);
});

test("a clear tone has a smooth ring, noise has dots around a faint one", async ({ page }) => {
  await open(page);
  const out = await page.evaluate((VALUES) => {
    const { Box } = window as any, L = (window as any).oversampleLineDrawing;
    // Insects, whose ring has teeth, and nothing from the earlier layers.
    const insects = () => { const v = new Array(VALUES).fill(0); v[0] = 1; return v; }, none = () => [[], new Array(96).fill(0)];
    let seed = 1;
    const hiss = Array.from({ length: 64_000 }, () => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return (2 * seed) / 0x7fffffff - 1; });
    // Louder and quieter, as real sounds are: loudness is against that of the seconds before.
    const swell = (i: number) => 0.02 + 0.28 * (0.5 - 0.5 * Math.cos((2 * Math.PI * i) / 64_000));
    const sounds: Record<string, (i: number) => number> = { tone: (i) => swell(i) * Math.sin((2 * Math.PI * 3000 * i) / 32_000), noise: (i) => swell(i) * hiss[i % 64_000] };
    const shape = (px: Uint8ClampedArray) => {
      const at = (x: number, y: number) => { const i = 4 * (240 * y + x); return (Math.max(px[i], px[i + 1], px[i + 2]) * px[i + 3]) / 255; };
      // `spread`: how much the light is at different distances from the middle.
      // `grains`: pixels that are brighter than those on both sides.
      let sum = 0, mean = 0, far = 0, bright = 0, grains = 0;
      const each = (f: (a: number, r: number, x: number, y: number) => void) => { for (let y = 1; y < 159; y++) for (let x = 1; x < 239; x++) f(at(x, y), Math.hypot(x - 119.5, y - 79.5), x, y); };
      each((a, r) => { sum += a; mean += a * r; });
      mean /= sum;
      each((a, r, x, y) => {
        far += a * (r - mean) ** 2;
        if (a > 150) bright++;
        if (a > 40 && (a > 1.3 * Math.max(at(x - 1, y), at(x + 1, y)) || a > 1.3 * Math.max(at(x, y - 1), at(x, y + 1)))) grains++;
      });
      return { spread: Math.sqrt(far / sum), bright, grains };
    };
    return Object.fromEntries(Object.entries(sounds).map(([name, sound]) => {
      // At 7 s the sound is loudest. Without the older rings.
      const box = new Box("rings", 0, insects, sound, none), draw = (off: string) => { L.picture(box.el, 7, "rings", 1, off); return shape(box.pixels()); };
      box.video(7);
      return [name, { on: draw("older"), off: draw("older tone") }];
    }));
  }, VALUES);
  // A tone has a bright line without the teeth. Noise has little of the line and
  // many grains.
  expect(out.tone.on.spread).toBeLessThan(0.5 * out.tone.off.spread);
  expect(out.tone.on.grains).toBeLessThan(0.5 * out.tone.off.grains);
  expect(out.tone.on.bright).toBeGreaterThan(300);
  expect(out.noise.on.bright).toBeLessThan(0.2 * out.noise.off.bright);
  expect(out.noise.on.grains).toBeGreaterThan(1.5 * out.noise.off.grains);
});

test("digital silence is a plain grey line", async ({ page }) => {
  await open(page);
  const out = await page.evaluate((VALUES) => {
    const { Box } = window as any;
    return ["rings", "traces"].map((style) => {
      const a: Uint8ClampedArray = new Box(style, 0, () => new Array(VALUES).fill(0)).rest(7.13);
      let grey = 0, other = 0;
      for (let i = 0; i < a.length; i += 4) {
        const c = [a[i], a[i + 1], a[i + 2]], most = Math.max(...c);
        if (a[i + 3] < 60) continue;
        if (most > 100 && most - Math.min(...c) < 40) grey++;
        if (most - Math.min(...c) >= 40) other++;
      }
      return { style, grey: grey > 50, other };
    });
  }, VALUES);
  expect(out).toEqual(["rings", "traces"].map((style) => ({ style, grey: true, other: 0 })));
});

test("the last picture stays while the next one's sound is on its way", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => {
    const { Box, lit, unlike } = window as any;
    const app = (window as any).oversampleLineDrawing;
    const box = new Box("scope"), before = box.rest(7.13);
    app.frame(box.el, 60, "scope");
    const same = unlike(before, box.pixels());
    // Another sound: nothing of the one before.
    app.start(box.el, 2, 32_000, 0);
    const canvas = box.el.querySelector("canvas")!;
    return { lit: lit(before) > 50, same, width: canvas.width };
  });
  expect(out).toEqual({ lit: true, same: 0, width: 0 });
});
