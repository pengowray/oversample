import { test, expect, type Page } from "@playwright/test";
import path from "node:path";
import { canvas, snapshot } from "./chroma_util";

/**
 * Notes, pitch and speech sounds of what the microphone gives (src/live_sounds.rs).
 * The fake microphone plays 2 s of a piano and 2 s of speech, over and over.
 */
const sound = path.resolve("research/small-models/app/test.wav");

test.use({
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${sound}`,
    ],
  },
});

async function open(page: Page) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  await page.waitForFunction(() => typeof (window as any).__oversample_test === "function");
  return errors;
}

const recording = (page: Page) => page.evaluate(() => (window as any).__oversample_test().recording as boolean);

async function record(page: Page) {
  await page.keyboard.press("r");
  // The first recording asks which mic to use, or to confirm it.
  const confirm = page.locator('.modal-dialog button:text-is("Record")').first();
  await expect
    .poll(async () => {
      if (await confirm.isVisible()) await confirm.click().catch(() => {});
      return recording(page);
    }, { timeout: 25_000 })
    .toBe(true);
}

async function overlay(page: Page, name: string) {
  await page.locator(".overlays-btn").first().click();
  await page.getByRole("switch", { name }).click();
  await page.keyboard.press("Escape");
}

/** White pixels: the marks of the notes. The Chromagram's own colours are not. */
const white = (page: Page) =>
  canvas(page).evaluate((c: HTMLCanvasElement) => {
    const d = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
    let n = 0;
    for (let i = 0; i < d.length; i += 4) if (Math.min(d[i], d[i + 1], d[i + 2]) > 185) n++;
    return n;
  });

test("notes are marked while recording, and stay when it stops", async ({ page }) => {
  test.setTimeout(120_000);
  const errors = await open(page);
  await record(page);
  await page.locator(".view-radio-group .mode-radio-btn").first().click();
  await page.getByRole("tab", { name: "Chromagram" }).click();
  await page.keyboard.press("Escape");
  const total = async () => (await snapshot(page)).liveTotalTime;
  await expect.poll(total, { timeout: 30_000 }).toBeGreaterThan(5);
  const on = await white(page);
  expect(on).toBeGreaterThan(300);
  await page.keyboard.press("r");
  await expect.poll(() => recording(page)).toBe(false);
  // Until the recording's own notes are found, those heard live are shown.
  const least: number[] = [];
  for (let i = 0; i < 40; i++) {
    least.push(await white(page));
    await page.waitForTimeout(50);
  }
  expect(Math.min(...least), least.join(" ")).toBeGreaterThan(200);
  await overlay(page, "Music notes");
  await expect.poll(() => white(page)).toBeLessThan(Math.min(...least) / 4);
  expect(errors).toEqual([]);
});

test("the pitch strip goes along with live sound, with the speech sounds", async ({ page }) => {
  test.setTimeout(120_000);
  const errors = await open(page);
  await page.locator('button[title="Toggle live listening (L)"]').first().click();
  await expect.poll(async () => (await snapshot(page)).liveTotalTime, { timeout: 30_000 }).toBeGreaterThan(1);
  await overlay(page, "Pitch and formants");
  await expect(page.locator(".pitch-strip-sounds")).toHaveText("Speech", { timeout: 40_000 });
  // The colours of the kinds along the top: vowels are orange, and go on being found.
  const vowels = () =>
    page.locator(".pitch-strip-stage canvas").evaluate((c: HTMLCanvasElement) => {
      const d = c.getContext("2d")!.getImageData(0, 0, c.width, Math.round(c.height * 0.1)).data;
      let n = 0;
      for (let i = 0; i < d.length; i += 4) if (d[i] > 200 && d[i + 1] > 120 && d[i + 1] < 200 && d[i + 2] < 80) n++;
      return n;
    });
  await expect.poll(vowels, { timeout: 40_000 }).toBeGreaterThan(50);
  expect(errors).toEqual([]);
});
