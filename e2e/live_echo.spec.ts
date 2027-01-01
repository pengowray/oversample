import { test, expect, type Page } from "@playwright/test";
import path from "path";

/**
 * Echo separation on live sound (src/source_layers/live.rs), with the real fast network and
 * Chromium's fake mic, which plays a tone that rises again and again.
 */
const wavPath = path.resolve(process.cwd(), "e2e", "fixtures", "fake-audio.wav");

test.use({
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${wavPath}`,
    ],
  },
});

type Snap = {
  listening: boolean;
  recording: boolean;
  liveTotalTime: number;
  scrollOffset: number;
  visibleTime: number;
};

const snap = (page: Page) =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

/** The part of the picture's columns, from `from` to `to` (seconds in the view), with a layer,
 * and the time of the last one. */
const coloured = (page: Page, from: number, to: number) =>
  page.evaluate(
    ([from, to]) => {
      const s = (window as unknown as { __oversample_test: () => Snap }).__oversample_test();
      const c = document.querySelector<HTMLCanvasElement>(".source-layers-canvas");
      if (!c?.width) return { part: 0, last: 0 };
      const data = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
      const has = (x: number) => {
        for (let y = 0; y < c.height; y++) if (data[(y * c.width + x) * 4 + 3] > 60) return true;
        return false;
      };
      const at = (secs: number) => Math.round(((secs - s.scrollOffset) / s.visibleTime) * c.width);
      let count = 0;
      for (let x = at(from); x < at(to); x++) if (has(x)) count++;
      let last = c.width - 1;
      while (last > 0 && !has(last)) last--;
      return { part: count / (at(to) - at(from)), last: s.scrollOffset + (last / c.width) * s.visibleTime };
    },
    [from, to],
  );

async function listens(page: Page) {
  await page.addInitScript(() => localStorage.setItem("oversample_source_layers_on", "true"));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator(".listen-btn").click();
  await expect.poll(async () => (await snap(page)).listening).toBe(true);
}

async function records(page: Page) {
  await page.locator(".rec-btn").click();
  await expect
    .poll(async () => (await snap(page)).recording)
    .toBe(true);
}

test("live sound has its layers while listening and recording, and they stay after Stop", async ({ page }) => {
  test.setTimeout(120_000);
  await listens(page);
  await expect(page.locator(".source-layers-note")).toHaveCount(0);
  await expect.poll(async () => (await coloured(page, 0.1, 2)).part, { timeout: 30_000 }).toBeGreaterThan(0.9);

  await records(page);
  // Monitor stays off after the recording, which then stays the open file.
  await page.locator(".listen-btn").click();
  await expect.poll(async () => (await snap(page)).listening).toBe(true);
  await page.locator(".listen-btn").click();
  await expect.poll(async () => (await snap(page)).listening).toBe(false);
  const start = (await snap(page)).liveTotalTime;
  await expect.poll(async () => (await snap(page)).liveTotalTime).toBeGreaterThan(start + 4);
  // The layers go on, no more than 2 s behind on a busy computer.
  await expect
    .poll(async () => (await snap(page)).liveTotalTime - (await coloured(page, 0, 1)).last)
    .toBeLessThan(2);
  expect((await coloured(page, 0.1, start + 1)).part).toBeGreaterThan(0.9);

  // From Stop until the saved sound has layers of its own, some are always there.
  await page.evaluate(() => {
    const seen = ((window as unknown as { seen: number[] }).seen = []) as number[];
    const look = () => {
      const c = document.querySelector<HTMLCanvasElement>(".source-layers-canvas");
      const data = c?.width ? c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data : [];
      let n = 0;
      for (let i = 3; i < data.length; i += 40) if (data[i] > 60) n++;
      seen.push(n);
      if (seen.length < 300) requestAnimationFrame(look);
    };
    look();
  });
  await page.locator(".stop-btn").click();
  await expect.poll(async () => (await snap(page)).recording).toBe(false);
  await page.waitForFunction(() => (window as unknown as { seen: number[] }).seen.length >= 300, undefined, {
    timeout: 60_000,
  });
  const seen = await page.evaluate(() => (window as unknown as { seen: number[] }).seen);
  expect(Math.min(...seen)).toBeGreaterThan(seen[0] / 3);
});

test("an open file keeps its layers while something else is recorded", async ({ page }) => {
  test.setTimeout(90_000);
  await listens(page);
  await records(page);
  await page.locator('input[type="file"]').first().setInputFiles(wavPath);
  await page.locator(".file-item", { hasText: "fake-audio" }).first().click();
  await expect(page.locator(".source-layers-note")).toHaveCount(0);
  await expect.poll(async () => (await coloured(page, 0.1, 1.9)).part, { timeout: 30_000 }).toBeGreaterThan(0.9);
  expect((await snap(page)).recording).toBe(true);
});
