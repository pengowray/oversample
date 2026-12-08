import { test, expect, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";

/**
 * Steady tones in the live view. The live columns have 1025 rows with Dual FFT,
 * and the overview and a short window have far fewer pixels. Every tone has to
 * be drawn, wherever it is between the rows that a pixel shows.
 */
const RATE = 48_000;
/** Equally loud, 1 kHz apart, each at another place in its row. */
const TONES = Array.from({ length: 18 }, (_, i) => Math.round(2000 + i * 1003.7));

function tonesWav(): Buffer {
  const frames = RATE * 4;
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
  let seed = 99;
  for (let i = 0; i < frames; i++) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    let v = (seed / 0xffffffff - 0.5) * 120;
    for (const f of TONES) v += 60 * Math.sin((2 * Math.PI * f * i) / RATE);
    b.writeInt16LE(Math.round(v), 44 + i * 2);
  }
  return b;
}

const wavPath = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "oversample-tones-")), "tones.wav");
fs.writeFileSync(wavPath, tonesWav());
test.afterAll(() => fs.rmSync(path.dirname(wavPath), { recursive: true, force: true }));

test.use({
  viewport: { width: 1280, height: 560 },
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${wavPath}`,
    ],
  },
});

type Snap = { liveTotalTime: number; sampleRate: number };
const snapshot = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

/** For each tone, how much brighter the brightest of the 3 pixel rows around it
 * is than the background, in the canvas's first seconds. */
async function tonesOverBackground(page: Page, canvas: string, nyquist: number): Promise<number[]> {
  const rows = await page.evaluate((selector) => {
    const c = document.querySelector(selector) as HTMLCanvasElement;
    const d = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
    const [from, to] = [Math.floor(c.width * 0.05), Math.floor(c.width * 0.25)];
    return Array.from({ length: c.height }, (_, y) => {
      let sum = 0;
      for (let x = from; x < to; x++) sum += d[(y * c.width + x) * 4 + 1];
      return sum / (to - from);
    });
  }, canvas);
  // Below the lowest tone there is only noise.
  const noise = rows.slice(Math.ceil(rows.length * (1 - 1500 / nyquist)));
  const background = noise.reduce((a, b) => a + b, 0) / noise.length;
  return TONES.map((f) => {
    const y = Math.floor(rows.length * (1 - f / nyquist));
    return Math.round(Math.max(...rows.slice(Math.max(0, y - 1), y + 2)) - background);
  });
}

test("live: every steady tone is drawn in the overview and in a short window", async ({ page }) => {
  test.setTimeout(60_000);
  await page.goto("/");
  await page.waitForFunction(() => typeof (window as { __oversample_test?: unknown }).__oversample_test === "function");
  await page.locator('button[title="Toggle live listening (L)"]').first().click();
  await expect.poll(async () => (await snapshot(page)).liveTotalTime, { timeout: 30_000 }).toBeGreaterThan(5);
  const nyquist = (await snapshot(page)).sampleRate / 2;

  const main = await tonesOverBackground(page, ".chart-stage canvas", nyquist);
  // Equally loud tones are equally bright.
  expect(Math.max(...main) - Math.min(...main), `tones in the main view: ${main}`).toBeLessThan(10);

  // The button names the view it changes to.
  await page.locator(".overview-toolbar button", { hasText: "Spectrogram" }).click();
  await expect
    .poll(async () => Math.min(...(await tonesOverBackground(page, ".overview-strip canvas", nyquist))), {
      timeout: 10_000,
    })
    .toBeGreaterThan(20);
});
