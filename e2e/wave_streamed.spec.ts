import { expect, test, type Page } from "@playwright/test";
import fs from "fs";
import { LOUD_AT, makeMarkedFile, markerHz, openIn } from "./streamed_util";

/**
 * The Wave view of a streamed file (one over 512 MB once decoded; here a
 * 200 s file with the threshold lowered by a test hook) draws the real
 * samples anywhere in the file, in every mode. The test file is a tone at
 * 0.3 of full scale whose frequency names its second (20 kHz + 250 Hz ×
 * (second mod 40), so the zero-crossing chart sees it), with one second at
 * 0.75 starting at `LOUD_AT` s (150 s). The right channel is half the left,
 * so the views of both channels mixed show 0.225 and 0.5625.
 *
 * Before 0.5.470 the Wave view read a streamed file with a plain read, which
 * gives silence for the parts not in memory, and worked out the band split
 * and the zero-crossing rate from the first 30 s only.
 */

const BASE_HZ = 20_000;

type Col = [number, number] | null;
type WaveView = {
  fileId: number;
  mode: string;
  draws: number;
  firstTime: number;
  secsPerPx: number;
  bands: Col[][];
};
type Snap = { currentFileId: number | null; duration: number; scrollOffset: number; visibleTime: number };
type Win = { __oversample_test: () => Snap & { waveView: WaveView | null } };

const snap = (page: Page) => page.evaluate(() => (window as unknown as Win).__oversample_test());
const waveView = (page: Page) =>
  page.evaluate(() => (window as unknown as Win).__oversample_test().waveView);

/** Indexes of the columns lying wholly inside `from..to` seconds. */
function columnsIn(w: WaveView, from: number, to: number): number[] {
  const out: number[] = [];
  const n = w.bands[0]?.length ?? 0;
  for (let k = 0; k < n; k++) {
    const t0 = w.firstTime + k * w.secsPerPx;
    if (t0 >= from && t0 + w.secsPerPx <= to) out.push(k);
  }
  return out;
}

const top = (c: Col) => (c ? Math.max(Math.abs(c[0]), Math.abs(c[1])) : 0);

/** Opens the Wave view's menu (a second click on the selected view opens
 * it). */
async function waveMenu(page: Page) {
  const wave = page.locator(".view-radio-group button", { hasText: /^Wave/ });
  const simple = page.getByRole("button", { name: "Simple", exact: true });
  for (let i = 0; i < 3 && !(await simple.isVisible()); i++) {
    await wave.click();
    await page.waitForTimeout(200);
  }
  await expect(simple).toBeVisible();
}

/** Closes a menu by clicking an empty part of the file list. */
async function closeMenu(page: Page) {
  await page.keyboard.press("Escape");
  await page.mouse.click(100, 650);
}

/** Opens the Wave view in mode `mode`. */
async function waveMode(page: Page, mode: string) {
  await waveMenu(page);
  await page.getByRole("button", { name: mode, exact: true }).click();
  await closeMenu(page);
}

/** Clicks the overview so the view shows second `t`, and returns the time
 * in the middle of the view. */
async function jumpTo(page: Page, t: number): Promise<number> {
  const { duration } = await snap(page);
  const overview = page.locator(".overview-strip").first();
  const box = (await overview.boundingBox())!;
  await page.mouse.click(box.x + (box.width * t) / duration, box.y + box.height / 2);
  await expect
    .poll(async () => {
      const s = await snap(page);
      return Math.abs(s.scrollOffset + s.visibleTime / 2 - t);
    }, { timeout: 10_000 })
    .toBeLessThan(2);
  const s = await snap(page);
  return s.scrollOffset + s.visibleTime / 2;
}

/** The Wave view as drawn in mode `mode` once every column inside
 * `from..to` s has samples. */
