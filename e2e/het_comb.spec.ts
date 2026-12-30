import { test, expect, type Page } from "@playwright/test";
import fs from "node:fs";
import { heard, heardChannels, openSettings, openTone, toneWav, typeInto } from "./tone";

/**
 * The HET comb: the HFR band is split into bands, 8 kHz wide unless the user
 * changes it, and every band is heard at 1.5 to 9.5 kHz. The bands can be
 * separated from left to right and by pitch. Auto uses the comb when the HFR
 * band is wider than 30 kHz. The older comb (2 to 5 carriers, hearing both
 * sides of each) is still there.
 */

test.use({
  viewport: { width: 1440, height: 900 },
  launchOptions: { args: ["--autoplay-policy=no-user-gesture-required"] },
});

const carriers = (page: Page, name: string) =>
  page.locator(".het-carriers").getByRole("button", { name, exact: true });
const row = (page: Page, label: string) =>
  page.locator(".layer-panel .layer-panel-slider-row").filter({ hasText: label });

test("Auto uses the comb for a wide band, without the settings it ignores", async ({ page }) => {
  await openTone(page, 61_000);
  const auto = row(page, "Carriers").getByRole("button", { name: "Auto" });
  await expect(carriers(page, "Comb")).toHaveClass(/auto-derived/);
  await expect(row(page, "Range")).toHaveCount(0);
  await expect(row(page, "Spacing")).toHaveCount(0);

  await carriers(page, "3").click();
  await expect(carriers(page, "3")).toHaveClass(/sel/);
  await expect(carriers(page, "Comb")).toHaveClass("factor-preset");
  await expect(row(page, "Range")).toBeVisible();
  await expect(row(page, "Spacing")).toBeVisible();
  await carriers(page, "1").click();
  await expect(row(page, "Range")).toBeVisible();
  await expect(row(page, "Spacing")).toHaveCount(0);

  await carriers(page, "Comb").click();
  await expect(carriers(page, "Comb")).toHaveClass(/sel/);
  await expect(auto).not.toHaveClass(/on/);
  await expect(row(page, "Range")).toHaveCount(0);

  await carriers(page, "1").click();
  await auto.click();
  await expect(carriers(page, "Comb")).toHaveClass(/auto-derived/);
});

test("a call at a carrier of the old comb is heard at 6 kHz, where 3 carriers are silent", async ({ page }) => {
  // With the HFR band at 16-96 kHz, 3 carriers are at 31, 61 and 91 kHz.
  await openTone(page, 61_000);
  const comb = await heard(page);
  expect(comb.hz).toBeGreaterThan(5_900);
  expect(comb.hz).toBeLessThan(6_100);
  expect(comb.peak).toBeGreaterThan(0.1);

  await page.locator(".mode-radio-btn", { hasText: "HET" }).first().click();
  await carriers(page, "3").click();
  const old = await heard(page);
  expect(old.peak).toBeLessThan(comb.peak / 100);
});

const tuning = (page: Page) =>
  page.evaluate(() => {
    const s = (window as any).__oversample_test();
    return { width: s.combWidth, edge: s.combEdge, heardLo: s.combHeardLo, step: s.combStep };
  });
const NORMAL = { width: 8_000, edge: 500, heardLo: 1_500, step: 0 };

