import { expect, test, type Page } from "@playwright/test";

/**
 * "Overlay left and right channels" in the Wave view. Many 2-channel files
 * have the same sound in both channels. They were drawn in blue with an orange
 * outline, as if left and right were two sounds.
 */

/** 3 s at 48 kHz, 16-bit, 2 channels. `right` gets the left sample. */
function wav(right: (left: number, frame: number) => number): Buffer {
  const sr = 48_000;
  const frames = sr * 3;
  const b = Buffer.alloc(44 + frames * 4);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + frames * 4, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(2, 22);
  b.writeUInt32LE(sr, 24);
  b.writeUInt32LE(sr * 4, 28);
  b.writeUInt16LE(4, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(frames * 4, 40);
  for (let i = 0; i < frames; i++) {
    const swell = 0.2 + 0.6 * Math.abs(Math.sin((2 * Math.PI * i) / sr));
    const left = Math.round(0.6 * 32767 * swell * Math.sin((2 * Math.PI * 3000 * i) / sr));
    b.writeInt16LE(left, 44 + i * 4);
    b.writeInt16LE(right(left, i), 46 + i * 4);
  }
  return b;
}

const waveCanvas = (page: Page) => page.locator(".waveform-container .chart-stage > canvas").first();

/** How many pixels of the wave (under the legend) are blue, orange and green. */
const colours = (page: Page) =>
  waveCanvas(page).evaluate((c: HTMLCanvasElement) => {
    const { data } = c.getContext("2d")!.getImageData(0, 40, c.width, c.height - 40);
    const n = { blue: 0, orange: 0, green: 0 };
    for (let i = 0; i < data.length; i += 4) {
      const [r, g, b] = [data[i], data[i + 1], data[i + 2]];
      if (b > r + 50 && b > g + 30) n.blue++;
      if (r > b + 80 && r > g + 40) n.orange++;
      if (g > r + 30 && g > b + 30) n.green++;
    }
    return n;
  });

const simple = (page: Page) => page.getByRole("button", { name: "Simple", exact: true });

/** Opens the Wave view's menu: a second click on the selected view opens it. */
async function waveMenu(page: Page) {
  const wave = page.locator(".view-radio-group button", { hasText: /^Wave/ });
  await expect(wave).toBeVisible({ timeout: 30_000 });
  for (let i = 0; i < 3 && !(await simple(page).isVisible()); i++) {
    await wave.click();
    await page.waitForTimeout(300);
  }
  await expect(simple(page)).toBeVisible();
}

async function waveSimple(page: Page) {
  await waveMenu(page);
  await simple(page).click();
  await page.keyboard.press("Escape");
}

async function openOverlay(page: Page, name: string, buffer: Buffer) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer });
  await expect(page.locator(".file-item", { hasText: name })).toBeVisible({ timeout: 30_000 });
  await waveSimple(page);
  await waveMenu(page);
  await page.getByLabel("Overlay left and right channels").check();
  await page.keyboard.press("Escape");
}

test("left and right overlay: identical channels are one wave", async ({ page }) => {
  await openOverlay(page, "same.wav", wav((left) => left));
  await expect(waveCanvas(page)).toHaveAttribute("data-left-right", "Left and right are identical", {
    timeout: 30_000,
  });
  const n = await colours(page);
  expect(n.green).toBeGreaterThan(1000);
  expect(n.orange).toBe(0);
  // The dashed line of the play position is blue.
  expect(n.blue).toBeLessThan(n.green / 20);
});

test("left and right overlay: a difference too small to see is one wave", async ({ page }) => {
  await openOverlay(page, "nearly.wav", wav((left, i) => left + (i % 7 === 0 ? 1 : 0)));
  await expect(waveCanvas(page)).toHaveAttribute("data-left-right", "Left and right are nearly identical", {
    timeout: 30_000,
  });
  expect((await colours(page)).orange).toBe(0);
});

test("left and right overlay: different channels are both drawn", async ({ page }) => {
  // The same until the last tenth of a second.
  await openOverlay(page, "end.wav", wav((left, i) => (i > 48_000 * 2.9 ? Math.round(left / 3) : left)));
  await expect(waveCanvas(page)).toHaveAttribute("data-left-right", "Left, Right", { timeout: 30_000 });
  // Also once the whole file has been read.
  await page.waitForTimeout(2000);
  await expect(waveCanvas(page)).toHaveAttribute("data-left-right", "Left, Right");
  const n = await colours(page);
  expect(n.blue).toBeGreaterThan(1000);
  expect(n.orange).toBeGreaterThan(100);
});
