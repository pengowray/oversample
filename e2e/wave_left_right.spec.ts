import { expect, test, type Page } from "@playwright/test";

/**
 * "Overlay left and right channels" in the Wave view. Many 2-channel files
 * have the same sound in both channels. They were drawn in blue with an orange
 * outline, as if left and right were two sounds. With two sounds, the outline
 * hid the left channel at most zooms.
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
    const n = { blue: 0, orange: 0, green: 0, grey: 0 };
    for (let i = 0; i < data.length; i += 4) {
      const [r, g, b] = [data[i], data[i + 1], data[i + 2]];
      if (b > r + 50 && b > g + 30) n.blue++;
      if (r > b + 80 && r > g + 40) n.orange++;
      if (g > r + 30 && g > b + 30) n.green++;
      if (Math.min(r, g, b) > 100 && Math.max(r, g, b) - Math.min(r, g, b) < 20) n.grey++;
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
  await openFile(page, name, buffer);
  await waveSimple(page);
  await waveMenu(page);
  await page.getByLabel("Overlay left and right channels").check();
  await page.keyboard.press("Escape");
}

async function openFile(page: Page, name: string, buffer: Buffer) {
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer });
  await expect(page.locator(".file-item", { hasText: name })).toBeVisible({ timeout: 30_000 });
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
  await expect(waveCanvas(page)).toHaveAttribute("data-left-right", "Left, Right, Both", { timeout: 30_000 });
  // Also once the whole file has been read.
  await page.waitForTimeout(2000);
  await expect(waveCanvas(page)).toHaveAttribute("data-left-right", "Left, Right, Both");
  const n = await colours(page);
  // Right is quieter at the end, so nothing is orange.
  expect(n.blue).toBeGreaterThan(200);
  expect(n.orange).toBe(0);
  expect(n.grey).toBeGreaterThan(1000);
});

test("left and right overlay: neither channel hides the other at any zoom", async ({ page }) => {
  // The same loudness, a quarter of a wave apart.
  const right = (_: number, i: number) => {
    const swell = 0.2 + 0.6 * Math.abs(Math.sin((2 * Math.PI * i) / 48_000));
    return Math.round(0.6 * 32767 * swell * Math.cos((2 * Math.PI * 3000 * i) / 48_000));
  };
  await openOverlay(page, "apart.wav", wav(right));
  await expect(waveCanvas(page)).toHaveAttribute("data-left-right", "Left, Right, Both", { timeout: 30_000 });
  const box = (await waveCanvas(page).boundingBox())!;
  // Near the left edge: the file ends before the middle of the view.
  await page.mouse.move(box.x + 150, box.y + box.height / 2);
  await page.keyboard.down("Control");
  let lines = 0;
  for (let i = 0; i < 36; i++) await page.mouse.wheel(0, -100);
  for (let step = 0; step < 14; step++) {
    await page.waitForTimeout(400);
    const n = await colours(page);
    // Zoomed out, both reach the same level and all is grey.
    if (n.blue + n.orange > 1500) {
      lines++;
      expect(n.blue / n.orange, `blue ${n.blue}, orange ${n.orange} after ${step} steps`).toBeGreaterThan(0.6);
      expect(n.blue / n.orange, `blue ${n.blue}, orange ${n.orange} after ${step} steps`).toBeLessThan(1.7);
    }
    for (let i = 0; i < 4; i++) await page.mouse.wheel(0, -100);
  }
  await page.keyboard.up("Control");
  expect(lines, "zooms with separate lines").toBeGreaterThan(4);
});

test("Info and Data analysis say that the channels are identical", async ({ page }) => {
  await page.goto("/");
  await openFile(page, "same.wav", wav((left) => left));
  await page.locator('button[title="Show info panel"]').first().click();
  const tab = async (name: RegExp) => {
    await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
    await page.locator(".sidebar-tab-option", { hasText: name }).click();
  };
  await tab(/^Info$/);
  const row = page.locator(".right-sidebar .metadata-row", { hasText: /^Channels/ });
  await expect(row.locator(".metadata-value")).toHaveText("2 (identical)", { timeout: 30_000 });
  await tab(/^Data analysis$/);
  await expect(page.locator(".right-sidebar .analysis-stats")).toContainText("2 (identical)");
  // A file with two sounds, opened after it.
  await openFile(page, "stereo.wav", wav((left) => Math.round(left / 2)));
  await expect(page.locator(".right-sidebar .analysis-stats")).toContainText("Stereo");
});