test("Fine output adjustment shows the comb's range, and its handles change the comb", async ({
  page,
}) => {
  await openTone(page, 61_000);
  const head = page.locator(".fine-out-head");
  if ((await head.getAttribute("aria-expanded")) !== "true") await head.click();
  const range = page.locator(".fine-out-value");
  await expect(range).toHaveText([/^9\.5\skHz$/, /^1\.5\skHz$/]);
  // 16.5 to 96.5 kHz in steps of 8 kHz.
  await expect(page.locator(".fine-out-comb-band")).toHaveCount(10);
  await expect(page.locator(".fine-out-snap")).toHaveCount(0);

  const reset = page.getByRole("button", { name: "Reset", exact: true });
  await expect(reset).toBeDisabled();
  await typeInto(page, "#after-pitch", "2");
  await expect(range).toHaveText([/^4\.8\skHz$/, /^750\sHz$/]);
  await reset.click();
  await expect(range).toHaveText([/^9\.5\skHz$/, /^1\.5\skHz$/]);

  const drag = async (selector: string, dy: number) => {
    const box = (await page.locator(selector).first().boundingBox())!;
    const at = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    await page.mouse.move(at.x, at.y);
    await page.mouse.down();
    await page.mouse.move(at.x, at.y + dy, { steps: 5 });
    await page.mouse.up();
  };
  // The middle of the heard range: every band is heard higher.
  await drag(".fine-out-band", -20);
  let now = await tuning(page);
  expect(now).toEqual({ ...NORMAL, heardLo: expect.any(Number) });
  expect(now.heardLo).toBeGreaterThan(2_000);
  // Its top: wider bands, so fewer of them.
  await drag(".fine-out-knob", -20);
  now = await tuning(page);
  expect(now.width).toBeGreaterThan(8_500);
  expect(await page.locator(".fine-out-comb-band").count()).toBeLessThan(10);
  // The recording: the bands begin elsewhere and are as wide as before.
  await drag(".fine-out-carriers", -5);
  expect((await tuning(page)).width).toBe(now.width);
  expect((await tuning(page)).edge).not.toBe(now.edge);
  await reset.click();
  expect(await tuning(page)).toEqual(NORMAL);

  // Picking carriers brings their settings back.
  await carriers(page, "3").click();
  await expect(page.locator("#het-carrier")).toBeVisible();
  await expect(page.locator(".fine-out-snap")).toBeVisible();
});

test("the band width can be dragged, and changes the pitch heard", async ({ page }) => {
  await openTone(page, 61_000);
  const slider = row(page, "Band width").locator('input[type="range"]');
  const box = (await slider.boundingBox())!;
  const at = async (share: number) => page.mouse.move(box.x + box.width * share, box.y + box.height / 2);
  await at(0.34);
  await page.mouse.down();
  for (let s = 0.34; s <= 0.7; s += 0.06) await at(s);
  const dragged = (await tuning(page)).width;
  await at(0.9);
  expect((await tuning(page)).width).toBeGreaterThan(dragged);
  await page.mouse.up();

  // The lowest band begins at 16.5 kHz as before: 16.5, 26.5, 36.5, 46.5,
  // 56.5. The tone is 4.5 kHz into the last, so it is heard at 6 kHz.
  await typeInto(page, "#het-band-width", "10");
  await expect.poll(() => tuning(page)).toEqual({ ...NORMAL, width: 10_000, edge: 6_500 });
  expect(Math.abs((await heard(page)).hz - 6_000)).toBeLessThan(100);
});

test("Low left, high right plays low bands on the left and high bands on the right", async ({ page }) => {
  await openTone(page, 20_500);
  expect(await heardChannels(page)).toHaveLength(1);
  await openSettings(page, "HET");
  await page.getByRole("checkbox", { name: "Low left, high right" }).click();
  const [left, right] = await heardChannels(page);
  expect(Math.abs(left.hz - 5_500)).toBeLessThan(100);
  expect(left.peak).toBeGreaterThan(0.1);
  expect(right.peak).toBeLessThan(left.peak / 50);
});

test("By pitch plays each band higher than the one below it, lowered to fit", async ({ page }) => {
  await openTone(page, 61_000);
  await expect(page.locator("#het-band-step")).toHaveCount(0);
  await page.getByRole("checkbox", { name: "By pitch" }).click();
  await expect(page.locator("#het-band-step")).toHaveValue("2");
  // 10 bands: up to 1.5 + 9 × 2 + 8 = 27.5 kHz, so Auto divides by 3.
  await expect(page.locator("#after-pitch")).toHaveValue("3");
  // The tone is 4.5 kHz into the sixth band: 1.5 + 5 × 2 + 4.5 = 16 kHz.
  expect(Math.abs((await heard(page)).hz - 16_000 / 3)).toBeLessThan(100);

  await openSettings(page, "HET");
  await page.getByRole("checkbox", { name: "By pitch" }).click();
  await expect(page.locator("#after-pitch")).toHaveValue("1");
  // A pitch shift set by hand stays.
  await typeInto(page, "#after-pitch", "1.5");
  await page.getByRole("checkbox", { name: "By pitch" }).click();
  await expect(page.locator("#after-pitch")).toHaveValue("1.5");
});

