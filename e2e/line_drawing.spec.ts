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
    const RATE = 32_000, SECS = 90;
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
      /** `axis`: how many times as high the axis of frequencies is. */
      constructor(public style: string, public first = 0, public reads = reading, public sound = at, public layers = earlier, public rate = RATE, axis = 1) {
        document.body.append(this.el);
        app.start(this.el, 1, rate, first, 6, axis);
      }
      send(t: number) {
        const now = Math.floor(t * 10), order: number[] = [];
        for (let p = now; p <= now + 12; p++) order.push(p);
        for (let p = Math.max(this.first, now - 90); p < now; p++) order.push(p);
        const missing = (p: number) => this.pieces[p % 160] !== p && p < SECS * 10 + 12;
        const from = order.find(missing);
        for (let p = from ?? 0; from !== undefined && p < from + 10 && missing(p); p++) {
          app.sound(this.el, p, Float32Array.from({ length: this.rate / 10 }, (_, i) => (p < SECS * 10 ? this.sound((p * this.rate) / 10 + i) : 0)));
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
      const { Box: Plain, lit, unlike } = window as any;
      // A note of 0.4 s each half second, and a beat with each. Some
      // are where the sound gets 30 dB louder.
      const notes = Array.from({ length: 180 }, (_, i) => [45 + ((i * 7) % 40), i / 2, i / 2 + 0.4, 0.8]).flat();
      class Box extends Plain {
        constructor(style: string) {
          super(style);
          (window as any).oversampleLineDrawing.music(this.el, Float32Array.from(notes), Float64Array.from({ length: 360 }, (_, i) => (i % 2 ? Number(i % 8 === 1) : i / 4)));
        }
      }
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

test("a long note is drawn in music and not in talking, also after a jump past its start", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => {
    const { Box: Plain, unlike } = window as any, app = (window as any).oversampleLineDrawing;
    const kind = (region: number) => () => Array.from({ length: 58 }, (_, i) => (i === region ? 1 : 0));
    // Notes of 6 s, each longer than the readings that are sent for a picture.
    const notes = Array.from({ length: 12 }, (_, i) => [60 + i, 2 + 7 * i, 8 + 7 * i, 0.9]).flat();
    const box = (style: string, region: number, played: number[]) => {
      const b = new Plain(style, 0, kind(region));
      app.music(b.el, Float32Array.from(played), new Float64Array());
      return b;
    };
    return ["rings-traces", "traces", "rings"].flatMap((style) =>
      [1, 8].map((region) => {
        const seek = box(style, region, notes).rest(7.5), through = box(style, region, notes);
        through.play(0, 7.5, 0.1);
        return { style, region, played: unlike(seek, through.rest(7.5)), notes: unlike(seek, box(style, region, []).rest(7.5)) > 0 };
      }),
    );
  });
  // Region 1 is music, and 8 people.
  expect(out).toEqual(out.map(({ style, region }) => ({ style, region, played: 0, notes: region === 1 })));
});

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

test("separate calls are arcs with gaps in the silences, clearer the larger their share", async ({ page }) => {
  await open(page);
  const out = await page.evaluate((VALUES) => {
    const { Box, lit } = window as any, L = (window as any).oversampleLineDrawing;
    // A tone in the first half of each 1/3 s, and hardly anything in the second.
    const calls = (i: number) => (((3 * i) / 32_000) % 1 < 0.5 ? 0.3 : 0.0005) * Math.sin((2 * Math.PI * 3000 * i) / 32_000);
    const none = () => [[], new Array(96).fill(0)];
    return ["tone flags", ""].map((off) => [0, 0.05, 0.4, 0.95].map((share) => {
      const v = new Array(VALUES).fill(0);
      v[7] = share; v[9] = 1 - share;
      const box = new Box("rings", 0, () => v, calls, none);
      box.video(6);
      const draw = (parts: string) => {
        L.picture(box.el, 6, "rings", 1, `older ${off} ${parts}`);
        const a: Uint8ClampedArray = box.pixels(), half = [0, 0];
        // The first half of the 1/3 s goes from the bottom over the left to the top.
        for (let i = 3; i < a.length; i += 4) half[((i - 3) / 4) % 240 < 120 ? 0 : 1] += a[i] > 60 ? 1 : 0;
        return { call: half[0], silence: half[1] };
      };
      return { with: draw(""), without: draw("gaps"), empty: lit(box.pixels()) < 50 };
    }));
  }, VALUES);
  for (const [none, least, some, most] of out) {
    const left = (o: typeof none) => o.with.silence / o.without.silence;
    // A twentieth is what any moment has of it.
    expect(left(none)).toBe(1);
    expect(left(least)).toBe(1);
    expect(left(some)).toBeLessThan(0.97);
    expect(left(most)).toBeLessThan(0.35);
    // The call itself stays.
    expect(most.with.call).toBeGreaterThan(0.85 * most.without.call);
    expect(most.empty).toBe(false);
  }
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
      // A drop is noise: without the pieces of Tone or noise.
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
      // On the rings the shape of music is the outline of its notes.
      (window as any).oversampleLineDrawing.music(box.el, Float32Array.from([60, 7, 8, 0.9, 64, 7, 8, 0.9, 67, 7, 8, 0.9]), null);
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
    "rings-traces": ["older", "shapes", "textures", "tone", "flags", "notes", "particles", "rain", "gaps"],
    rings: ["older", "shapes", "textures", "tone", "flags", "particles", "rain", "gaps"],
    traces: ["older", "shapes", "textures", "tone", "flags", "notes", "particles", "rain"],
    strokes: ["up", "down", "level", "click", "textures", "particles"],
    scope: ["older", "shapes", "tone", "flags", "rain", "gaps"],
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
    const { Sound } = (window as any).oversampleLineSound, { heardPaths } = (window as any).oversampleLineParts;
    const RATE = 44_100;
    let seed = 1; const hiss = () => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return (2 * seed) / 0x7fffffff - 1; };
    // Whistles of 150 ms with hiss between them.
    const x = Float32Array.from({ length: 6 * RATE }, (_, i) => { const u = (i / RATE) % 0.4; return 0.05 * hiss() + (u < 0.15 ? 0.3 * Math.sin((2 * Math.PI * 2500 * i) / RATE) : 0); });
    // The pieces that a picture at `to` has of the time `from` to `to`, with the sound
    // up to `there`.
    const pieces = (from: number, to: number, there: number) => {
      const S = new Sound(RATE, 0), n = RATE / 10, list: string[] = [];
      for (let p = 0; (p + 1) / 10 <= there + 1e-9; p++) S.add(p, x.slice(p * n, (p + 1) * n));
      while (!S.measure(to)); S.use(4);
      heardPaths(S, from, to, true, (at: number, p: number) => { list.push(`${at.toFixed(5)} ${p.toFixed(5)}`); return [0, 0]; }, () => 1);
      return list;
    };
    const all = new Set(pieces(3.5, 4.5, 6)); let [seen, other] = [0, 0];
    // Drawn later or earlier, and live: with only 0.1 to 0.2 s of sound after it.
    for (let t = 4; t < 4.4; t += 0.0171) for (const q of pieces(t - 1 / 3, t, Math.ceil(t * 10) / 10 + 0.1)) { seen++; if (!all.has(q)) other++; }
    return { seen, other };
  });
  expect(out.seen).toBeGreaterThan(5000);
  expect(out.other).toBe(0);
});

