import { test, expect, type Page } from "@playwright/test";
import { stayLocal } from "./fake_classifier";
import fs from "node:fs";

/**
 * The Line drawing box while BirdNET+ V3.0 is not on the device: the network for voices and
 * instruments, which comes with the app, chooses the lines (`moments::from_tags`). The other
 * tests use a stand-in worker, which has no such network. The video: video_panes.spec.ts.
 */

const box = (page: Page) => page.locator('.pip-box[data-pip="drawing"]');
const facts = (page: Page) => box(page).locator(".pip-facts");
const download = (page: Page) => box(page).getByRole("button", { name: "Download BirdNET+ V3.0 (72 MB)" });

/** 2 s of a piano, then 2 s of speech. */
async function open(page: Page): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await stayLocal(page);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "test.wav", mimeType: "audio/wav", buffer: fs.readFileSync("research/small-models/app/test.wav") });
  await expect.poll(async () => (await page.evaluate(() => (window as any).__oversample_test())).currentFile).toBe("test.wav");
  await page.locator(".overlays-btn").click();
  await page.locator('[data-pip-row="drawing"] [role="switch"]').click();
  await page.keyboard.press("Escape");
  await expect(box(page)).toBeVisible();
  return errors;
}

/** Puts the box at `s` seconds, in the size of the window. */
const at = async (page: Page, s: string) => box(page).getByRole("slider", { name: "Play position" }).fill(s);

/** The share of the drawing's pixels that are not black. */
const drawn = (page: Page) =>
  box(page)
    .locator(".pip-drawing-host canvas")
    .evaluate((c: HTMLCanvasElement) => {
      const px = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
      let lit = 0;
      for (let i = 0; i < px.length; i += 4) lit += px[i + 3] > 40 && px[i] + px[i + 1] + px[i + 2] > 120 ? 1 : 0;
      return lit / (px.length / 4);
    });

test("without BirdNET the lines are drawn, music and people are named, and the download is offered", async ({ page }) => {
  test.setTimeout(180_000);
  const errors = await open(page);
  await expect(download(page)).toBeVisible();
  await expect(box(page).locator(".pip-empty")).toHaveCount(0);
  await expect.poll(() => drawn(page), { timeout: 60_000 }).toBeGreaterThan(0.01);
  await page.screenshot({ path: "test-results/line-without-birdnet-small.png" });
  // The button can be pressed in each place that it has: under the drawing and beside the text.
  for (const [w, h] of [[250, 190], [340, 190], [400, 190], [600, 190]]) {
    await box(page).evaluate((e: HTMLElement, [w, h]) => Object.assign(e.style, { width: `${w}px`, height: `${h}px` }), [w, h]);
    await download(page).click({ trial: true, timeout: 5000 });
  }
  await box(page).getByRole("button", { name: "Fill the window" }).click();
  await at(page, "1.2");
  // The network hears 3 s at a time, so each part of this short sound has some of the other.
  await expect(facts(page)).toHaveText(/^Sounds like music/, { timeout: 60_000 });
  await page.screenshot({ path: "test-results/line-without-birdnet-music.png" });
  await at(page, "3.5");
  await expect(facts(page)).toHaveText(/^Sounds like people talking/, { timeout: 60_000 });
  await page.screenshot({ path: "test-results/line-without-birdnet-people.png" });
  // Strokes has only what BirdNET gives: the reason and the button are in its place.
  await box(page).getByRole("button", { name: "Strokes", exact: true }).click();
  await expect(box(page).locator(".pip-empty")).toContainText("Needs an AI model.");
  await expect(download(page)).toHaveCount(1);
  await expect(facts(page)).toHaveText("");
  expect(errors).toEqual([]);
});

test("the lines are drawn again some time after the network could not be loaded", async ({ page }) => {
  test.setTimeout(120_000);
  let asked = 0;
  await page.route(/players[^/]*\.onnx/, (r) => (++asked === 1 ? r.abort() : r.fallback()));
  await page.addInitScript(() => {
    const now = Date.now.bind(Date);
    (window as any).later = 0;
    Date.now = () => now() + (window as any).later;
  });
  const errors = await open(page);
  await expect(box(page).locator(".pip-empty")).toContainText("Needs an AI model.", { timeout: 30_000 });
  // It is not tried again before 30 s.
  await page.waitForTimeout(1000);
  expect(asked).toBe(1);
  await page.evaluate(() => ((window as any).later = 31_000));
  await expect(box(page).locator(".pip-empty")).toHaveCount(0, { timeout: 30_000 });
  await expect.poll(() => drawn(page), { timeout: 60_000 }).toBeGreaterThan(0.01);
  expect(asked).toBe(2);
  expect(errors).toEqual([]);
});