test("Space plays after a click on a checkbox, and ticks one reached with Tab", async ({ page }) => {
  await openTone(page, 61_000);
  const playing = () => page.evaluate(() => (window as any).__oversample_test().isPlaying as boolean);
  const sides = page.getByRole("checkbox", { name: "Low left, high right" });
  const pitch = page.getByRole("checkbox", { name: "By pitch" });
  await sides.click();
  for (const on of [true, false]) {
    await page.keyboard.press("Space");
    await expect.poll(playing).toBe(on);
    await expect(sides).toBeChecked();
  }
  await page.keyboard.press("Tab");
  await expect(pitch).toBeFocused();
  await page.keyboard.press("Space");
  await expect(pitch).toBeChecked();
  await expect(sides).toBeChecked();
  expect(await playing()).toBe(false);
});

test("the popup says when bands are too high to hear, and which side they are on", async ({ page }) => {
  await openTone(page, 61_000);
  const summary = page.locator(".freq-summary");
  await expect(summary).toHaveText(/^Each 8\skHz band is heard at 1\.5–\u2060?9\.5\skHz$/);
  // A wider band, dragged in the diagram, leaves the pitch shift on Auto.
  const head = page.locator(".fine-out-head");
  if ((await head.getAttribute("aria-expanded")) !== "true") await head.click();
  const knob = (await page.locator(".fine-out-knob").first().boundingBox())!;
  await page.mouse.move(knob.x + knob.width / 2, knob.y + knob.height / 2);
  await page.mouse.down();
  await page.mouse.move(knob.x + knob.width / 2, knob.y - 10, { steps: 4 });
  await page.mouse.up();
  await page.getByRole("checkbox", { name: "By pitch" }).click();
  await expect(page.locator("#after-pitch")).not.toHaveValue("1");
  await expect(page.locator(".fine-out-inaudible")).toHaveCount(0);
  await typeInto(page, "#after-pitch", "1");
  await expect(page.locator(".fine-out-inaudible")).toHaveCount(1);
  await expect(page.locator(".fine-out-side")).toHaveCount(0);
  await page.getByRole("checkbox", { name: "Low left, high right" }).click();
  await expect(page.locator(".fine-out-side")).toHaveText(["heard left", "heard right"]);
  await head.click();
  await expect(summary).toContainText(/Above 20\skHz is too high to hear\./);
});

test("Reset is in the popup's first row and covers Carriers", async ({ page }) => {
  await openTone(page, 61_000);
  const reset = page.locator(".mode-title-row").getByRole("button", { name: "Reset" });
  await expect(reset).toBeDisabled();
  await carriers(page, "3").click();
  await expect(reset).toBeEnabled();
  await reset.click();
  await expect(carriers(page, "Comb")).toHaveClass(/auto-derived/);
  await expect(reset).toBeDisabled();
});

test("the comb's lines can be dragged at the right edge of the spectrogram", async ({ page }) => {
  await openTone(page, 61_000);
  await page.keyboard.press("Escape");
  const canvas = (await page.locator(".spectrogram-container .chart-stage canvas").first().boundingBox())!;
  const top = await page.evaluate(() => (window as any).__oversample_test().fileMaxFreq);
  const y = (hz: number) => canvas.y + canvas.height * (1 - hz / top);
  const x = canvas.x + canvas.width - 30;
  const drag = async (from: number, to: number, atX = x) => {
    await page.mouse.move(atX, y(from) + 3);
    await page.mouse.move(atX, y(from));
    await page.mouse.down();
    await page.mouse.move(atX, y((from + to) / 2));
    await page.mouse.move(atX, y(to));
    await page.mouse.up();
  };
  // The edge 5 bands above the lowest, up 10 kHz: each band is 2 kHz wider,
  // and the lowest still begins at 16.5 kHz.
  await drag(56_500, 66_500);
  let now = await tuning(page);
  expect(Math.abs(now.width - 10_000)).toBeLessThanOrEqual(200);
  const lowest = now.edge + now.width * Math.round((16_500 - now.edge) / now.width);
  expect(Math.abs(lowest - 16_500)).toBeLessThan(1);
  // The lowest edge moves all of them.
  await drag(16_500, 19_500);
  expect((await tuning(page)).width).toBe(now.width);
  const moved = await tuning(page);
  // Distance from 19.5 kHz to the nearest edge, above or below it.
  const off = (((19_500 - moved.edge) % now.width) + now.width) % now.width;
  expect(Math.min(off, now.width - off)).toBeLessThan(400);
  // Elsewhere a drag moves the recording, as it does without the comb.
  await drag(16_500 + 2 * now.width, 60_000, canvas.x + canvas.width / 3);
  expect(await tuning(page)).toEqual(moved);
});

