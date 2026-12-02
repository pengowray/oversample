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

/** Mono 16-bit WAV: FM calls from 55 to 42 kHz over louder 4 and 6.5 kHz tones and very faint noise. */
function callsOverLowSound(): Buffer {
  const n = Math.round(RATE * SECONDS);
  const data = Buffer.alloc(n * 2);
  let seed = 98765;
  const rnd = () => ((seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff) * 2 - 1;
  const starts = CALLS.map((t) => Math.round(t * RATE));
  const len = Math.round(CALL_SECS * RATE);
  let phase = 0;
  for (let i = 0; i < n; i++) {
    const t = i / RATE;
    let s = 0.12 * Math.sin(2 * Math.PI * 4_000 * t) + 0.08 * Math.sin(2 * Math.PI * 6_500 * t);
    s += rnd() * 0.0005;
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
