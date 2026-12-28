import { test, expect, type Page } from "@playwright/test";

/**
 * Shift+click and Shift+drag move the nearest edge of the selection or of the
 * HFR band (src/components/shift_extend.rs), and the spectrogram's cells have
 * edges when they are drawn large (src/canvas/cell_edges.rs).
 */

type Range = { timeStart: number; timeEnd: number; freqLow: number | null; freqHigh: number | null };
type Snap = {
  currentFile: string | null;
  scrollOffset: number;
  zoom: number;
  hfrOn: boolean;
  hfrBandLo: number;
  hfrBandHi: number;
  regions: Range[];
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

const main = (page: Page) => page.locator(".main-view .chart-stage > canvas");
const timeStrip = (page: Page) => page.locator(".time-gutter canvas").first();
const bandStrip = (page: Page) => page.locator(".band-gutter canvas").first();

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
  return errors;
}

/** Page position of a fraction of a canvas's width and height. */
async function at(page: Page, canvas: ReturnType<typeof main>, fx: number, fy: number) {
  const box = (await canvas.boundingBox())!;
  return [box.x + box.width * fx, box.y + box.height * fy] as const;
}

async function drag(page: Page, canvas: ReturnType<typeof main>, from: [number, number], to: [number, number]) {
  await page.mouse.move(...(await at(page, canvas, ...from)));
  await page.mouse.down();
  await page.mouse.move(...(await at(page, canvas, ...to)), { steps: 5 });
  await page.mouse.up();
}

async function shiftClick(page: Page, canvas: ReturnType<typeof main>, fx: number, fy: number) {
  await page.keyboard.down("Shift");
  await page.mouse.click(...(await at(page, canvas, fx, fy)));
  await page.keyboard.up("Shift");
}

async function useSelectionTool(page: Page) {
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
}

/** Seconds and Hz at a fraction of the spectrogram. */
async function point(page: Page, fx: number, fy: number) {
  const box = (await main(page).boundingBox())!;
  const s = await snap(page);
  return {
    t: s.scrollOffset + fx * (box.width / s.zoom) * (512 / RATE),
    f: (RATE / 2) * (1 - fy),
  };
}

const sel = async (page: Page) => (await snap(page)).selection!;

test("Shift+click on the spectrogram moves the nearest edge, with both tools", async ({ page }) => {
  const errors = await open(page);
  await useSelectionTool(page);
  await drag(page, main(page), [0.3, 0.3], [0.5, 0.6]);
  const first = await sel(page);

  // Past the end: only the end moves.
  await shiftClick(page, main(page), 0.7, 0.45);
  const longer = await sel(page);
  expect(longer.timeEnd).toBeCloseTo((await point(page, 0.7, 0)).t, 1);
  expect(longer).toEqual({ ...first, timeEnd: longer.timeEnd });

  // Inside, near the start: the start moves in.
  await shiftClick(page, main(page), 0.32, 0.45);
  const shorter = await sel(page);
  expect(shorter.timeStart).toBeGreaterThan(first.timeStart);
  expect(shorter).toEqual({ ...longer, timeStart: shorter.timeStart });

  // Above, with the Hand tool: only the top moves, and the view stays.
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Hand" }).click();
  const scroll = (await snap(page)).scrollOffset;
  await shiftClick(page, main(page), 0.5, 0.15);
  const higher = await sel(page);
  expect(Math.abs(higher.freqHigh! - (await point(page, 0, 0.15)).f)).toBeLessThan(300);
  expect(higher).toEqual({ ...shorter, freqHigh: higher.freqHigh });

  // A Shift+drag takes the edge along.
  await page.keyboard.down("Shift");
  await drag(page, main(page), [0.75, 0.4], [0.6, 0.4]);
  await page.keyboard.up("Shift");
  const dragged = await sel(page);
  expect(dragged.timeEnd).toBeCloseTo((await point(page, 0.6, 0)).t, 1);
  expect(dragged).toEqual({ ...higher, timeEnd: dragged.timeEnd });

  // Two quick Shift+clicks neither annotate nor clear the selection.
  await shiftClick(page, main(page), 0.8, 0.4);
  await shiftClick(page, main(page), 0.8, 0.4);
  expect((await sel(page)).timeEnd).toBeCloseTo((await point(page, 0.8, 0)).t, 1);
  expect((await snap(page)).regions).toEqual([]);
  expect((await snap(page)).scrollOffset).toBe(scroll);
  expect(errors).toEqual([]);
});

