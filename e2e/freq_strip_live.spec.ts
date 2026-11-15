import { test, expect, type Page } from "@playwright/test";
import * as fs from "node:fs";
import * as path from "node:path";

/**
 * The frequency strip beside the live waterfall must use the waterfall's
 * frequency scale, unzoomed and zoomed. Chromium's fake microphone plays a
 * WAV with steady tones at known frequencies; the test finds the rows where
 * the waterfall draws them and checks each is at its frequency on the range
 * the strip's ticks are drawn for.
 *
 * This is a separate file from freq_strip.spec.ts because the fake
 * microphone's file is set when the browser starts, per spec file.
 */

const TONES = [3_000, 8_000, 15_000];

/** Mono 16-bit 48 kHz WAV with a steady sine at each of `tones` (Hz). */
function toneWav(tones: number[], seconds: number): Buffer {
  const rate = 48_000;
  const n = rate * seconds;
  const data = Buffer.alloc(n * 2);
  const amp = 20_000 / tones.length;
  for (let i = 0; i < n; i++) {
    let v = 0;
    for (const f of tones) v += Math.sin((2 * Math.PI * f * i) / rate);
    data.writeInt16LE(Math.round(v * amp), i * 2);
  }
  const h = Buffer.alloc(44);
  h.write("RIFF", 0);
  h.writeUInt32LE(36 + data.length, 4);
  h.write("WAVE", 8);
  h.write("fmt ", 12);
  h.writeUInt32LE(16, 16);
  h.writeUInt16LE(1, 20);
  h.writeUInt16LE(1, 22);
  h.writeUInt32LE(rate, 24);
  h.writeUInt32LE(rate * 2, 28);
  h.writeUInt16LE(2, 32);
  h.writeUInt16LE(16, 34);
  h.write("data", 36);
  h.writeUInt32LE(data.length, 40);
  return Buffer.concat([h, data]);
}

// Written when the spec loads, before the browser starts. Whole seconds of
// whole cycles, so the loop has no click.
const micFile = path.resolve(process.cwd(), "e2e", "fixtures", "steady-tones-mic.wav");
fs.mkdirSync(path.dirname(micFile), { recursive: true });
fs.writeFileSync(micFile, toneWav(TONES, 2));

