import { test, expect, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";
import { annotate, savedFullPeak, setSavedFullPeak } from "./saved_peak";

/**
 * The whole-file levels, measured by reading each file from start to end
 * after it opens.
 *
 * - A recording read from disk as it is needed (a WAV of more than 512 MB
 *   once decoded) gets the peak of its loudest sample as its whole-file peak,
 *   even when that sample is minutes after the start. (Until 0.5.452 the
 *   peak scan read silence for the parts not loaded yet, so these files got
 *   the peak of their first 30 s or so.)
 * - The Data analysis tab's Level group ends on the whole file, and says so
 *   once, under its heading.
 * - A short file held in memory gets the same whole-file peak as the peak of
 *   its first 30 s.
 * - A saved whole-file peak (which older versions could have measured wrongly)
 *   is replaced once the file has been read, and saved again.
 * - The reading goes on while the file plays. With Full-wave Auto gain, the
 *   gain of the playing stream comes down smoothly when the whole-file peak
 *   arrives, without restarting the stream. (Until 0.5.454 a streamed file's
 *   reading waited while it played, and the gain stayed at the first-30 s
 *   peak's until the next play.)
 * - Auto gain never rises while the file plays. When the whole-file peak is
 *   lower than a saved one, the playing stream keeps its gain, the Gain
 *   button keeps showing it, and the higher gain applies from the next play.
 * - The "Sel" peak of a selection in a part of a streamed file that is not
 *   loaded is the peak of its samples. (Until 0.5.454 it read silence there.)
 *
 * The long recording is a 1 kHz tone at 0.05 of full scale, 192 kHz, 16-bit
 * mono, 730 s (280 MB), with one second at 0.4 starting at 300 s and one at
 * 0.8 starting at 600 s, written to a temporary folder.
 */
const RATE = 192_000;
const SECONDS = 730;
const LOUD_AT = 600;
const MID_AT = 300;
const NAME = "level-pass-long.wav";

type Snap = {
  currentFile: string | null;
  peakDb: number | null;
  fullPeakDb: number | null;
  regions: { timeStart: number }[];
  selection: { timeStart: number; timeEnd: number } | null;
  selectionPeak: { db: number | null } | null;
  isPlaying: boolean;
  streamGeneration: number;
  streamAutoGain: { baseDb: number; trimDb: number; value: number } | null;
  streamHealth: { chunks: number; minLeadSecs: number | null; lateChunks: number };
  levelPass: { framesRead: number; total: number; done: boolean } | null;
  visibleTime: number;
  zoom: number;
  sampleRate: number;
  duration: number;
  scrollOffset: number;
};
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

function wavHeader(rate: number, frames: number): Buffer {
  const dataBytes = frames * 2;
  const header = Buffer.alloc(44);
  header.write("RIFF", 0);
  header.writeUInt32LE(36 + dataBytes, 4);
  header.write("WAVEfmt ", 8);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(rate, 24);
  header.writeUInt32LE(rate * 2, 28);
  header.writeUInt16LE(2, 32);
  header.writeUInt16LE(16, 34);
  header.write("data", 36);
  header.writeUInt32LE(dataBytes, 40);
  return header;
}

function toneSecond(rate: number, amp: number): Buffer {
  const second = Buffer.alloc(rate * 2);
  for (let i = 0; i < rate; i++) {
    second.writeInt16LE(Math.round(amp * Math.sin((2 * Math.PI * 1000 * i) / rate) * 32767), i * 2);
  }
  return second;
}

let dir = "";
let longPath = "";
let shortPath = "";

test.beforeAll(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-levels-"));
  longPath = path.join(dir, NAME);
  const quiet = toneSecond(RATE, 0.05);
  const mid = toneSecond(RATE, 0.4);
  const loud = toneSecond(RATE, 0.8);
  const fd = fs.openSync(longPath, "w");
  fs.writeSync(fd, wavHeader(RATE, RATE * SECONDS));
  for (let s = 0; s < SECONDS; s++) fs.writeSync(fd, s === LOUD_AT ? loud : s === MID_AT ? mid : quiet);
  fs.closeSync(fd);

  shortPath = path.join(dir, "level-pass-short.wav");
  const rate = 48_000;
  fs.writeFileSync(
    shortPath,
    Buffer.concat([wavHeader(rate, rate * 5), toneSecond(rate, 0.3), toneSecond(rate, 0.3), toneSecond(rate, 0.6), toneSecond(rate, 0.3), toneSecond(rate, 0.3)]),
  );
});

test.afterAll(() => {
  if (dir) fs.rmSync(dir, { recursive: true, force: true });
});

async function open(page: Page, file: string) {
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(file);
  await expect.poll(async () => (await snap(page)).currentFile, { timeout: 60_000 }).toBe(path.basename(file));
}

