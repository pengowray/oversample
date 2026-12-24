import { test, expect, type Page } from "@playwright/test";

/**
 * The spectrogram during playback on a slow device (src/canvas/tile_work.rs,
 * `behind`). Chrome's CPU throttling stands in for the slow device.
 *
 * The limits below fit the computer they were written on (Ryzen 5 3600).
 * There, before v0.5.592, 0 to 17% of the view had a tile in the second half
 * of such a run, because most tiles were done only after they had left the
 * view. On a computer twice as fast these tests could pass without the fix.
 */

const RATE = 192_000;

/** Null until a file is open. */
type ViewTiles = { lod: number; points: (number | null)[] } | null;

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

type Snapshot = { currentFile: string | null; scrollOffset: number };
const snapshot = (page: Page) =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snapshot }).__oversample_test());

type Run = { slowdown: number; zoomSteps: number; fftMode?: string };

/** Opens a file with the processor `slowdown` times slower, plays it for 12 s
 * and returns the level of the view's tiles and the mean share of the view
 * that had a tile of any level in the last 6 s. */
async function playSlowly(page: Page, { slowdown, zoomSteps, fftMode }: Run): Promise<{ lod: number; share: number }> {
  if (fftMode) {
    await page.addInitScript((m) => localStorage.setItem("oversample_fft_mode", m), fftMode);
  }
  const cdp = await page.context().newCDPSession(page);
  await page.goto("/");
  const input = page.locator('input[type="file"][accept*=".wav"]').first();
  await input.waitFor({ state: "attached" });
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: slowdown });
  await input.setInputFiles({ name: "noise.wav", mimeType: "audio/wav", buffer: noiseWav(40) });
  await expect.poll(async () => (await snapshot(page)).currentFile, { timeout: 60_000 }).toBe("noise.wav");
  if (zoomSteps > 0) {
    const half = (await page.locator(".main-view .zoom-half-time button").boundingBox())!;
    await page.mouse.move(half.x + half.width / 2, half.y + half.height / 2);
    for (let i = 0; i < zoomSteps; i++) {
      await page.mouse.wheel(0, -100);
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
