import { test, expect, type Page } from "@playwright/test";

/**
 * Wave view, Triple mode, with HFR off: the wave is split at the band the
 * HFR control shows (dimmed) and would play once on, so every lane has a
 * band with something in it. Before 0.5.473 Triple used no band while HFR
 * had none, and drew "0–96 kHz", "0–0 kHz" and "0–0 kHz" lanes, two of them
 * empty. A lane that would be empty (below a band starting at 0 Hz, above a
 * band reaching the top of the file) is left out.
 *
 * The lanes are drawn on a canvas, so the test reads their labels from the
 * canvas's `data-triple-lanes` attribute (top lane first, separated by "|")
 * and looks for trace colours in each lane's rows.
 */

const NBSP = " ";
const label = (lo: string, hi: string) => `${lo}–${hi}${NBSP}kHz`;

/** Mono 16-bit WAV at `rate` holding a tone at each of `tones` Hz. */
function tonesWav(rate: number, tones: number[], seconds = 1): Buffer {
  const n = Math.round(rate * seconds);
  const data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) {
    const t = i / rate;
    const v = tones.reduce((a, hz) => a + (0.4 / tones.length) * Math.sin(2 * Math.PI * hz * t), 0);
    data.writeInt16LE(Math.round(v * 32767), i * 2);
  }
  const h = Buffer.alloc(44);
  h.write("RIFF", 0);
  h.writeUInt32LE(36 + data.length, 4);
  h.write("WAVE", 8);
  h.write("fmt ", 12);
  h.writeUInt32LE(16, 16);
  h.writeUInt16LE(1, 20);
  h.writeUInt16LE(1, 22);
  h.writeUInt32LE(rate, 24);
  h.writeUInt32LE(rate * 2, 28);
  h.writeUInt16LE(2, 32);
  h.writeUInt16LE(16, 34);
  h.write("data", 36);
  h.writeUInt32LE(data.length, 40);
  return Buffer.concat([h, data]);
}

async function openTriple(page: Page, rate: number, tones: number[]) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('input[type="file"]').first().setInputFiles({
    name: `tones-${rate}.wav`,
    mimeType: "audio/wav",
    buffer: tonesWav(rate, tones),
  });
  await expect(page.locator(".band-gutter").first()).toBeVisible({ timeout: 30_000 });
  // Wave view, then its menu (a second click on the selected view opens it).
  const wave = page.locator(".view-radio-group button", { hasText: /^Wave/ });
  const triple = page.getByRole("button", { name: "Triple", exact: true });
  for (let i = 0; i < 3 && !(await triple.isVisible()); i++) {
    await wave.click();
    await page.waitForTimeout(200);
  }
  await triple.click();
  await page.keyboard.press("Escape");
}

const canvas = (page: Page) => page.locator(".waveform-container canvas[data-triple-lanes]").first();

async function laneLabels(page: Page): Promise<string[]> {
  const text = await canvas(page).getAttribute("data-triple-lanes", { timeout: 30_000 });
  return (text ?? "").split("|");
}

/** The share of each lane's pixels drawn in a trace colour, top lane first. */
async function laneInk(page: Page, lanes: number): Promise<number[]> {
  return canvas(page).evaluate((c: HTMLCanvasElement, lanes: number) => {
    const ctx = c.getContext("2d")!;
    const out: number[] = [];
    for (let i = 0; i < lanes; i++) {
      const y0 = Math.ceil((i * c.height) / lanes) + 14;
      const y1 = Math.floor(((i + 1) * c.height) / lanes) - 1;
      const data = ctx.getImageData(0, y0, c.width, y1 - y0).data;
      let ink = 0;
      for (let p = 0; p < data.length; p += 4) {
        const [r, g, b] = [data[p], data[p + 1], data[p + 2]];
        if (Math.max(r, g, b) > 60 && Math.max(r, g, b) - Math.min(r, g, b) > 30) ink++;
      }
      out.push(ink / (data.length / 4));
    }
    return out;
  }, lanes);
}