test("a tone is one long line and noise is short pieces, from the sound's own frequencies", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => {
    const { Sound } = (window as any).oversampleLineSound, RATE = 44_100;
    const of = (sound: (t: number, i: number) => number) => {
      const S = new Sound(RATE, 0), n = RATE / 10;
      for (let p = 0; p < 50; p++) S.add(p, Float32Array.from({ length: n }, (_, i) => sound((p * n + i) / RATE, p * n + i)));
      while (!S.measure(4));
      // How many spectra the strongest peak of each goes on for, 40 at most.
      const lasts: number[] = [];
      for (let k = 320; k < 340; k++) { let i = 0, m = 0; while (m < 40 && (i = S.links(k + m)[i]) >= 0) m++; lasts.push(m); }
      const top = S.peaks(330)[0];
      return { lasts: lasts.sort((a, b) => a - b)[10], share: top[2], hz: 100 * 150 ** (top[0] / 160) };
    };
    const noise = (seed: number) => () => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return 0.2 * ((2 * seed) / 0x7fffffff - 1); };
    return {
      tone: of((t) => 0.3 * Math.sin(2 * Math.PI * 3000 * t)),
      // 2 to 6 kHz in 0.5 s, over and over.
      slide: of((t) => { const u = t % 0.5; return 0.3 * Math.sin(2 * Math.PI * (2000 * u + 4000 * u * u)); }),
      noise: of(noise(1)), other: of(noise(2)),
    };
  });
  expect(out.tone.lasts).toBe(40);
  expect(out.tone.share).toBeGreaterThan(0.95);
  expect(out.slide.lasts).toBeGreaterThan(12);
  for (const n of [out.noise, out.other]) { expect(n.lasts).toBeLessThan(6); expect(n.share).toBeLessThan(0.7); }
  // Two noises that are as noisy as each other are different pictures.
  expect(out.noise.hz).not.toBe(out.other.hz);
});

test("the strongest frequency has the colour of its flag, on the ring, the traces and Scope", async ({ page }) => {
  await open(page);
  const out = await page.evaluate((VALUES) => {
    const { Box } = window as any, L = (window as any).oversampleLineDrawing;
    // The quiet region has a grey line.
    const quiet = () => { const v = new Array(VALUES).fill(0); v[9] = 1; return v; }, none = () => [[], new Array(96).fill(0)];
    // Which of red, green and blue most coloured pixels have most of.
    const colour = (a: Uint8ClampedArray) => {
      const n = [0, 0, 0];
      for (let i = 0; i < a.length; i += 4) { const c = [a[i], a[i + 1], a[i + 2]], top = Math.max(...c); if (a[i + 3] > 100 && top - Math.min(...c) > 90) n[c.indexOf(top)]++; }
      const most = Math.max(...n); return most < 8 ? "none" : ["red", "green", "blue"][n.indexOf(most)];
    };
    const swell = (i: number) => 0.02 + 0.28 * (0.5 - 0.5 * Math.cos((2 * Math.PI * i) / 64_000));
    return Object.fromEntries(["rings", "traces", "scope"].map((style) => [style, [500, 2500, 5500, 6500].map((hz) => {
      const box = new Box(style, 0, quiet, (i: number) => swell(i) * Math.sin((2 * Math.PI * hz * i) / 32_000), none);
      box.video(7);
      return ["", "flags"].map((off) => { L.picture(box.el, 7, style, 1, off); return colour(box.pixels()); });
    })]));
  }, VALUES);
  // 500 Hz has no flag.
  const each = [["none", "none"], ["red", "none"], ["green", "none"], ["blue", "none"]];
  expect(out).toEqual({ rings: each, traces: each, scope: each });
});

test("in Scope the samples of a tone are joined and those of noise are loose", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => {
    const { Sound, orbit } = (window as any).oversampleLineSound, RATE = 44_100;
    let seed = 1; const hiss = () => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return (2 * seed) / 0x7fffffff - 1; };
    const sounds: Record<string, (t: number) => number> = {
      tone: (t) => 0.3 * Math.sin(2 * Math.PI * 3000 * t),
      slide: (t) => { const u = t % 0.2; return 0.3 * Math.sin(2 * Math.PI * (2000 * u + 10_000 * u * u)); },
      // From nothing to full loudness in 40 ms.
      louder: (t) => 0.3 * Math.min(1, (t % 0.2) / 0.04) * Math.sin(2 * Math.PI * 1500 * t),
      noise: () => 0.2 * hiss(),
    };
    return Object.fromEntries(Object.entries(sounds).map(([name, sound]) => {
      const S = new Sound(RATE, 0), n = RATE / 10; for (let p = 0; p < 50; p++) S.add(p, Float32Array.from({ length: n }, (_, i) => sound((p * n + i) / RATE)));
      let sum = 0, all = 0;
      for (let t = 4.02; t < 4.5; t += 0.05) { while (!S.measure(t)); S.use(t); const { again } = orbit(S, t, 360); for (const x of again) { sum += x; all++; } }
      return [name, sum / all];
    }));
  });
  for (const name of ["tone", "slide", "louder"]) expect(out[name], name).toBeGreaterThan(0.75);
  expect(out.noise).toBeLessThan(0.5);
});

/** Puts `Picture` in the page: a style of a sound at a time, with the line of a region (the grey one of the
 * quiet region), without the older lines, and measures of what is lit in it. */
