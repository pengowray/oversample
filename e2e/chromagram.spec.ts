import { test, expect, type Page } from "@playwright/test";
import * as fs from "node:fs";
import { RATE, at, canvas, hz, rowsAt, snapshot, tonesWav, type Octaves, type Tone } from "./chroma_util";

/**
 * The Chromagram: notes over time as a piano roll (src/canvas/note_tiles.rs,
 * oversample-core/src/dsp/notes.rs). It shows the octaves with notes in the
 * file, and at least two (src/canvas/note_fit.rs).
 */

const KEYS_PX = 32;

/** Opens a file in the Chromagram. Gives the errors of the page. */
async function open(page: Page, file: ReturnType<typeof tonesWav>) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  const input = page.locator('input[type="file"][accept*=".wav"]').first();
  await input.waitFor({ state: "attached" });
  await input.setInputFiles(file);
  await expect.poll(async () => (await snapshot(page)).currentFile, { timeout: 60_000 }).toBe(file.name);
  await page.locator(".view-radio-group .mode-radio-btn").first().click();
  await page.getByRole("tab", { name: "Chromagram" }).click();
  await page.keyboard.press("Escape");
  await expect(canvas(page)).toHaveAttribute("data-ready", "true", { timeout: 30_000 });
  return errors;
}

/** Zooms with the wheel over the zoom corner until `done`. */
async function zoomTo(page: Page, wheel: number, done: (zoom: number) => boolean) {
  const half = (await page.locator(".main-view .zoom-half-time button").boundingBox())!;
  await page.mouse.move(half.x + half.width / 2, half.y + half.height / 2);
  for (let i = 0; i < 80 && !done((await snapshot(page)).zoom); i++) {
    await page.mouse.wheel(0, wheel);
    await page.waitForTimeout(60);
  }
  await expect(canvas(page)).toHaveAttribute("data-ready", "true", { timeout: 30_000 });
}

/** Moves the pointer to the middle of a note's row. */
async function pointAt(page: Page, note: number, { first, count }: Octaves) {
  const box = (await canvas(page).boundingBox())!;
  await page.mouse.move(box.x + 200, box.y + box.height * (1 - (note - first * 12 + 0.5) / (count * 12)));
}
const noteName = (page: Page) => page.locator(".chroma-note");

async function menu(page: Page, button: string | RegExp) {
  await page.locator(".view-radio-group .mode-radio-btn").first().click();
  await page.getByRole("button", { name: button }).click();
  await page.keyboard.press("Escape");
  await expect(canvas(page)).toHaveAttribute("data-ready", "true", { timeout: 30_000 });
}

test("each note has its own row, and only its own row is bright", async ({ page }) => {
  // E2, A4, C and D flat of octave 5 together, A6.
  const notes = [[at(4, 2)], [at(9, 4)], [at(0, 5), at(1, 5)], [at(9, 6)]];
  const tones = notes.flatMap((own, i) => own.map((n) => ({ from: i + 0.1, to: i + 0.9, hz: hz(n) })));
  const errors = await open(page, tonesWav("notes.wav", 5, tones));
  const octaves = { first: 2, count: 5 };
  for (const [i, own] of notes.entries()) {
    const light = await rowsAt(page, octaves, i + 0.5);
    const rows = own.map((n) => n - octaves.first * 12);
    const others = light.filter((_, r) => !rows.includes(r));
    for (const r of rows) expect(light[r], `row ${r}`).toBeGreaterThan(0.35);
    expect(Math.max(...others), `beside row ${rows}`).toBeLessThan(0.15);
  }
  expect(errors).toEqual([]);
});