const hfrSwitch = (page: Page) => page.locator(".hearing-bar .hfr-switch .switch-btn-top");
const hfrIsOn = (page: Page) => page.locator(".hearing-bar .hfr-switch.on");
/** The band the HFR control shows, as the lane labels write it. */
const hfrBand = (page: Page) =>
  page
    .locator(".hearing-bar .hfr-switch .switch-btn-value-text")
    .evaluate((e) => (e.textContent ?? "").replace(/\u2060/g, ""));

for (const { rate, tones, labels } of [
  // HFR's default band runs from the lowest bat frequency (16 kHz) to the
  // top of the file, so there is no lane above it.
  { rate: 96_000, tones: [8_000, 30_000], labels: [label("16", "48"), label("0", "16")] },
  { rate: 44_100, tones: [5_000, 19_000], labels: [label("16", "22.05"), label("0", "16")] },
  // At 22.05 kHz the whole file is under 16 kHz, so the band is all of it.
  { rate: 22_050, tones: [3_000], labels: [label("0", "11.025")] },
]) {
  test(`Triple with HFR off at ${rate / 1000} kHz: every lane has a band and a trace`, async ({ page }) => {
    await openTriple(page, rate, tones);
    await expect.poll(() => laneLabels(page), { timeout: 30_000 }).toEqual(labels);
    await expect(hfrIsOn(page)).toHaveCount(0);
    // The HFR control shows the band of the middle lane (the top one when
    // there is none above it), dimmed.
    expect(await hfrBand(page)).toBe(labels[0]);
    await expect
      .poll(async () => Math.min(...(await laneInk(page, labels.length))), { timeout: 30_000 })
      .toBeGreaterThan(0.01);

    // Turning HFR on plays that band, so the lanes stay as they are.
    await hfrSwitch(page).click();
    await expect(hfrIsOn(page)).toHaveCount(1);
    await page.waitForTimeout(500);
    expect(await laneLabels(page)).toEqual(labels);
    expect(await hfrBand(page)).toBe(labels[0]);
    await hfrSwitch(page).click();
    await expect(hfrIsOn(page)).toHaveCount(0);
    await page.waitForTimeout(500);
    expect(await laneLabels(page)).toEqual(labels);
  });
}

test("Triple keeps a band set with HFR on once HFR is turned off", async ({ page }) => {
  // Tones below, inside and above the band dragged below.
  await openTriple(page, 96_000, [8_000, 30_000, 47_000]);
  await hfrSwitch(page).click();
  await expect(hfrIsOn(page)).toHaveCount(1);
  // Drag on the frequency strip from 40 kHz down to 20 kHz (snapped to 5 kHz).
  const strip = (await page.locator(".band-gutter canvas").first().boundingBox())!;
  const view = await page.evaluate(() => {
    const s = (window as unknown as { __oversample_test: () => { displayFreqLo: number; displayFreqHi: number } })
      .__oversample_test();
    return [s.displayFreqLo, s.displayFreqHi];
  });
  const yOf = (hz: number) => strip.y + strip.height * (1 - (hz - view[0]) / (view[1] - view[0]));
  const x = strip.x + strip.width / 2;
  await page.mouse.move(x, yOf(40_000));
  await page.mouse.down();
  for (let k = 1; k <= 10; k++) await page.mouse.move(x, yOf(40_000 - 2_000 * k));
  await page.mouse.up();
  await page.mouse.move(5, 5);
  await expect.poll(async () => (await laneLabels(page)).length, { timeout: 10_000 }).toBe(3);
  const labels = await laneLabels(page);
  // The middle lane is the band, which the HFR control shows.
  expect(await hfrBand(page)).toBe(labels[1]);
  expect(labels[0]).toMatch(/–48 kHz$/);
  expect(labels[2]).toMatch(/^0–/);

  // HFR off: the same band, the same lanes, each with a trace.
  await hfrSwitch(page).click();
  await expect(hfrIsOn(page)).toHaveCount(0);
  await page.waitForTimeout(500);
  expect(await laneLabels(page)).toEqual(labels);
  expect(await hfrBand(page)).toBe(labels[1]);
  await expect
    .poll(async () => Math.min(...(await laneInk(page, 3))), { timeout: 30_000 })
    .toBeGreaterThan(0.01);
});