async function pictures(page: Page) {
  await open(page);
  await page.evaluate((VALUES) => {
    const w = window as any, only = (region: number) => () => { const v = new Array(VALUES).fill(0); v[region] = 1; return v; }, none = () => [[], new Array(96).fill(0)];
    w.swell = (i: number) => 0.02 + 0.28 * (0.5 - 0.5 * Math.cos((2 * Math.PI * i) / 64_000));
    w.tone = (hz: number) => (i: number) => w.swell(i) * Math.sin((2 * Math.PI * hz * i) / 32_000);
    w.hiss = (seed: number) => (i: number) => { let x = Math.imul(i + 1, 0x9e3779b1) ^ Math.imul(seed, 0x85ebca6b); x = Math.imul(x ^ (x >>> 15), 0x2c1b3c6d); x = Math.imul(x ^ (x >>> 12), 0x297a2d39); return w.swell(i) * (((x ^ (x >>> 15)) >>> 0) / 2 ** 31 - 1); };
    w.Picture = class {
      a: Uint8ClampedArray;
      constructor(style: string, sound: (i: number) => number, t = 7, off = "", region = 9) {
        const box = new w.Box(style, 0, only(region), sound, none); box.video(t);
        w.oversampleLineDrawing.picture(box.el, t, style, 1, `older ${off}`); this.a = box.pixels();
      }
      lit() { const out: [number, number][] = []; for (let i = 0; i < this.a.length; i += 4) if (this.a[i + 3] > 60) out.push([(i / 4) % 240, Math.floor(i / 960)]); return out; }
      /** How many px apart the 10th and the 90th hundredth of the lit pixels are, by their distance from the middle. */
      wide() { const r = this.lit().map(([x, y]) => Math.hypot(x - 120, y - 80)).sort((a, b) => a - b); return r[Math.floor(0.9 * r.length)] - r[Math.floor(0.1 * r.length)]; }
      /** Where the outer side of the ring stands out by 2 px or more, as places around it from 0 to 1. */
      teeth() {
        const N = 120, far = new Array(N).fill(0), out: number[] = [];
        for (const [x, y] of this.lit()) { const i = Math.floor(((((Math.atan2(y + 0.5 - 80, x + 0.5 - 120) / (2 * Math.PI) - 0.25) % 1) + 1) % 1) * N); far[i] = Math.max(far[i], Math.hypot(x + 0.5 - 120, y + 0.5 - 80)); }
        let up = true, best = [0, far[0]];
        for (let i = 1; i < N; i++) { if (up ? far[i] > best[1] : far[i] < best[1]) best = [i, far[i]]; else if (Math.abs(far[i] - best[1]) >= 2) { if (up) out.push((best[0] + 0.5) / N); up = !up; best = [i, far[i]]; } }
        return out;
      }
      /** How many pixels are clearly brighter than the ground, from column x0 to x1. */
      bright(x0 = 0, x1 = 240) { let n = 0; for (let i = 0; i < this.a.length; i += 4) { const x = (i / 4) % 240; if (x >= x0 && x < x1 && Math.max(this.a[i], this.a[i + 1], this.a[i + 2]) * this.a[i + 3] > 45 * 255) n++; } return n; }
      /** The separate things of 12 px or less. */
      dots() {
        const on = new Set(this.lit().map(([x, y]) => y * 240 + x)); let n = 0;
        for (const first of [...on]) { if (!on.delete(first)) continue; const todo = [first]; let size = 0; while (todo.length) { const k = todo.pop()!; size++; for (const d of [-241, -240, -239, -1, 1, 239, 240, 241]) if (on.delete(k + d)) todo.push(k + d); } if (size <= 12) n++; }
        return n;
      }
      /** The places of the pixels with a clear colour, from left to right. */
      colours() { return this.lit().filter(([x, y]) => { const c = this.a.slice(4 * (y * 240 + x), 4 * (y * 240 + x) + 3); return Math.max(...c) - Math.min(...c) > 90; }).map(([x]) => x).sort((a, b) => a - b); }
      /** The mean colour of the bright pixels. */
      mean() { const m = [0, 0, 0]; let n = 0; for (const [x, y] of this.lit()) { const i = 4 * (y * 240 + x); if (Math.max(this.a[i], this.a[i + 1], this.a[i + 2]) < 90) continue; n++; for (const c of [0, 1, 2]) m[c] += this.a[i + c]; } return m.map((v) => v / (n || 1)); }
    };
  }, VALUES);
}

test("noise is drawn as pieces at many frequencies on the ring, and as dots in Scope", async ({ page }) => {
  await pictures(page);
  const out = await page.evaluate(() => {
    const { Picture, tone, hiss, unlike } = window as any, of = (style: string, sound: any, off = "") => new Picture(style, sound, 7, off);
    return {
      tone: of("rings", tone(3000)).wide(), noise: of("rings", hiss(1)).wide(), pieces: of("rings", hiss(1)).dots(),
      others: unlike(of("rings", hiss(1)).a, of("rings", hiss(2)).a),
      scope: [of("scope", hiss(1)).dots(), of("scope", hiss(1), "tone").dots(), of("scope", tone(3000)).dots()],
    };
  });
  expect(out.tone).toBeLessThan(6);
  expect(out.noise).toBeGreaterThan(out.tone + 6);
  expect(out.pieces).toBeGreaterThan(10);
  expect(out.others).toBeGreaterThan(3000);
  const [noise, off, clean] = out.scope;
  expect(noise).toBeGreaterThan(2 * off + 15);
  expect(clean).toBeLessThan(3);
});

test("on the traces a tone is one line and the noise beside it is loose pieces", async ({ page }) => {
  await pictures(page);
  const out = await page.evaluate(() => {
    // 1.5 kHz, at 0.54 of the width, and noise around 8 kHz, at 0.87.
    const { Picture, tone, hiss, unlike } = window as any, a = tone(1500);
    const sound = (seed: number) => { const h = hiss(seed); return (i: number) => { let v = 0; for (let k = 0; k < 10; k++) v += h(i - k); return 0.4 * a(i) + (v / 4) * Math.sin((2 * Math.PI * 8000 * i) / 32_000); }; };
    const [on, off] = ["", "tone"].map((part) => [1, 2, 3, 4].map((seed) => new Picture("traces", sound(seed), 7, part)));
    const bright = (list: any[], x0: number, x1: number) => list.reduce((n, p) => n + p.bright(x0, x1), 0);
    return { tone: bright(on, 122, 137) / bright(off, 122, 137), noise: bright(on, 188, 215) / bright(off, 188, 215), others: unlike(on[0].a, on[1].a) };
  });
  expect(out.tone).toBeGreaterThan(0.8);
  expect(out.tone).toBeLessThan(1.15);
  expect(out.noise).toBeGreaterThan(1.35);
  // As noisy as each other, and different pictures.
  expect(out.others).toBeGreaterThan(300);
});