test("Shift+click on the time strip moves an edge and keeps the frequencies", async ({ page }) => {
  const errors = await open(page);
  await useSelectionTool(page);
  await drag(page, main(page), [0.3, 0.3], [0.5, 0.6]);
  const first = await sel(page);
  await shiftClick(page, timeStrip(page), 0.2, 0.5);
  const longer = await sel(page);
  expect(longer.timeStart).toBeLessThan(first.timeStart);
  expect(longer).toEqual({ ...first, timeStart: longer.timeStart });
  await shiftClick(page, timeStrip(page), 0.45, 0.5);
  const shorter = await sel(page);
  expect(shorter.timeEnd).toBeLessThan(first.timeEnd);
  expect(shorter).toEqual({ ...longer, timeEnd: shorter.timeEnd });
  // A plain click still clears it.
  await page.mouse.click(...(await at(page, timeStrip(page), 0.9, 0.5)));
  expect((await snap(page)).selection).toBeNull();
  expect(errors).toEqual([]);
});

test("Shift+click on the frequency strip moves one edge of the band", async ({ page }) => {
  const errors = await open(page);
  await drag(page, bandStrip(page), [0.6, 0.7], [0.6, 0.45]);
  const first = await snap(page);
  expect(first.hfrOn).toBe(true);

  const click = async (freq: number, wobble: number) => {
    const [x, y] = await at(page, bandStrip(page), 0.6, 1 - freq / (RATE / 2));
    await page.keyboard.down("Shift");
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x, y + wobble);
    await page.mouse.up();
    await page.keyboard.up("Shift");
    return snap(page);
  };
  const higher = await click(40_100, 1);
  expect([higher.hfrBandLo, higher.hfrBandHi]).toEqual([first.hfrBandLo, 40_000]);
  const lower = await click(35_100, 1);
  expect([lower.hfrBandLo, lower.hfrBandHi]).toEqual([first.hfrBandLo, 35_000]);
  const wider = await click(5_000, 0);
  expect([wider.hfrBandLo, wider.hfrBandHi, wider.hfrOn]).toEqual([5_000, 35_000, true]);
  expect(errors).toEqual([]);
});

test("with nothing selected, Shift+click on the spectrogram moves an edge of the focused band", async ({ page }) => {
  const errors = await open(page);
  // Dragging on the strip sets the band and gives it the focus.
  await drag(page, bandStrip(page), [0.6, 0.7], [0.6, 0.45]);
  const first = await snap(page);
  await shiftClick(page, main(page), 0.5, 0.2);
  const higher = await snap(page);
  expect(higher.hfrBandLo).toBe(first.hfrBandLo);
  expect(Math.abs(higher.hfrBandHi - (await point(page, 0, 0.2)).f)).toBeLessThan(300);
  await shiftClick(page, main(page), 0.5, 0.6);
  const shrunk = await snap(page);
  expect(shrunk.hfrBandHi).toBe(higher.hfrBandHi);
  expect(Math.abs(shrunk.hfrBandLo - (await point(page, 0, 0.6)).f)).toBeLessThan(300);
  expect(shrunk.selection).toBeNull();
  expect(errors).toEqual([]);
});

test("Ctrl+drag on the frequency strip sets frequencies between its steps", async ({ page }) => {
  const errors = await open(page);
  const strip = async (from: number, to: number) => {
    const y = (hz: number) => 1 - hz / (RATE / 2);
    await drag(page, bandStrip(page), [0.6, y(from)], [0.6, y(to)]);
    return snap(page);
  };
  const box = (await bandStrip(page).boundingBox())!;
  const px = RATE / 2 / box.height;
  await page.keyboard.down("Control");
  const free = await strip(31_400, 36_700);
  expect(Math.abs(free.hfrBandLo - 31_400)).toBeLessThan(px);
  expect(Math.abs(free.hfrBandHi - 36_700)).toBeLessThan(px);
  expect(free.hfrOn).toBe(true);
  // With Shift too, the nearest edge moves as freely.
  await page.keyboard.down("Shift");
  await page.mouse.click(...(await at(page, bandStrip(page), 0.6, 1 - 38_600 / (RATE / 2))));
  await page.keyboard.up("Shift");
  const wider = await snap(page);
  expect(wider.hfrBandLo).toBe(free.hfrBandLo);
  expect(Math.abs(wider.hfrBandHi - 38_600)).toBeLessThan(px);
  await page.keyboard.up("Control");
  const steps = await strip(31_400, 36_700);
  expect([steps.hfrBandLo, steps.hfrBandHi]).toEqual([30_000, 40_000]);
  expect(errors).toEqual([]);
});

