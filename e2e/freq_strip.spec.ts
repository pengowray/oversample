import { test, expect, type Page } from "@playwright/test";
import * as path from "node:path";
import { pinch } from "./touch";

/**
 * The frequency strip beside each view (BandGutter, src/components/gutter.rs)
 * must use the same frequency scale as the view it sits beside, zoomed or not.
 *
 * Each test opens a generated WAV with steady tones at known frequencies,
 * then reads pixels:
 *  - the rows where the tones are drawn in the view's canvas, and
 *  - the rows of the tick marks in the strip's label column.
 * Both are compared with the range the view reports through the test hook
 * (`displayFreqLo` / `displayFreqHi`). A drag on the strip across a tone must
 * select a band around that tone.
 *
 * Set FREQ_STRIP_SHOT_DIR to save a screenshot of each state there.
 */

const SHOT_DIR = process.env.FREQ_STRIP_SHOT_DIR;

// The listening test reads Chromium's fake microphone: the chirp that
// global-setup writes. The other tests do not use the microphone.
const fakeAudio = path.resolve(process.cwd(), "e2e", "fixtures", "fake-audio.wav");
test.use({
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${fakeAudio}`,
    ],
  },
});

async function shot(page: Page, name: string) {
  if (SHOT_DIR) await page.screenshot({ path: path.join(SHOT_DIR, name) });
}

/** Mono 16-bit WAV with a steady sine at each of `tones` (Hz). */
function wav(rate: number, seconds: number, tones: number[]): Buffer {
  const n = Math.round(rate * seconds);
  const data = Buffer.alloc(n * 2);
  const amp = 24_000 / tones.length;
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

type Snap = {
  displayFreqLo: number;
  displayFreqHi: number;
  fileMaxFreq: number;
  minFreq: number | null;
  maxFreq: number | null;
  hfrBandLo: number;
  hfrBandHi: number;
};

function snap(page: Page): Promise<Snap> {
  return page.evaluate(() =>
    (window as unknown as { __oversample_test: () => Snap }).__oversample_test(),
  );
}

async function openWav(page: Page, rate: number, tones: number[]) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('input[type="file"]').first().setInputFiles({
    name: `tones-${rate}.wav`,
    mimeType: "audio/wav",
    buffer: wav(rate, 2, tones),
  });
  await expect(page.locator(".band-gutter canvas").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(
    () => typeof (window as { __oversample_test?: unknown }).__oversample_test === "function",
  );
  await expect.poll(async () => (await snap(page)).fileMaxFreq).toBe(rate / 2);
}

/** The view's own canvas: the spectrogram, waveform or dot plot. */
const PLOT = ".chart-row .chart-stage > canvas";
const STRIP = ".band-gutter canvas";

/** Width of the strip's label column (gutter_renderer::LABEL_COL_WIDTH). */
const LABEL_COL = 22;

type Rect = { top: number; height: number; left: number; width: number };

async function rect(page: Page, sel: string): Promise<Rect> {
  return page.locator(sel).first().evaluate((el) => {
    const r = el.getBoundingClientRect();
    return { top: r.top, height: r.height, left: r.left, width: r.width };
  });
}

/**
 * Rows (canvas pixels) of the tick marks in the strip's label column. The
 * ticks are short light lines on a near-black column, so any bright pixel in
 * the tick's column is a tick. Returns the centre of each run of bright rows.
 */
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
 * First and last rows (canvas pixels) of the selected band on the strip:
 * with HFR on, the strip's checkerboard is cleared to near black over the
 * band, just right of the label column.
 */
async function stripBandRows(page: Page): Promise<{ top: number; bottom: number }> {
  return page.locator(STRIP).first().evaluate((el, x) => {
    const c = el as HTMLCanvasElement;
    const d = c.getContext("2d")!.getImageData(x, 0, 1, c.height).data;
    const dark: number[] = [];
    for (let y = 0; y < c.height; y++) {
      if ((d[y * 4] + d[y * 4 + 1] + d[y * 4 + 2]) / 3 < 30) dark.push(y);
    }
    return { top: dark[0], bottom: dark[dark.length - 1] + 1 };
  }, LABEL_COL + 5);
}

/**
 * Rows (canvas pixels) of the steady tones in the view's canvas: a high
 * percentile of each row's brightness across the columns that hold the
 * recording (the 2 second file fills only the left of the canvas), then the
 * centre of each run of rows brighter than `frac` of the way from the darkest
 * row to the brightest. `channel` picks green for the dot plot's green dots.
 */
async function toneRows(page: Page, channel: "lum" | "green" = "lum", frac = 0.6): Promise<number[]> {
  return page.locator(PLOT).first().evaluate(
    (el, { channel, frac }) => {
      const c = el as HTMLCanvasElement;
      const ctx = c.getContext("2d")!;
      // Skip the label column at the left edge (60 px on the dot plot).
      const x0 = 70;
      const w = c.width - x0;
      const img = ctx.getImageData(x0, 0, w, c.height).data;
      const value = (x: number, y: number) => {
        const i = (y * w + x) * 4;
        return channel === "green" ? img[i + 1] - (img[i] + img[i + 2]) / 2 : (img[i] + img[i + 1] + img[i + 2]) / 3;
      };
      // Columns that hold the recording: on the spectrogram, a column with
      // colour in a fifth of its rows (the dashed lines of an HFR band cross
      // the empty part too); on the dot plot, any green dot.
      const cols: number[] = [];
      for (let x = 0; x < w; x += 3) {
        let max = 0;
        let lit = 0;
        for (let y = 0; y < c.height; y++) {
          const v = value(x, y);
          max = Math.max(max, v);
          if (v > 20) lit++;
        }
        if (channel === "green" ? max > 40 : lit > c.height / 5) cols.push(x);
      }
      const profile: number[] = [];
      for (let y = 0; y < c.height; y++) {
        const vals: number[] = cols.map((x) => value(x, y));
        vals.sort((a, b) => a - b);
        // Upper quartile, so sparse dots still count; vertical lines (the
        // play marker) cover only a few columns and do not.
        profile.push(vals[Math.floor(vals.length * 0.75)]);
      }
      const max = Math.max(...profile);
      const floor = Math.min(...profile);
      const cut = floor + (max - floor) * frac;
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
    },
    { channel, frac },
  );
}

/** The y (canvas pixels, top = 0) of `f` on a scale from lo (bottom) to hi (top). */
const yOf = (f: number, lo: number, hi: number, h: number) => h - ((f - lo) / (hi - lo)) * h;
const fOf = (y: number, lo: number, hi: number, h: number) => lo + (1 - y / h) * (hi - lo);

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
  // Top to bottom, the order stripTicks finds them in.
  return out.sort((a, b) => a - b);
}

/**
 * Checks the strip and the view agree: same top and height, the strip's ticks
 * where the view's range puts them, and each visible tone drawn at its
 * frequency on that range. Returns the range.
 */
async function expectSameScale(page: Page, tones: number[], opts: { channel?: "lum" | "green"; label: string }) {
  // Retried until it passes, so a redraw still in progress after the last
  // input does not fail the check.
  let out: Awaited<ReturnType<typeof checkSameScale>> | undefined;
  await expect(async () => {
    out = await checkSameScale(page, tones, opts);
  }).toPass({ timeout: 5_000 });
  return out!;
}

async function checkSameScale(page: Page, tones: number[], opts: { channel?: "lum" | "green"; label: string }) {
  const s = await snap(page);
  const lo = s.displayFreqLo;
  const hi = s.displayFreqHi;
  const strip = await rect(page, STRIP);
  const plot = await rect(page, PLOT);
  expect(Math.abs(strip.top - plot.top), `${opts.label}: strip and view tops`).toBeLessThan(1);
  expect(Math.abs(strip.height - plot.height), `${opts.label}: strip and view heights`).toBeLessThan(1);

  const ticks = await stripTicks(page);
  const want = expectedTicks(lo, hi, strip.height);
  expect(ticks.length, `${opts.label}: strip ticks ${JSON.stringify(ticks.map(Math.round))} for ${lo}-${hi} Hz`).toBe(want.length);
  ticks.forEach((y, i) => {
    expect(Math.abs(y - want[i]), `${opts.label}: strip tick ${i} at ${y.toFixed(1)}, want ${want[i].toFixed(1)}`).toBeLessThan(1.5);
  });

  const visible = tones.filter((f) => yOf(f, lo, hi, plot.height) > 10 && yOf(f, lo, hi, plot.height) < plot.height - 10);
  const rows = await toneRows(page, opts.channel ?? "lum");
  // One Hz-per-pixel step, or 3 px, whichever is more: the FFT's bins can be
  // wider than a pixel.
  const tol = Math.max(((hi - lo) / plot.height) * 3, 150);
  for (const f of visible) {
    const near = rows.map((y) => fOf(y, lo, hi, plot.height)).sort((a, b) => Math.abs(a - f) - Math.abs(b - f))[0];
    expect(near, `${opts.label}: tone ${f} Hz drawn rows ${JSON.stringify(rows.map(Math.round))}`).toBeDefined();
    expect(Math.abs(near - f), `${opts.label}: tone ${f} Hz drawn at ${near?.toFixed(0)} Hz`).toBeLessThan(tol);
  }
  return { lo, hi, plot, strip };
}

/** Shift+wheel over `sel` at the height of `freq`, `ticks` steps in (or out with `dir` 100). */
async function shiftWheel(page: Page, sel: string, xFrac: number, freq: number, ticks: number, dir = -100) {
  const s = await snap(page);
  const r = await rect(page, sel);
  const y = r.top + yOf(freq, s.displayFreqLo, s.displayFreqHi, r.height);
  await page.mouse.move(r.left + r.width * xFrac, y);
  await page.keyboard.down("Shift");
  for (let i = 0; i < ticks; i++) {
    await page.mouse.wheel(0, dir);
    await page.waitForTimeout(30);
  }
  await page.keyboard.up("Shift");
}

/** Drags on the strip from `fromHz` to `toHz` on the range the view shows. */
async function dragStrip(page: Page, fromHz: number, toHz: number) {
  const s = await snap(page);
  const r = await rect(page, STRIP);
  const x = r.left + LABEL_COL + 10;
  const y0 = r.top + yOf(fromHz, s.displayFreqLo, s.displayFreqHi, r.height);
  const y1 = r.top + yOf(toHz, s.displayFreqLo, s.displayFreqHi, r.height);
  await page.mouse.move(x, y0);
  await page.mouse.down();
  for (let i = 1; i <= 10; i++) await page.mouse.move(x, y0 + ((y1 - y0) * i) / 10);
  await page.mouse.up();
}

async function showView(page: Page, title: string) {
  await page.locator(`.view-radio-group button[title="${title}"]`).first().click();
  await expect(page.locator(PLOT).first()).toBeVisible();
}

/** Picks a "Freq Range" preset in the Spectrogram button's settings. */
async function freqPreset(page: Page, value: string) {
  // A click on the selected view button opens its settings.
  await page.locator('.view-radio-group button[title="Spectrogram"]').first().click();
  const select = page.locator(`select:has(option[value="${value}"])`).first();
  await expect(select).toBeVisible();
  await select.selectOption(value);
  await page.keyboard.press("Escape");
}

test.describe("frequency strip scale (desktop)", () => {
  test.use({ viewport: { width: 1440, height: 900 } });

  test("48 kHz file: strip matches the spectrogram unzoomed, after Shift+wheel, and on the 0-20 kHz preset", async ({ page }) => {
    const tones = [5_000, 10_000, 20_000];
    await openWav(page, 48_000, tones);
    await expectSameScale(page, tones, { label: "unzoomed" });
    await shot(page, "48k-unzoomed.png");

    // Shift+wheel on the spectrogram, zooming in around the 10 kHz tone.
    await shiftWheel(page, PLOT, 0.5, 10_000, 6);
    const z = await expectSameScale(page, tones, { label: "Shift+wheel on spectrogram" });
    expect(z.hi - z.lo).toBeLessThan(20_000);
    await shot(page, "48k-shift-wheel.png");

    // A drag down the strip from 11.8 to 8.2 kHz selects 8-12 kHz: the band
    // snaps outwards to whole kHz below 20 kHz (axis_drag::apply_axis_drag).
    await dragStrip(page, 11_800, 8_200);
    const b = await snap(page);
    expect([b.hfrBandLo, b.hfrBandHi]).toEqual([8_000, 12_000]);
    const d = await expectSameScale(page, tones, { label: "after strip drag" });
    // The band is shaded on the strip from 8 to 12 kHz on the view's scale.
    const band = await stripBandRows(page);
    expect(Math.abs(band.top - yOf(12_000, d.lo, d.hi, d.strip.height))).toBeLessThan(2);
    expect(Math.abs(band.bottom - yOf(8_000, d.lo, d.hi, d.strip.height))).toBeLessThan(2);
    await shot(page, "48k-strip-drag.png");

    // The 0-20 kHz preset.
    await freqPreset(page, "20k");
    const p = await expectSameScale(page, tones, { label: "0-20 kHz preset" });
    expect([p.lo, p.hi]).toEqual([0, 20_000]);
    await shot(page, "48k-preset-20k.png");
  });

  test("192 kHz file: strip matches after Shift+wheel on the strip itself", async ({ page }) => {
    const tones = [20_000, 40_000, 60_000];
    await openWav(page, 192_000, tones);
    await expectSameScale(page, tones, { label: "unzoomed" });
    await shiftWheel(page, STRIP, 0.75, 40_000, 5);
    const z = await expectSameScale(page, tones, { label: "Shift+wheel on strip" });
    expect(z.hi - z.lo).toBeLessThan(96_000);
    await shot(page, "192k-strip-wheel.png");
  });

  test("dot plot unzoomed: strip matches the dot plot", async ({ page }) => {
    await openWav(page, 48_000, [10_000]);
    await showView(page, "Dot plot");
    const s = await expectSameScale(page, [10_000], { channel: "green", label: "dot plot unzoomed" });
    expect(s.hi).toBe(24_000);
    await shot(page, "48k-dots-unzoomed.png");
  });

  test("waveform and dot plot: the waveform's strip shows the whole range, the dot plot's the zoom", async ({ page }) => {
    const tones = [5_000, 10_000, 20_000];
    await openWav(page, 48_000, tones);
    await shiftWheel(page, PLOT, 0.5, 10_000, 6);
    const zoomed = await snap(page);
    await showView(page, "Waveform");
    // The waveform draws amplitude: its strip shows 0-24 kHz, not the zoom.
    await expect.poll(async () => [(await snap(page)).displayFreqLo, (await snap(page)).displayFreqHi]).toEqual([0, 24_000]);
    const strip = await rect(page, STRIP);
    const want = expectedTicks(0, 24_000, strip.height);
    await expect(async () => {
      const ticks = await stripTicks(page);
      expect(ticks.length, `waveform strip ticks ${JSON.stringify(ticks.map(Math.round))}`).toBe(want.length);
      ticks.forEach((y, i) => expect(Math.abs(y - want[i]), `waveform strip tick ${i}`).toBeLessThan(1.5));
    }).toPass({ timeout: 5_000 });
    expect(await rangeBarRows(page), "no range bar beside the waveform").toBeNull();
    // Shift+wheel on the waveform's strip leaves the zoom alone.
    await shiftWheel(page, STRIP, 0.5, 10_000, 3);
    const after = await snap(page);
    expect([after.minFreq, after.maxFreq]).toEqual([zoomed.minFreq, zoomed.maxFreq]);
    await shot(page, "48k-waveform-zoomed.png");

    await showView(page, "Dot plot");
    // A pure tone crosses zero twice per cycle, so each dot sits at the tone.
    const d = await expectSameScale(page, [10_000], { channel: "green", label: "dot plot zoomed" });
    expect([d.lo, d.hi]).toEqual([zoomed.displayFreqLo, zoomed.displayFreqHi]);
    await shot(page, "48k-dots-zoomed.png");
  });

  test("XForm's resampling: strip matches the resampled picture, zoomed, and after XForm is turned off", async ({ page }) => {
    const tones = [10_000, 20_000, 60_000];
    await openWav(page, 192_000, tones);
    await page.locator(".view-bar").getByText("XForm").first().click();
    await expect.poll(async () => (await snap(page)).displayFreqHi).toBeLessThan(96_000);
    const top = (await snap(page)).displayFreqHi;
    await expectSameScale(page, tones, { label: "XForm unzoomed" });
    await shiftWheel(page, PLOT, 0.5, 10_000, 4);
    const z = await expectSameScale(page, tones, { label: "XForm zoomed" });
    expect(z.hi).toBeLessThanOrEqual(top);
    await shot(page, "192k-xform-zoomed.png");
    // Zooming all the way out under XForm stores "not zoomed", so turning
    // XForm off shows the whole file, not 0 to the resampled top.
    await shiftWheel(page, PLOT, 0.5, 10_000, 20, 100);
    await expect.poll(async () => [(await snap(page)).minFreq, (await snap(page)).maxFreq]).toEqual([null, null]);
    await page.locator(".view-bar").getByText("XForm").first().click();
    await expect.poll(async () => (await snap(page)).displayFreqHi).toBe(96_000);
    await expectSameScale(page, tones, { label: "XForm off" });
  });

  test("switching files while zoomed: each file's strip matches its own view", async ({ page }) => {
    await openWav(page, 25_600, [2_000, 4_000, 8_000]);
    await shiftWheel(page, PLOT, 0.3, 4_000, 6);
    const a = await expectSameScale(page, [2_000, 4_000, 8_000], { label: "25.6 kHz zoomed" });
    await addWav(page, 384_000, [30_000, 60_000, 120_000]);
    await expectSameScale(page, [30_000, 60_000, 120_000], { label: "384 kHz opened" });
    await shiftWheel(page, PLOT, 0.3, 60_000, 8);
    const b = await expectSameScale(page, [30_000, 60_000, 120_000], { label: "384 kHz zoomed" });
    await page.locator(".file-item", { hasText: "tones-25600" }).first().click();
    await expect.poll(async () => (await snap(page)).fileMaxFreq).toBe(12_800);
    const a2 = await expectSameScale(page, [2_000, 4_000, 8_000], { label: "back to 25.6 kHz" });
    expect([a2.lo, a2.hi]).toEqual([a.lo, a.hi]);
    await page.locator(".file-item", { hasText: "tones-384000" }).first().click();
    await expect.poll(async () => (await snap(page)).fileMaxFreq).toBe(192_000);
    const b2 = await expectSameScale(page, [30_000, 60_000, 120_000], { label: "back to 384 kHz" });
    expect([b2.lo, b2.hi]).toEqual([b.lo, b.hi]);
  });

  for (const kind of ["Flow", "Resonators"]) {
    test(`${kind}: strip matches the view, unzoomed and zoomed from the strip`, async ({ page }) => {
      const tones = [5_000, 10_000, 20_000];
      await openWav(page, 48_000, tones);
      await spectrogramKind(page, kind);
      await expectSameScale(page, tones, { label: `${kind} unzoomed` });
      await shiftWheel(page, STRIP, 0.5, 10_000, 6);
      const z = await expectSameScale(page, tones, { label: `${kind} zoomed` });
      expect(z.hi - z.lo).toBeLessThan(20_000);
      await shot(page, `48k-${kind.toLowerCase()}-zoomed.png`);
    });
  }
});

test.describe("frequency strip scale (phone)", () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true });

  test("pinch on the spectrogram: strip follows", async ({ page }) => {
    const tones = [20_000, 40_000, 60_000];
    await openWav(page, 192_000, tones);
    await expectSameScale(page, tones, { label: "phone unzoomed" });
    await pinch(page, "y", 60, 240);
    const z = await expectSameScale(page, tones, { label: "phone pinch" });
    expect(z.hi - z.lo).toBeLessThan(90_000);
    await shot(page, "phone-192k-pinch.png");

    // A drag on the strip selects the frequencies its labels show.
    await dragStrip(page, 39_000, 46_000);
    const b = await snap(page);
    expect([b.hfrBandLo, b.hfrBandHi]).toEqual([35_000, 50_000]);
  });

  test("pinch on the strip: strip and spectrogram zoom together", async ({ page }) => {
    const tones = [20_000, 40_000, 60_000];
    await openWav(page, 192_000, tones);
    await stripPinch(page, 60, 240);
    const z = await expectSameScale(page, tones, { label: "phone strip pinch" });
    expect(z.hi - z.lo).toBeLessThan(90_000);
    await shot(page, "phone-192k-strip-pinch.png");
  });
});

/**
 * Rows (canvas pixels) of the range bar down the strip's left edge: the
 * bright run in its first column, below the "kHz" unit at the top. Null when
 * there is no bar.
 */
async function rangeBarRows(page: Page): Promise<{ top: number; bottom: number } | null> {
  return page.locator(STRIP).first().evaluate((el) => {
    const c = el as HTMLCanvasElement;
    const d = c.getContext("2d")!.getImageData(1, 0, 1, c.height).data;
    const bright: number[] = [];
    for (let y = 14; y < c.height; y++) {
      if ((d[y * 4] + d[y * 4 + 1] + d[y * 4 + 2]) / 3 > 120) bright.push(y);
    }
    return bright.length ? { top: bright[0], bottom: bright[bright.length - 1] + 1 } : null;
  });
}

/** Records the strings drawn with fillText on the view's own canvas. */
function recordPlotText() {
  const drawn: string[] = [];
  (window as unknown as { __plotText: string[] }).__plotText = drawn;
  const fillText = CanvasRenderingContext2D.prototype.fillText;
  CanvasRenderingContext2D.prototype.fillText = function (text: string, ...rest: [number, number, number?]) {
    if (this.canvas.closest?.(".chart-stage")) drawn.push(String(text));
    return fillText.call(this, text, ...rest);
  };
}

/** Adds a WAV to the open page (no reload) and waits until it is shown. */
async function addWav(page: Page, rate: number, tones: number[]) {
  await page.locator('input[type="file"]').first().setInputFiles({
    name: `tones-${rate}.wav`,
    mimeType: "audio/wav",
    buffer: wav(rate, 2, tones),
  });
  await expect.poll(async () => (await snap(page)).fileMaxFreq, { timeout: 30_000 }).toBe(rate / 2);
}

/** Picks a spectrogram kind (Flow, Resonators) from the Spectrogram button's tabs. */
async function spectrogramKind(page: Page, label: string) {
  await page.locator(".view-radio-group button").first().click();
  const tab = page.locator(".view-kind-tab", { hasText: label }).first();
  if (!(await tab.isVisible())) await page.locator(".view-radio-group button").first().click();
  await tab.click();
  await page.keyboard.press("Escape");
  await expect(tab).toBeHidden();
}

/** Starts live listening and waits for the waterfall to have data. */
async function startListening(page: Page) {
  await page.locator('button[title="Toggle live listening (L)"]').first().click();
  await page.waitForFunction(
    () => {
      const s = (window as unknown as { __oversample_test: () => { liveActive: boolean; liveTotalTime: number } }).__oversample_test();
      return s.liveActive && s.liveTotalTime > 0.3;
    },
    undefined,
    { timeout: 25_000 },
  );
}

/** Picks the Selection tool from the tool button. */
async function selectionTool(page: Page) {
  await page.locator(".tool-combo-btn").first().click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).first().click();
}

/**
 * Drags a selection box on the spectrogram from `topHz` down to `bottomHz`
 * and returns how far (px) the box's "..." button is below the box's top edge.
 */
async function selectionButtonOffset(page: Page, topHz: number, bottomHz: number): Promise<number> {
  const s = await snap(page);
  const r = await rect(page, PLOT);
  const y0 = r.top + yOf(topHz, s.displayFreqLo, s.displayFreqHi, r.height);
  const y1 = r.top + yOf(bottomHz, s.displayFreqLo, s.displayFreqHi, r.height);
  await page.mouse.move(r.left + 120, y0);
  await page.mouse.down();
  await page.mouse.move(r.left + 400, y1, { steps: 6 });
  await page.mouse.up();
  const btn = page.locator(".canvas-overflow-btn").first();
  await expect(btn).toBeVisible();
  const after = await snap(page);
  const sel = (after as unknown as { selection: { freqHigh: number } | null }).selection;
  expect(sel, "selection made").not.toBeNull();
  const boxTop = r.top + yOf(sel!.freqHigh, after.displayFreqLo, after.displayFreqHi, r.height);
  const b = (await btn.boundingBox())!;
  return b.y - boxTop;
}

test.describe("frequency strip scale (regressions)", () => {
  test.use({ viewport: { width: 1440, height: 900 } });

  test("while listening, the dot plot and waveform of a 192 kHz file use the file's range", async ({ page }) => {
    await openWav(page, 192_000, [40_000]);
    await startListening(page);
    // The spectrogram draws the live waterfall whatever file is selected; the
    // dot plot and waveform draw the selected file.
    await page.locator(".file-item", { hasText: "tones-192000" }).first().click();
    await showView(page, "Dot plot");
    await expect.poll(async () => (await snap(page)).displayFreqHi).toBe(96_000);
    await expectSameScale(page, [40_000], { channel: "green", label: "dot plot while listening" });
    await shot(page, "listening-192k-dots.png");
    await showView(page, "Waveform");
    await expect.poll(async () => (await snap(page)).displayFreqHi).toBe(96_000);
    await page.locator('button[title="Toggle live listening (L)"]').first().click();
  });


  test("the selection's ... button sits at the box's top with XForm resampling and with a preset above the picture's top", async ({ page }) => {
    // Control: no resampling, no preset.
    await openWav(page, 48_000, [10_000]);
    await selectionTool(page);
    expect(Math.abs(await selectionButtonOffset(page, 15_000, 8_000)), "no preset").toBeLessThan(12);

    // XForm resamples a 192 kHz file's display to 0-24 kHz.
    await openWav(page, 192_000, [10_000, 20_000]);
    await page.locator(".view-bar").getByText("XForm").first().click();
    await expect.poll(async () => (await snap(page)).displayFreqHi).toBeLessThan(96_000);
    const top = (await snap(page)).displayFreqHi;
    await selectionTool(page);
    expect(Math.abs(await selectionButtonOffset(page, 15_000, 8_000)), "XForm").toBeLessThan(12);
    await shot(page, "xform-selection-button.png");

    // The 0-50 kHz preset, picked before XForm's resampling, reaches above
    // the resampled picture's top: the view draws up to that top.
    await openWav(page, 192_000, [10_000, 20_000]);
    await freqPreset(page, "50k");
    await page.locator(".view-bar").getByText("XForm").first().click();
    await expect.poll(async () => (await snap(page)).displayFreqHi).toBe(top);
    expect((await snap(page)).maxFreq).toBe(50_000);
    await expectSameScale(page, [10_000, 20_000], { label: "0-50 kHz preset under XForm" });
    await selectionTool(page);
    expect(Math.abs(await selectionButtonOffset(page, 15_000, 8_000)), "0-50 kHz preset under XForm").toBeLessThan(12);
  });

  test("the strip has at least 3 labels at the deepest zoom and just past a 5 kHz span", async ({ page }) => {
    await openWav(page, 48_000, [10_500]);
    // About a 5.4 kHz span.
    await shiftWheel(page, PLOT, 0.5, 10_500, 11);
    await expect.poll(async () => (await stripTicks(page)).length, { message: "5 kHz span" }).toBeGreaterThanOrEqual(3);
    // The smallest span Shift+wheel allows (500 Hz).
    await shiftWheel(page, PLOT, 0.5, 10_500, 40);
    const s = await snap(page);
    expect(s.displayFreqHi - s.displayFreqLo).toBeLessThan(600);
    await expect.poll(async () => (await stripTicks(page)).length, { message: "500 Hz span" }).toBeGreaterThanOrEqual(3);
    await expectSameScale(page, [10_500], { label: "deepest zoom" });
    await shot(page, "48k-deepest-zoom.png");
  });

  test("zoomed: the strip's range bar shows the part in view, and the view's labels show only on hover", async ({ page }) => {
    await page.addInitScript(recordPlotText);
    await openWav(page, 48_000, [10_000]);
    expect(await rangeBarRows(page), "no bar unzoomed").toBeNull();
    await shiftWheel(page, PLOT, 0.5, 10_000, 6);
    const z = await expectSameScale(page, [10_000], { label: "zoomed" });
    // The bar runs from hi to lo on the scale of the whole file, 0-24 kHz.
    await expect(async () => {
      const bar = await rangeBarRows(page);
      expect(bar, "bar when zoomed").not.toBeNull();
      expect(Math.abs(bar!.top - yOf(z.hi, 0, 24_000, z.strip.height))).toBeLessThan(2);
      expect(Math.abs(bar!.bottom - yOf(z.lo, 0, 24_000, z.strip.height))).toBeLessThan(2);
    }).toPass({ timeout: 5_000 });
    // Pointer over the middle of the view: the view draws no frequency labels.
    const r = await rect(page, PLOT);
    await page.mouse.move(r.left + r.width / 2, r.top + r.height / 2);
    await page.evaluate(() => ((window as unknown as { __plotText: string[] }).__plotText.length = 0));
    await page.mouse.move(r.left + r.width / 2 + 5, r.top + r.height / 2 + 5);
    await page.waitForTimeout(500);
    const atRest = await page.evaluate(() => (window as unknown as { __plotText: string[] }).__plotText);
    expect(atRest.filter((t) => /^\d+(\.\d)?$/.test(t))).toEqual([]);
    // Pointer over the left of the view: the labels fade in.
    await page.mouse.move(r.left + 20, r.top + r.height / 2);
    await expect
      .poll(async () => (await page.evaluate(() => (window as unknown as { __plotText: string[] }).__plotText)).filter((t) => /^\d+$/.test(t)).length)
      .toBeGreaterThan(0);
    await shot(page, "48k-zoomed-hover-labels.png");
  });

  test("the Freq Range list names the range drawn, and Escape closes it", async ({ page }) => {
    await page.addInitScript(recordPlotText);
    await openWav(page, 48_000, [10_000]);
    // The unzoomed dot plot has no "24k MAX" at the top of its scale.
    await showView(page, "Dot plot");
    await expectSameScale(page, [10_000], { channel: "green", label: "dot plot" });
    const drawn = await page.evaluate(() => (window as unknown as { __plotText: string[] }).__plotText);
    expect(drawn.filter((t) => t.includes("MAX"))).toEqual([]);
    await showView(page, "Spectrogram");

    const select = page.locator('select:has(option[value="50k"])').first();
    const openSettings = async () => {
      await page.locator('.view-radio-group button[title="Spectrogram"]').first().click();
      await expect(select).toBeVisible();
    };
    // Unzoomed: Full. Presets at or above this file's 24 kHz draw the same
    // as Full, so they cannot be picked.
    await openSettings();
    await expect(select).toHaveValue("full");
    await expect(select.locator('option[value="50k"]')).toBeDisabled();
    await expect(select.locator('option[value="20k"]')).toBeEnabled();
    // Escape closes the menu, also with the list focused.
    await select.focus();
    await page.keyboard.press("Escape");
    await expect(select).toBeHidden();

    // After Shift+wheel the list shows the range drawn.
    await shiftWheel(page, PLOT, 0.5, 10_000, 6);
    const z = await snap(page);
    await openSettings();
    await expect(select).toHaveValue("shown");
    const khz = (hz: number) => (Math.round(hz / 100) / 10).toString();
    await expect(select.locator('option[value="shown"]')).toHaveText(`${khz(z.displayFreqLo)} \u2013 ${khz(z.displayFreqHi)} kHz`);
    await shot(page, "48k-freq-range-list-zoomed.png");
    await page.keyboard.press("Escape");
    await expect(select).toBeHidden();
  });
});

/** A two-finger vertical pinch on the strip, the gap growing from startGap to endGap px. */
async function stripPinch(page: Page, startGap: number, endGap: number) {
  await page.locator(STRIP).first().evaluate(
    (el, { startGap, endGap }) => {
      const r = el.getBoundingClientRect();
      const cx = r.left + r.width / 2;
      const cy = r.top + r.height / 2;
      const mk = (id: number, y: number) =>
        new Touch({ identifier: id, target: el, clientX: cx, clientY: y, pageX: cx, pageY: y, screenX: cx, screenY: y, radiusX: 1, radiusY: 1, rotationAngle: 0, force: 1 });
      const fire = (type: string, touches: Touch[]) =>
        el.dispatchEvent(new TouchEvent(type, { cancelable: true, bubbles: true, composed: true, touches, targetTouches: touches, changedTouches: touches }));
      const pts = (gap: number) => [mk(0, cy - gap / 2), mk(1, cy + gap / 2)];
      fire("touchstart", pts(startGap));
      for (let i = 1; i <= 6; i++) fire("touchmove", pts(startGap + ((endGap - startGap) * i) / 6));
      fire("touchend", []);
    },
    { startGap, endGap },
  );
}

// The live waterfall's scale is checked from its pixels in freq_strip_live.spec.ts,
// which needs its own fake microphone file.