test("the ring has a tooth for each pulse of an insect or a motor, and a spike for each click, at their times", async ({ page }) => {
  await pictures(page);
  const out = await page.evaluate(() => {
    const { Picture, tone, hiss } = window as any, a = tone(3000), h = hiss(1), low = hiss(2), only = "shapes beats particles";
    // 30 pulses a second, the loudest at 1/60 s, 3/60 s and so on: at 0.05, 0.15 and so on of the ring.
    const beat = (i: number) => a(i) * 10 ** (-(15 * (0.5 + 0.5 * Math.cos((2 * Math.PI * 30 * i) / 32_000))) / 20);
    // A click every 1/15 s.
    const clicks = (i: number) => { const u = i % (32_000 / 15); return u < 400 ? h(i) * Math.exp(-u / 60) : 0.01 * low(i); };
    const teeth = (sound: any, region: number) => new Picture("rings", sound, 7, only, region).teeth();
    const [INSECTS, CLICKS, MOTORS, QUIET] = [0, 4, 5, 9];
    return { insect: teeth(beat, INSECTS), motor: teeth(beat, MOTORS), quiet: teeth(beat, QUIET), steady: [INSECTS, MOTORS].map((r) => teeth(a, r)), clicks: teeth(clicks, CLICKS) };
  });
  // The ring's first tooth can be cut by its start.
  for (const list of [out.insect, out.motor]) {
    expect(list.length).toBeGreaterThan(7);
    expect(list.length).toBeLessThan(11);
    for (const u of list) expect(Math.abs(((10 * u) % 1) - 0.5)).toBeLessThan(0.3);
  }
  // No pulses, no teeth.
  expect(out.quiet).toEqual([]);
  expect(out.steady).toEqual([[], []]);
  for (const at of [0.2, 0.4, 0.6, 0.8]) expect(out.clicks.some((u: number) => Math.abs(u - at) < 0.03), `${at}: ${out.clicks}`).toBe(true);
});

test("a pulse is there from its loudest moment on, grows as it fades, and is as short as its sound", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => {
    const { Sound } = (window as any).oversampleLineSound, RATE = 32_000, tone = (i: number) => 0.02 * Math.sin((2 * Math.PI * 1000 * i) / RATE);
    // A click at 2.5 s that fades by 60 dB in `fall` seconds, over a steady tone.
    const at = (fall: number) => {
      const S = new Sound(RATE, 0), n = RATE / 10, sound = (i: number) => { const u = i / RATE - 2.5; return tone(i) + (u >= 0 ? 0.5 * 10 ** ((-3 * u) / fall) * Math.sin((2 * Math.PI * 4000 * i) / RATE) : 0); };
      const list: any[] = [];
      for (let q = 0; q < 40; q++) S.add(q, Float32Array.from({ length: n }, (_, i) => sound(q * n + i)));
      for (let t = 2.52; t < 2.8; t += 1 / 60) { while (!S.measure(t)); S.use(t); list.push(S.pulses(t - 1 / 3, t).filter((p: any) => Math.abs(p.at - 2.5) < 0.004)); }
      return list;
    };
    return { slow: at(0.4), short: at(0.01) };
  });
  for (const list of [out.slow, out.short]) for (const p of list) expect(p.length).toBe(1);
  const sizes = out.slow.map((p: any[]) => p[0].size);
  for (let i = 1; i < sizes.length; i++) expect(sizes[i]).toBeGreaterThan(sizes[i - 1] - 0.5);
  expect(sizes[sizes.length - 1]).toBeGreaterThan(sizes[0] + 5);
  // It begins and ends at the click, not where the sound before or after it was quietest.
  for (const [p] of out.short) { expect(p.b - p.a).toBeLessThan(0.02); expect(p.size).toBeGreaterThan(15); }
});

test("on the traces a note is solid from its start, and a quiet hum does not flicker", async ({ page }) => {
  await pictures(page);
  const out = await page.evaluate(() => {
    const { Picture, hiss } = window as any, h = hiss(1), RATE = 32_000, START = 6.8, sin = (cycles: number) => Math.sin(2 * Math.PI * cycles);
    // A note from 6.8 s that glides up from 2 kHz by 60 kHz a second, as a bird's do, over quiet
    // hiss. The peak of a glide is wide, so its sides show how solid the line is.
    const note = (i: number) => { const u = i / RATE - START; return 0.02 * h(i) + (u >= 0 && u < 0.2 ? 0.3 * sin(2000 * u + 30_000 * u * u) : 0); };
    // A hum of 1 kHz all the time, with a loud call of 0.15 s every second.
    const hum = (i: number) => 0.01 * sin((1000 * i) / RATE) + 0.002 * h(i) + (i % RATE < 4800 ? 0.3 * sin((4000 * i) / RATE) : 0);
    // How bright the picture is from x0 to x1.
    const bright = (sound: any, t: number, x0 = 0, x1 = 240) => { const p = new Picture("traces", sound, t, "flags"); let sum = 0; for (let i = 0; i < p.a.length; i += 4) { const x = (i / 4) % 240; if (x >= x0 && x < x1) sum += Math.max(p.a[i] - 16, 0); } return sum; };
    return {
      young: [0.012, 0.016, 0.02].map((d) => bright(note, START + d)), old: bright(note, START + 0.04),
      hum: Array.from({ length: 8 }, (_, i) => bright(hum, 6.5 + i / 60, 104, 120)),
    };
  });
  expect(Math.min(...out.young)).toBeGreaterThan(out.old);
  expect(Math.min(...out.hum)).toBeGreaterThan(0.85 * Math.max(...out.hum));
});

test("on the traces only the tip of a clear peak has the colour of its frequency", async ({ page }) => {
  await pictures(page);
  const out = await page.evaluate(() => {
    const { Picture, tone, hiss } = window as any, a = tone(3300), b = hiss(1);
    return { noise: new Picture("traces", b).colours().length, both: new Picture("traces", (i: number) => a(i) + 0.15 * b(i)).colours() };
  });
  expect(out.noise).toBeLessThan(4);
  expect(out.both.length).toBeGreaterThan(5);
  // The peak of 3.3 kHz is at 0.70 of the width, and its tip is narrow.
  expect(out.both[out.both.length - 1] - out.both[0]).toBeLessThan(14);
  expect(out.both[0]).toBeGreaterThan(140);
});

test("a ring keeps what it has of a time when the pitch changes after it", async ({ page }) => {
  await pictures(page);
  const out = await page.evaluate(() => {
    // 2.5 kHz until 6.99 s, then 4 kHz.
    const { Picture, tone } = window as any, a = tone(2500), b = tone(4000), sound = (i: number) => (i < 223_680 ? a(i) : b(i));
    const [before, after] = [6.975, 7.025].map((t) => new Picture("rings", sound, t, "beats"));
    // The part of the ring from 6.72 to 6.95 s, by its angle.
    const lit = (p: any) => new Set(p.lit().filter(([x, y]: number[]) => { const u = (((Math.atan2(y - 80, x - 120) / (2 * Math.PI) - 0.25) % 1) + 1) % 1; return u > 0.16 && u < 0.85; }).map(([x, y]: number[]) => y * 240 + x));
    const p = lit(before), q = lit(after); let same = 0; for (const k of p) if (q.has(k)) same++;
    return { size: p.size, same: same / Math.max(p.size, q.size) };
  });
  expect(out.size).toBeGreaterThan(200);
  expect(out.same).toBeGreaterThan(0.85);
});

test("there is a ring for the lowest and highest sounds and at the start of a recording", async ({ page }) => {
  await pictures(page);
  const out = await page.evaluate(() => {
    const { Picture, tone } = window as any, a = tone(2500);
    return {
      ...Object.fromEntries([50, 60, 100, 14_800].map((hz) => [`${hz} Hz`, new Picture("rings", tone(hz)).lit().length])),
      start: new Picture("rings", (i: number) => a(i + 32_000), 0.01).lit().length,
    };
  });
  for (const [name, lit] of Object.entries(out)) expect(lit, name).toBeGreaterThan(250);
});

