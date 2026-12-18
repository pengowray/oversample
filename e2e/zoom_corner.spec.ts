import { test, expect, type Page } from "@playwright/test";

/**
 * The zoom corner under the kHz strip (src/components/zoom_corner.rs): wheel,
 * drag and a slider on each half; the "Full range" button over the
 * spectrogram; and the Zoom button beside a selection's play button.
 */

type Range = { timeStart: number; timeEnd: number; freqLow: number | null; freqHigh: number | null };
type Snap = {
  currentFile: string | null;
  scrollOffset: number;
  zoom: number;
  visibleTime: number;
  duration: number;
  fileMaxFreq: number;
  minFreq: number | null;
  maxFreq: number | null;
  displayFreqLo: number;
  displayFreqHi: number;
  selection: Range | null;
};

const RATE = 96_000;
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

function chirpWav(seconds: number): Buffer {
  const n = RATE * seconds;
  const data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) {
    const t = (i / RATE) % 0.05;
    const v = 0.5 * Math.sin(2 * Math.PI * (40_000 * t - 300_000 * t * t)) + 0.05 * Math.sin(i * i * 0.37);
    data.writeInt16LE(Math.round(v * 32767), i * 2);
  }
  const h = Buffer.alloc(44);
  h.write("RIFF", 0);
  h.writeUInt32LE(36 + data.length, 4);
  h.write("WAVEfmt ", 8);
  h.writeUInt32LE(16, 16);
  h.writeUInt16LE(1, 20);
  h.writeUInt16LE(1, 22);
  h.writeUInt32LE(RATE, 24);
  h.writeUInt32LE(RATE * 2, 28);
  h.writeUInt16LE(2, 32);
  h.writeUInt16LE(16, 34);
  h.write("data", 36);
  h.writeUInt32LE(data.length, 40);
  return Buffer.concat([h, data]);
}

const main = (page: Page) => page.locator(".main-view .chart-stage > canvas").first();
const khzHalf = (page: Page) => page.locator(".main-view .zoom-half-khz button");
const timeHalf = (page: Page) => page.locator(".main-view .zoom-half-time button");
const popup = (page: Page) => page.locator(".zoom-popup");

async function open(page: Page): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "chirps.wav", mimeType: "audio/wav", buffer: chirpWav(20) });
  await expect.poll(async () => (await snap(page)).currentFile).toBe("chirps.wav");
  await expect(main(page)).toBeVisible({ timeout: 30_000 });
  await expect.poll(async () => (await snap(page)).visibleTime).toBeGreaterThan(0);
  return errors;
}

const span = (s: Snap) => s.displayFreqHi - s.displayFreqLo;
const freqCentre = (s: Snap) => (s.displayFreqHi + s.displayFreqLo) / 2;
const timeCentre = (s: Snap) => s.scrollOffset + s.visibleTime / 2;

async function centreOf(page: Page, loc: ReturnType<typeof khzHalf>) {
  const box = (await loc.boundingBox())!;
  return [box.x + box.width / 2, box.y + box.height / 2] as const;
}

async function wheel(page: Page, loc: ReturnType<typeof khzHalf>, dy: number) {
  await page.mouse.move(...(await centreOf(page, loc)));
  await page.mouse.wheel(0, dy);
}

async function drag(page: Page, loc: ReturnType<typeof khzHalf>, dx: number, dy: number) {
  const [x, y] = await centreOf(page, loc);
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + dx, y + dy, { steps: 8 });
  await page.mouse.up();
}

