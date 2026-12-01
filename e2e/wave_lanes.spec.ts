import { test, expect, type Page } from "@playwright/test";

/**
 * Wave view, Stacked bands mode: the "Same amplitude scale for all bands"
 * checkbox (src/components/view_button.rs) and the dB magnification drawn
 * beside each lane's range (src/canvas/wave_cells.rs). The lanes are drawn
 * on a canvas, so the test reads the dB texts from the canvas's
 * `data-lane-db` attribute, which lists them top lane first.
 */

/**
 * Mono 16-bit 96 kHz WAV: a loud 12.5 kHz tone plus a quiet 32.5 kHz tone,
 * each in the middle of a 5 kHz band.
 */
function twoToneWav(seconds: number): Buffer {
  const rate = 96_000;
  const n = Math.round(rate * seconds);
  const data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) {
    const t = i / rate;
    const v = 0.5 * Math.sin(2 * Math.PI * 12_500 * t) + 0.02 * Math.sin(2 * Math.PI * 32_500 * t);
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

async function openWav(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('input[type="file"]').first().setInputFiles({
    name: "two-tones.wav",
    mimeType: "audio/wav",
    // 1 s is small enough for the bands to be split in one go.
    buffer: twoToneWav(1),
  });
  await expect(page.locator(".band-gutter").first()).toBeVisible({ timeout: 30_000 });
}

/** The dB texts once they read the same twice, 300 ms apart. */
async function settled(page: Page): Promise<string> {
  let last = await laneDb(page);
  for (;;) {
    await page.waitForTimeout(300);
    const now = await laneDb(page);
    if (now === last) return now ?? "";
    last = now;
  }
}

const laneDb = (page: Page) =>
  page.locator(".waveform-container canvas[data-lane-db]").first().getAttribute("data-lane-db");

/** Wave view, Stacked bands, and the scale checkbox. */
async function openStackedBands(page: Page) {
  await openWav(page);
  // Wave view, then its menu (a second click on the selected view opens it).
  // Its name gains the corner mark "◢" once selected.
  const wave = page.locator(".view-radio-group button", { hasText: /^Wave/ });
  await wave.click();
  await wave.click();
  await page.getByRole("button", { name: "Stacked bands", exact: true }).click();
  const shared = page.getByLabel("Same amplitude scale for all bands");
  await expect(shared).toBeVisible();
  return shared;
}

/**
 * The dB texts on every animation frame for 1 s after `action`, with the
 * time in ms since the action.
 */
async function framesAfter(page: Page, action: () => Promise<void>) {
  await page.evaluate(() => {
    const w = window as unknown as { __laneFrames: { t: number; v: string }[] };
    w.__laneFrames = [];
    const canvas = document.querySelector(".waveform-container canvas[data-lane-db]");
    const t0 = performance.now();
    const step = () => {
      w.__laneFrames.push({ t: performance.now() - t0, v: canvas?.getAttribute("data-lane-db") ?? "" });
      if (performance.now() - t0 < 1000) requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  });
  await action();
  await page.waitForTimeout(1200);
  return page.evaluate(
    () => (window as unknown as { __laneFrames: { t: number; v: string }[] }).__laneFrames,
  );
}

/** The values in order, each run of repeats counted once. */
const changes = (frames: { v: string }[]) =>
  frames.map((f) => f.v).filter((v, i, a) => i === 0 || v !== a[i - 1]);

test("Stacked bands: shared scale hides the per-lane dB, per-lane scale shows it", async ({ page }) => {
  const shared = await openStackedBands(page);
  await expect(shared).not.toBeChecked();

  // Per-lane scale (the default): every labelled lane has a dB text. The
  // loudest lane (the 12.5 kHz tone) reads "0 dB"; the others are magnified.
  await expect.poll(() => laneDb(page), { timeout: 20_000 }).toMatch(/0 dB/);
  const texts = (await settled(page)).split(",");
  expect(texts.length).toBeGreaterThan(1);
  for (const t of texts) expect(t).toMatch(/^(0|\+\d+) dB$/);
  expect(texts.filter((t) => t === "0 dB").length).toBe(1);
  expect(texts.some((t) => t.startsWith("+"))).toBe(true);

  // One shared scale: the numbers count down with the scale, then go.
  const down = await framesAfter(page, () => shared.check());
  expect(changes(down).length).toBeGreaterThan(3);
  expect(down[down.length - 1].v).toBe("");

  // Back to per-lane scale: the numbers count up to the same values.
  const up = await framesAfter(page, () => shared.uncheck());
  const seen = changes(up);
  expect(seen.length).toBeGreaterThan(3);
  expect(seen[seen.length - 1]).toBe(texts.join(","));
  // The animation ends: nothing changes after the first 600 ms.
  const lastChange = up.filter((f, i) => i > 0 && f.v !== up[i - 1].v).pop();
  expect(lastChange?.t ?? 0).toBeLessThan(600);

  // The checkbox belongs to Stacked bands only.
  await page.getByRole("button", { name: "Simple", exact: true }).click();
  await expect(shared).toHaveCount(0);
});

test("Stacked bands: no scale animation with reduced motion", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  const shared = await openStackedBands(page);
  await expect.poll(() => laneDb(page), { timeout: 20_000 }).toMatch(/0 dB/);
  const texts = await settled(page);
  const down = await framesAfter(page, () => shared.check());
  expect(changes(down)).toEqual([texts, ""]);
  const up = await framesAfter(page, () => shared.uncheck());
  expect(changes(up)).toEqual(["", texts]);
});
