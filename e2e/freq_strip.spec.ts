import { test, expect, type Page } from "@playwright/test";
import { drawnNow, numberLabels, recordCanvasText } from "./xform_util";

/**
 * The frequency strip beside the spectrogram (src/components/gutter.rs,
 * src/canvas/gutter_renderer.rs). Zoomed in frequency, its numbers give the
 * picture's own scale and the picture has no numbers of its own; the thin
 * bar at its left edge marks the part of the recording's range shown. The
 * labels are drawn on a canvas, so the test reads them from a record of
 * `fillText` calls (`recordCanvasText`).
 */

/** Mono 16-bit 48 kHz WAV of steady tones at 1, 2 and 3 kHz. */
function threeTones(seconds: number): Buffer {
  const rate = 48_000;
  const n = Math.round(rate * seconds);
  const data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) {
    const t = i / rate;
    const v = 0.25 * [1000, 2000, 3000].reduce((s, f) => s + Math.sin(2 * Math.PI * f * t), 0);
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

/** The bottom and top of the frequency view in Hz, as the picture uses them. */
async function view(page: Page): Promise<[number, number]> {
  return page.evaluate(() => {
    const s = (window as any).__oversample_test();
    return [s.displayFreqLo, s.displayFreqHi] as [number, number];
  });
}

/** Shift+wheel over the bottom of the strip: zooms in on the low frequencies. */
async function zoomLow(page: Page, steps: number) {
  const box = (await page.locator(".band-gutter canvas").first().boundingBox())!;
  await page.mouse.move(box.x + box.width - 6, box.y + box.height - 1);
  await page.keyboard.down("Shift");
  for (let i = 0; i < steps; i++) {
    await page.mouse.wheel(0, -100);
    await page.waitForTimeout(30);
  }
  await page.keyboard.up("Shift");
  // Away from the picture, so no hover text is drawn.
  await page.mouse.move(700, 20);
}

/**
 * The middle of the bright line within `y ± 12` px of the spectrogram: the
 * centre of the rows at least 60% as bright as the brightest, in a column.
 */
async function lineCentreNear(page: Page, y: number): Promise<number> {
  return page.evaluate((y) => {
    const canvas = document.querySelector(".chart-stage canvas") as HTMLCanvasElement;
    const ctx = canvas.getContext("2d")!;
    const rows: [number, number][] = [];
    for (let r = Math.max(0, Math.round(y) - 12); r <= Math.round(y) + 12; r++) {
      const d = ctx.getImageData(120, r, 20, 1).data;
      let sum = 0;
      for (let i = 0; i < d.length; i += 4) sum += d[i] + d[i + 1] + d[i + 2];
      rows.push([r, sum]);
    }
    const max = Math.max(...rows.map(([, s]) => s));
    const bright = rows.filter(([, s]) => s >= 0.6 * max);
    // A row's pixels cover r to r + 1, so its middle is r + 0.5.
    return bright.reduce((t, [r]) => t + r + 0.5, 0) / bright.length;
  }, y);
}

test("zoomed, the strip's numbers are the picture's scale and the picture has none", async ({ page }) => {
  await page.addInitScript(recordCanvasText);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "three-tones.wav", mimeType: "audio/wav", buffer: threeTones(3) });
  await expect(page.locator(".band-gutter canvas").first()).toBeVisible({ timeout: 30_000 });
  await page.mouse.move(700, 20);
  await page.waitForTimeout(1500);

  // Unzoomed: the whole 0 to 24 kHz range, and the thin bar takes no presses.
  const bar = page.locator(".band-gutter-bar").first();
  await expect(bar).toBeHidden();
  const whole = numberLabels(await drawnNow(page), "band-gutter");
  expect(Math.max(...whole.keys())).toBeGreaterThanOrEqual(20);

  // Zoomed to about 0 to 5 kHz.
  await zoomLow(page, 11);
  await page.waitForTimeout(1500);
  const [lo, hi] = await view(page);
  expect(hi).toBeLessThan(6_000);
  const drawn = await drawnNow(page);
  const strip = numberLabels(drawn, "band-gutter");
  for (const khz of [1, 2, 3, 4]) expect(strip.has(khz), `strip label ${khz}`).toBe(true);
  expect(Math.max(...strip.keys())).toBeLessThanOrEqual(hi / 1000);
  expect(drawn.some((d) => d.where.includes("band-gutter") && d.text === "kHz")).toBe(true);

  // Each label sits at its frequency's height in the picture.
  const height = await page.evaluate(
    () => (document.querySelector(".chart-stage canvas") as HTMLCanvasElement).height,
  );
  const stripHeight = await page.evaluate(
    () => (document.querySelector(".band-gutter canvas") as HTMLCanvasElement).height,
  );
  expect(stripHeight).toBe(height);
  for (const [khz, label] of strip) {
    const y = height * (1 - (khz * 1000 - lo) / (hi - lo));
    expect(Math.abs(label.y - y), `${khz} kHz label`).toBeLessThanOrEqual(1);
  }
  // The tones are drawn at the heights of the 1, 2 and 3 kHz labels.
  for (const khz of [1, 2, 3]) {
    const centre = await lineCentreNear(page, strip.get(khz)!.y);
    expect(Math.abs(centre - strip.get(khz)!.y), `${khz} kHz tone`).toBeLessThanOrEqual(3);
  }

  // No numbers over the picture.
  expect([...numberLabels(drawn, "chart-stage").keys()]).toEqual([]);

  // The thin bar: its hover text, and a drag up it moves the view up.
  await expect(bar).toBeVisible();
  await expect(bar).toHaveAttribute("title", "Part of the recording's frequency range shown");
  const box = (await bar.boundingBox())!;
  const span = hi - lo;
  const y0 = box.y + box.height * (1 - (lo + span / 2) / 24_000);
  await page.mouse.move(box.x + box.width / 2, y0);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width / 2, y0 - 40, { steps: 5 });
  await page.mouse.up();
  const [lo2, hi2] = await view(page);
  expect(lo2).toBeGreaterThan(lo + 500);
  expect(hi2 - lo2).toBeCloseTo(span, 0);
});