test("a frequency just over or under a whole kHz has the colour of its own kHz", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => [2030, 3040, 5050, 7070, 2985, 6985].map((hz) => {
    const { Sound } = (window as any).oversampleLineSound, { bandOf } = (window as any).oversampleLineParts, S = new Sound(32_000, 0);
    for (let p = 0; p < 30; p++) S.add(p, Float32Array.from({ length: 3200 }, (_, i) => 0.3 * Math.sin((2 * Math.PI * hz * (p * 3200 + i)) / 32_000)));
    while (!S.measure(2)); return bandOf(S, S.peaks(200)[0][3]);
  }));
  expect(out).toEqual([2, 3, 5, 7, 2, 6]);
});

/** Calls of a bat, 4 ms from 60 to 35 kHz about 11 times a second, over a little noise: by
 * sample of a recording at 256 kHz. */
const BAT_RATE = 256_000;
const bat = `(i) => {
  const t = i / ${BAT_RATE}, u = (t % 0.0917) / 0.004;
  const call = u < 1 ? 0.3 * Math.sin(Math.PI * u) ** 2 * Math.sin(2 * Math.PI * 0.004 * (60000 * u - 12500 * u * u)) : 0;
  return call + 0.002 * Math.sin(i * i);
}`;

for (const style of STYLES) {
  test(`${style}: a bat's calls in real time have the same picture however it is reached`, async ({ page }) => {
    await open(page);
    const out = await page.evaluate(({ style, bat, rate }) => {
      const { Box, reading, layers, lit, unlike } = window as any, sound = eval(bat);
      const make = () => new Box(style, 0, reading, sound, layers, rate, 10);
      return [0.9, 7.13].map((t) => {
        const seek = make().rest(t);
        const played = make(); played.play(Math.max(0, t - 2), t, 0.05);
        const back = make(); back.play(t + 1, t + 2, 0.1);
        return { t, drawn: lit(seek) > 50, played: unlike(seek, played.rest(t)), back: unlike(seek, back.rest(t)), video: unlike(seek, make().video(t)) };
      });
    }, { style, bat, rate: BAT_RATE });
    expect(out).toEqual(out.map((o) => ({ t: o.t, drawn: true, played: 0, back: 0, video: 0 })));
  });
}

test("a bat's short call is as strong wherever in a frame it is, and has the colour of its 10 kHz", async ({ page }) => {
  await open(page);
  const out = await page.evaluate((rate) => {
    const { Sound } = (window as any).oversampleLineSound, { bandOf } = (window as any).oversampleLineParts;
    const measured = (rate: number, axis: number, slower: number, sound: (t: number) => number) => {
      const S = new Sound(rate, 0, axis, slower);
      for (let p = 0; p < 30; p++) S.add(p, Float32Array.from({ length: rate / 10 }, (_, i) => sound(p / 10 + i / rate)));
      while (!S.measure(2)); S.use(2); return S;
    };
    // 2 ms at 45.5 kHz from 1.8 s on, later by 1 ms each time. Level: the highest of the frames around it.
    const levels = Array.from({ length: 10 }, (_, ms) => {
      const from = 1.8 + ms / 1000, S = measured(rate, 10, 1, (t) => (t >= from && t < from + 0.002 ? 0.3 * Math.sin(2 * Math.PI * 45_500 * t) : 0.0003 * Math.sin((t * rate) ** 2)));
      return Math.max(...[179, 180, 181, 182].map((k) => S.db[k]));
    });
    const tone = (hz: number) => (t: number) => 0.3 * Math.sin(2 * Math.PI * hz * t);
    const band = (S: any) => bandOf(S, S.peaks(200)[0][3]), tones = [23_100, 45_500, 110_700, 39_950, 49_950, 89_950];
    return {
      apart: Math.max(...levels) - Math.min(...levels),
      real: tones.map((hz) => band(measured(rate, 10, 1, tone(hz)))),
      slowed: tones.map((hz) => band(measured(rate / 10, 1, 10, tone(hz / 10)))),
    };
  }, BAT_RATE);
  // With one window in each frame of 10 ms it can be missed.
  expect(out.apart).toBeLessThan(6);
  // The flags of high sound are for each 10 kHz. The last three are just under one.
  expect(out.real).toEqual([2, 4, 1, 3, 4, 8]);
  expect(out.slowed).toEqual(out.real);
});

test("at 500 kHz a video's first picture has all of its sound measured", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => {
    const { Box, reading, layers, unlike } = window as any, rate = 500_000;
    // Loud until 4.5 s before the picture, so that its levels depend on the oldest sound.
    const sound = (i: number) => {
      const t = i / rate, u = (t % 0.0917) / 0.004, loud = t < 15.5 ? 0.6 : 0.02;
      return (u < 1 ? loud * Math.sin(Math.PI * u) ** 2 * Math.sin(2 * Math.PI * 0.004 * (60000 * u - 12500 * u * u)) : 0) + 0.0005 * Math.sin(i * i);
    };
    const make = () => new Box("rings", 0, reading, sound, layers, rate, 10), box = make();
    for (let i = 0; i < 60; i++) box.frame(20);
    return unlike(box.pixels(), make().video(20));
  });
  expect(out).toBe(0);
});

test("in real time Traces and Scope show a bat's calls between their lines and figures", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(({ bat, rate }) => {
    const { Sound, STEP, orbit } = (window as any).oversampleLineSound, call = eval(bat);
    // Also with wind that is louder than the calls: noise under 1.5 kHz.
    const inWind = (much: number) => {
      const S = new Sound(rate, 0, 10); let low = 0, lower = 0, seed = 1;
      for (let p = 0; p < 50; p++) S.add(p, Float32Array.from({ length: rate / 10 }, (_, i) => {
        seed = (Math.imul(seed, 1_664_525) + 1_013_904_223) | 0; low += 0.036 * (seed / 2 ** 31 - low); lower += 0.036 * (low - lower);
        return call(p * (rate / 10) + i) + much * lower;
      }));
      while (!S.measure(4)); S.use(4);
      // Each time that a line or a figure stands for, the call in it is where it looks.
      const found = (every: number) => {
        let calls = 0, seen = 0, pitched = 0;
        for (let k = Math.ceil(1.5 / every); (k + 1) * every < 4; k++) {
          const from = k * every, to = (k + 1) * every, first = Math.ceil(from / 0.0917) * 0.0917, at = S.loudest(from, to);
          // A call in the frame where two times meet is in one of the two.
          if (first < from + 0.005 || first + 0.009 > to) continue;
          calls++; const u = at - Math.round(at / 0.0917) * 0.0917, hz = S.hz(S.peak[Math.floor(at / STEP)]);
          if (u > -0.001 && u < 0.005) seen++; if (hz > 30_000 && hz < 65_000) pitched++;
        }
        return { many: calls > 10, seen: seen / calls, pitched: pitched / calls };
      };
      const again = orbit(S, S.loudest(2, 2.1), 360).again.reduce((n: number, x: number) => n + x, 0) / 360;
      return { traces: found(1 / 9), scope: found(0.05), again };
    };
    return [0, 6].map(inWind);
  }, { bat, rate: BAT_RATE });
  expect(out[0].again).toBeGreaterThan(0.6);
  for (const { traces, scope } of out) for (const of of [traces, scope]) {
    expect(of.many).toBe(true); expect(of.seen).toBeGreaterThan(0.9); expect(of.pitched).toBeGreaterThan(0.8);
  }
});