test("wheel and drag on the corner halves zoom around the middle of the view", async ({ page }) => {
  const errors = await open(page);
  const start = await snap(page);
  expect(start.minFreq).toBeNull();
  await expect(khzHalf(page)).toHaveAttribute("aria-label", "Zoom kHz");
  await expect(timeHalf(page)).toHaveAttribute("aria-label", "Zoom time");

  // kHz: wheel up zooms in around the middle frequency.
  await wheel(page, khzHalf(page), -100);
  await expect.poll(async () => span(await snap(page))).toBeLessThan(span(start) * 0.95);
  let s = await snap(page);
  expect(freqCentre(s)).toBeCloseTo(freqCentre(start), 0);
  // Wheel down zooms back out.
  await wheel(page, khzHalf(page), 100);
  await expect.poll(async () => span(await snap(page))).toBeGreaterThan(span(s));

  // Time: wheel up zooms in, and the middle of the view stays put.
  const t0 = await snap(page);
  await wheel(page, timeHalf(page), -100);
  await expect.poll(async () => (await snap(page)).zoom).toBeGreaterThan(t0.zoom * 1.05);
  s = await snap(page);
  expect(timeCentre(s)).toBeCloseTo(timeCentre(t0), 2);
  await wheel(page, timeHalf(page), 100);
  await expect.poll(async () => (await snap(page)).zoom).toBeLessThan(s.zoom);

  // kHz drag: up zooms in, down zooms out. No popup opens after a drag.
  const f0 = await snap(page);
  await drag(page, khzHalf(page), 0, -60);
  const f1 = await snap(page);
  expect(span(f1)).toBeLessThan(span(f0) * 0.75);
  expect(freqCentre(f1)).toBeCloseTo(freqCentre(f0), 0);
  await drag(page, khzHalf(page), 0, 30);
  expect(span(await snap(page))).toBeGreaterThan(span(f1));
  await expect(popup(page)).toHaveCount(0);

  // Time drag: right zooms in around the middle.
  const z0 = await snap(page);
  await drag(page, timeHalf(page), 60, 0);
  const z1 = await snap(page);
  expect(z1.zoom).toBeGreaterThan(z0.zoom * 1.3);
  expect(timeCentre(z1)).toBeCloseTo(timeCentre(z0), 2);
  await drag(page, timeHalf(page), -30, 0);
  expect((await snap(page)).zoom).toBeLessThan(z1.zoom);
  await expect(popup(page)).toHaveCount(0);

  expect(errors).toEqual([]);
});

test("a click on a corner half opens its slider", async ({ page }) => {
  const errors = await open(page);

  // kHz slider: opens focused; the arrow keys zoom; Escape closes it.
  await khzHalf(page).click();
  await expect(popup(page)).toBeVisible();
  const slider = popup(page).locator('input[type="range"]');
  await expect(slider).toBeFocused();
  const before = await snap(page);
  for (let i = 0; i < 10; i++) await page.keyboard.press("ArrowUp");
  await expect.poll(async () => span(await snap(page))).toBeLessThan(span(before) * 0.9);
  await page.keyboard.press("Escape");
  await expect(popup(page)).toHaveCount(0);

  // The Full range button in it shows the whole range.
  await khzHalf(page).click();
  await expect(popup(page)).toBeVisible();
  await popup(page).getByRole("button", { name: "Full range" }).click();
  await expect.poll(async () => (await snap(page)).maxFreq).toBeNull();
  expect((await snap(page)).minFreq).toBeNull();

  // A second click on the same half closes it; opening the other half's
  // slider closes the first.
  await khzHalf(page).click();
  await expect(popup(page)).toHaveCount(0);
  await khzHalf(page).click();
  await expect(popup(page)).toHaveCount(1);
  await timeHalf(page).click();
  await expect(popup(page)).toHaveCount(1);
  await expect(popup(page)).toContainText("Zoom time");

  // Time slider: the arrow keys zoom in; the slider follows the wheel.
  const t0 = await snap(page);
  for (let i = 0; i < 10; i++) await page.keyboard.press("ArrowRight");
  await expect.poll(async () => (await snap(page)).zoom).toBeGreaterThan(t0.zoom * 1.2);
  const value = Number(await popup(page).locator('input[type="range"]').inputValue());
  await wheel(page, timeHalf(page), 100);
  await expect
    .poll(async () => Number(await popup(page).locator('input[type="range"]').inputValue()))
    .toBeLessThan(value);

  // Whole recording fits the 20 s file in the view.
  await popup(page).getByRole("button", { name: "Whole recording" }).click();
  await expect.poll(async () => (await snap(page)).visibleTime).toBeCloseTo(20, 0);
  expect((await snap(page)).scrollOffset).toBeCloseTo(0, 1);

  // A click outside closes it.
  const box = (await main(page).boundingBox())!;
  await page.mouse.click(box.x + box.width * 0.5, box.y + box.height * 0.5);
  await expect(popup(page)).toHaveCount(0);

  expect(errors).toEqual([]);
});