async function drawnOver(page: Page, mode: string, from: number, to: number): Promise<WaveView> {
  const id = (await snap(page)).currentFileId;
  let w: WaveView | null = null;
  await expect
    .poll(
      async () => {
        w = await waveView(page);
        if (!w || w.fileId !== id || w.mode !== mode) return false;
        const cols = columnsIn(w, from, to);
        return cols.length > 0 && w.bands.every((b) => cols.every((k) => b[k] !== null));
      },
      { timeout: 60_000, intervals: [250], message: `${mode} drawn over ${from}..${to} s` },
    )
    .toBe(true);
  return w!;
}

/** The canvas column at second `t`: the height, as a share of the canvas,
 * from the top to the bottom of the green trace, and the share of its rows
 * drawn in any colour (grey lines and the background are not counted). */
async function columnAt(page: Page, t: number): Promise<{ green: number; coloured: number }> {
  const s = await snap(page);
  const frac = (t - s.scrollOffset) / s.visibleTime;
  return page.evaluate((frac) => {
    const c = document.querySelector(".waveform-container .chart-stage canvas") as HTMLCanvasElement;
    const ctx = c.getContext("2d")!;
    const x = Math.round(frac * c.width);
    const data = ctx.getImageData(x, 0, 1, c.height).data;
    let lo = -1;
    let hi = -1;
    let coloured = 0;
    for (let y = 0; y < c.height; y++) {
      const [r, g, b] = [data[4 * y], data[4 * y + 1], data[4 * y + 2]];
      if (g > 80 && g > r + 25 && g > b + 25) {
        if (lo < 0) lo = y;
        hi = y;
      }
      if (Math.max(r, g, b) > 60 && Math.max(r, g, b) - Math.min(r, g, b) > 30) coloured++;
    }
    return { green: lo < 0 ? 0 : (hi - lo + 1) / c.height, coloured: coloured / c.height };
  }, frac);
}

const traceHeightAt = async (page: Page, t: number) => (await columnAt(page, t)).green;