test("in real time each frame of the sound is in one line of Traces and one figure of Scope", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(({ bat, rate, STEP }) => {
    const { Box } = window as any, { Sound } = (window as any).oversampleLineSound, of = Sound.prototype.loudest;
    const none = () => [[], new Array(96).fill(0)], reading = () => Array.from({ length: 58 }, (_, i) => (i === 0 ? 1 : 0));
    return ["traces", "scope"].map((style) => {
      // The times that a picture's lines or figures ask for, from the oldest on.
      const asked: number[][] = []; let S: any;
      Sound.prototype.loudest = function (t0: number, t1: number) { asked.push([t0, t1]); S = this; return of.call(this, t0, t1); };
      new Box(style, 0, reading, eval(bat), none, rate, 10).video(8); Sound.prototype.loudest = of;
      const used = new Map<number, number>(), first = Math.ceil(asked[0][0] / STEP) + 1, last = Math.floor(asked[asked.length - 1][0] / STEP) - 1;
      for (let k = first; k <= last; k++) {
        S.db.fill(-60); S.db[k % S.db.length] = -10;
        used.set(k, asked.filter(([t0, t1]) => Math.floor(of.call(S, t0, t1) / STEP) === k).length);
      }
      // A line that has just begun has no frame after its moment: another picture would come
      // once that is measured.
      let after = 0; S.db.forEach((_: number, i: number) => { S.db[i] = i; });
      for (let t = 6; t < 8; t += 0.001) for (const every of [1 / 9, 0.05]) if (Math.floor(of.call(S, Math.floor(t / every) * every, t) / STEP + 1e-6) > Math.floor(t / STEP + 1e-6)) after++;
      return { style, frames: used.size > 20, once: [...used.values()].every((n) => n === 1), after };
    });
  }, { bat, rate: BAT_RATE, STEP: 0.01 });
  expect(out).toEqual(["traces", "scope"].map((style) => ({ style, frames: true, once: true, after: 0 })));
});

test("there is no sound over half the sample rate", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => [[96_000, 10, 1], [192_000, 10, 1], [19_200, 1, 10], [32_000, 1, 1]].map(([rate, axis, slower]) => {
    const { Sound, BINS } = (window as any).oversampleLineSound, S = new Sound(rate, 0, axis, slower);
    for (let p = 0; p < 30; p++) S.add(p, Float32Array.from({ length: rate / 10 }, (_, i) => 0.1 * Math.sin((p * rate + i) ** 2)));
    while (!S.measure(2)); S.use(2);
    const over = Array.from({ length: BINS }, (_, b) => b).filter((b) => S.hz(b / BINS) >= rate / 2);
    return [over.length, over.filter((b) => S.level(200, b) > 0).length];
  }));
  expect(out).toEqual([[36, 0], [14, 0], [14, 0], [0, 0]]);
});

test("Scope's colour goes slowly from one frequency to the next", async ({ page }) => {
  await pictures(page);
  const out = await page.evaluate(() => {
    const { Picture, tone, hiss } = window as any, [a, b, n] = [tone(2500), tone(5500), hiss(1)];
    const run = (sound: any, from: number, to: number) => {
      let step = 0, was: number[] | null = null; const all: number[][] = [];
      for (let t = from; t < to; t += 1 / 30) { const m = new Picture("scope", sound, t).mean(); if (was) step = Math.max(step, ...m.map((v, i) => Math.abs(v - was![i]))); was = m; all.push(m); }
      return { step, first: all[0], last: all[all.length - 1] };
    };
    // From the one to the other between 6.5 and 7.5 s; and both equally loud.
    const x = (i: number) => Math.min(1, Math.max(0, i / 32_000 - 6.5));
    return { fade: run((i: number) => (1 - x(i)) * a(i) + x(i) * b(i), 6.6, 7.4), equal: run((i: number) => 0.5 * a(i) + 0.5 * b(i) + 0.03 * n(i), 6.8, 7.2) };
  });
  expect(out.fade.first[0] - out.fade.first[1]).toBeGreaterThan(60);
  expect(out.fade.last[1] - out.fade.last[0]).toBeGreaterThan(60);
  expect(out.fade.step).toBeLessThan(60);
  expect(out.equal.step).toBeLessThan(60);
});

