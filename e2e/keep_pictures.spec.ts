import { test, expect, type Page } from "@playwright/test";
import { annotate } from "./annotate";
import { setRows, sweepWav, xformSwitch } from "./xform_util";

/**
 * The spectrograms of files that are open but not shown are kept
 * (src/canvas/tile_scheduler.rs `install`, src/canvas/tile_cache.rs
 * `file_opened`), and are made again when a setting has changed since.
 */

const A = { name: "first.wav", mimeType: "audio/wav", buffer: sweepWav(256_000, 6) };
const B = { name: "second.wav", mimeType: "audio/wav", buffer: sweepWav(192_000, 5) };

const spec = (page: Page) => page.locator(".main-view .chart-stage > canvas").first();
/** Shows the spectrogram, or opens its menu when it is shown. */
const specButton = (page: Page) => page.locator(".view-radio-group button").first();

/** How many of 40 places across the view have their full tile. */
const fullTiles = (page: Page) =>
  page.evaluate(() => ((window as any).__oversample_view_tiles(40)?.full ?? 0) as number);

/** Makes `file` the open one, and waits until its picture is complete. */
async function opens(page: Page, file: { name: string }) {
  await page.locator(".file-item").filter({ hasText: file.name }).click();
  await drawn(page, file);
}

async function drawn(page: Page, file: { name: string }) {
  await expect(page.locator(".file-item.active")).toContainText(file.name);
  await page.mouse.move(700, 20);
  await expect.poll(() => fullTiles(page), { timeout: 20_000 }).toBe(40);
  // The Auto range and the frame that draws the last tile.
  await page.waitForTimeout(600);
}

async function start(page: Page) {
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto("/");
  const input = page.locator('input[type="file"][accept*=".wav"]').first();
  for (const [n, file] of [A, B].entries()) {
    await input.setInputFiles(file);
    await expect(page.locator(".file-item")).toHaveCount(n + 1);
    await drawn(page, file);
  }
}

/** The spectrogram as 80 × 60 grey values. */
const picture = (page: Page) =>
  spec(page).evaluate((canvas: HTMLCanvasElement) => {
    const small = Object.assign(document.createElement("canvas"), { width: 80, height: 60 });
    const ctx = small.getContext("2d")!;
    ctx.drawImage(canvas, 0, 0, 80, 60);
    const px = ctx.getImageData(0, 0, 80, 60).data;
    return Array.from({ length: 80 * 60 }, (_, i) => (px[4 * i] + px[4 * i + 1] + px[4 * i + 2]) / 3);
  });

/** The mean difference of two pictures, in grey values from 0 to 255. */
const differ = (a: number[], b: number[]) => a.reduce((sum, v, i) => sum + Math.abs(v - b[i]), 0) / a.length;

async function setFft(page: Page, size: string) {
  await specButton(page).click();
  await page.locator("select.setting-select", { has: page.locator('option[value="8192"]') }).selectOption(size);
  await page.keyboard.press("Escape");
  await page.mouse.move(700, 20);
}

/** Opens `file` on a page that is 6 times slower: for each frame that has a new
 * spectrogram, how many of 40 places across the view have their full tile. */
async function fullTilesOfFirstFrames(page: Page, file: { name: string }): Promise<number[]> {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 6 });
  await page.evaluate(() => {
    const w = window as any;
    const canvas = () => document.querySelector(".main-view .chart-stage > canvas") as HTMLCanvasElement | null;
    const old = canvas();
    w.__seen = [];
    const look = () => {
      const now = canvas();
      if (now && now !== old && now.width > 300) w.__seen.push(w.__oversample_view_tiles(40)?.full ?? 0);
      requestAnimationFrame(look);
    };
    look();
  });
  await page.locator(".file-item").filter({ hasText: file.name }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__seen.length)).toBeGreaterThan(3);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 1 });
  return page.evaluate(() => (window as any).__seen);
}

/** XForm shows the playback mode, and the frequencies of the tiles stay as they are. */
const PLAIN = { Resampling: "Off" };

test("going back to an open file shows its whole picture at once", async ({ page }) => {
  await start(page);
  await opens(page, A);
  const before = await picture(page);
  await opens(page, B);
  expect(differ(before, await picture(page))).toBeGreaterThan(3);

  expect(Math.min(...(await fullTilesOfFirstFrames(page, A)))).toBe(40);
  await drawn(page, A);
  expect(differ(before, await picture(page))).toBeLessThan(0.5);
});

test("an FFT size chosen while another file is open changes both pictures", async ({ page }) => {
  await start(page);
  await opens(page, A);
  const dual = await picture(page);
  await opens(page, B);
  await setFft(page, "256");
  await drawn(page, B);
  await opens(page, A);
  const kept = await picture(page);
  expect(differ(dual, kept)).toBeGreaterThan(1);
  // Made again with the same size.
  await setFft(page, "1024");
  await drawn(page, A);
  await setFft(page, "256");
  await drawn(page, A);
  expect(differ(kept, await picture(page))).toBeLessThan(0.5);
});