test.use({
  viewport: { width: 1440, height: 900 },
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${micFile}`,
    ],
  },
});

const PLOT = ".chart-row .chart-stage > canvas";
const STRIP = ".band-gutter canvas";
/** Width of the strip's label column (gutter_renderer::LABEL_COL_WIDTH). */
const LABEL_COL = 22;

type Snap = { displayFreqLo: number; displayFreqHi: number; liveActive: boolean; liveTotalTime: number };
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

const yOf = (f: number, lo: number, hi: number, h: number) => h - ((f - lo) / (hi - lo)) * h;
const fOf = (y: number, lo: number, hi: number, h: number) => lo + (1 - y / h) * (hi - lo);

/** Rows (canvas pixels) of the tick marks in the strip's label column. */
async function stripTicks(page: Page): Promise<number[]> {
  return page.locator(STRIP).first().evaluate((el, x) => {
    const c = el as HTMLCanvasElement;
    const d = c.getContext("2d")!.getImageData(x, 0, 1, c.height).data;
    const rows: number[] = [];
    let sum = 0;
    let wsum = 0;
    for (let y = 0; y <= c.height; y++) {
      const lum = y < c.height ? (d[y * 4] + d[y * 4 + 1] + d[y * 4 + 2]) / 3 : 0;
      const w = lum > 60 ? lum : 0;
      if (w > 0) {
        sum += w * (y + 0.5);
        wsum += w;
      } else if (wsum > 0) {
        rows.push(sum / wsum);
        sum = 0;
        wsum = 0;
      }
    }
    return rows;
  }, LABEL_COL - 2);
}

/**
 * The tick rows the strip draws for a range `h` px tall, except near the ends:
 * the smallest of these spacings that puts the ticks at least 36 px apart
 * (freq_axis::label_step).
 */
function expectedTicks(lo: number, hi: number, h: number): number[] {
  const steps = [100, 500, 1_000, 5_000, 10_000, 20_000, 50_000];
  const step = steps.find((s) => (s / (hi - lo)) * h >= 36) ?? 50_000;
  const out: number[] = [];
  for (let k = Math.max(Math.ceil(lo / step), 1); k * step < hi; k++) {
    const y = yOf(k * step, lo, hi, h);
    if (y < 8 || y > h - 6) continue;
    out.push(y + 0.5);
  }
  return out.sort((a, b) => a - b);
}

/**
 * Rows (canvas pixels) of the steady tones in the waterfall: for each row, the
 * upper quartile of its brightness over the columns that have any bright
 * pixel, then the centre of each run of rows brighter than 60% of the way
 * from the darkest row to the brightest.
 */
async function waterfallToneRows(page: Page): Promise<number[]> {
  return page.locator(PLOT).first().evaluate((el) => {
    const c = el as HTMLCanvasElement;
    const x0 = 70;
    const w = c.width - x0;
    const img = c.getContext("2d")!.getImageData(x0, 0, w, c.height).data;
    const lum = (x: number, y: number) => {
      const i = (y * w + x) * 4;
      return (img[i] + img[i + 1] + img[i + 2]) / 3;
    };
    const cols: number[] = [];
    for (let x = 0; x < w; x += 2) {
      let max = 0;
      for (let y = 0; y < c.height; y++) max = Math.max(max, lum(x, y));
      if (max > 120) cols.push(x);
    }
    const profile: number[] = [];
    for (let y = 0; y < c.height; y++) {
      const vals = cols.map((x) => lum(x, y)).sort((a, b) => a - b);
      profile.push(vals.length ? vals[Math.floor(vals.length * 0.75)] : 0);
    }
    const max = Math.max(...profile);
    const floor = Math.min(...profile);
    const cut = floor + (max - floor) * 0.6;
    const rows: number[] = [];
    let sum = 0;
    let wsum = 0;
    for (let y = 0; y <= c.height; y++) {
      const v = y < c.height ? profile[y] : -1;
      if (v > cut) {
        sum += (v - cut) * (y + 0.5);
        wsum += v - cut;
      } else if (wsum > 0) {
        rows.push(sum / wsum);
        sum = 0;
        wsum = 0;
      }
    }
    return rows;
  });
}

/**
 * Checks the strip's ticks are where the range the app reports puts them, and
 * that each tone in view is drawn in the waterfall at its frequency on that
 * same range. Together: the strip and the waterfall use one scale.
 */
async function expectTonesOnStripScale(page: Page, label: string) {
  await expect(async () => {
    const s = await snap(page);
    const lo = s.displayFreqLo;
    const hi = s.displayFreqHi;
    const strip = (await page.locator(STRIP).first().boundingBox())!;
    const plot = (await page.locator(PLOT).first().boundingBox())!;
    expect(Math.abs(strip.y - plot.y), `${label}: tops`).toBeLessThan(1);
    expect(Math.abs(strip.height - plot.height), `${label}: heights`).toBeLessThan(1);
    const ticks = await stripTicks(page);
    const want = expectedTicks(lo, hi, strip.height);
    expect(ticks.length, `${label}: strip ticks ${JSON.stringify(ticks.map(Math.round))} for ${lo}-${hi} Hz`).toBe(want.length);
    ticks.forEach((y, i) => expect(Math.abs(y - want[i]), `${label}: tick ${i}`).toBeLessThan(1.5));
    const rows = await waterfallToneRows(page);
    const visible = TONES.filter((f) => yOf(f, lo, hi, plot.height) > 10 && yOf(f, lo, hi, plot.height) < plot.height - 10);
    expect(visible.length, `${label}: tones in view`).toBeGreaterThan(0);
    const tol = Math.max(((hi - lo) / plot.height) * 4, 150);
    for (const f of visible) {
      const near = rows
        .map((y) => fOf(y, lo, hi, plot.height))
        .sort((a, b) => Math.abs(a - f) - Math.abs(b - f))[0];
      expect(near, `${label}: tone ${f} Hz, rows ${JSON.stringify(rows.map(Math.round))}`).toBeDefined();
      expect(Math.abs(near - f), `${label}: tone ${f} Hz drawn at ${near?.toFixed(0)} Hz`).toBeLessThan(tol);
    }
  }).toPass({ timeout: 10_000 });
}

test("the live waterfall's tones are at their frequencies on the strip's scale, unzoomed and zoomed", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(
    () => typeof (window as { __oversample_test?: unknown }).__oversample_test === "function",
  );
  await page.locator('button[title="Toggle live listening (L)"]').first().click();
  await page.waitForFunction(
    () => {
      const s = (window as unknown as { __oversample_test: () => Snap }).__oversample_test();
      return s.liveActive && s.liveTotalTime > 2;
    },
    undefined,
    { timeout: 25_000 },
  );
  await expectTonesOnStripScale(page, "live unzoomed");

  // Shift+wheel around the 8 kHz tone.
  const s = await snap(page);
  const r = (await page.locator(PLOT).first().boundingBox())!;
  await page.mouse.move(r.x + r.width * 0.5, r.y + yOf(8_000, s.displayFreqLo, s.displayFreqHi, r.height));
  await page.keyboard.down("Shift");
  for (let i = 0; i < 6; i++) {
    await page.mouse.wheel(0, -100);
    await page.waitForTimeout(30);
  }
  await page.keyboard.up("Shift");
  await page.mouse.move(r.x + r.width * 0.5, r.y + r.height * 0.5);
  const z = await snap(page);
  expect(z.displayFreqHi - z.displayFreqLo).toBeLessThan(15_000);
  await expectTonesOnStripScale(page, "live zoomed");
  if (process.env.FREQ_STRIP_SHOT_DIR) {
    await page.screenshot({ path: path.join(process.env.FREQ_STRIP_SHOT_DIR, "live-tones-zoomed.png") });
  }
  await page.locator('button[title="Toggle live listening (L)"]').first().click();
});