/** Zero crossings per second of `x`, halved: the pitch of one tone. */
const pitch = (x: ArrayLike<number>, rate: number) => {
  let crossings = 0;
  for (let i = 1; i < x.length; i++) if (x[i - 1] < 0 !== x[i] < 0) crossings++;
  return (crossings / 2) * (rate / x.length);
};

test("an exported WAV has the comb's sound and _HET-comb in its name", async ({ page }) => {
  await openTone(page, 61_000);
  await page.keyboard.press("Escape");
  const showInfo = page.locator('button[title="Show info panel"]').first();
  if (await showInfo.count()) await showInfo.click();
  await page.locator(".sidebar-tab-dropdown").first().click();
  await page.locator(".sidebar-tab-option", { hasText: /^Export$/ }).first().click();
  await page.locator(".export-radio", { hasText: "WAV" }).locator("input").check();
  const started = page.waitForEvent("download", { timeout: 60_000 });
  await page.locator(".export-panel button", { hasText: /^Export .*\(\./ }).first().click();
  const download = await started;
  expect(download.suggestedFilename()).toMatch(/_HET-comb\.wav$/);
  const buf = fs.readFileSync(await download.path());
  // The fmt chunk is not always the first one.
  const fmt = buf.indexOf("fmt ", 12, "latin1") + 8;
  const rate = buf.readUInt32LE(fmt + 4);
  const data = buf.indexOf("data", fmt + 16, "latin1") + 8;
  const x = Array.from({ length: rate }, (_, i) => buf.readInt16LE(data + i * 2));
  expect(Math.abs(pitch(x, rate) - 6_000)).toBeLessThan(100);
});

test("a selection's frequency range sets the bands, in its sound and in the diagram", async ({
  page,
}, testInfo) => {
  await openTone(page, 61_000);
  await page.keyboard.press("Escape");
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  // About 38 to 67 kHz of 0 to 96 kHz.
  const box = (await page.locator(".main-view .chart-stage > canvas").boundingBox())!;
  await page.mouse.move(box.x + box.width * 0.1, box.y + box.height * 0.3);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.6, box.y + box.height * 0.6, { steps: 5 });
  await page.mouse.up();
  await page.evaluate(() => ((window as any).__played.length = 0));
  await page.locator(".canvas-item-play").click();
  await page.waitForFunction(() => (window as any).__played.length >= 1);
  const [rate, [x]] = await page.evaluate(() => (window as any).__played[0] as [number, number[][]]);
  expect(Math.abs(pitch(x, rate) - 6_000)).toBeLessThan(150);

  await page.locator(".mode-radio-btn", { hasText: "HET" }).first().click();
  const head = page.locator(".fine-out-head");
  if ((await head.getAttribute("aria-expanded")) !== "true") await head.click();
  // 32.5 to 72.5 kHz in steps of 8 kHz.
  await expect(page.locator(".fine-out-comb-band")).toHaveCount(5);
  await page.screenshot({ path: testInfo.outputPath("selection.png") });
});

test("on a phone, Reset can be reached with 3 carriers", async ({ browser }, testInfo) => {
  const context = await browser.newContext({
    viewport: { width: 375, height: 812 },
    isMobile: true,
    hasTouch: true,
  });
  const page = await context.newPage();
  await page.goto("/");
  await page.locator('input[type="file"]').first().setInputFiles({
    name: "tone.wav",
    mimeType: "audio/wav",
    buffer: toneWav(61_000),
  });
  await expect(page.locator(".band-gutter").first()).toBeVisible({ timeout: 30_000 });
  const head = page.locator(".fine-out-head");
  for (let i = 0; i < 2 && !(await head.isVisible()); i++) {
    if (!(await page.locator(".hear-sheet.open").count())) await page.locator(".hear-chip").tap();
    await page.locator(".hear-sheet").getByText("Heterodyne", { exact: true }).tap();
    await page.waitForTimeout(400);
  }
  if ((await head.getAttribute("aria-expanded")) !== "true") await head.tap();
  await carriers(page, "3").tap();
  const reset = page.getByRole("button", { name: "Reset", exact: true });
  await reset.scrollIntoViewIfNeeded();
  await expect(reset).toBeInViewport({ ratio: 1 });
  await expect(page.locator(".fine-out-snap")).toBeInViewport({ ratio: 1 });
  await page.screenshot({ path: testInfo.outputPath("phone-3-scrolled.png") });
  await context.close();
});