test("a streamed file's whole-file peak is its loudest sample", async ({ page }) => {
  test.setTimeout(240_000);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, longPath);
  // Read from disk as needed, not held in memory: the case the old scan got wrong.
  await expect(page.getByText(/Streaming large file/).first()).toBeVisible({ timeout: 30_000 });

  // The first 30 s have the quiet tone only.
  await expect.poll(async () => (await snap(page)).peakDb, { timeout: 30_000 }).not.toBeNull();
  expect((await snap(page)).peakDb!).toBeCloseTo(20 * Math.log10(0.05), 1);
  // The whole file has the loud second at 600 s.
  await expect
    .poll(async () => (await snap(page)).fullPeakDb, { timeout: 180_000, intervals: [1000] })
    .not.toBeNull();
  expect((await snap(page)).fullPeakDb!).toBeCloseTo(20 * Math.log10(0.8), 1);
});

test("Data analysis Level group ends on the whole file", async ({ page }) => {
  test.setTimeout(240_000);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, longPath);
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  await tabs.click();
  await page.locator(".sidebar-tab-option", { hasText: "Data analysis" }).dispatchEvent("mousedown");

  const level = page.locator(".setting-group").filter({ has: page.locator(".setting-group-title", { hasText: /^Level$/i }) });
  // The bar over the tab says which part of the file is measured.
  await expect(page.locator(".part-name")).toHaveText("Whole file");
  const peak = level.locator("details.da-row").first();
  // 20 log10(0.8) = -1.9 dBFS.
  await expect(peak).toContainText("1.9 dBFS", { timeout: 180_000 });
  await expect(peak).not.toHaveClass(/da-warning/);
});

test("a short file's whole-file peak equals its first-30 s peak", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, shortPath);
  await expect.poll(async () => (await snap(page)).fullPeakDb, { timeout: 30_000 }).not.toBeNull();
  // Give the reading time to finish and replace the value it was given at load.
  await page.waitForTimeout(1500);
  const s = await snap(page);
  expect(s.fullPeakDb).toBe(s.peakDb);
  expect(s.peakDb!).toBeCloseTo(20 * Math.log10(0.6), 1);
});

test("a wrong saved whole-file peak is replaced and saved again", async ({ page }) => {
  test.setTimeout(300_000);
  const loud = 20 * Math.log10(0.8);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, longPath);
  await expect(page.locator(".chart-stage canvas").first()).toBeVisible({ timeout: 30_000 });
  await annotate(page);
  // Saved with the whole-file peak once the reading has finished.
  await expect
    .poll(() => savedFullPeak(page, NAME), { timeout: 180_000, intervals: [1000] })
    .toBeCloseTo(loud, 1);

  // A copy saved by an older version, with the peak of the first 30 s.
  await setSavedFullPeak(page, NAME, -26.0);
  await page.reload();
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, longPath);
  await expect.poll(async () => (await snap(page)).regions.length, { timeout: 30_000 }).toBe(1);
  await expect
    .poll(async () => (await snap(page)).fullPeakDb, { timeout: 180_000, intervals: [1000] })
    .toBeCloseTo(loud, 1);
  await expect
    .poll(() => savedFullPeak(page, NAME), { timeout: 30_000, intervals: [500] })
    .toBeCloseTo(loud, 1);
});

/** Gain on, in Peak mode, with its peak taken from `source` ("Full", "Sel"...). */
async function peakGainFrom(page: Page, source: string) {
  await page.getByTitle("Gain settings").click();
  await page.locator(".layer-panel button", { hasText: "Normalize to peak" }).click();
  await page.getByTitle("Gain settings").click();
  await page.locator(".peak-src-btn", { hasText: source }).click();
  await page.getByTitle("Gain settings").click();
}