test("Dots view: the strip gives the scale, the chart's left edge shows the ZC readout on hover", async ({ page }) => {
  await page.addInitScript(recordCanvasText);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "three-tones.wav", mimeType: "audio/wav", buffer: threeTones(3) });
  await expect(page.locator(".band-gutter canvas").first()).toBeVisible({ timeout: 30_000 });
  await page.locator(".view-radio-group button", { hasText: /^Dots/ }).click();
  const chart = page.locator(".chart-stage canvas").first();
  await expect(chart).toBeVisible();
  await page.mouse.move(700, 20);

  // Unzoomed the chart and the strip both run 0 to 24 kHz, and the dots use
  // the whole width: no label column.
  await page.waitForTimeout(1000);
  let drawn = await drawnNow(page);
  expect(Math.max(...numberLabels(drawn, "band-gutter").keys())).toBe(20);
  expect([...numberLabels(drawn, "chart-stage").keys()]).toEqual([]);
  const stage = (await page.locator(".chart-stage").first().boundingBox())!;
  const time = (await page.locator(".time-gutter").first().boundingBox())!;
  expect(Math.abs(stage.x - time.x)).toBeLessThanOrEqual(1);

  // Zoomed: the strip's labels are the chart's scale.
  await zoomLow(page, 11);
  await page.waitForTimeout(1000);
  drawn = await drawnNow(page);
  const strip = numberLabels(drawn, "band-gutter");
  for (const khz of [1, 2, 3, 4]) expect(strip.has(khz), `strip label ${khz}`).toBe(true);
  expect([...numberLabels(drawn, "chart-stage").keys()]).toEqual([]);

  // ZC playback: hovering the chart's left edge shows each label with the
  // frequency heard after the division.
  await page.locator('button[title^="ZC"]').first().click();
  const box = (await chart.boundingBox())!;
  await page.evaluate(() => ((window as any).__canvasText as unknown[]).splice(0));
  await page.mouse.move(box.x + 20, box.y + box.height / 2);
  await expect
    .poll(
      async () =>
        (await page.evaluate(() => (window as any).__canvasText as { where: string; text: string }[])).some(
          (d) => d.where.includes("chart-stage") && /^\d+ kHz → /.test(d.text),
        ),
      { timeout: 5_000 },
    )
    .toBe(true);
});