test("the notes that the model hears are marked, and the Overlays menu turns the marks off", async ({ page }) => {
  // The first 2 s are a piano, the last 2 s speech.
  const buffer = fs.readFileSync("research/small-models/app/test.wav");
  const errors = await open(page, { name: "piano.wav", mimeType: "audio/wav", buffer });
  // The marks are white; the Chromagram's own colours are not.
  const white = () =>
    canvas(page).evaluate((c: HTMLCanvasElement) => {
      const d = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
      let n = 0;
      for (let i = 0; i < d.length; i += 4) if (Math.min(d[i], d[i + 1], d[i + 2]) > 185) n++;
      return n;
    });
  // The marks come a part at a time: wait until there are no more for a second.
  let on = 0;
  await expect.poll(async () => {
    const before = on;
    on = await white();
    return on > 300 && on === before;
  }, { timeout: 30_000, intervals: [1000] }).toBe(true);
  await page.locator(".overlays-btn").first().click();
  const notes = page.getByRole("switch", { name: "Music notes" });
  await notes.click();
  await expect.poll(white).toBeLessThan(on / 4);
  await notes.click();
  await expect.poll(white).toBe(on);
  expect(errors).toEqual([]);
});

test("a worker that doesn't know the notes network: the Overlays menu says so after 20 s", async ({ page }) => {
  // As the script of an older version of the app that the browser has kept.
  await page.route("**/birdnet-worker_loader.js", (r) =>
    r.fulfill({ contentType: "text/javascript", body: 'postMessage({ msg: { type: "Ready" } });' }));
  const buffer = fs.readFileSync("research/small-models/app/test.wav");
  const errors = await open(page, { name: "piano.wav", mimeType: "audio/wav", buffer });
  await page.locator(".overlays-btn").first().click();
  const row = page.locator(".overlay-row", { hasText: "Music notes" });
  await expect(row).toContainText("Couldn't load: no answer from the worker", { timeout: 40_000 });
  expect(errors).toEqual([]);
});

test("the note at the pointer is named, and Auto shows the octaves with notes", async ({ page }) => {
  await open(page, tonesWav("notes.wav", 3, [{ from: 0.5, to: 2, hz: 440 }]));
  // An octave alone would have very high rows, so the next one is there too.
  await pointAt(page, at(9, 4), { first: 4, count: 2 });
  await expect(noteName(page)).toHaveText("A4 440\u00a0Hz");
  await pointAt(page, at(11, 5), { first: 4, count: 2 });
  await expect(noteName(page)).toHaveText("B5 988\u00a0Hz");
  await page.locator(".view-radio-group .mode-radio-btn").first().click();
  await expect(page.getByRole("button", { name: "Auto (C4\u2013B5)" })).toBeVisible();
  await page.keyboard.press("Escape");
  await menu(page, /^Musical/);
  await pointAt(page, at(0, 7), { first: 0, count: 9 });
  await expect(noteName(page)).toHaveText("C7 2.09\u00a0kHz");
  // In the 12-note layout a row has all octaves of a note.
  await menu(page, "12 notes");
  await pointAt(page, 9, { first: 0, count: 1 });
  // Its name is on the key.
  await expect(noteName(page)).toHaveText("");
  const box = (await canvas(page).boundingBox())!;
  await page.mouse.move(box.x + 210, box.y - 30);
  await expect(noteName(page)).toHaveCount(0);
});

test("the rows follow the tuning of the recording", async ({ page }) => {
  // C, F, G and A minor chords, 40 cents above A4 = 440 Hz.
  const chords = [[0, 4, 7], [5, 9, 12], [7, 11, 14], [9, 12, 16]];
  const tones = chords.flatMap((chord, i) =>
    chord.map((n) => ({ from: i * 1.5 + 0.05, to: i * 1.5 + 1.45, hz: hz(at(n, 4) + 0.4), loud: 0.1 })),
  );
  await open(page, tonesWav("sharp.wav", 6, tones));
  const octaves = { first: 4, count: 2 };
  await pointAt(page, at(9, 4), octaves);
  await expect(noteName(page)).toHaveText("A4 450\u00a0Hz");
  const contrast = async () => {
    const light = await rowsAt(page, octaves, 0.75);
    const others = light.filter((_, r) => ![0, 4, 7].includes(r));
    return Math.min(light[0], light[4], light[7]) - Math.max(...others);
  };
  const matched = await contrast();
  expect(matched).toBeGreaterThan(0.3);
  await menu(page, "A4 = 440\u00a0Hz");
  await pointAt(page, at(9, 4), octaves);
  await expect(noteName(page)).toHaveText("A4 440\u00a0Hz");
  await expect.poll(contrast).toBeLessThan(matched - 0.1);
  await menu(page, /^Match recording \(A4 = 450\sHz\)/);
  await expect.poll(contrast).toBeCloseTo(matched, 1);
});

