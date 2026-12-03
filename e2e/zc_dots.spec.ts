import { test, expect, type Page } from "@playwright/test";

/**
 * The Dots view (src/components/zc_chart.rs) on a recording like a real one:
 * quiet bat calls over louder low sound (insects, wind), at 384 kHz. Each
 * call's dots must sit at the call's frequency. The zero-crossing high-pass
 * used to let 4 to 7 kHz through, so the low sound made the crossings and
 * the calls were drawn at a few kHz.
 */

const RATE = 384_000;
const SECONDS = 2;
/** Start times of the calls, in seconds. */
const CALLS = [0.3, 0.45, 0.6, 0.75, 0.9, 1.05];
const CALL_SECS = 0.005;
const CALL_TOP = 55_000;
const CALL_BOTTOM = 42_000;

/** Mono 16-bit WAV: FM calls from 55 to 42 kHz over louder 4 and 6.5 kHz tones and faint noise. */
function callsOverLowSound(): Buffer {
  const n = Math.round(RATE * SECONDS);
  const data = Buffer.alloc(n * 2);
  let seed = 98765;
  const rnd = () => ((seed = (Math.imul(seed, 1103515245) + 12345) & 0x7fffffff) / 0x7fffffff) * 2 - 1;
  const starts = CALLS.map((t) => Math.round(t * RATE));
  const len = Math.round(CALL_SECS * RATE);
  let phase = 0;
  for (let i = 0; i < n; i++) {
    const t = i / RATE;
    let s = 0.12 * Math.sin(2 * Math.PI * 4_000 * t) + 0.08 * Math.sin(2 * Math.PI * 6_500 * t);
    s += rnd() * 0.003;
    const start = starts.find((st) => i >= st && i < st + len);
    if (start !== undefined) {
      const u = (i - start) / len;
      phase += (2 * Math.PI * (CALL_TOP + (CALL_BOTTOM - CALL_TOP) * u)) / RATE;
      s += 0.08 * Math.sin(phase) * Math.sin(Math.PI * u);
    } else {
      phase = 0;
    }
    data.writeInt16LE(Math.round(Math.max(-1, Math.min(1, s)) * 32767), i * 2);
  }
  const h = Buffer.alloc(44);
  h.write("RIFF", 0);
  h.writeUInt32LE(36 + data.length, 4);
  h.write("WAVE", 8);
  h.write("fmt ", 12);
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

type CallDots = { count: number; inBand: number };

/**
 * For each call: how many green dot pixels the chart has within 4 px of the
 * call's time, and how many of them lie between 38 and 60 kHz.
 */
async function dotsAtCalls(page: Page): Promise<CallDots[]> {
  return page.evaluate(
    ({ calls, callSecs }) => {
      const s = (window as any).__oversample_test();
      const c = document.querySelector(".chart-stage canvas") as HTMLCanvasElement;
      const ctx = c.getContext("2d")!;
      const d = ctx.getImageData(0, 0, c.width, c.height).data;
      const lo = s.displayFreqLo as number;
      const hi = s.displayFreqHi as number;
      return calls.map((t0: number) => {
        const t = t0 + callSecs / 2;
        const x = Math.round(((t - s.scrollOffset) / s.visibleTime) * c.width);
        let count = 0;
        let inBand = 0;
        for (let px = Math.max(0, x - 4); px <= Math.min(c.width - 1, x + 4); px++) {
          for (let py = 0; py < c.height; py++) {
            const i = (py * c.width + px) * 4;
            const [r, g, b] = [d[i], d[i + 1], d[i + 2]];
            if (g > 90 && g > r + 30 && g > b + 30) {
              count++;
              const hz = hi - (py / c.height) * (hi - lo);
              if (hz >= 38_000 && hz <= 60_000) inBand++;
            }
          }
        }
        return { count, inBand };
      });
    },
    { calls: CALLS, callSecs: CALL_SECS },
  );
}

test("Dots view: calls over louder low sound are drawn at the call's frequency", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "calls-over-low-sound.wav", mimeType: "audio/wav", buffer: callsOverLowSound() });
  await expect(page.locator(".band-gutter canvas").first()).toBeVisible({ timeout: 30_000 });
  await page.locator(".view-radio-group button", { hasText: /^Dots/ }).click();
  await expect(page.locator(".chart-stage canvas").first()).toBeVisible();
  await page.mouse.move(700, 20);

  // The calls are all in view.
  const s = await page.evaluate(() => (window as any).__oversample_test());
  expect(s.scrollOffset).toBeLessThanOrEqual(CALLS[0]);
  expect(s.scrollOffset + s.visibleTime).toBeGreaterThan(CALLS[CALLS.length - 1] + CALL_SECS);

  // Every call has dots, and most of them are at its frequency.
  await expect
    .poll(
      async () => {
        const got = await dotsAtCalls(page);
        const ok = got.every((c) => c.count >= 3 && c.inBand >= 0.6 * c.count);
        return ok ? "ok" : JSON.stringify(got);
      },
      { timeout: 15_000 },
    )
    .toBe("ok");
});

