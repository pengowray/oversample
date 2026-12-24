import { expect, test, type Page } from "@playwright/test";

/**
 * The plain waveform (Simple, Band wave, Triple). A steep wave was drawn as
 * separate dashes at about 2 to 12 samples per pixel, and as steps when a
 * sample was wider than a pixel.
 */

const RATE = 48_000;

/** 3 s of a 3 kHz tone at 48 kHz, 16-bit mono: 16 samples to a wave. */
function tone(): Buffer {
  const frames = RATE * 3;
  const b = Buffer.alloc(44 + frames * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + frames * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(frames * 2, 40);
  for (let i = 0; i < frames; i++) {
    b.writeInt16LE(Math.round(20_000 * Math.sin((2 * Math.PI * 3000 * i) / RATE)), 44 + i * 2);
  }
  return b;
}

const waveCanvas = (page: Page) => page.locator(".waveform-container .chart-stage > canvas").first();

/**
 * Of the wave between x = 300 and 700: how many separate pieces it is in, and
 * the largest step of its middle from one column to the next, as a part of
 * its height.
 */
const shape = (page: Page) =>
  waveCanvas(page).evaluate((c: HTMLCanvasElement) => {
    const [x0, w, h] = [300, 400, c.height];
    const { data } = c.getContext("2d")!.getImageData(x0, 0, w, h);
    const lit = new Uint8Array(w * h);
    for (let i = 0; i < lit.length; i++) {
      const [r, g, b] = [data[i * 4], data[i * 4 + 1], data[i * 4 + 2]];
      if (g > r + 14 && g > b + 14) lit[i] = 1;
    }
    const mids: (number | null)[] = [];
    let [top, bottom] = [h, 0];
    for (let x = 0; x < w; x++) {
      let [sum, n] = [0, 0];
      for (let y = 0; y < h; y++) {
        if (!lit[y * w + x]) continue;
        sum += y;
        n++;
        top = Math.min(top, y);
        bottom = Math.max(bottom, y);
      }
      mids.push(n ? sum / n : null);
    }
    let step = 0;
    for (let x = 1; x < w; x++) {
      const [a, b] = [mids[x - 1], mids[x]];
      if (a !== null && b !== null) step = Math.max(step, Math.abs(a - b));
    }
    let pieces = 0;
    for (let i = 0; i < lit.length; i++) {
      if (lit[i] !== 1) continue;
      pieces++;
      const todo = [i];
      lit[i] = 2;
      while (todo.length) {
        const at = todo.pop()!;
        const [ax, ay] = [at % w, Math.floor(at / w)];
        for (let y = Math.max(ay - 1, 0); y <= Math.min(ay + 1, h - 1); y++) {
          for (let x = Math.max(ax - 1, 0); x <= Math.min(ax + 1, w - 1); x++) {
            if (lit[y * w + x] !== 1) continue;
            lit[y * w + x] = 2;
            todo.push(y * w + x);
          }
        }
      }
    }
    return { pieces, height: Math.max(bottom - top, 0), step: step / Math.max(bottom - top, 1) };
  });

const simple = (page: Page) => page.getByRole("button", { name: "Simple", exact: true });

async function openWave(page: Page, name: string, buffer: Buffer) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer });
  await expect(page.locator(".file-item", { hasText: name })).toBeVisible({ timeout: 30_000 });
  const wave = page.locator(".view-radio-group button", { hasText: /^Wave/ });
  await expect(wave).toBeVisible({ timeout: 30_000 });
  // A second click on the selected view opens its menu.
  for (let i = 0; i < 3 && !(await simple(page).isVisible()); i++) {
    await wave.click();
    await page.waitForTimeout(300);
  }
  await simple(page).click();
  await page.keyboard.press("Escape");
}

test("the plain waveform is one line at every zoom", async ({ page }) => {
  await openWave(page, "tone.wav", tone());
  const box = (await waveCanvas(page).boundingBox())!;
  await page.mouse.move(box.x + 150, box.y + box.height / 2);
  await page.keyboard.down("Control");
  for (let i = 0; i < 40; i++) await page.mouse.wheel(0, -100);
  const broken: string[] = [];
  let step = 1;
  for (let i = 41; i <= 80; i++) {
    await page.mouse.wheel(0, -100);
    await page.waitForTimeout(150);
    const s = await shape(page);
    // The dashed line of the play position can cut the wave in two.
    if (s.pieces < 1 || s.pieces > 2) broken.push(`${s.pieces} pieces after ${i} steps`);
    step = s.step;
  }
  await page.keyboard.up("Control");
  expect(broken).toEqual([]);
  // Zoomed in the most, a sample is several pixels wide.
  expect(step, "largest jump, as a part of the wave's height").toBeLessThan(0.1);
});