test("playing during the reading: the whole-file peak arrives and the gain comes down", async ({ page }) => {
  test.setTimeout(240_000);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, longPath);
  await peakGainFrom(page, "Full");
  await page.locator(".play-main-btn").click();
  await expect.poll(async () => (await snap(page)).isPlaying, { timeout: 10_000 }).toBe(true);
  // Follow the stream's gain node once its fade-in is over.
  await expect.poll(async () => (await snap(page)).streamHealth.chunks, { timeout: 10_000 }).toBeGreaterThan(0);
  await page.evaluate(() => {
    const w = window as unknown as { __gains: number[]; __oversample_stream_gain: () => number | null };
    w.__gains = [];
    setInterval(() => {
      const v = w.__oversample_stream_gain();
      if (v !== null) w.__gains.push(v);
    }, 4);
  });
  const start = await snap(page);
  // The reading has not finished: the stream starts with the first-30 s
  // peak's gain.
  expect(start.fullPeakDb).toBeNull();
  expect(start.levelPass?.done ?? false).toBe(false);
  const quietDb = 20 * Math.log10(0.05);
  expect(start.streamAutoGain!.baseDb).toBeCloseTo(-3 - quietDb, 1);

  // It finishes while the file plays.
  await expect
    .poll(async () => (await snap(page)).fullPeakDb, { timeout: 180_000, intervals: [250] })
    .not.toBeNull();
  const loudDb = 20 * Math.log10(0.8);
  await page.waitForTimeout(500);
  const end = await snap(page);
  expect(end.isPlaying).toBe(true);
  expect(end.fullPeakDb!).toBeCloseTo(loudDb, 1);
  // The same stream, with its gain brought down to the whole-file peak's.
  expect(end.streamGeneration).toBe(start.streamGeneration);
  expect(end.streamAutoGain!.baseDb + end.streamAutoGain!.trimDb).toBeCloseTo(-3 - loudDb, 1);
  await expect(page.locator(".hearing-bar")).toContainText("Peak -1 dB");
  // No chunk was scheduled late (each would leave a gap in the sound).
  expect(end.streamHealth.lateChunks).toBe(0);
  expect(end.streamHealth.minLeadSecs!).toBeGreaterThan(0.1);
  // The gain node went down over several steps, not in one jump. (The node's
  // value as read here can lag: early readings can still show the end of the
  // fade-in at the start of the stream, about 0.75.)
  const gains: number[] = await page.evaluate(() => (window as unknown as { __gains: number[] }).__gains);
  const target = 10 ** ((quietDb - loudDb) / 20);
  expect(Math.max(...gains)).toBeGreaterThan(0.7);
  expect(gains[gains.length - 1]).toBeCloseTo(target, 2);
  const between = gains.filter((g) => g < 0.7 && g > target * 1.05);
  expect(between.length).toBeGreaterThanOrEqual(3);
});

test("a whole-file peak below the saved one raises the gain only at the next play", async ({ page }) => {
  test.setTimeout(360_000);
  const loudDb = 20 * Math.log10(0.8);
  // Saved by an older version, 3.9 dB above the true peak: Auto gain -5 dB
  // from it, -1 dB from the true peak.
  const savedDb = 2.0;
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, longPath);
  await expect(page.locator(".chart-stage canvas").first()).toBeVisible({ timeout: 30_000 });
  await annotate(page);
  await expect
    .poll(() => savedFullPeak(page, NAME), { timeout: 180_000, intervals: [1000] })
    .toBeCloseTo(loudDb, 1);
  await setSavedFullPeak(page, NAME, savedDb);
  await page.reload();
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, longPath);
  await expect.poll(async () => (await snap(page)).regions.length, { timeout: 30_000 }).toBe(1);
  await peakGainFrom(page, "Full");
  await page.locator(".play-main-btn").click();
  await expect.poll(async () => (await snap(page)).isPlaying, { timeout: 10_000 }).toBe(true);
  await expect.poll(async () => (await snap(page)).streamHealth.chunks, { timeout: 10_000 }).toBeGreaterThan(0);
  await page.evaluate(() => {
    const w = window as unknown as { __gains: number[]; __oversample_stream_gain: () => number | null };
    w.__gains = [];
    setInterval(() => {
      const v = w.__oversample_stream_gain();
      if (v !== null) w.__gains.push(v);
    }, 4);
  });
  const start = await snap(page);
  // The reading has not finished: the stream starts with the saved peak's gain.
  expect(start.levelPass?.done ?? false).toBe(false);
  expect(start.fullPeakDb!).toBeCloseTo(savedDb, 1);
  expect(start.streamAutoGain!.baseDb).toBeCloseTo(-3 - savedDb, 1);
  await expect(page.locator(".hearing-bar")).toContainText("Peak -5 dB");

  // The true peak arrives while the file plays.
  await expect
    .poll(async () => (await snap(page)).fullPeakDb, { timeout: 180_000, intervals: [250] })
    .toBeCloseTo(loudDb, 1);
  await page.waitForTimeout(1000);
  const end = await snap(page);
  expect(end.isPlaying).toBe(true);
  // The same stream, with the gain it started with.
  expect(end.streamGeneration).toBe(start.streamGeneration);
  expect(end.streamAutoGain!.baseDb).toBeCloseTo(-3 - savedDb, 1);
  expect(end.streamAutoGain!.trimDb).toBeCloseTo(0, 2);
  await expect(page.locator(".hearing-bar")).toContainText("Peak -5 dB");
  // The gain node never went above 1 once the fade-in reached it. (Readings
  // can lag, so the fade-in's own rise is left out.)
  const gains: number[] = await page.evaluate(() => (window as unknown as { __gains: number[] }).__gains);
  const faded = gains.findIndex((g) => g > 0.999);
  expect(faded).toBeGreaterThanOrEqual(0);
  expect(Math.max(...gains.slice(faded))).toBeLessThan(1.001);
  expect(gains[gains.length - 1]).toBeCloseTo(1, 3);

  // After stopping, the Gain button shows the higher gain, and the next
  // play uses it.
  await page.locator(".play-main-btn").click(); // stop
  await expect.poll(async () => (await snap(page)).isPlaying, { timeout: 10_000 }).toBe(false);
  await expect(page.locator(".hearing-bar")).toContainText("Peak -1 dB");
  await page.locator(".play-main-btn").click();
  await expect.poll(async () => (await snap(page)).isPlaying, { timeout: 10_000 }).toBe(true);
  await expect.poll(async () => (await snap(page)).streamAutoGain, { timeout: 10_000 }).not.toBeNull();
  const next = await snap(page);
  expect(next.streamGeneration).not.toBe(start.streamGeneration);
  expect(next.streamAutoGain!.baseDb).toBeCloseTo(-3 - loudDb, 1);
  expect(next.streamAutoGain!.trimDb).toBeCloseTo(0, 2);
  await expect(page.locator(".hearing-bar")).toContainText("Peak -1 dB");
});