/**
 * Mono 16-bit WAV with 5 ms FM calls (55 to 42 kHz, or under Nyquist) starting at `calls`, over
 * quiet noise, or with `noise` 0 over a 2 kHz tone only.
 */
function callsWav(rate: number, seconds: number, calls: number[], seed: number, noise = 0.0005): Buffer {
  const n = Math.round(rate * seconds);
  const data = Buffer.alloc(n * 2);
  const rnd = () => ((seed = (Math.imul(seed, 1103515245) + 12345) & 0x7fffffff) / 0x7fffffff) * 2 - 1;
  const top = Math.min(55_000, rate * 0.4);
  const bottom = top * 0.75;
  const len = Math.round(0.005 * rate);
  const starts = calls.map((t) => Math.round(t * rate));
  let phase = 0;
  for (let i = 0; i < n; i++) {
    let s = noise > 0 ? rnd() * noise : 0.2 * Math.sin((2 * Math.PI * 2_000 * i) / rate);
    const start = starts.find((st) => i >= st && i < st + len);
    if (start !== undefined) {
      const u = (i - start) / len;
      phase += (2 * Math.PI * (top + (bottom - top) * u)) / rate;
      s += 0.3 * Math.sin(phase) * Math.sin(Math.PI * u);
    } else {
      phase = 0;
    }
    data.writeInt16LE(Math.round(Math.max(-1, Math.min(1, s)) * 32767), i * 2);
  }
  const h = Buffer.alloc(44);
  h.write("RIFF", 0);
  h.writeUInt32LE(36 + data.length, 4);
  h.write("WAVEfmt ", 8);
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

/** Green dot pixels in the Dots chart within 4 px of each timeline time in `times`. */
function dotPixelsAt(page: Page, times: number[]): Promise<number[]> {
  return page.evaluate((times) => {
    const s = (window as any).__oversample_test();
    const c = document.querySelector(".chart-stage canvas") as HTMLCanvasElement;
    const d = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
    return times.map((t: number) => {
      const x = Math.round(((t - s.scrollOffset) / s.visibleTime) * c.width);
      let count = 0;
      for (let px = Math.max(0, x - 4); px <= Math.min(c.width - 1, x + 4); px++) {
        for (let py = 0; py < c.height; py++) {
          const i = (py * c.width + px) * 4;
          if (d[i + 1] > 90 && d[i + 1] > d[i] + 30 && d[i + 1] > d[i + 2] + 30) count++;
        }
      }
      return count;
    });
  }, times);
}

async function zoomInUntil(page: Page, maxVisible: number) {
  const box = (await page.locator(".chart-stage canvas").first().boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  for (let i = 0; i < 60; i++) {
    const s = await page.evaluate(() => (window as any).__oversample_test());
    if (s.visibleTime < maxVisible) return;
    await page.keyboard.down("Control");
    await page.mouse.wheel(0, -100);
    await page.keyboard.up("Control");
  }
}

test("Dots view: a timeline shows each clip's dots at its place", async ({ page }) => {
  test.setTimeout(180_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto("/");
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles([
    { name: "dots-a.wav", mimeType: "audio/wav", buffer: callsWav(192_000, 2, [0.5, 0.6, 0.7], 1) },
    { name: "dots-b.wav", mimeType: "audio/wav", buffer: callsWav(96_000, 2, [1.2, 1.3, 1.4], 2) },
  ]);
  await expect(page.locator(".file-item:not(.loading)")).toHaveCount(2, { timeout: 60_000 });
  await page.getByRole("button", { name: /^Project/ }).first().click();
  await page.getByRole("button", { name: "Create project" }).click();
  const row = (name: string) => page.locator(".project-file-item", { hasText: name });
  await expect(row("dots-b.wav")).toBeVisible({ timeout: 30_000 });
  await row("dots-a.wav").click();
  await row("dots-b.wav").click({ modifiers: ["Control"] });
  await page.getByRole("button", { name: "Create Timeline" }).click();
  await expect
    .poll(async () => (await page.evaluate(() => (window as any).__oversample_test())).timelineStarts)
    .toEqual([0, 2]);
  await page.locator(".view-radio-group button", { hasText: /^Dots/ }).click();
  await page.mouse.move(700, 20);

  // Calls of a at 0.5 to 0.7 s; calls of b at 2 + 1.2 to 1.4 s. None at 1.25 s
  // (where b's calls would be if it were not placed after a) or at 2.5 s.
  await expect
    .poll(
      async () => {
        const [a1, a2, b1, b2, none1, none2] = await dotPixelsAt(page, [0.5025, 0.7025, 3.2025, 3.4025, 1.2025, 2.5]);
        const ok = a1 >= 3 && a2 >= 3 && b1 >= 3 && b2 >= 3 && none1 === 0 && none2 === 0;
        return ok ? "ok" : JSON.stringify([a1, a2, b1, b2, none1, none2]);
      },
      { timeout: 20_000 },
    )
    .toBe("ok");
  // Dots are in view, so there is no line about the nearest dots.
  await expect(page.locator(".dots-empty")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("Dots view: the line offers the first dots only when none are in view", async ({ page }) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto("/");
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "late.wav", mimeType: "audio/wav", buffer: callsWav(192_000, 5, [2.3, 2.4, 2.5], 3) });
  await expect(page.locator(".band-gutter canvas").first()).toBeVisible({ timeout: 30_000 });
  await page.locator(".view-radio-group button", { hasText: /^Dots/ }).click();

  // The whole file is in view, with its dots: no line.
  await expect
    .poll(async () => (await dotPixelsAt(page, [2.3025]))[0], { timeout: 15_000 })
    .toBeGreaterThan(2);
  await expect(page.locator(".dots-empty")).toHaveCount(0);

  // Zoomed in on the first 2 s, which have no calls.
  await zoomInUntil(page, 1.9);
  const button = page.locator(".dots-empty-btn");
  await expect(page.locator(".dots-empty-line")).toContainText("No dots in view.");
  await expect(button).toHaveText("Go to the first dots at 2.3s");
  const zoom = (await page.evaluate(() => (window as any).__oversample_test())).zoom;

  await button.click();
  const s = await page.evaluate(() => (window as any).__oversample_test());
  expect(s.scrollOffset).toBeLessThan(2.3);
  expect(s.scrollOffset + s.visibleTime).toBeGreaterThan(2.31);
  expect(s.zoom).toBe(zoom);
  await expect(page.locator(".dots-empty")).toHaveCount(0);
  await expect
    .poll(async () => (await dotPixelsAt(page, [2.3025]))[0], { timeout: 10_000 })
    .toBeGreaterThan(2);
  expect(errors).toEqual([]);
});

test("Dots view: a recording with no dots says so and offers nothing", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "quiet.wav", mimeType: "audio/wav", buffer: callsWav(192_000, 2, [], 4, 0) });
  await expect(page.locator(".band-gutter canvas").first()).toBeVisible({ timeout: 30_000 });
  await page.locator(".view-radio-group button", { hasText: /^Dots/ }).click();
  await expect(page.locator(".dots-empty-line")).toHaveText("No dots anywhere in this recording.", {
    timeout: 15_000,
  });
  await expect(page.locator(".dots-empty-btn")).toHaveCount(0);
});
