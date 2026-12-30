import { test, expect, type Page } from "@playwright/test";

/**
 * The zoom corner under the kHz strip (src/components/zoom_corner.rs): wheel,
 * drag and a slider on each half; the "Full range" button over the
 * spectrogram; the Zoom button beside a selection's play button; and what zooming
 * does to the playhead while a recording plays (view_zoom.rs, playhead.rs).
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
const markTime = (s: Snap) => s.scrollOffset + s.visibleTime * 0.1;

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

test("wheel and drag on the corner halves zoom; the lowest frequency and the play mark stay", async ({ page }) => {
  const errors = await open(page);
  const start = await snap(page);
  expect(start.minFreq).toBeNull();
  await expect(khzHalf(page)).toHaveAttribute("aria-label", "Zoom kHz");
  await expect(timeHalf(page)).toHaveAttribute("aria-label", "Zoom time");

  // kHz: wheel up zooms in, and the lowest frequency shown stays.
  await wheel(page, khzHalf(page), -100);
  await expect.poll(async () => span(await snap(page))).toBeLessThan(span(start) * 0.95);
  let s = await snap(page);
  expect(s.displayFreqLo).toBeCloseTo(start.displayFreqLo, 0);
  // Wheel down zooms back out.
  await wheel(page, khzHalf(page), 100);
  await expect.poll(async () => span(await snap(page))).toBeGreaterThan(span(s));

  // Time: wheel up zooms in, and the "play here" mark stays put. The mark
  // is 10% of the way across the view.
  const t0 = await snap(page);
  await wheel(page, timeHalf(page), -100);
  await expect.poll(async () => (await snap(page)).zoom).toBeGreaterThan(t0.zoom * 1.05);
  s = await snap(page);
  expect(markTime(s)).toBeCloseTo(markTime(t0), 2);
  await wheel(page, timeHalf(page), 100);
  await expect.poll(async () => (await snap(page)).zoom).toBeLessThan(s.zoom);

  // kHz drag: up zooms in, down zooms out. No popup opens after a drag.
  const f0 = await snap(page);
  await drag(page, khzHalf(page), 0, -60);
  const f1 = await snap(page);
  expect(span(f1)).toBeLessThan(span(f0) * 0.75);
  expect(f1.displayFreqLo).toBeCloseTo(f0.displayFreqLo, 0);
  await drag(page, khzHalf(page), 0, 30);
  expect(span(await snap(page))).toBeGreaterThan(span(f1));
  await expect(popup(page)).toHaveCount(0);

  // Time drag: right zooms in, and the "play here" mark stays put.
  const z0 = await snap(page);
  await drag(page, timeHalf(page), 60, 0);
  const z1 = await snap(page);
  expect(z1.zoom).toBeGreaterThan(z0.zoom * 1.3);
  expect(markTime(z1)).toBeCloseTo(markTime(z0), 2);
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

test("with a selection, the corner zooms to it; a double-click shows everything again", async ({ page }) => {
  const errors = await open(page);
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  const box = (await main(page).boundingBox())!;
  await page.mouse.move(box.x + box.width * 0.3, box.y + box.height * 0.3);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.5, box.y + box.height * 0.6, { steps: 5 });
  await page.mouse.up();
  const start = await snap(page);
  const sel = start.selection!;
  const selSpan = sel.timeEnd - sel.timeStart;
  const band = sel.freqHigh! - sel.freqLow!;

  // Time: while the view is wider than the selection, the selection stays inside it.
  for (let i = 0; i < 60; i++) {
    const s = await snap(page);
    if (s.visibleTime < selSpan * 1.15) break;
    await wheel(page, timeHalf(page), -100);
    await expect.poll(async () => (await snap(page)).zoom).toBeGreaterThan(s.zoom);
  }
  let s = await snap(page);
  expect(s.visibleTime).toBeLessThan(selSpan * 1.15);
  expect(s.visibleTime).toBeGreaterThanOrEqual(selSpan);
  expect(s.scrollOffset).toBeLessThanOrEqual(sel.timeStart + 1e-6);
  expect(s.scrollOffset + s.visibleTime).toBeGreaterThanOrEqual(sel.timeEnd - 1e-6);

  // kHz: the view closes in on the selection's band, then shows the band's low end.
  for (let i = 0; i < 60; i++) {
    const f = await snap(page);
    if (span(f) < band * 1.2) break;
    await wheel(page, khzHalf(page), -100);
    await expect.poll(async () => span(await snap(page))).toBeLessThan(span(f));
  }
  s = await snap(page);
  expect(span(s)).toBeGreaterThanOrEqual(band - 1);
  expect(s.displayFreqLo).toBeLessThanOrEqual(sel.freqLow! + 1);
  expect(s.displayFreqHi).toBeGreaterThanOrEqual(sel.freqHigh! - 1);
  for (let i = 0; i < 4; i++) await wheel(page, khzHalf(page), -100);
  await expect.poll(async () => span(await snap(page))).toBeLessThan(band * 0.8);
  expect((await snap(page)).displayFreqLo).toBeCloseTo(sel.freqLow!, 0);

  // A double-click on each half shows the whole range and the whole recording.
  await khzHalf(page).dblclick();
  await expect.poll(async () => (await snap(page)).minFreq).toBeNull();
  await timeHalf(page).dblclick();
  await expect.poll(async () => (await snap(page)).visibleTime).toBeCloseTo(start.duration, 1);
  await expect(popup(page)).toHaveCount(0);
  expect(errors).toEqual([]);
});

type Playing = { playheadTime: number; isPlaying: boolean };
const playhead = (page: Page) =>
  page.evaluate(() => {
    const s = (window as unknown as { __oversample_test: () => Snap & Playing }).__oversample_test();
    return { ...s, share: (s.playheadTime - s.scrollOffset) / s.visibleTime };
  });
const away = (page: Page) => page.locator(".main-view .playhead-away");

test("while a recording plays, zooming time never loses the playhead", async ({ page }) => {
  const errors = await open(page);
  await page.getByRole("button", { name: "Play", exact: true }).first().click();
  await expect.poll(async () => (await playhead(page)).playheadTime).toBeGreaterThan(0.5);
  const inView = async (name: string) => {
    const p = await playhead(page);
    expect(p.isPlaying, name).toBe(true);
    // A frame's step is a large part of a view of some milliseconds.
    expect(p.share, name).toBeGreaterThanOrEqual(-0.5);
    expect(p.share, name).toBeLessThanOrEqual(1.5);
  };

  // A slow drag on the corner, in and out: longer than the view it began in.
  const [x, y] = await centreOf(page, timeHalf(page));
  const before = await playhead(page);
  await page.mouse.move(x, y);
  await page.mouse.down();
  for (const dx of [40, 120, 200, 300, 400, 300, 150, 60]) {
    await page.mouse.move(x + dx, y, { steps: 3 });
    await page.waitForTimeout(250);
    await inView(`drag ${dx}`);
  }
  await page.mouse.up();
  expect((await playhead(page)).playheadTime - before.playheadTime).toBeGreaterThan(1);

  // The slider, to its closest zoom at once and back.
  await timeHalf(page).click();
  const slider = popup(page).getByRole("slider");
  for (const value of ["190", "150", "199", "90"]) {
    await slider.fill(value);
    await page.waitForTimeout(400);
    await inView(`slider ${value}`);
    await expect(away(page)).toHaveCount(0);
  }
  await page.keyboard.press("Escape");

  // The wheel on the corner, and Ctrl+wheel far from the playhead.
  for (let i = 0; i < 30; i++) await wheel(page, timeHalf(page), -100);
  await page.waitForTimeout(300);
  await inView("wheel");
  const box = (await main(page).boundingBox())!;
  await page.mouse.move(box.x + box.width * 0.9, box.y + box.height / 2);
  await page.keyboard.down("Control");
  for (let i = 0; i < 12; i++) await page.mouse.wheel(0, -100);
  await page.keyboard.up("Control");
  await page.waitForTimeout(300);
  await inView("Ctrl+wheel");
  expect(errors).toEqual([]);
});

test("a button shows the playhead again after the view was scrolled away from it", async ({ page }) => {
  const errors = await open(page);
  const time = (await playhead(page)).visibleTime;
  // A view of 2 s, so that the recording is much longer.
  await drag(page, timeHalf(page), 100 * Math.log2(Math.max(1, time / 2)), 0);
  await page.getByRole("button", { name: "Play", exact: true }).first().click();
  await expect.poll(async () => (await playhead(page)).playheadTime).toBeGreaterThan(1);
  await expect(away(page)).toHaveCount(0);

  // Playing: scrolled ahead, so the playhead is to the left.
  const overview = (await page.locator(".overview-strip canvas").last().boundingBox())!;
  const box = (await main(page).boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  for (let i = 0; i < 6; i++) await page.mouse.wheel(300, 0);
  await expect(away(page)).toHaveClass(/left/);
  await expect(away(page)).toHaveText("Playhead");
  await away(page).click();
  await expect(away(page)).toHaveCount(0);
  await expect.poll(async () => (await playhead(page)).share).toBeLessThan(1);
  // And the view follows it again.
  const scroll = (await playhead(page)).scrollOffset;
  await expect.poll(async () => (await playhead(page)).scrollOffset).toBeGreaterThan(scroll + 0.5);

  // Paused, and scrolled back: it is to the right.
  await page.getByRole("button", { name: "Pause", exact: true }).first().click();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  for (let i = 0; i < 12; i++) await page.mouse.wheel(-300, 0);
  await expect(away(page)).toHaveClass(/right/);
  const at = (await playhead(page)).playheadTime;
  await away(page).click();
  await expect(away(page)).toHaveCount(0);
  const shown = await playhead(page);
  expect(shown.playheadTime).toBe(at);
  expect(shown.share).toBeGreaterThanOrEqual(0);
  expect(shown.share).toBeLessThanOrEqual(1);

  // The overview has it at its time.
  const mark = (await page.locator(".overview-playhead").boundingBox())!;
  const share = (mark.x + mark.width / 2 - overview.x) / overview.width;
  expect(share).toBeCloseTo(at / shown.duration, 2);
  expect(errors).toEqual([]);
});