test("short notes stay in the picture when it is zoomed out", async ({ page }) => {
  test.setTimeout(120_000);
  // 50 ms each. At the farthest zoom a pixel is 0.5 s long.
  const times = [31.37, 60.02, 88.8, 121.11, 150.49];
  const note = at(9, 5);
  const long = { from: 5, to: 15, hz: hz(at(0, 3)) };
  await open(page, tonesWav("short.wav", 200, [long, ...times.map((t) => ({ from: t, to: t + 0.05, hz: hz(note) }))]));
  for (const zoom of [0.3, 0.02]) {
    await zoomTo(page, 100, (z) => z <= zoom * 1.01);
    // Only parts of a file this long are looked at when it is opened. The
    // octave of the short notes is added when a tile has one.
    const octaves = { first: 3, count: 3 };
    await pointAt(page, note, octaves);
    await expect(noteName(page)).toHaveText("A5 880\u00a0Hz");
    for (const t of times) {
      const { scrollOffset, zoom: now } = await snapshot(page);
      const width = await canvas(page).evaluate((c: HTMLCanvasElement) => c.width);
      const x = ((t - scrollOffset) * now * RATE) / 512;
      if (x < KEYS_PX + 5 || x > width - 5) continue;
      const light = await rowsAt(page, octaves, t + 0.025, 5);
      expect(light[note - octaves.first * 12], `zoom ${zoom}, ${t} s`).toBeGreaterThan(0.2);
    }
  }
});

test("the picture stays the same while it scrolls", async ({ page }) => {
  test.setTimeout(120_000);
  const tones: Tone[] = [];
  for (let i = 0; i < 700; i++) tones.push({ from: i * 0.17, to: i * 0.17 + 0.06, hz: hz(at((i * 7) % 12, 3 + (i % 3))) });
  await open(page, tonesWav("scroll.wav", 120, tones));
  await zoomTo(page, 100, (z) => z <= 0.2);
  const worst = await page.evaluate(async (edge) => {
    const c = document.querySelector<HTMLCanvasElement>(".main-view .chart-stage canvas")!;
    const box = c.getBoundingClientRect();
    const w = window as unknown as { __oversample_test: () => Snapshot };
    const px = () => {
      const s = w.__oversample_test();
      return Math.round((s.scrollOffset * s.zoom * 48_000) / 512);
    };
    const copy = async () => {
      do await new Promise((done) => setTimeout(done, 100));
      while (c.dataset.ready !== "true");
      return { at: px(), data: c.getContext("2d")!.getImageData(0, 0, c.width, c.height) };
    };
    // Tiles beside the view change the brightness a little when they come.
    await new Promise((done) => setTimeout(done, 1500));
    let before = await copy();
    const out: { by: number; change: number }[] = [];
    for (let step = 0; step < 12; step++) {
      c.dispatchEvent(
        new WheelEvent("wheel", { deltaY: 3 + (step % 5) * 2.3, clientX: box.left + 300, clientY: box.top + 200, bubbles: true, cancelable: true }),
      );
      const now = await copy();
      const by = now.at - before.at;
      let sum = 0;
      let n = 0;
      for (let y = 0; y < c.height; y += 3) {
        for (let x = edge + 60; x < c.width - by - 5; x++) {
          const i = (y * c.width + x) * 4;
          for (let k = 0; k < 3; k++) sum += Math.abs(now.data.data[i + k] - before.data.data[i + by * 4 + k]);
          n += 3;
        }
      }
      out.push({ by, change: sum / n });
      before = now;
    }
    return out;
  }, KEYS_PX);
  console.log(worst.map((s) => `${s.by}px ${s.change.toFixed(2)}`).join(" "));
  expect(worst.some((s) => s.by > 0)).toBe(true);
  for (const s of worst) expect.soft(s.change).toBeLessThan(0.5);
});
