import { test, expect } from "@playwright/test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

/**
 * The Pulse close-up with live sound. The fake microphone plays a faint low
 * noise, a tone that rises from 2 to 7 kHz in 1.4 s, and three short chirps from
 * 9 to 4 kHz, over and over.
 */
const RATE = 48_000;
const SECONDS = 5;
const file = path.join(os.tmpdir(), "oversample-pulse-live.wav");

function sound(): Buffer {
  const n = RATE * SECONDS;
  const b = Buffer.alloc(44 + n * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(n * 2, 40);
  const sweep = (t: number, len: number, from: number, to: number) => {
    if (t < 0 || t >= len) return 0;
    const edge = Math.min(1, t / 0.005, (len - t) / 0.005);
    return 0.4 * edge * Math.sin(2 * Math.PI * (from * t + ((to - from) / (2 * len)) * t * t));
  };
  let seed = 1;
  for (let i = 0; i < n; i++) {
    seed = (seed * 48271) % 2147483647;
    const t = i / RATE;
    let v = 0.0005 * (seed / 1073741824 - 1) + sweep(t - 1, 1.4, 2_000, 7_000);
    for (const at of [3.2, 3.7, 4.2]) v += sweep(t - at, 0.05, 9_000, 4_000);
    b.writeInt16LE(Math.round(v * 32767), 44 + i * 2);
  }
  return b;
}
// The browser opens the file when it starts, which is before `beforeAll`.
if (!fs.existsSync(file)) {
  const own = `${file}.${process.pid}`;
  fs.writeFileSync(own, sound());
  fs.renameSync(own, file);
}

test.use({
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${file}`,
    ],
  },
});

test("live, a sound that goes on keeps its detailed picture, and the whole sound fits in the box", async ({ page }) => {
  test.setTimeout(90_000);
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('button[title="Toggle live listening (L)"]').first().click();
  await expect(page.locator(".overlays-btn")).not.toHaveClass(/disabled/, { timeout: 20_000 });
  await page.locator(".overlays-btn").first().click();
  await page.locator('[data-pip-row="pulse"] [role="switch"]').click();
  await page.keyboard.press("Escape");
  const box = page.locator('.pip-box[data-pip="pulse"]');
  await expect(box.locator(".pip-detail")).toHaveText(/\d/, { timeout: 15_000 });
  // Two rounds of the sound, so the scale has settled.
  await page.waitForTimeout(SECONDS * 2000);

  // Each picture of the next two rounds: the pulse's time, how detailed the
  // picture is, and the highest row with a bright line in it.
  const seen = await page.evaluate(async (ms) => {
    const box = document.querySelector('.pip-box[data-pip="pulse"]')!;
    const c = box.querySelector("canvas")!;
    const out: { time: string; detail: string; top: number }[] = [];
    const began = performance.now();
    let last = "";
    while (performance.now() - began < ms) {
      await new Promise((r) => requestAnimationFrame(r));
      const { data, width, height } = c.getContext("2d")!.getImageData(0, 0, c.width, c.height);
      let [top, hash] = [height, 0];
      // Right of the kHz axis, above the ms bar.
      for (let y = 0; y < height * 0.85; y++) {
        for (let x = Math.ceil(width * 0.12); x < width; x++) {
          const i = 4 * (y * width + x);
          hash = (hash * 31 + data[i]) | 0;
          if (data[i] > 200 && data[i + 1] > 200 && data[i + 2] < 90) top = Math.min(top, y);
        }
      }
      const detail = c.getAttribute("data-detail")!;
      if (`${hash} ${detail}` === last) continue;
      last = `${hash} ${detail}`;
      const time = box.querySelector(".pip-detail")!.textContent!;
      out.push({ time, detail, top: top / height });
    }
    return out;
  }, SECONDS * 2000);

  const text = JSON.stringify(seen, null, 1);
  // The rising tone has the most pictures: one each time that more of it is there.
  const times = [...new Set(seen.map((s) => s.time))];
  const of = (time: string) => seen.filter((s) => s.time === time);
  const long = times.filter((t) => of(t).length >= 4);
  expect(long.length, text).toBeGreaterThanOrEqual(1);
  for (const t of long) {
    const details = of(t).map((s) => s.detail);
    // At most the first is a quick one.
    expect(details.slice(1), text).toEqual(details.slice(1).map(() => "full"));
    // The tone's top is in the picture, with some room above it.
    expect(Math.min(...of(t).map((s) => s.top)), text).toBeGreaterThan(0.03);
  }
  expect(times.length, text).toBeGreaterThanOrEqual(3);
  expect(errors).toEqual([]);
});
