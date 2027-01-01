import { test, expect, type Page } from "@playwright/test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { at, canvas, hz, rowsAt, snapshot, tonesWav } from "./chroma_util";

/**
 * While the mic is open, the Chromagram's Auto range and tuning follow the
 * notes heard so far (src/canvas/note_fit.rs, `LiveSurvey` in
 * oversample-core/src/dsp/note_survey.rs). More about its live view is in
 * live.spec.ts.
 */

/** C, F, G and A minor, 40 cents above A4 = 440 Hz. */
const CHORDS = [[0, 4, 7], [5, 9, 12], [7, 11, 14], [9, 12, 16]];
const CHORD_SECS = 1.5;
/** Then C2, once. */
const LOW_NOTE_AT = 15;

const tones = Array.from({ length: 20 }, (_, i) => i).flatMap((i) =>
  CHORDS[i % 4].map((n) => ({
    from: i * CHORD_SECS + 0.05,
    to: (i + 1) * CHORD_SECS - 0.05,
    hz: hz(at(n, 4) + 0.4),
    loud: 0.1,
  })),
);
tones.push({ from: LOW_NOTE_AT, to: LOW_NOTE_AT + 1, hz: hz(at(0.4, 2)), loud: 0.3 });

// The launch arguments need the path before any test runs.
const wavPath = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "chromagram-live-")), "chords.wav");
fs.writeFileSync(wavPath, tonesWav("chords.wav", 30, tones).buffer);
test.afterAll(() => fs.rmSync(path.dirname(wavPath), { recursive: true, force: true }));

test.use({
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${wavPath}`,
    ],
  },
});

type Watched = { blank: string[]; frames: number };

/** Notes each frame in which much less of the view has notes than before. */
function watchForBlanks(page: Page) {
  return page.evaluate(() => {
    const seen: Watched = { blank: [], frames: 0 };
    (window as unknown as { __seen: Watched }).__seen = seen;
    const small = document.createElement("canvas");
    [small.width, small.height] = [150, 100];
    const ctx = small.getContext("2d", { willReadFrequently: true })!;
    let before = 0;
    const look = () => {
      const c = document.querySelector<HTMLCanvasElement>(".main-view .chart-stage canvas")!;
      ctx.drawImage(c, 60, 0, c.width - 60, c.height, 0, 0, 150, 100);
      const { data } = ctx.getImageData(0, 0, 150, 100);
      const lit = new Set<number>();
      for (let i = 0; i < data.length; i += 4) {
        if (data[i] + data[i + 1] + data[i + 2] > 120) lit.add((i / 4) % 150);
      }
      if (before > 20 && lit.size < before * 0.7) seen.blank.push(`${before} to ${lit.size}`);
      before = lit.size;
      seen.frames++;
      requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  });
}

test("the live Chromagram fits its octaves and tuning to the notes heard so far", async ({ page }) => {
  test.setTimeout(120_000);
  await page.goto("/");
  await page.waitForFunction(() => typeof (window as any).__oversample_test === "function");
  await page.locator(".listen-btn").click();
  await page.locator(".view-radio-group .mode-radio-btn").first().click();
  await page.getByRole("tab", { name: "Chromagram" }).click();
  await watchForBlanks(page);

  const auto = page.getByRole("button", { name: /^Auto \(/ });
  const matched = page.getByRole("button", { name: /^Match recording/ });
  await expect(auto).toHaveText("Auto (C1\u2013B7)");
  await expect(auto).toHaveText("Auto (C4\u2013B5)", { timeout: 20_000 });
  await expect(matched).toHaveText("Match recording (A4 = 450\u00a0Hz)", { timeout: 20_000 });
  await page.keyboard.press("Escape");

  // Everything heard so far is in the new rows, also what came before them:
  // the notes in between stay dark.
  const played = new Set(CHORDS.flat());
  const rows = Array.from({ length: 24 }, (_, r) => r);
  const contrast = async () => {
    const { scrollOffset, liveTotalTime } = await snapshot(page);
    const light = rows.map(() => 0);
    for (let t = Math.max(scrollOffset + 0.6, 0.6); t < liveTotalTime - 0.6; t += 0.25) {
      const now = await rowsAt(page, { first: 4, count: 2 }, t);
      rows.forEach((r) => (light[r] = Math.max(light[r], now[r])));
    }
    const of = (which: boolean) => rows.filter((r) => played.has(r) === which).map((r) => light[r]);
    return Math.min(...of(true)) - Math.max(...of(false));
  };
  await expect.poll(contrast, { timeout: 10_000 }).toBeGreaterThan(0.15);

  // One low note adds its octave and those between.
  await page.locator(".view-radio-group .mode-radio-btn").first().click();
  await expect(auto).toHaveText("Auto (C2\u2013B5)", { timeout: 30_000 });
  await expect(matched).toHaveText("Match recording (A4 = 450\u00a0Hz)");
  await page.keyboard.press("Escape");
  const { blank, frames } = await page.evaluate(() => (window as unknown as { __seen: Watched }).__seen);
  expect(frames).toBeGreaterThan(50);
  expect(blank).toEqual([]);
  await expect(canvas(page)).toBeVisible();
});

for (const listenFirst of [false, true]) {
  const how = listenFirst ? "Monitor and then Record" : "Record";
  test(`the picture stays when a recording stops, after ${how}`, async ({ page }) => {
    test.setTimeout(90_000);
    await page.goto("/");
    await page.waitForFunction(() => typeof (window as any).__oversample_test === "function");
    const time = async () => (await snapshot(page)).liveTotalTime;
    if (listenFirst) {
      await page.locator(".listen-btn").click();
      await expect.poll(time, { timeout: 20_000 }).toBeGreaterThan(3);
    }
    const record = page.locator(".rec-btn");
    await record.click();
    const recording = () => page.evaluate(() => (window as any).__oversample_test().recording as boolean);
    await expect
      .poll(async () => recording())
      .toBe(true);
    if (listenFirst) {
      // Monitor stays off after the recording, which then stays the open file.
      await page.locator(".listen-btn").click();
      await expect.poll(async () => (await snapshot(page)).listening).toBe(true);
      await page.locator(".listen-btn").click();
      await expect.poll(async () => (await snapshot(page)).listening).toBe(false);
    }
    await page.locator(".view-radio-group .mode-radio-btn").first().click();
    await page.getByRole("tab", { name: "Chromagram" }).click();
    await expect(page.getByRole("button", { name: /^Match recording/ })).toHaveText(
      "Match recording (A4 = 450\u00a0Hz)",
      { timeout: 30_000 },
    );
    await page.keyboard.press("Escape");

    await watchForBlanks(page);
    await page.waitForTimeout(500);
    await record.click();
    await expect.poll(recording).toBe(false);
    // Then the file's own notes are drawn.
    await expect(page.locator(".main-view .chart-stage canvas").first()).toHaveAttribute("data-ready", "true", {
      timeout: 20_000,
    });
    await page.waitForTimeout(500);
    const { blank, frames } = await page.evaluate(() => (window as unknown as { __seen: Watched }).__seen);
    expect(frames).toBeGreaterThan(30);
    expect(blank).toEqual([]);
  });
}
