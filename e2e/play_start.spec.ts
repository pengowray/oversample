import { test, expect, type Page } from "@playwright/test";

/**
 * The Play button's start setting (Auto, All, Here, Sel): the caption above
 * its caret and where Play starts come from one rule (`playback::play_start`
 * in src/audio/playback.rs).
 */

type Range = { timeStart: number; timeEnd: number };
type Snap = {
  currentFile: string | null;
  scrollOffset: number;
  zoom: number;
  sampleRate: number;
  duration: number;
  isPlaying: boolean;
  selection: Range | null;
  lastStream: { startSecs: number } | null;
};
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

function noiseWav(sampleRate: number, seconds: number, seed = 777): Buffer {
  const n = Math.floor(sampleRate * seconds);
  const data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    data.writeInt16LE(Math.round((seed / 0xffffffff - 0.5) * 0.05 * 32767), i * 2);
  }
  const header = Buffer.alloc(44);
  header.write("RIFF", 0);
  header.writeUInt32LE(36 + data.length, 4);
  header.write("WAVEfmt ", 8);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(sampleRate, 24);
  header.writeUInt32LE(sampleRate * 2, 28);
  header.writeUInt16LE(2, 32);
  header.writeUInt16LE(16, 34);
  header.write("data", 36);
  header.writeUInt32LE(data.length, 40);
  return Buffer.concat([header, data]);
}

const caption = (page: Page) => page.locator(".play-from-btn");
const play = (page: Page) => page.locator(".play-main-btn");

/** Presses Play, checks where it started, and stops it. */
async function playsFrom(page: Page, secs: number) {
  const before = (await snap(page)).lastStream;
  await play(page).click();
  await expect.poll(async () => (await snap(page)).lastStream).not.toEqual(before);
  expect((await snap(page)).lastStream!.startSecs).toBeCloseTo(secs, 2);
  await page.locator(".stop-btn").click();
  await expect.poll(async () => (await snap(page)).isPlaying).toBe(false);
}

async function chooseStart(page: Page, label: RegExp) {
  await caption(page).click();
  await page.locator(".layer-panel-opt", { hasText: label }).click();
}

test("the start caption and where Play starts follow one rule", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "start.wav", mimeType: "audio/wav", buffer: noiseWav(96_000, 8) });
  await expect.poll(async () => (await snap(page)).currentFile).toBe("start.wav");
  const canvas = page.locator(".main-view .chart-stage > canvas");
  await expect(canvas).toBeVisible({ timeout: 30_000 });

  // Auto with no selection, at the start of the file: plays from the start.
  await expect(caption(page)).toHaveText(/From start/);
  await playsFrom(page, 0);

  // Auto with a selection in view: plays the selection.
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  const box = (await canvas.boundingBox())!;
  const s = await snap(page);
  const shown = Math.min((box.width / s.zoom) * (512 / s.sampleRate), s.duration - s.scrollOffset);
  const x = (f: number) => box.x + (box.width * f * shown) / ((box.width / s.zoom) * (512 / s.sampleRate));
  await page.mouse.move(x(0.4), box.y + box.height * 0.3);
  await page.mouse.down();
  await page.mouse.move(x(0.6), box.y + box.height * 0.6, { steps: 5 });
  await page.mouse.up();
  const sel = (await snap(page)).selection!;
  expect(sel).not.toBeNull();
  await expect(caption(page)).toHaveText(/Selection/);
  await playsFrom(page, sel.timeStart);

  // All: from the start, with the selection still there.
  await chooseStart(page, /^Start of recording/);
  await expect(caption(page)).toHaveText(/From start/);
  await playsFrom(page, 0);

  // Selected: the selection again.
  await chooseStart(page, /^Selection/);
  await expect(caption(page)).toHaveText(/Selection/);
  await playsFrom(page, sel.timeStart);
});