test("the label over the spectrogram has the number of bands and their width", async ({ page }) => {
  await openTone(page, 61_000);
  const label = page.locator(".comb-label");
  await expect(label).toHaveText(/^10\s?bands × 8\s?kHz$/);
  // It opens and closes the settings, which say the same.
  await page.keyboard.press("Escape");
  await expect(page.locator(".mode-settings")).toHaveCount(0);
  await label.click();
  await expect(page.locator(".comb-count")).toHaveText("10");
  await typeInto(page, "#het-band-width", "16");
  await expect(page.locator(".comb-count")).toHaveText("5");
  await expect(label).toHaveText(/^5\s?bands × 16\s?kHz$/);
  await label.click();
  await expect(page.locator(".mode-settings")).toHaveCount(0);

  // The handle under it: the bands get narrower. 32.5 kHz is the edge of 16.5 + 16.
  const canvas = (await page.locator(".main-view .chart-stage > canvas").first().boundingBox())!;
  const top = await page.evaluate(() => (window as any).__oversample_test().fileMaxFreq);
  const at = (hz: number) => [canvas.x + canvas.width - 13, canvas.y + canvas.height * (1 - hz / top)] as const;
  await page.mouse.move(...at(32_500));
  await page.mouse.move(...at(32_400));
  await page.mouse.down();
  await page.mouse.move(...at(28_000));
  await page.mouse.move(...at(26_500));
  await page.mouse.up();
  await expect.poll(async () => Math.abs((await tuning(page)).width - 10_000)).toBeLessThanOrEqual(500);
  await expect(label).toHaveText(/^8\s?bands × (9\.5|10|10\.5)\s?kHz$/);

  // Only the comb has it.
  await page.locator(".mode-radio-btn", { hasText: "PS" }).first().click();
  await expect(label).toHaveCount(0);
});

test.describe("on a phone", () => {
  test.use({
    viewport: { width: 375, height: 812 },
    hasTouch: true,
    isMobile: true,
    userAgent:
      "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36",
  });

  test("a finger moves only the handle of the comb", async ({ page }) => {
    await page.goto("/");
    await page.locator('input[type="file"]').first().setInputFiles({
      name: "tone.wav",
      mimeType: "audio/wav",
      buffer: toneWav(61_000),
    });
    await expect(page.locator(".band-gutter").first()).toBeVisible({ timeout: 30_000 });
    await page.locator(".hear-chip").tap();
    await page.locator(".hear-sheet").getByText("Heterodyne", { exact: true }).tap();
    await page.locator(".hear-sheet-backdrop").tap({ position: { x: 180, y: 40 } });
    await expect(page.locator(".hear-sheet.open")).toHaveCount(0);
    await expect(page.locator(".comb-label")).toBeVisible();
    const canvas = (await page.locator(".main-view .chart-stage > canvas").first().boundingBox())!;
    const top = await page.evaluate(() => (window as any).__oversample_test().fileMaxFreq);
    const y = (hz: number) => canvas.y + canvas.height * (1 - hz / top);
    const touch = await page.context().newCDPSession(page);
    const drag = async (x: number, from: number, to: number) => {
      const point = (hz: number) => [{ x, y: y(hz) }];
      await touch.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: point(from) });
      for (const share of [0.3, 0.6, 1]) {
        await touch.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: point(from + (to - from) * share) });
      }
      await touch.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
    };
    const right = canvas.x + canvas.width;
    // Beside the label, on the edge between two bands.
    await drag(right - 13, 72_500, 84_500);
    expect(await tuning(page)).toEqual(NORMAL);
    await drag(right - 13, 24_500, 32_500);
    await expect.poll(async () => Math.abs((await tuning(page)).width - 16_000)).toBeLessThanOrEqual(1_000);
  });
});