test("Full range shows over the spectrogram while the kHz scale is zoomed in", async ({ page }) => {
  const errors = await open(page);
  const button = page.locator(".main-view .full-range-btn");
  await expect(button).toHaveCount(0);
  await wheel(page, khzHalf(page), -100);
  await expect(button).toBeVisible();
  await expect(button).toHaveText("Full range");
  await expect(button).toHaveAttribute("title", "Show 0 to 48 kHz");
  await button.click();
  await expect(button).toHaveCount(0);
  const s = await snap(page);
  expect(s.minFreq).toBeNull();
  expect(s.maxFreq).toBeNull();
  expect(errors).toEqual([]);
});

test("Zoom beside a selection fits the view to it", async ({ page }) => {
  const errors = await open(page);
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  const box = (await main(page).boundingBox())!;
  await page.mouse.move(box.x + box.width * 0.3, box.y + box.height * 0.3);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.5, box.y + box.height * 0.6, { steps: 5 });
  await page.mouse.up();
  const sel = (await snap(page)).selection!;
  expect(sel.freqLow).not.toBeNull();

  const zoom = page.locator(".main-view .canvas-item-zoom");
  await expect(zoom).toHaveAttribute("title", "Zoom to the selection");
  await zoom.click();
  const s = await snap(page);
  const selSpan = sel.timeEnd - sel.timeStart;
  expect(s.visibleTime).toBeCloseTo(selSpan * 1.1, 2);
  expect(timeCentre(s)).toBeCloseTo((sel.timeStart + sel.timeEnd) / 2, 2);
  const band = sel.freqHigh! - sel.freqLow!;
  expect(span(s)).toBeCloseTo(band * 1.1, -1);
  expect(freqCentre(s)).toBeCloseTo((sel.freqLow! + sel.freqHigh!) / 2, -1);
  expect(errors).toEqual([]);
});

test("Ctrl+wheel zooms time around the pointer", async ({ page }) => {
  const errors = await open(page);
  // Zoom in first, so the view can move either way.
  for (let i = 0; i < 12; i++) await wheel(page, timeHalf(page), -100);
  const before = await snap(page);
  expect(before.visibleTime).toBeLessThan(before.duration / 2);

  const box = (await main(page).boundingBox())!;
  const frac = 0.25;
  const timeAtPointer = (s: Snap) => s.scrollOffset + frac * s.visibleTime;
  const ctrlWheel = (dy: number) =>
    main(page).evaluate(
      (el, { x, y, dy }) => {
        el.dispatchEvent(
          new WheelEvent("wheel", { deltaY: dy, ctrlKey: true, clientX: x, clientY: y, bubbles: true, cancelable: true }),
        );
      },
      { x: box.x + box.width * frac, y: box.y + box.height / 2, dy },
    );

  for (let i = 0; i < 5; i++) await ctrlWheel(-100);
  await expect.poll(async () => (await snap(page)).zoom).toBeGreaterThan(before.zoom * 1.5);
  const zoomedIn = await snap(page);
  expect(timeAtPointer(zoomedIn)).toBeCloseTo(timeAtPointer(before), 2);

  for (let i = 0; i < 3; i++) await ctrlWheel(100);
  await expect.poll(async () => (await snap(page)).zoom).toBeLessThan(zoomedIn.zoom);
  expect(timeAtPointer(await snap(page))).toBeCloseTo(timeAtPointer(before), 2);
  expect(errors).toEqual([]);
});
