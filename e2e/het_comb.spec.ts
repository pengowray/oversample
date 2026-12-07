import { test, expect, type Page } from "@playwright/test";
import fs from "node:fs";

/**
 * The HET comb: carriers every 8 kHz, each with only the calls 1.5 to 9.5 kHz
 * above it, so every call in the HFR band is heard at 1.5 to 9.5 kHz. Auto
 * uses it when the HFR band is wider than 30 kHz. The older comb (2 to 5
 * carriers, hearing both sides of each) is still there.
 */

test.use({
  viewport: { width: 1440, height: 900 },
  launchOptions: { args: ["--autoplay-policy=no-user-gesture-required"] },
});

const RATE = 192_000;

/** Mono 16-bit WAV of one tone, 2 s, so playback has several chunks. */
function toneWav(hz: number): Buffer {
  const n = RATE * 2;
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
  for (let i = 0; i < n; i++) {
    b.writeInt16LE(Math.round(Math.sin((2 * Math.PI * hz * i) / RATE) * 8000), 44 + i * 2);
  }
  return b;
}

/** Keeps the samples of every buffer the app plays, as [rate, samples]. */
function installAudioTap() {
  const played: [number, number[]][] = [];
  (window as any).__played = played;
  const start = AudioBufferSourceNode.prototype.start;
  AudioBufferSourceNode.prototype.start = function (...args: any[]) {
    if (this.buffer) played.push([this.buffer.sampleRate, [...this.buffer.getChannelData(0)]]);
    return start.apply(this, args as any);
  };
}

async function openTone(page: Page, hz: number) {
  await page.addInitScript(installAudioTap);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('input[type="file"]').first().setInputFiles({
    name: "tone.wav",
    mimeType: "audio/wav",
    buffer: toneWav(hz),
  });
  await expect(page.locator(".band-gutter").first()).toBeVisible({ timeout: 30_000 });
  // The first click selects HET and turns HFR on, the second opens its panel.
  const het = page.locator(".mode-radio-btn", { hasText: "HET" }).first();
  await het.click();
  await het.click();
  await expect(page.locator(".het-carriers")).toBeVisible();
}

const carriers = (page: Page, name: string) =>
  page.locator(".het-carriers").getByRole("button", { name, exact: true });
const row = (page: Page, label: string) =>
  page.locator(".layer-panel .layer-panel-slider-row").filter({ hasText: label });

/**
 * Plays and returns the pitch and peak level of the second buffer played,
 * without its mean: a constant offset (0 Hz) is not heard.
 */
async function heard(page: Page): Promise<{ hz: number; peak: number }> {
  await page.evaluate(() => ((window as any).__played.length = 0));
  await page.keyboard.press("Escape");
  await page.keyboard.press("Space");
  await page.waitForFunction(() => (window as any).__played.length >= 2);
  const result = await page.evaluate(() => {
    const [rate, raw] = (window as any).__played[1] as [number, number[]];
    const mean = raw.reduce((a, b) => a + b, 0) / raw.length;
    const x = raw.map((v) => v - mean);
    let peak = 0;
    let crossings = 0;
    for (let i = 1; i < x.length; i++) {
      peak = Math.max(peak, Math.abs(x[i]));
      if (x[i - 1] < 0 !== x[i] < 0) crossings++;
    }
    return { hz: (crossings / 2) * (rate / x.length), peak };
  });
  await page.keyboard.press("Space");
  return result;
}

test("Auto uses the comb for a wide band, without the settings it ignores", async ({ page }) => {
  await openTone(page, 61_000);
  const auto = row(page, "Carriers").getByRole("button", { name: "Auto" });
  await expect(carriers(page, "Comb")).toHaveClass(/auto-derived/);
  await expect(row(page, "LP cutoff")).toHaveCount(0);
  await expect(row(page, "Spacing")).toHaveCount(0);

  await carriers(page, "3").click();
  await expect(carriers(page, "3")).toHaveClass(/sel/);
  await expect(carriers(page, "Comb")).toHaveClass("factor-preset");
  await expect(row(page, "LP cutoff")).toBeVisible();
  await expect(row(page, "Spacing")).toBeVisible();
  await carriers(page, "1").click();
  await expect(row(page, "LP cutoff")).toBeVisible();
  await expect(row(page, "Spacing")).toHaveCount(0);

  await carriers(page, "Comb").click();
  await expect(carriers(page, "Comb")).toHaveClass(/sel/);
  await expect(auto).not.toHaveClass(/on/);
  await expect(row(page, "LP cutoff")).toHaveCount(0);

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

test("Fine output adjustment shows the comb's range and has no carrier or snap", async ({
  page,
}) => {
  await openTone(page, 61_000);
  const head = page.locator(".fine-out-head");
  if ((await head.getAttribute("aria-expanded")) !== "true") await head.click();
  await expect(page.locator(".fine-out-value")).toHaveText([/^9\.5\skHz$/, /^1\.5\skHz$/]);
  // 16.5 to 96.5 kHz in steps of 8 kHz.
  await expect(page.locator(".fine-out-comb-band")).toHaveCount(10);
  await expect(page.locator(".fine-out-row", { hasText: "Carriers" })).toHaveText(
    /^Carriers15–87\skHz, 8\skHz apart$/,
  );
  await expect(page.locator(".fine-out-num")).toHaveCount(0);
  await expect(page.locator(".fine-out-snap")).toHaveCount(0);

  const reset = page.getByRole("button", { name: "Reset", exact: true });
  await expect(reset).toBeDisabled();
  await page.locator("#fine-out-het-ps").fill("2");
  await expect(page.locator(".fine-out-value")).toHaveText([/^4\.8\skHz$/, /^750\sHz$/]);
  await reset.click();
  await expect(page.locator(".fine-out-value")).toHaveText([/^9\.5\skHz$/, /^1\.5\skHz$/]);

  // Picking carriers brings their settings back.
  await carriers(page, "3").click();
  await expect(page.locator(".fine-out-num")).toBeVisible();
  await expect(page.locator(".fine-out-snap")).toBeVisible();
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
  const [rate, x] = await page.evaluate(() => (window as any).__played[0] as [number, number[]]);
  expect(Math.abs(pitch(x, rate) - 6_000)).toBeLessThan(150);

  await page.locator(".mode-radio-btn", { hasText: "HET" }).first().click();
  const head = page.locator(".fine-out-head");
  if ((await head.getAttribute("aria-expanded")) !== "true") await head.click();
  // 32.5 to 72.5 kHz in steps of 8 kHz.
  await expect(page.locator(".fine-out-comb-band")).toHaveCount(5);
  await expect(page.locator(".fine-out-row", { hasText: "Carriers" })).toHaveText(
    /^Carriers31–63\skHz, 8\skHz apart$/,
  );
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
