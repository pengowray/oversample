import { test, expect, type Page } from "@playwright/test";
import { toneWav } from "./tone";

/**
 * The sound device is released soon after playback ends. A running audio context keeps
 * it open also in silence. On Linux that also kept the mic of the same USB interface open
 * (2026-12-26), and the app could not record from it directly.
 */

test.use({ launchOptions: { args: ["--autoplay-policy=no-user-gesture-required"] } });

/** The states that the playback context has been in since the page opened. */
const states = (page: Page) => page.evaluate(() => (window as any).__states as string[]);
const state = async (page: Page) => (await states(page)).at(-1);
const played = (page: Page) => page.evaluate(() => (window as any).__starts as number);

/** Opens a tone of 2 s, repeated `times` times. */
async function opens(page: Page, times = 1) {
  await page.addInitScript(() => {
    const w = window as any;
    w.__states = [];
    w.__starts = 0;
    const start = AudioBufferSourceNode.prototype.start;
    const seen = new WeakSet();
    AudioBufferSourceNode.prototype.start = function (this: AudioBufferSourceNode, ...args: any) {
      const ctx = this.context as AudioContext;
      if (!seen.has(ctx)) {
        seen.add(ctx);
        w.__states.push(ctx.state);
        ctx.addEventListener("statechange", () => w.__states.push(ctx.state));
      }
      w.__starts += 1;
      return start.apply(this, args);
    } as any;
  });
  await page.goto("/");
  const wav = toneWav(5_000);
  const sound = wav.subarray(44);
  const long = Buffer.concat([wav.subarray(0, 44), ...Array(times).fill(sound)]);
  long.writeUInt32LE(36 + sound.length * times, 4);
  long.writeUInt32LE(sound.length * times, 40);
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "tone.wav", mimeType: "audio/wav", buffer: long });
  await expect(page.locator(".chart-stage canvas").first()).toBeVisible({ timeout: 30_000 });
}

const play = (page: Page) => page.locator(".play-main-btn").click();

test("the audio context is suspended after playback ends, and plays again", async ({ page }) => {
  await opens(page);
  await play(page);
  await expect.poll(() => played(page)).toBeGreaterThan(0);
  expect(await state(page)).toBe("running");
  await expect.poll(() => state(page), { timeout: 15_000 }).toBe("suspended");

  const before = await played(page);
  await play(page);
  await expect.poll(() => played(page)).toBeGreaterThan(before);
  expect(await state(page)).toBe("running");
  await expect.poll(() => state(page), { timeout: 15_000 }).toBe("suspended");
});

test("a long recording and a quick second Play are not interrupted", async ({ page }) => {
  await opens(page, 15);
  await play(page);
  await expect.poll(() => played(page)).toBeGreaterThan(0);
  await page.waitForTimeout(8_000);
  // Stopped, and played again within the 5 s.
  await play(page);
  await page.waitForTimeout(2_000);
  await play(page);
  await page.waitForTimeout(7_000);
  expect(await states(page)).toEqual(["running"]);

  await play(page);
  await expect.poll(() => state(page), { timeout: 10_000 }).toBe("suspended");
});
