import { test, expect, type Page } from "@playwright/test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

/**
 * A recording made in the browser has all of the mic's sound, in order, also
 * when the page is busy while it is made (src/audio/web_capture.rs).
 *
 * Chromium's fake mic plays a file in which every frame says its own place, so
 * each frame of a recording can be traced to the moment it came from. The page is
 * kept busy with loops, so the test does not need a busy computer.
 */

/** The fake mic's own rate, so that nothing resamples the file. */
const RATE = 44_100;
/** Even frames hold their place in a period, from 1. Odd frames hold the
 * period's number, from 1, below zero. Silence is the only 0. */
const PERIOD = 16_000;
const FILE_FRAMES = PERIOD * 300;

function countingWav(): Buffer {
  const b = Buffer.alloc(44 + FILE_FRAMES * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + FILE_FRAMES * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(FILE_FRAMES * 2, 40);
  for (let i = 0; i < FILE_FRAMES; i++) {
    b.writeInt16LE(i % 2 ? -Math.floor(i / PERIOD) - 1 : (i % PERIOD) + 1, 44 + i * 2);
  }
  return b;
}

// The launch arguments need the path before any test runs.
const wavPath = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "busy-recording-")), "counting.wav");
fs.writeFileSync(wavPath, countingWav());
test.afterAll(() => fs.rmSync(path.dirname(wavPath), { recursive: true, force: true }));

test.use({
  launchOptions: {
    args: [
      "--autoplay-policy=no-user-gesture-required",
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${wavPath}`,
    ],
  },
});

/** Unbroken sound: its first frame in the mic's file, and its length. */
type Run = { from: number; frames: number };

/** The open recording as runs of unbroken sound, without silence. */
async function runsOfSound(page: Page): Promise<Run[]> {
  const read = await page.waitForFunction(
    async ({ period, most }) => {
      const samples: Float32Array | null = await (window as any).__oversample_read_samples(0, most);
      if (!samples?.length) return null;
      const v = Array.from(samples, (x) => Math.round(x * 32768));
      const runs: { from: number; frames: number }[] = [];
      let next = -1;
      for (let i = 0; i < v.length; i++) {
        let place = -1;
        if (v[i] > 0 && v[i + 1] < 0) place = (-v[i + 1] - 1) * period + v[i] - 1;
        else if (v[i] < 0 && v[i - 1] > 0) place = (-v[i] - 1) * period + v[i - 1];
        if (place >= 0) {
          if (place === next) runs[runs.length - 1].frames++;
          else runs.push({ from: place, frames: 1 });
        }
        next = place < 0 ? -1 : place + 1;
      }
      // Where the browser lost sound, the frame before the gap and the one after
      // it can look like a pair with a place of its own.
      return runs.filter((run) => run.frames > 2);
    },
    { period: PERIOD, most: FILE_FRAMES },
    { timeout: 30_000 },
  );
  return (await read.jsonValue()) as Run[];
}

/** Seconds of sound that come again or in the wrong order, and seconds missing
 * between the first and the last frame. */
function faults(runs: Run[]) {
  let repeated = 0;
  let missing = 0;
  let end = runs[0].from;
  for (const { from, frames } of runs) {
    if (from > end) missing += from - end;
    else repeated += Math.min(end - from, frames);
    end = Math.max(end, from + frames);
  }
  return { repeated: repeated / RATE, missing: missing / RATE, secs: (end - runs[0].from) / RATE };
}

/** The app's capture has no fault. A computer that is too busy to run the
 * browser's audio thread can lose a little sound before the app gets it. */
function expectAllSound(runs: Run[]) {
  const { repeated, missing, secs } = faults(runs);
  expect(repeated, "seconds repeated").toBe(0);
  expect(missing, `seconds missing of ${secs}`).toBeLessThan(0.1 * secs);
}

async function isRecording(page: Page): Promise<boolean> {
  return page.evaluate(() => (window as any).__oversample_test().recording);
}

async function startsRecording(page: Page) {
  await page.keyboard.press("r");
  // The first recording asks which mic to use, or to confirm it.
  const confirm = page.locator('.modal-dialog button:text-is("Record")').first();
  await expect
    .poll(
      async () => {
        if (await confirm.isVisible()) await confirm.click();
        return isRecording(page);
      },
      { timeout: 25_000 },
    )
    .toBe(true);
}

async function openApp(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
}

/** Keeps the page busy for `ms` from now. Does not wait for the end of it. */
function keepBusy(page: Page, ms: number) {
  return page.evaluate((ms) => {
    setTimeout(() => {
      const end = performance.now() + ms;
      while (performance.now() < end);
    });
  }, ms);
}

test("a recording has all of the sound while the page is busy", async ({ page }) => {
  await openApp(page);
  await startsRecording(page);
  for (let i = 0; i < 5; i++) {
    await keepBusy(page, 400);
    await page.waitForTimeout(900);
  }
  await page.keyboard.press("r");
  await expect.poll(() => isRecording(page)).toBe(false);
  expectAllSound(await runsOfSound(page));
});

test("a recording stopped while the page is busy has its end", async ({ page }) => {
  await openApp(page);
  await startsRecording(page);
  const started = Date.now();
  await page.waitForTimeout(1500);
  await keepBusy(page, 2500);
  await page.waitForTimeout(2000);
  const secs = (Date.now() - started) / 1000;
  await page.keyboard.press("r");
  await expect.poll(() => isRecording(page)).toBe(false);
  const runs = await runsOfSound(page);
  expectAllSound(runs);
  expect(faults(runs).secs).toBeGreaterThan(0.9 * secs);
});

test("a recording says that the browser lost sound", async ({ page }) => {
  await page.addInitScript(() => {
    const contexts: AudioContext[] = ((window as any).__contexts = []);
    const Context = window.AudioContext;
    window.AudioContext = class extends Context {
      constructor(options?: AudioContextOptions) {
        super(options);
        contexts.push(this);
      }
    };
  });
  await openApp(page);
  await startsRecording(page);
  await page.waitForTimeout(3000);
  // What an audio thread that is not run for 1.5 s does: the context's clock
  // stands still, and the mic's sound is dropped.
  await page.evaluate(async () => {
    const running = (window as any).__contexts.filter((c: AudioContext) => c.state === "running");
    await Promise.all(running.map((c: AudioContext) => c.suspend()));
    await new Promise((resolve) => setTimeout(resolve, 1500));
    await Promise.all(running.map((c: AudioContext) => c.resume()));
  });
  await page.waitForTimeout(4500);
  await page.keyboard.press("r");
  await expect(
    page.getByText(
      /^About [12]\.\d s of sound is missing from this recording\. This can happen when the computer is busy or asleep\.$/,
    ),
  ).toBeVisible();
});