test("XForm that is turned on in the Wave view changes the spectrogram", async ({ page }) => {
  await start(page);
  await opens(page, A);
  const peak = () => page.evaluate(() => (window as any).__oversample_tile_peak_hz(0.003) as number | null);
  // The sweep of the test file, 90 to 30 kHz.
  expect(await peak()).toBeGreaterThan(30_000);
  await page.locator(".view-radio-group button").nth(1).click();
  await expect(page.locator(".main-waveform-full")).toBeVisible();
  const ps = page.getByTitle(/^PS —/).first();
  await ps.click();
  await xformSwitch(page).click();
  await setRows(page, { "Playback mode": "As heard", ...PLAIN });
  await specButton(page).click();
  await expect.poll(peak, { timeout: 20_000 }).toBeLessThan(20_000);
});

test("a file that is left while it plays opens at once where it was before", async ({ page }) => {
  const long = { name: "long.wav", mimeType: "audio/wav", buffer: sweepWav(256_000, 20) };
  await start(page);
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(long);
  await drawn(page, long);
  const scroll = () => page.evaluate(() => (window as any).__oversample_test().scrollOffset as number);
  const from = await scroll();
  await page.keyboard.press("Space");
  // More than the width of the view.
  await expect.poll(scroll, { timeout: 30_000 }).toBeGreaterThan(from + 5);
  await opens(page, B);
  expect(Math.min(...(await fullTilesOfFirstFrames(page, long)))).toBe(40);
  expect(await scroll()).toBeCloseTo(from, 1);
});

/** Turns the wheel over the zoom corner until the zoom is right. */
async function wheel(page: Page, dy: number, until: (zoom: number) => boolean) {
  const zoom = () => page.evaluate(() => (window as any).__oversample_test().zoom as number);
  const half = (await page.locator(".main-view .zoom-half-time button").boundingBox())!;
  await page.mouse.move(half.x + half.width / 2, half.y + half.height / 2);
  for (let i = 0; i < 60 && !until(await zoom()); i++) await page.mouse.wheel(0, dy);
}

test("a size that was chosen while zoomed in is not in the picture of another size", async ({ page }) => {
  await start(page);
  await opens(page, A);
  await wheel(page, -100, (z) => z >= 4);
  await drawn(page, A);
  await setFft(page, "256");
  await drawn(page, A);
  // The size that the file was opened with.
  await setFft(page, "2048");
  await drawn(page, A);
  await wheel(page, 100, (z) => z <= 1.2);
  await drawn(page, A);
  const after = await picture(page);
  await setFft(page, "1024");
  await drawn(page, A);
  await setFft(page, "2048");
  await drawn(page, A);
  expect(differ(after, await picture(page))).toBeLessThan(0.3);
});

test("zoomed out again, a plain FFT size has XForm's tiles", async ({ page }) => {
  await start(page);
  await opens(page, A);
  await setFft(page, "1024");
  await drawn(page, A);
  await wheel(page, -100, (z) => z >= 4);
  await drawn(page, A);
  await page.getByTitle(/^PS —/).first().click();
  await xformSwitch(page).click();
  await setRows(page, { "Playback mode": "As heard", ...PLAIN });
  await drawn(page, A);
  await wheel(page, 100, (z) => z <= 1.2);
  await drawn(page, A);
  const peak = () => page.evaluate(() => (window as any).__oversample_tile_peak_hz(0.003) as number | null);
  await expect.poll(peak, { timeout: 20_000 }).toBeLessThan(20_000);
});

test("HET under XForm follows the frequency range of the selected annotation", async ({ page }) => {
  await start(page);
  await opens(page, A);
  await annotate(page, 0.3, 0.6);
  const het = page.getByTitle(/^HET —/).first();
  await het.click();
  if (!(await page.locator("#het-carrier").isVisible())) await het.click();
  await page.locator(".het-carriers").getByRole("button", { name: "1", exact: true }).click();
  await page.locator("#het-carrier").fill("38");
  await page.locator("#het-carrier").press("Enter");
  await page.keyboard.press("Escape");
  await xformSwitch(page).click();
  await setRows(page, { "Playback mode": "As heard", ...PLAIN });
  await drawn(page, A);
  const inBand = await picture(page);
  // Removes the annotation's frequency range.
  await page.keyboard.press("q");
  await page.waitForTimeout(300);
  await drawn(page, A);
  const without = await picture(page);
  expect(differ(inBand, without)).toBeGreaterThan(0.5);
  await setFft(page, "1024");
  await drawn(page, A);
  await setFft(page, "dual");
  await drawn(page, A);
  expect(differ(without, await picture(page))).toBeLessThan(0.3);
});
