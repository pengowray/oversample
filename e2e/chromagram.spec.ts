import { test, expect, type Page } from "@playwright/test";

/**
 * The Chromagram: notes over time as a piano roll (src/canvas/note_tiles.rs,
 * oversample-core/src/dsp/notes.rs). The first and last octave it shows for a
 * 48 kHz file are 1 and 7.
 */

const RATE = 48_000;
const KEYS_PX = 32;
const ROWS = 7 * 12;

type Tone = { from: number; to: number; hz: number; loud?: number };

/** 16-bit WAV with sine tones, each with 5 ms of fade at its ends. */
function tonesWav(name: string, seconds: number, tones: Tone[]) {
  const n = RATE * seconds;
  const x = new Float64Array(n);
  for (const { from, to, hz, loud = 0.2 } of tones) {
    const a = Math.round(from * RATE);
    const b = Math.round(to * RATE);
    for (let i = a; i < b; i++) {
      const fade = Math.min(1, (i - a) / 240, (b - i) / 240);
      x[i] += loud * fade * Math.sin((2 * Math.PI * hz * i) / RATE);
    }
  }
  const b = Buffer.alloc(44 + n * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) b.writeInt16LE(Math.round(x[i] * 32767), 44 + i * 2);
  return { name, mimeType: "audio/wav", buffer: b };
}

type Snapshot = { currentFile: string | null; scrollOffset: number; zoom: number };
const snapshot = (page: Page) =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snapshot }).__oversample_test());

const canvas = (page: Page) => page.locator(".main-view .chart-stage canvas").first();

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

/** The mean brightness (0 to 1) of each note's row at a time, the lowest note first. */
function rowsAt(page: Page, time: number, pxWide = 1) {
  return page.evaluate(
    ([time, pxWide, rows]) => {
      const w = window as unknown as { __oversample_test: () => Snapshot };
      const c = document.querySelector<HTMLCanvasElement>(".main-view .chart-stage canvas")!;
      const { scrollOffset, zoom } = w.__oversample_test();
      const x = Math.round(((time - scrollOffset) * zoom * 48_000) / 512);
      const data = c.getContext("2d")!.getImageData(x - Math.floor(pxWide / 2), 0, pxWide, c.height);
      const out: number[] = [];
      for (let row = 0; row < rows; row++) {
        // The middle of the row.
        const y = Math.floor(c.height - (row + 0.5) * (c.height / rows));
        let most = 0;
        for (let i = 0; i < pxWide; i++) {
          const at = (y * pxWide + i) * 4;
          most = Math.max(most, (data.data[at] + data.data[at + 1] + data.data[at + 2]) / 765);
        }
        out.push(most);
      }
      return out;
    },
    [time, pxWide, ROWS] as const,
  );
}

/** Rows from C1 up. */
const row = (note: number, octave: number) => (octave - 1) * 12 + note;
const hz = (r: number) => 440 * 2 ** ((r - row(9, 4)) / 12);

test("each note has its own row, and only its own row is bright", async ({ page }) => {
  // E2, A4, C and D flat of octave 5 together, A6.
  const notes = [[row(4, 2)], [row(9, 4)], [row(0, 5), row(1, 5)], [row(9, 6)]];
  const tones = notes.flatMap((rows, i) => rows.map((r) => ({ from: i + 0.1, to: i + 0.9, hz: hz(r) })));
  const errors = await open(page, tonesWav("notes.wav", 5, tones));
  for (const [i, own] of notes.entries()) {
    const light = await rowsAt(page, i + 0.5);
    const others = light.filter((_, r) => !own.includes(r));
    for (const r of own) expect(light[r], `note ${r}`).toBeGreaterThan(0.35);
    expect(Math.max(...others), `beside note ${own}`).toBeLessThan(0.15);
  }
  expect(errors).toEqual([]);
});

test("the note at the pointer is named", async ({ page }) => {
  await open(page, tonesWav("notes.wav", 3, [{ from: 0.5, to: 2, hz: 440 }]));
  const box = (await canvas(page).boundingBox())!;
  const at = (r: number) => box.y + box.height * (1 - (r + 0.5) / ROWS);
  await page.mouse.move(box.x + 200, at(row(9, 4)));
  await expect(page.locator(".chroma-note")).toHaveText("A4 440\u00a0Hz");
  await page.mouse.move(box.x + 200, at(row(0, 7)));
  await expect(page.locator(".chroma-note")).toHaveText("C7 2.09\u00a0kHz");
  // In the 12-note layout a row has all octaves of a note.
  await page.locator(".view-radio-group .mode-radio-btn").first().click();
  await page.getByRole("button", { name: "12 notes" }).click();
  await page.keyboard.press("Escape");
  await page.mouse.move(box.x + 210, box.y + box.height * (1 - 9.5 / 12));
  // Its name is on the key.
  await expect(page.locator(".chroma-note")).toHaveText("");
  await page.mouse.move(box.x + 210, box.y - 30);
  await expect(page.locator(".chroma-note")).toHaveCount(0);
});

test("short notes stay in the picture when it is zoomed out", async ({ page }) => {
  test.setTimeout(120_000);
  // 50 ms each. At the farthest zoom a pixel is 0.5 s long.
  const times = [31.37, 60.02, 88.8, 121.11, 150.49];
  const r = row(9, 5);
  const long = { from: 5, to: 15, hz: hz(row(0, 3)) };
  await open(page, tonesWav("short.wav", 200, [long, ...times.map((t) => ({ from: t, to: t + 0.05, hz: hz(r) }))]));
  for (const zoom of [0.3, 0.02]) {
    await zoomTo(page, 100, (z) => z <= zoom * 1.01);
    for (const t of times) {
      const { scrollOffset, zoom: now } = await snapshot(page);
      const width = await canvas(page).evaluate((c: HTMLCanvasElement) => c.width);
      const x = ((t - scrollOffset) * now * RATE) / 512;
      if (x < KEYS_PX + 5 || x > width - 5) continue;
      const light = await rowsAt(page, t + 0.025, 5);
      expect(light[r], `zoom ${zoom}, ${t} s`).toBeGreaterThan(0.2);
    }
  }
});

test("the picture stays the same while it scrolls", async ({ page }) => {
  test.setTimeout(120_000);
  const tones: Tone[] = [];
  for (let i = 0; i < 700; i++) tones.push({ from: i * 0.17, to: i * 0.17 + 0.06, hz: hz(row((i * 7) % 12, 3 + (i % 3))) });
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