test("a selection's peak in a part of a streamed file that is not loaded", async ({ page }) => {
  test.setTimeout(240_000);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, longPath);
  // Once the reading has finished, the chunk cache keeps only the last few
  // minutes it read, so the second at 300 s is no longer loaded.
  await expect
    .poll(async () => (await snap(page)).levelPass?.done, { timeout: 180_000, intervals: [1000] })
    .toBe(true);

  const strip = (await page.locator(".overview-strip canvas").last().boundingBox())!;
  await page.mouse.click(strip.x + strip.width * (MID_AT / SECONDS), strip.y + strip.height / 2);
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  const view = await snap(page);
  const canvas = (await page.locator(".main-view .chart-stage > canvas").boundingBox())!;
  const x = (t: number) => canvas.x + ((t - view.scrollOffset) / view.visibleTime) * canvas.width;
  // Some of the second at 300 s and the quiet tone before it, inside the view.
  const from = Math.max(view.scrollOffset + 0.05, MID_AT - 0.5);
  const to = Math.min(view.scrollOffset + view.visibleTime - 0.05, MID_AT + 0.9);
  expect(from).toBeLessThan(MID_AT);
  expect(to).toBeGreaterThan(MID_AT + 0.2);
  await page.mouse.move(x(from), canvas.y + canvas.height * 0.1);
  await page.mouse.down();
  await page.mouse.move(x(to), canvas.y + canvas.height * 0.9, { steps: 5 });
  await page.mouse.up();
  await expect.poll(async () => (await snap(page)).selection).not.toBeNull();

  await peakGainFrom(page, "Sel");
  await expect.poll(async () => (await snap(page)).selectionPeak, { timeout: 30_000 }).not.toBeNull();
  // 20 log10(0.4) = -8.0 dBFS. Reading silence would give null.
  expect((await snap(page)).selectionPeak!.db).toBeCloseTo(20 * Math.log10(0.4), 1);
});

test("a recording that takes the place of a closed one in the list gets its own selection peak", async ({ page }) => {
  const loud = path.join(dir, "loud.wav");
  const quiet = path.join(dir, "quiet.wav");
  for (const [file, amp] of [[loud, 0.8], [quiet, 0.05]] as const) {
    fs.writeFileSync(file, Buffer.concat([wavHeader(48_000, 48_000 * 5), ...Array.from({ length: 5 }, () => toneSecond(48_000, amp))]));
  }
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, loud);
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  // The same samples in both.
  const select = async () => {
    const canvas = (await page.locator(".main-view .chart-stage > canvas").boundingBox())!;
    await page.mouse.move(canvas.x + canvas.width * 0.2, canvas.y + canvas.height * 0.1);
    await page.mouse.down();
    await page.mouse.move(canvas.x + canvas.width * 0.6, canvas.y + canvas.height * 0.9, { steps: 5 });
    await page.mouse.up();
    await expect.poll(async () => (await snap(page)).selection).not.toBeNull();
    return (await snap(page)).selection;
  };
  const first = await select();
  await peakGainFrom(page, "Sel");
  const peak = async () => (await snap(page)).selectionPeak?.db ?? 0;
  await expect.poll(peak).toBeCloseTo(20 * Math.log10(0.8), 1);

  await open(page, quiet);
  await page.locator(".file-item", { hasText: "loud" }).locator(".file-item-close").click();
  await expect(page.locator(".file-item")).toHaveCount(1);
  expect(await select()).toEqual(first);
  await expect.poll(peak).toBeCloseTo(20 * Math.log10(0.05), 1);
});
