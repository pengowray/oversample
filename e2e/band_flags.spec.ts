import { test, expect, type Page } from "@playwright/test";

/**
 * The colours of the HFR band on the frequency strip
 * (src/canvas/gutter_renderer.rs), when the view is moved so that the band's
 * lower edge is below it.
 */

type Snap = { displayFreqLo: number; displayFreqHi: number; hfrBandLo: number; hfrBandHi: number };
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

/** Mono 16-bit 48 kHz WAV of a quiet 1 kHz tone. */
function toneWav(): Buffer {
  const rate = 48_000;
  const n = rate * 3;
  const wav = Buffer.alloc(44 + n * 2);
  wav.write("RIFF", 0);
  wav.writeUInt32LE(36 + n * 2, 4);
  wav.write("WAVEfmt ", 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(1, 20);
  wav.writeUInt16LE(1, 22);
  wav.writeUInt32LE(rate, 24);
  wav.writeUInt32LE(rate * 2, 28);
  wav.writeUInt16LE(2, 32);
  wav.writeUInt16LE(16, 34);
  wav.write("data", 36);
  wav.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) {
    wav.writeInt16LE(Math.round(6000 * Math.sin((2 * Math.PI * 1000 * i) / rate)), 44 + i * 2);
  }
  return wav;
}

const strip = (page: Page) => page.locator(".band-gutter canvas").first();

/** Page position of a frequency on the strip's coloured flags. */
async function onStrip(page: Page, hz: number): Promise<[number, number]> {
  const box = (await strip(page).boundingBox())!;
  const { displayFreqLo: lo, displayFreqHi: hi } = await snap(page);
  return [box.x + box.width - 7, box.y + box.height * (1 - (hz - lo) / (hi - lo))];
}

/**
 * The strip's colour at a frequency, `fromRight` px from its right edge: in
 * the middle of the flags, or with 12 on their left edge.
 */
async function flagColour(page: Page, hz: number, fromRight = 7): Promise<number[]> {
  const { displayFreqLo: lo, displayFreqHi: hi } = await snap(page);
  return strip(page).evaluate((el, [frac, fromRight]) => {
    const c = el as HTMLCanvasElement;
    const d = c.getContext("2d")!.getImageData(c.width - fromRight, Math.round(c.height * (1 - frac)), 1, 1).data;
    return [d[0], d[1], d[2]];
  }, [(hz - lo) / (hi - lo), fromRight]);
}

/** Opens the recording and zooms in to about 0 to 5 kHz. */
async function openZoomed(page: Page) {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "tone.wav", mimeType: "audio/wav", buffer: toneWav() });
  await expect(strip(page)).toBeVisible({ timeout: 30_000 });
  await expect.poll(async () => (await snap(page)).displayFreqHi).toBeGreaterThan(20_000);

  const box = (await strip(page).boundingBox())!;
  await page.mouse.move(box.x + box.width - 6, box.y + box.height - 1);
  await page.keyboard.down("Shift");
  for (let i = 0; i < 11; i++) {
    await page.mouse.wheel(0, -100);
    await page.waitForTimeout(30);
  }
  await page.keyboard.up("Shift");
  await expect.poll(async () => (await snap(page)).displayFreqHi).toBeLessThan(6_000);
}

/** Drags a band on the strip, from one frequency to another. */
async function dragBand(page: Page, from: number, to: number) {
  await page.mouse.move(...(await onStrip(page, from)));
  await page.mouse.down();
  await page.mouse.move(...(await onStrip(page, to)), { steps: 8 });
  await page.mouse.up();
  await page.mouse.move(700, 20);
}

test("the band keeps its colours when its lower edge is below the view", async ({ page }) => {
  await openZoomed(page);
  await dragBand(page, 2_000, 4_000);
  const { hfrBandLo, hfrBandHi } = await snap(page);
  expect(hfrBandLo).toBeLessThan(2_200);
  expect(hfrBandHi).toBeGreaterThan(3_800);

  // Red from 2 to 3 kHz, orange from 3 to 4 kHz.
  const red = await flagColour(page, 2_800);
  const orange = await flagColour(page, 3_500);
  expect(red[0]).toBeGreaterThan(120);
  expect(red[1]).toBeLessThan(60);
  expect(orange[1]).toBeGreaterThan(90);

  // Move the view up, so that it starts between 2 and 3 kHz.
  const bar = (await page.locator(".band-gutter-bar").first().boundingBox())!;
  const before = await snap(page);
  const pxPerHz = bar.height / 24_000;
  const middle = (before.displayFreqLo + before.displayFreqHi) / 2;
  const y = bar.y + bar.height - middle * pxPerHz;
  await page.mouse.move(bar.x + bar.width / 2, y);
  await page.mouse.down();
  await page.mouse.move(bar.x + bar.width / 2, y - (2_400 - before.displayFreqLo) * pxPerHz, { steps: 6 });
  await page.mouse.up();
  await page.mouse.move(700, 20);
  const after = await snap(page);
  expect(after.displayFreqLo).toBeGreaterThan(hfrBandLo + 50);
  expect(after.displayFreqLo).toBeLessThan(2_700);
  expect([after.hfrBandLo, after.hfrBandHi]).toEqual([hfrBandLo, hfrBandHi]);

  expect(await flagColour(page, 2_800)).toEqual(red);
  expect(await flagColour(page, 3_500)).toEqual(orange);
});

test("the part of the band below 1 kHz has a black block with a light outline", async ({ page }) => {
  await openZoomed(page);
  await dragBand(page, 100, 2_900);
  expect((await snap(page)).hfrBandLo).toBeLessThan(200);

  // One dark colour, without the checks of the part outside the band.
  const black = await flagColour(page, 300);
  expect(Math.max(...black)).toBeLessThan(60);
  for (const hz of [450, 600, 750, 900]) expect(await flagColour(page, hz)).toEqual(black);
  // The outline is at the block's edge, and there is none outside the band.
  expect(Math.min(...(await flagColour(page, 600, 12)))).toBeGreaterThan(100);
  expect(Math.max(...(await flagColour(page, 3_600, 12)))).toBeLessThan(70);
});
