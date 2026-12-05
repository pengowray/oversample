import { test, expect, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";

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
 *
 * The long recording is a 1 kHz tone at 0.05 of full scale, 192 kHz, 16-bit
 * mono, 730 s (280 MB), with one second at 0.8 starting at 600 s, written to
 * a temporary folder.
 */
const RATE = 192_000;
const SECONDS = 730;
const LOUD_AT = 600;
const NAME = "level-pass-long.wav";

type Snap = {
  currentFile: string | null;
  peakDb: number | null;
  fullPeakDb: number | null;
  regions: { timeStart: number }[];
  selection: { timeStart: number } | null;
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
  const loud = toneSecond(RATE, 0.8);
  const fd = fs.openSync(longPath, "w");
  fs.writeSync(fd, wavHeader(RATE, RATE * SECONDS));
  for (let s = 0; s < SECONDS; s++) fs.writeSync(fd, s === LOUD_AT ? loud : quiet);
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

/** Text of every saved annotation file. */
const savedTexts = (page: Page): Promise<string[]> =>
  page.evaluate(async () => {
    const out: string[] = [];
    let dir: FileSystemDirectoryHandle;
    try {
      dir = await (await navigator.storage.getDirectory()).getDirectoryHandle("oversample-annotations");
    } catch {
      return out;
    }
    const entries = (dir as unknown as { entries: () => AsyncIterable<[string, FileSystemFileHandle]> }).entries();
    for await (const [, handle] of entries) {
      try {
        out.push(await (await handle.getFile()).text());
      } catch {}
    }
    return out;
  });

/** The whole-file peak in the saved annotation file of `name`, if any. */
async function savedFullPeak(page: Page, name: string): Promise<number | null> {
  const text = (await savedTexts(page)).find((t) => t.includes(name));
  const m = text?.match(/peak_db_full: ([0-9.eE+-]+)/);
  return m ? Number(m[1]) : null;
}

/** Replaces the whole-file peak in the saved annotation file of `name`. */
const setSavedFullPeak = (page: Page, name: string, value: number) =>
  page.evaluate(
    async ([name, value]) => {
      const dir = await (await navigator.storage.getDirectory()).getDirectoryHandle("oversample-annotations");
      const entries = (dir as unknown as { entries: () => AsyncIterable<[string, FileSystemFileHandle]> }).entries();
      for await (const [, handle] of entries) {
        const text = await (await handle.getFile()).text();
        if (!text.includes(name as string)) continue;
        const w = await handle.createWritable();
        await w.write(text.replace(/peak_db_full: [0-9.eE+-]+/, `peak_db_full: ${value}`));
        await w.close();
      }
    },
    [name, value] as const,
  );

/** Draws a selection near the start of the view and makes it an annotation. */
async function annotate(page: Page) {
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  const box = (await page.locator(".main-view .chart-stage > canvas").boundingBox())!;
  await page.mouse.move(box.x + box.width * 0.2, box.y + box.height * 0.3);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.4, box.y + box.height * 0.6, { steps: 5 });
  await page.mouse.up();
  await page.locator('.canvas-overflow-btn[title="Selection options"]').click();
  await page.locator(".canvas-overflow-item", { hasText: "Annotate Region" }).click();
  await expect(page.locator(".annotation-inline-label-editor")).toBeVisible();
  await page.keyboard.press("Enter");
  await expect.poll(async () => (await snap(page)).regions.length).toBe(1);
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
  // One line under the heading says which part of the file every row covers.
  const note = level.locator(".da-group-note");
  await expect(note).toHaveText("Whole file", { timeout: 180_000 });
  const peak = level.locator("details.da-row").first();
  // 20 log10(0.8) = -1.9 dBFS.
  await expect(peak).toContainText("1.9 dBFS");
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