test("Shift+click on the waveform moves a time edge", async ({ page }, info) => {
  const errors = await open(page);
  await useSelectionTool(page);
  await drag(page, main(page), [0.3, 0.3], [0.5, 0.6]);
  const first = await sel(page);
  await page.locator(".view-radio-group button", { hasText: /^Wave/ }).click();
  const wave = page.locator(".waveform-container .chart-stage > canvas");
  await expect(wave).toBeVisible();
  await shiftClick(page, wave, 0.7, 0.5);
  const longer = await sel(page);
  expect(longer.timeEnd).toBeGreaterThan(first.timeEnd);
  expect(longer).toEqual({ ...first, timeEnd: longer.timeEnd });

  // The waveform at the largest zoom: 24 px for each sample.
  await page.mouse.move(...(await at(page, wave, 0.3, 0.5)));
  await page.keyboard.down("Control");
  for (let i = 0; i < 150; i++) await page.mouse.wheel(0, -100);
  await page.keyboard.up("Control");
  await expect.poll(async () => (await snap(page)).zoom).toBe(24 * 512);
  await page.waitForTimeout(500);
  await page.screenshot({ path: info.outputPath("wave.png") });
  expect(errors).toEqual([]);
});

test("a Shift+click in 3D moves an edge of the selection", async ({ page }) => {
  const errors = await open(page);
  await useSelectionTool(page);
  await drag(page, main(page), [0.3, 0.3], [0.5, 0.6]);
  const first = await sel(page);
  const flat = await at(page, main(page), 0.8, 0.6);
  await page.locator(".view-3d-switch .switch-btn-top").click();
  await expect(page.locator("canvas.view-3d-canvas")).toBeVisible();
  await page.keyboard.down("Shift");
  await page.mouse.click(...flat);
  await page.keyboard.up("Shift");
  await expect.poll(async () => (await sel(page))?.timeEnd).toBeGreaterThan(first.timeEnd);
  expect((await sel(page)).timeStart).toBe(first.timeStart);
  expect(errors).toEqual([]);
});

test("cells of the spectrogram have edges at the largest zoom", async ({ page }, info) => {
  const errors = await open(page);
  const [x, y] = await at(page, main(page), 0.3, 0.5);
  await page.mouse.move(x, y);
  await page.keyboard.down("Control");
  for (let i = 0; i < 150; i++) await page.mouse.wheel(0, -100);
  await page.keyboard.up("Control");
  // The rows of the default FFT size are under 1 px high until zoomed in.
  await page.keyboard.down("Shift");
  for (let i = 0; i < 25; i++) await page.mouse.wheel(0, -100);
  await page.keyboard.up("Shift");
  await expect.poll(async () => (await snap(page)).zoom).toBe(24 * 512);
  await page.waitForTimeout(1500);
  await page.mouse.move(x, 5);
  await page.screenshot({ path: info.outputPath("cells.png") });

  // Along the middle of a row, brightness steps at every cell's edge: 24 px apart.
  const steps = await page.evaluate(() => {
    const canvas = document.querySelector(".main-view .chart-stage > canvas") as HTMLCanvasElement;
    const d = canvas.getContext("2d")!.getImageData(200, Math.round(canvas.height * 0.15) + 9, 240, 1).data;
    const out: number[] = [];
    for (let i = 1; i < 239; i++) {
      const diff = (j: number) =>
        Math.abs(d[i * 4] - d[j * 4]) + Math.abs(d[i * 4 + 1] - d[j * 4 + 1]) + Math.abs(d[i * 4 + 2] - d[j * 4 + 2]);
      if (diff(i - 1) > 12 && diff(i + 1) > 12) out.push(i);
    }
    return out;
  });
  expect(steps.length).toBeGreaterThanOrEqual(9);
  for (let i = 1; i < steps.length; i++) expect(steps[i] - steps[i - 1]).toBe(24);
  expect(errors).toEqual([]);
});
