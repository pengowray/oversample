import { test, expect, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";
import { openIn } from "./streamed_util";
import { LEFT, RATE, RIGHT, readingOf, storeModels, V3_BYTES, V3_CLASSES, V3_FILE, wav } from "./fake_classifier";

/**
 * The Abstract view (src/abstract_view.rs) with a stand-in for BirdNET+ V3.0, which has a level
 * line at 0.6 of the model's frequency axis in every 1/3 s: 2.02 kHz, or 20.2 kHz when it gets
 * the recording 10 times slower.
 */

const LINE_HZ = 100 * 150 ** 0.6;
const FILE = path.join(os.tmpdir(), `abstract-${process.pid}.wav`);
test.beforeAll(() => fs.writeFileSync(FILE, wav([LEFT], 1)));
test.afterAll(() => fs.rmSync(FILE, { force: true }));

// A mic without a permission question, for "New live recording".
test.use({
  launchOptions: { args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream"] },
});

const steps = { left: readingOf(0), right: readingOf(8), neither: readingOf(9) };
const worker = { analyse: false, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, steps };
const stage = (page: Page) => page.locator(".chart-stage");
const note = (page: Page) => page.locator(".abstract-note");
const button = (page: Page) => page.locator(".view-radio-group button").first();

async function open(page: Page, stored = true) {
  const asked = await storeModels(page, worker, stored ? [{ name: V3_FILE, bytes: V3_BYTES }] : []);
  await page.goto("/");
  await openIn(page, FILE, null);
  await button(page).click();
  await page.getByRole("tab", { name: "Abstract" }).click();
  return asked;
}

/** The share of the columns of the spectrogram that have a light grey or white px, as the model's
 * level lines are, near `hz`, with `top` Hz at the canvas's top. */
const whiteAt = (page: Page, hz: number, top: number) =>
  page.evaluate(({ hz, top }) => {
    const c = document.querySelector<HTMLCanvasElement>(".chart-stage > canvas")!;
    const y = Math.round(c.height * (1 - hz / top));
    const d = c.getContext("2d")!.getImageData(0, y - 4, c.width, 9).data;
    let n = 0;
    for (let x = 0; x < c.width; x++) {
      for (let r = 0; r < 9; r++) {
        const i = (r * c.width + x) * 4;
        if (Math.min(d[i], d[i + 1], d[i + 2]) > 110) { n++; break; }
      }
    }
    return n / c.width;
  }, { hz, top });

test("Abstract is between Spectrogram and Flow, and asks for its model", async ({ page }) => {
  await open(page, false);
  const tabs = page.getByRole("tab");
  await expect(tabs).toHaveText(["Spectrogram", "Abstract", "Flow", "Chromagram", "Resonators"]);
  await expect(button(page)).toHaveText(/Abstract/);
  await expect(stage(page).locator(".abstract-card")).toContainText("The Abstract view needs an AI model");
  await expect(stage(page).getByRole("button", { name: "Download BirdNET+ V3.0 (72 MB)" })).toBeVisible();
  await page.getByRole("tab", { name: "Spectrogram" }).click();
  await expect(stage(page).locator(".abstract-card")).toHaveCount(0);
});

test("the model's lines are drawn at their frequencies, and the settings change them", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const asked = await open(page);
  const top = RATE / 2;
  // Most of 0 to 96 kHz is above 15 kHz: the model gets the recording 10 times slower.
  await expect.poll(() => whiteAt(page, 10 * LINE_HZ, top), { timeout: 40_000 }).toBeGreaterThan(0.7);
  await expect(note(page)).toHaveCount(0);
  const rates = () => [...new Set(asked.filter((a) => a.startsWith("steps-at-")))];
  expect(rates()).toEqual([`steps-at-${RATE / 10}`]);
  await expect(page.locator(".abstract-hears")).toContainText("Auto (150\u00a0kHz)");

  const level = page.locator(".line-part[data-part=level] button");
  await level.click();
  await expect(level).toHaveAttribute("aria-checked", "false");
  await expect.poll(() => whiteAt(page, 10 * LINE_HZ, top)).toBeLessThan(0.1);
  await level.click();

  await page.getByRole("button", { name: "15\u00a0kHz", exact: true }).click();
  await expect.poll(() => whiteAt(page, LINE_HZ, top), { timeout: 40_000 }).toBeGreaterThan(0.7);
  expect(rates()).toEqual([`steps-at-${RATE / 10}`, `steps-at-${RATE}`]);

  // Both settings are kept, and the readings are made once for each.
  await page.reload();
  await openIn(page, FILE, null);
  await button(page).click();
  await page.getByRole("tab", { name: "Abstract" }).click();
  await expect(page.getByRole("button", { name: "15\u00a0kHz", exact: true })).toHaveAttribute("aria-pressed", "true");
  expect(errors).toEqual([]);
});

test("an empty entry that waits for a recording has no progress note", async ({ page }) => {
  await open(page);
  await expect.poll(() => whiteAt(page, 10 * LINE_HZ, RATE / 2), { timeout: 40_000 }).toBeGreaterThan(0.7);
  await page.getByRole("button", { name: "New live recording" }).click();
  await expect(page.locator(".file-item")).toHaveCount(2);
  // Longer than a read goes on before its note comes up.
  await page.waitForTimeout(2500);
  await expect(note(page)).toHaveCount(0);
});

test("it is drawn during playback, without XForm, and zoomed far out nothing is read", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const asked = await open(page);
  const lines = () => whiteAt(page, 10 * LINE_HZ, RATE / 2);
  await expect.poll(lines, { timeout: 40_000 }).toBeGreaterThan(0.7);
  await page.keyboard.press("Escape");
  await expect(page.locator(".xform-switch [aria-disabled=true], .xform-switch[aria-disabled=true]").first()).toBeVisible();
  await page.keyboard.press("Space");
  await page.waitForTimeout(1500);
  expect(await lines()).toBeGreaterThan(0.6);
  await page.keyboard.press("Space");

  // The card "Playing 1:1" is over the zoom corner.
  await page.getByRole("button", { name: "Don't show again" }).click();
  // Under 4 px for each second that the model gets.
  const half = (await page.locator(".main-view .zoom-half-time button").boundingBox())!;
  await page.mouse.move(half.x + half.width / 2, half.y + half.height / 2);
  const zoomIn = note(page).filter({ hasText: "Zoom in to see the Abstract view" });
  for (let i = 0; i < 80 && !(await zoomIn.isVisible()); i++) {
    await page.mouse.wheel(0, 100);
    await page.waitForTimeout(60);
  }
  await expect(zoomIn).toBeVisible();
  const read = asked.length;
  await page.waitForTimeout(1000);
  expect(asked.length).toBe(read);
  expect(errors).toEqual([]);
});