test("digital silence is a plain grey line", async ({ page }) => {
  await open(page);
  const out = await page.evaluate((VALUES) => {
    const { Box } = window as any;
    return ["rings", "traces"].map((style) => {
      const a: Uint8ClampedArray = new Box(style, 0, () => new Array(VALUES).fill(0), () => 0).rest(7.13);
      let grey = 0, other = 0;
      for (let i = 0; i < a.length; i += 4) {
        const c = [a[i], a[i + 1], a[i + 2]], most = Math.max(...c);
        if (a[i + 3] < 60) continue;
        if (most > 60 && most - Math.min(...c) < 40) grey++;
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

test("notes are drawn in the colour of their name, and can be turned off", async ({ page }) => {
  await open(page);
  const out = await page.evaluate((styles) => {
    const { Box, unlike } = window as any, L = (window as any).oversampleLineDrawing;
    const none = () => [[], new Array(96).fill(0)], plain = () => [1, ...new Array(57).fill(0)];
    // A4 from 6 s to 8 s.
    const sound = (i: number) => { const t = i / 32_000; return (t > 6 && t < 8 ? 0.3 * Math.sin(2 * Math.PI * 440 * t) : 0) + 0.001 * Math.sin(i * i); };
    return styles.map((style) => {
      const box = new Box(style, 0, plain, sound, none), before = box.video(7.5);
      L.music(box.el, Float32Array.from([69, 6, 8, 0.9]), null);
      const on = box.video(7.5); L.picture(box.el, 7.5, style, 1, "played");
      const off = box.pixels();
      return { style, drawn: unlike(on, before) > 200, off: unlike(off, before) };
    });
  }, ["rings-traces", "rings", "traces", "strokes"]);
  expect(out).toEqual(["rings-traces", "rings", "traces", "strokes"].map((style) => ({ style, drawn: true, off: 0 })));
});

test("the notes that sound in music have an outline in the ring, with four corners at most", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => {
    const { Sound } = (window as any).oversampleLineSound, { noteShape } = (window as any).oversampleLineMusic;
    const heard = (midi: number[], region = 1, tune = 1, from = 6) => {
      // Each note has a tone of its own, the first ones the loudest.
      const tone = (i: number) => midi.reduce((sum, m, n) => sum + 0.1 * 0.8 ** n * Math.sin((2 * Math.PI * 440 * 2 ** ((m - 69) / 12) * i) / 32_000), 0);
      const S = new Sound(32_000, 0), t = 7.5;
      for (let p = 0; p < 80; p++) S.add(p, Float32Array.from({ length: 3200 }, (_, i) => (p < 60 ? 0 : tone(p * 3200 + i)) + 1e-4 * Math.sin((p * 3200 + i) ** 2)));
      while (!S.measure(t));
      const shares = new Map(Array.from({ length: 30 }, (_, m) => [m, Array.from({ length: 58 }, (_, i) => (i === region ? 1 : 0))]));
      const v = { sound: S, off: new Set(), notes: midi.map((m) => ({ midi: m, a: from, b: 8, sure: 0.9 })), shares, now: t, late: 6 };
      const names = "C C# D D# E F F# G G# A A# B".split(" "), sides: string[] = []; let start = "", dots = 0;
      const name = (x: number, y: number) => names[Math.round(((Math.atan2(x, -y) / (2 * Math.PI)) * 12 + 12) % 12) % 12];
      const g = { save() {}, restore() {}, setLineDash() {}, beginPath() {}, stroke() {}, fill() { dots++; }, arc() {}, moveTo: (x: number, y: number) => { start = name(x, y); }, lineTo: (x: number, y: number) => { sides.push(`${start}-${name(x, y)}`); } };
      noteShape(g, v, { tune, light: [255, 255, 255] }, t, 100, 1);
      return [sides.sort().join(" "), dots];
    };
    // The strength of every side of a chord of five equally sure notes, held for 3 s, at
    // times 1/30 s apart.
    const held = (midi: number[], how = "held") => {
      const S = new Sound(32_000, 0), tone = (i: number) => midi.reduce((sum, m) => { for (let h = 1; h < 6; h++) sum += (0.05 / h) * Math.sin((2 * Math.PI * 440 * 2 ** ((m - 69) / 12) * h * i) / 32_000); return sum; }, 0);
      for (let p = 0; p < 100; p++) S.add(p, Float32Array.from({ length: 3200 }, (_, i) => (p < 60 || p >= 90 ? 0 : tone(p * 3200 + i)) + 1e-4 * Math.sin((p * 3200 + i) ** 2)));
      const shares = new Map(Array.from({ length: 30 }, (_, m) => [m, Array.from({ length: 58 }, (_, i) => (i === 1 ? 1 : 0))]));
      let before: Map<string, number> | null = null, jump = 0, least = 9;
      for (let t = 6.3; t < 8.9; t += 1 / 30) {
        while (!S.measure(t));
        // Struck: again every 0.5 s, with 0.05 s between.
        const times = how === "struck" ? [6, 6.5, 7, 7.5, 8, 8.5].map((a) => [a, a + 0.45]) : [[6, how === "ends" ? 8 : 9]];
        const v = { sound: S, off: new Set(), notes: times.flatMap(([a, b]) => midi.map((m) => ({ midi: m, a, b, sure: 0.9 }))), shares, now: t, late: 6 };
        const sides = new Map<string, number>(); let start = "";
        const g = { save() {}, restore() {}, setLineDash() {}, beginPath() {}, fill() {}, arc() {}, strokeStyle: "", moveTo: (x: number, y: number) => { start = String(Math.round(Math.atan2(x, -y) * 6 / Math.PI)); }, lineTo(x: number, y: number) { sides.set(`${start} ${Math.round(Math.atan2(x, -y) * 6 / Math.PI)}`, Number(/([\d.]+)\)$/.exec(this.strokeStyle)![1])); }, stroke() {} };
        noteShape(g, v, { tune: 1, light: [255, 255, 255] }, t, 100, 1);
        least = Math.min(least, [...sides.values()].filter((x) => x > 0.3).length);
        if (before) for (const k of new Set([...before.keys(), ...sides.keys()])) jump = Math.max(jump, Math.abs((before.get(k) || 0) - (sides.get(k) || 0)));
        before = sides;
      }
      return [least, jump < 0.35];
    };
    return {
      held: [[48, 52, 55, 58, 62], [48, 51, 55, 58, 62, 65]].map((midi) => held(midi)),
      struck: held([48, 52, 55, 58, 62], "struck"), ends: held([48, 52, 55, 58, 62], "ends"),
      one: heard([60]), fifth: heard([48, 67]), major: heard([60, 64, 67]), octaves: heard([48, 64, 79]),
      four: heard([60, 64, 67, 70]), many: [3, 4].includes(heard([60, 62, 64, 65, 67, 69])[1] as number),
      talk: heard([60, 64, 67], 8), noMusic: heard([60, 64, 67], 9, 0),
    };
  });
  expect(out).toEqual({
    held: [[4, true], [4, true]], struck: [4, true], ends: [0, true],
    one: ["", 1], fifth: ["C-G", 2], major: ["C-E C-G E-G", 3], octaves: ["C-E C-G E-G", 3],
    four: ["C-A# C-E E-G G-A#", 4], many: true, talk: ["", 0], noMusic: ["", 0],
  });
});

test("the ring has the mark of music only while no notes have an outline in it", async ({ page }) => {
  await open(page);
  const out = await page.evaluate((FIRST_MARK) => {
    const { Box, unlike } = window as any, L = (window as any).oversampleLineDrawing;
    const music = FIRST_MARK + (window as any).oversampleLineMarks.MARKS.findIndex((m: any) => m.id === "music");
    const none = () => [[], new Array(96).fill(0)], sound = (i: number) => 0.2 * Math.sin((2 * Math.PI * 262 * i) / 32_000) + 0.001 * Math.sin(i * i);
    const drawn = (mark: number, notes: number[] | null) => {
      const box = new Box("rings", 0, () => Array.from({ length: 58 }, (_, i) => (i === 1 ? 1 : i === music ? mark : 0)), sound, none);
      L.music(box.el, notes && Float32Array.from(notes), null); return box.video(8);
    };
    const mark = (notes: number[] | null) => unlike(drawn(1, notes), drawn(0, notes)) > 200;
    return { unknown: mark(null), none: mark([]), old: mark([60, 1, 3, 0.9]), chord: mark([60, 4, 9, 0.9, 64, 4, 9, 0.9]) };
  }, FIRST_MARK);
  expect(out).toEqual({ unknown: true, none: true, old: true, chord: false });
});

test("the rings swell with the beats only in music", async ({ page }) => {
  await open(page);
  const out = await page.evaluate((MUSIC) => {
    const { Box, unlike } = window as any, L = (window as any).oversampleLineDrawing;
    const none = () => [[], new Array(96).fill(0)];
    const region = (r: number) => () => Array.from({ length: 58 }, (_, i) => (i === r ? 1 : 0));
    // A hit each second, which is too seldom for the swelling with even repeats.
    const sound = (i: number) => { const t = i / 32_000, u = t % 1; return 0.4 * Math.exp(-8 * u) * Math.sin(2 * Math.PI * 500 * t) + 0.002 * Math.sin(i * i); };
    const changes = (r: number) => {
      const box = new Box("rings", 0, region(r), sound, none);
      L.music(box.el, null, Float64Array.from({ length: 24 }, (_, i) => (i % 2 ? 0 : i / 2)));
      return [7.03, 7.8].map((t) => { const on = box.video(t); L.picture(box.el, t, "rings", 1, "beats"); return unlike(on, box.pixels()); });
    };
    return { music: changes(MUSIC), other: changes(0) };
  }, 1);
  // Much just after the beat, less long after it.
  expect(out.music[0]).toBeGreaterThan(1000);
  expect(out.music[1]).toBeLessThan(out.music[0]);
  expect(out.other).toEqual([0, 0]);
});

/** The Abstract view's picture of `spans`, each [from, to] in s, in a canvas of 256 x 300 px
 * that goes from `t0` to `t1` (js/line-strokes.js), made in the order given. */
async function abstract(page: Page, t0: number, t1: number, spans: [number, number][], off = "", hz = [0, 24_000]) {
  return page.evaluate(({ t0, t1, spans, off, hz }) => {
    const canvas = Object.assign(document.createElement("canvas"), { width: 256, height: 300 });
    const g = canvas.getContext("2d")!;
    const box = new (window as any).Box("strokes");
    for (const [from, to] of spans) {
      while (box.send(to));
      const x = (s: number) => ((s - t0) / (t1 - t0)) * 256;
      const place = { x: x(from), wide: x(to) - x(from), high: 300, lo: hz[0], hi: hz[1], z: 1 };
      while (!(window as any).oversampleLineDrawing.abstract(box.el, g, from, to, place, off));
    }
    return [...g.getImageData(0, 0, 256, 300).data];
  }, { t0, t1, spans, off, hz });
}
/** How many px of `a` and `b` differ by more than rounding. */
const differ = (a: number[], b: number[]) => a.filter((v, i) => Math.abs(v - b[i]) > 2).length;

test("Abstract: a part has the same picture in one piece, in parts and in any order", async ({ page }) => {
  await open(page);
  for (const t of [0, 8, 40]) {
    const whole = await abstract(page, t, t + 2, [[t, t + 2]]);
    expect(whole.filter((v, i) => i % 4 < 3 && v > 90).length, `${t} s has lines`).toBeGreaterThan(500);
    const halves: [number, number][] = [[t, t + 1], [t + 1, t + 2]];
    // At the edge between two parts the browser rounds some px of a curve another way:
    // up to 60 of the 307,200 values. Lines that end there give many more.
    expect(differ(whole, await abstract(page, t, t + 2, halves)), `${t} s in halves`).toBeLessThan(100);
    expect(differ(whole, await abstract(page, t, t + 2, [halves[1], halves[0]])), `${t} s backwards`).toBeLessThan(100);
    const after = await abstract(page, t, t + 2, [[t + 20, t + 22], [t, t + 2]]);
    expect(differ(whole, after), `${t} s after a later part`).toBe(0);
  }
});

test("Abstract: it is opaque up to 15 kHz and clear above, at the frequencies of the view", async ({ page }) => {
  await open(page);
  // The row where 15 kHz is, from 0 to 24 kHz and from 10 to 20 kHz.
  for (const [hz, row] of [[[0, 24_000], 112.5], [[10_000, 20_000], 150]] as const) {
    const a = await abstract(page, 8, 10, [[8, 10]], "up down level click textures", [...hz]);
    const alpha = (y: number) => a[(Math.floor(y) * 256 + 100) * 4 + 3];
    expect([alpha(row - 3), alpha(row + 3), alpha(299)]).toEqual([0, 255, 255]);
  }
  // A 220 Hz to 7 kHz sound: each part adds something.
  const all = await abstract(page, 8, 10, [[8, 10]]);
  for (const off of ["up", "down", "level", "click", "textures"]) {
    expect(differ(all, await abstract(page, 8, 10, [[8, 10]], off)), off).toBeGreaterThan(20);
  }
});

test("the rings swell most with the first beat of a bar", async ({ page }) => {
  await open(page);
  const out = await page.evaluate(() => {
    const { Box } = window as any, L = (window as any).oversampleLineDrawing;
    const music = () => Array.from({ length: 58 }, (_, i) => (i === 1 ? 1 : 0));
    const none = () => [[], new Array(96).fill(0)];
    // The same hit each second.
    const sound = (i: number) => { const t = i / 32_000, u = t % 1; return 0.4 * Math.exp(-8 * u) * Math.sin(2 * Math.PI * 500 * t); };
    // How far from the middle the newest ring is just after the beat at 7 s, against
    // the same ring without beats.
    const size = (box: any, off: string) => {
      L.picture(box.el, 7.03, "rings", 1, off);
      const px: Uint8ClampedArray = box.pixels();
      let [sum, all] = [0, 0];
      for (let i = 0; i < 240 * 160; i++) {
        const a = px[4 * i + 3];
        sum += a * Math.hypot((i % 240) + 0.5 - 120, Math.floor(i / 240) + 0.5 - 80); all += a;
      }
      return sum / all;
    };
    const swells = (first: number[]) => {
      const box = new Box("rings", 0, music, sound, none);
      L.music(box.el, null, Float64Array.from({ length: 24 }, (_, i) => (i % 2 ? Number(first.includes((i - 1) / 2)) : i / 2)));
      box.video(7.03);
      return size(box, "older") / size(box, "older beats");
    };
    return { first: swells([3, 7, 11]), other: swells([4, 8]), unknown: swells([]) };
  });
  expect(out.first).toBeGreaterThan(out.unknown + 0.01);
  expect(out.unknown).toBeGreaterThan(out.other + 0.01);
  expect(out.other).toBeGreaterThan(1.02);
});

test("textures are grey, as in the menu", async ({ page }) => {
  await open(page);
  const only = await abstract(page, 8, 10, [[8, 10]], "up down level click");
  const px = Array.from({ length: only.length / 4 }, (_, i) => only.slice(4 * i, 4 * i + 3));
  expect(px.filter((c) => Math.max(...c) > 90).length).toBeGreaterThan(200);
  expect(px.filter((c) => Math.max(...c) - Math.min(...c) > 25).length).toBe(0);
});