test.describe("Wave view of a streamed file", () => {
  let dir = "";
  let file = "";
  test.beforeAll(() => {
    ({ dir, file } = makeMarkedFile("wave.wav", 200, 96_000, 2, ["-c:a", "pcm_s16le"], BASE_HZ));
  });
  test.afterAll(() => fs.rmSync(dir, { recursive: true, force: true }));

  test("every mode draws the loud second at 150 s", async ({ page }) => {
    test.setTimeout(300_000);
    await page.goto("/");
    await openIn(page, file, 1);
    await waveMode(page, "Simple");
    await jumpTo(page, LOUD_AT + 0.5);
    const [from, to] = [LOUD_AT + 0.1, LOUD_AT + 0.9];

    // The canvas itself: the trace at the loud second is tall (0.75 of full
    // scale), not the flat line of silence.
    await expect
      .poll(() => traceHeightAt(page, LOUD_AT + 0.5), { timeout: 60_000, message: "trace height at the loud second" })
      .toBeGreaterThan(0.4);
    expect(await traceHeightAt(page, LOUD_AT - 0.5), "trace height a second before").toBeLessThan(0.3);

    const loudest = (w: WaveView, bands: number[]) =>
      Math.max(...bands.flatMap((b) => columnsIn(w, from, to).map((k) => top(w.bands[b][k]))));
    let w = await drawnOver(page, "wave", from, to);
    expect(loudest(w, [0]), "Simple").toBeGreaterThan(0.5);
    expect(loudest(w, [0]), "Simple").toBeLessThan(0.65);

    await waveMode(page, "Band wave");
    w = await drawnOver(page, "wave", from, to);
    expect(loudest(w, [0]), "Band wave").toBeGreaterThan(0.5);

    await waveMode(page, "Triple");
    // HFR is off: the lanes are above and below the band HFR would play
    // (16 kHz to the top of the file), as for a file held in memory
    // (wave_triple.spec.ts).
    await expect(page.locator(".waveform-container canvas[data-triple-lanes]").first()).toHaveAttribute(
      "data-triple-lanes",
      "16–48 kHz|0–16 kHz",
    );
    // The canvas: the band holding the tone is drawn at the loud second, and
    // is taller there than a second before.
    await expect
      .poll(async () => (await columnAt(page, LOUD_AT + 0.5)).coloured, {
        timeout: 60_000,
        message: "Triple drawn at the loud second",
      })
      .toBeGreaterThan(0.1);
    const quiet = (await columnAt(page, LOUD_AT - 0.5)).coloured;
    expect((await columnAt(page, LOUD_AT + 0.5)).coloured, "Triple, loud against quiet").toBeGreaterThan(1.8 * quiet);
    w = await drawnOver(page, "split", from, to);
    expect(loudest(w, [0, 1, 2]), "Triple").toBeGreaterThan(0.5);

    await waveMode(page, "Stacked bands");
    w = await drawnOver(page, "lanes", from, to);
    expect(loudest(w, w.bands.map((_, i) => i)), "Stacked bands").toBeGreaterThan(0.5);

    await waveMode(page, "Simple");
    await waveMenu(page);
    await page.getByLabel("Overlay left and right channels").check();
    await closeMenu(page);
    w = await drawnOver(page, "left-right", from, to);
    expect(loudest(w, [0]), "left").toBeGreaterThan(0.65);
    expect(loudest(w, [1]), "right").toBeGreaterThan(0.3);
    expect(loudest(w, [1]), "right").toBeLessThan(0.45);
  });

  test("the zero-crossing rate and the band split follow the file", async ({ page }) => {
    test.setTimeout(300_000);
    await page.goto("/");
    await openIn(page, file, 1);
    await waveMode(page, "Triple");
    await page.locator(".mode-radio-btn", { hasText: "ZC" }).first().click();
    await closeMenu(page);
    for (const t of [60.5, 107.5, 193.5]) {
      const mid = await jumpTo(page, t);
      const second = Math.floor(mid);
      const [from, to] = [second + 0.2, second + 0.8];
      const w = await drawnOver(page, "zc", from, to);
      const rates = columnsIn(w, from, to)
        .map((k) => w.bands[0][k]![1])
        .filter((hz) => hz > 0)
        .sort((a, b) => a - b);
      expect(rates.length, `ZC rates at ${second} s`).toBeGreaterThan(0);
      const median = rates[Math.floor(rates.length / 2)];
      expect(Math.abs(median - markerHz(second, BASE_HZ)), `ZC rate at ${second} s: ${median} Hz`).toBeLessThan(500);
    }

    // Back to normal playback: Triple shows the tone in one of its bands.
    await page.locator(".mode-radio-btn", { hasText: "1:1" }).first().click();
    await closeMenu(page);
    for (const t of [60.5, 107.5, 193.5]) {
      const mid = await jumpTo(page, t);
      const second = Math.floor(mid);
      const [from, to] = [second + 0.2, second + 0.8];
      const w = await drawnOver(page, "split", from, to);
      const level = Math.max(...[0, 1, 2].flatMap((b) => columnsIn(w, from, to).map((k) => top(w.bands[b][k]))));
      expect(level, `band split at ${second} s`).toBeGreaterThan(0.2);
      expect(level, `band split at ${second} s`).toBeLessThan(0.4);
    }

    // Band wave with HFR (still on from ZC): the band holding the tone and
    // the whole wave behind it.
    await waveMode(page, "Band wave");
    for (const t of [60.5, 193.5]) {
      const mid = await jumpTo(page, t);
      const second = Math.floor(mid);
      const [from, to] = [second + 0.2, second + 0.8];
      const w = await drawnOver(page, "split", from, to);
      for (const [band, name] of [[1, "band"], [3, "whole wave"]] as const) {
        const level = Math.max(...columnsIn(w, from, to).map((k) => top(w.bands[band][k])));
        expect(level, `Band wave ${name} at ${second} s`).toBeGreaterThan(0.15);
        expect(level, `Band wave ${name} at ${second} s`).toBeLessThan(0.35);
      }
    }
  });
});
