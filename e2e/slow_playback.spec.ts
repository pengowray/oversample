import os from "os";
import { test, expect, type CDPSession, type Page } from "@playwright/test";

/**
 * The spectrogram during playback on a slow device (src/canvas/tile_work.rs,
 * `behind`). Chrome's CPU throttling stands in for the slow device.
 *
 * The limits below fit a Ryzen 5 3600 with nothing else running, so
 * `throttleTo` slows the browser less on a slower or busy computer, and more
 * on a faster one. Before v0.5.592, 0 to 17% of the view had a tile in the
 * second half of such a run, because most tiles were done only after they had
 * left the view.
 *
 * Zoomed out, each tile in view first gets a quick picture
 * (`schedule_quick_tile`), and the full tile replaces it later.
 *
 * The tests are skipped while the computer has more than 2 running programs
 * for each processor thread: the page then draws 3 to 9 frames a second also
 * without throttling (2026-12-24), so no slowdown can be set.
 */

test.beforeEach(() => {
  const load = os.loadavg()[0];
  test.skip(load > 2 * os.cpus().length, `The computer is too busy (load ${load.toFixed(0)}, ${os.cpus().length} threads)`);
});

const RATE = 192_000;

/** Null until a file is open. */
type ViewTiles = { lod: number; points: (number | null)[]; full: number } | null;

function noiseWav(seconds: number): Buffer {
  const n = RATE * seconds;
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
  let x = 1;
  for (let i = 0; i < n; i++) {
    x = (Math.imul(x, 1103515245) + 12345) & 0x7fffffff;
    b.writeInt16LE(((x >> 16) % 6000) - 3000, 44 + i * 2);
  }
  return b;
}

const viewTiles = (page: Page) =>
  page.evaluate(() =>
    (window as unknown as { __oversample_view_tiles: (n: number) => ViewTiles }).__oversample_view_tiles(40),
  );

/** The share of the view that has a tile of any level, from 0 to 1. */
const covered = (v: ViewTiles) => (v ? v.points.filter((p) => p !== null).length / v.points.length : 0);

/** The time that one round of the work in `throttleTo` takes on the computer
 * that the limits are for (ms). */
const REFERENCE_ROUND_MS = 20;

/** Makes the page's processor `slowdown` times slower than the computer that
 * the limits are for, as it is now. */
async function throttleTo(page: Page, cdp: CDPSession, slowdown: number) {
  const roundMs = await page.evaluate(() => {
    const a = new Float32Array(1 << 14);
    const rounds = 50;
    const start = performance.now();
    for (let k = 0; k < rounds * 40; k++) {
      for (let i = 0; i < a.length; i++) a[i] = a[i] * 0.5 + Math.sin(i * 0.01 + k);
    }
    return (performance.now() - start) / rounds;
  });
  const rate = Math.max(1, (slowdown * REFERENCE_ROUND_MS) / roundMs);
  test.info().annotations.push({ type: "throttling", description: `${roundMs.toFixed(1)} ms a round, rate ${rate.toFixed(1)}` });
  await cdp.send("Emulation.setCPUThrottlingRate", { rate });
}

type Snapshot = { currentFile: string | null; scrollOffset: number };
const snapshot = (page: Page) =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snapshot }).__oversample_test());

/** `zoomSteps` is negative to zoom out. Without `preload`, only the view asks
 * for tiles. */
type Run = { slowdown: number; zoomSteps: number; fftMode?: string; preload?: boolean };

/** Opens a file with the processor `slowdown` times slower, plays it for 12 s
 * and returns the level of the view's tiles and the mean share of the view
 * that had a tile of any level in the last 6 s. */
async function playSlowly(page: Page, { slowdown, zoomSteps, fftMode, preload = true }: Run): Promise<{ lod: number; share: number }> {
  if (fftMode) {
    await page.addInitScript((m) => localStorage.setItem("oversample_fft_mode", m), fftMode);
  }
  const cdp = await page.context().newCDPSession(page);
  await page.goto("/");
  const input = page.locator('input[type="file"][accept*=".wav"]').first();
  await input.waitFor({ state: "attached" });
  if (!preload) {
    await page.evaluate(() => (window as unknown as { __oversample_preload_off: () => void }).__oversample_preload_off());
  }
  await throttleTo(page, cdp, slowdown);
  await input.setInputFiles({ name: "noise.wav", mimeType: "audio/wav", buffer: noiseWav(40) });
  await expect.poll(async () => (await snapshot(page)).currentFile, { timeout: 60_000 }).toBe("noise.wav");
  if (zoomSteps !== 0) {
    const half = (await page.locator(".main-view .zoom-half-time button").boundingBox())!;
    await page.mouse.move(half.x + half.width / 2, half.y + half.height / 2);
    for (let i = 0; i < Math.abs(zoomSteps); i++) {
      await page.mouse.wheel(0, zoomSteps > 0 ? -100 : 100);
      await page.waitForTimeout(80);
    }
  }
  await expect.poll(async () => covered(await viewTiles(page)), { timeout: 60_000 }).toBeGreaterThan(0);
  const before = (await snapshot(page)).scrollOffset;
  await page.keyboard.press("Space");
  await page.waitForTimeout(6_000);
  const shares: number[] = [];
  let lod = 0;
  for (let i = 0; i < 24; i++) {
    const v = await viewTiles(page);
    lod = v?.lod ?? 0;
    shares.push(covered(v));
    await page.waitForTimeout(250);
  }
  // The view followed the playback all along.
  expect((await snapshot(page)).scrollOffset - before).toBeGreaterThan(8);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 1 });
  return { lod, share: shares.reduce((a, b) => a + b, 0) / shares.length };
}

test("a slow device draws the spectrogram while it plays", async ({ page }) => {
  test.setTimeout(180_000);
  const { share } = await playSlowly(page, { slowdown: 4, zoomSteps: 0 });
  expect(share).toBeGreaterThan(0.5);
});

for (const { fftMode, slowdown } of [
  { fftMode: "dual", slowdown: 2 },
  { fftMode: "8192", slowdown: 4 },
]) {
  test(`zoomed in, a slow device draws baseline tiles while it plays (FFT size ${fftMode})`, async ({ page }) => {
    test.setTimeout(180_000);
    const { lod, share } = await playSlowly(page, { slowdown, zoomSteps: 16, fftMode });
    // The view's own tiles are finer than the baseline's (level 2).
    expect(lod).toBeGreaterThan(2);
    expect(share).toBeGreaterThan(0.6);
  });
}

for (const slowdown of [2, 4]) {
  test(`zoomed out, a device ${slowdown} times slower draws quick tiles while it plays, and full ones after`, async ({
    page,
  }) => {
    test.setTimeout(180_000);
    const { lod, share } = await playSlowly(page, { slowdown, zoomSteps: -14, preload: false });
    // Each tile has 4 times the sound of a baseline tile.
    expect(lod).toBe(1);
    // About 0.1 on a device 4 times slower before the quick tiles.
    expect(share).toBeGreaterThan(0.6);
    await page.keyboard.press("Space");
    await expect.poll(async () => (await viewTiles(page))?.full, { timeout: 30_000 }).toBe(40);
  });
}
