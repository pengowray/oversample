import { test, expect, type Page } from "@playwright/test";
import path from "path";

/**
 * The zoom corner (src/components/zoom_corner.rs) while listening live, with
 * Chromium's fake audio capture as in live.spec.ts: the view has no file, so
 * the kHz range comes from the live sound's rate.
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
  zoom: number;
  minFreq: number | null;
  maxFreq: number | null;
  liveActive: boolean;
  liveTotalTime: number;
  following: boolean;
};
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

test("while listening, the corner zooms kHz and time, and Full range shows", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => typeof (window as { __oversample_test?: unknown }).__oversample_test === "function");
  await page.locator('button[title="Toggle live listening (L)"]').first().click();
  await expect.poll(async () => (await snap(page)).liveTotalTime, { timeout: 25_000 }).toBeGreaterThan(0.05);

  const khz = page.locator(".main-view .zoom-half-khz button");
  await khz.click();
  const popup = page.locator(".zoom-popup");
  await expect(popup).toContainText("Showing");
  // The slider takes the focus 50 ms after the popup opens.
  await expect(popup.locator('input[type="range"]')).toBeFocused();
  for (let i = 0; i < 10; i++) await page.keyboard.press("ArrowUp");
  await expect.poll(async () => (await snap(page)).maxFreq).not.toBeNull();
  const s = await snap(page);
  expect(s.maxFreq! - (s.minFreq ?? 0)).toBeGreaterThan(0);
  await page.keyboard.press("Escape");
  const full = page.locator(".main-view .full-range-btn");
  await expect(full).toBeVisible();
  await full.click();
  await expect(full).toHaveCount(0);

  // Time: wheel up zooms in and the view keeps following the live sound.
  const z0 = (await snap(page)).zoom;
  const time = page.locator(".main-view .zoom-half-time button");
  const box = (await time.boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(0, -100);
  await expect.poll(async () => (await snap(page)).zoom).toBeGreaterThan(z0);
  expect((await snap(page)).following).toBe(true);
  // Live has no end, so the time slider has no "Whole recording".
  await time.click();
  await expect(popup).toContainText("Zoom time");
  await expect(popup.getByRole("button", { name: "Whole recording" })).toHaveCount(0);
  await page.keyboard.press("Escape");

  await page.locator('button[title="Toggle live listening (L)"]').first().click();
  expect(errors).toEqual([]);
});
