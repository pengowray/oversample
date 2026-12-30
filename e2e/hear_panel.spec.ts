import { test, expect, type Page } from "@playwright/test";
import { sweepWav } from "./xform_util";

/**
 * The TE, PS and ZC settings panels (src/components/mode_button.rs): the
 * Auto button, the factor presets, the typed factor's limit, and the Play
 * tones, Play noise and Reset buttons under "Fine output adjustment".
 */

async function openSweep(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('input[type="file"]').first().setInputFiles({
    name: "sweep-384.wav",
    mimeType: "audio/wav",
    buffer: sweepWav(384_000, 2),
  });
  await expect(page.locator(".band-gutter").first()).toBeVisible({ timeout: 30_000 });
}

/** Selects a playback mode, opens its settings panel and the section in it. */
async function openSection(page: Page, mode: string) {
  const button = page.locator(".mode-radio-btn", { hasText: mode }).first();
  const head = page.locator(".fine-out-head");
  await button.click();
  if (!(await head.isVisible())) await button.click();
  await expect(head).toBeVisible();
  if ((await head.getAttribute("aria-expanded")) !== "true") await head.click();
  await expect(page.locator(".fine-out-svg")).toBeVisible();
}

const factorField = (page: Page) => page.locator(".layer-panel .factor-input").first();
const auto = (page: Page) => page.locator(".layer-panel .auto-toggle").first();
const preset = (page: Page, label: string) =>
  page.locator(".layer-panel .factor-preset", { hasText: new RegExp(`^${label}$`) });
const footer = (page: Page, name: string) =>
  page.locator(".fine-out-btn", { hasText: new RegExp(`^${name}$`) });

for (const [mode, sign] of [["TE", "×"], ["PS", "÷"]]) {
  test(`${mode}: Auto sets the factor as soon as it is pressed`, async ({ page }) => {
    await openSweep(page);
    await openSection(page, mode);
    await expect(page.locator(".layer-panel .factor-preset")).toHaveText([
      "4", "8", "10", "16", "32",
    ].map((n) => sign + n));
    await expect(auto(page)).toHaveText("Auto");
    await expect(auto(page)).toHaveClass(/\bon\b/);
    const autoFactor = await factorField(page).inputValue();

    // A preset the Auto factor is not: Auto goes off and the factor is the preset's.
    const other = autoFactor === "32" ? "4" : "32";
    await preset(page, sign + other).click();
    await expect(factorField(page)).toHaveValue(other);
    await expect(auto(page)).not.toHaveClass(/\bon\b/);
    await expect(preset(page, sign + other)).toHaveClass(/\bsel\b/);

    await auto(page).click();
    await expect(auto(page)).toHaveClass(/\bon\b/);
    await expect(factorField(page)).toHaveValue(autoFactor);
  });

  test(`${mode}: Reset returns to Auto and is off when nothing is changed`, async ({ page }) => {
    await openSweep(page);
    await openSection(page, mode);
    const autoFactor = await factorField(page).inputValue();
    await expect(footer(page, "Reset")).toBeDisabled();
    await preset(page, sign + (autoFactor === "32" ? "4" : "32")).click();
    await expect(footer(page, "Reset")).toBeEnabled();
    await footer(page, "Reset").click();
    await expect(factorField(page)).toHaveValue(autoFactor);
    await expect(auto(page)).toHaveClass(/\bon\b/);
    await expect(footer(page, "Reset")).toBeDisabled();
  });
}

test("TE: a typed factor goes up to 256", async ({ page }) => {
  await openSweep(page);
  await openSection(page, "TE");
  await factorField(page).fill("256");
  await factorField(page).press("Enter");
  await expect(factorField(page)).toHaveValue("256");
  await expect(page.locator(".fine-out-factor")).toHaveText("256×");
  await factorField(page).fill("999");
  await factorField(page).press("Enter");
  await expect(factorField(page)).toHaveValue("256");
});

test("TE: Speed and Frequency say what the factor and the pitch shift do", async ({ page }) => {
  await openSweep(page);
  await openSection(page, "TE");
  await factorField(page).fill("16");
  await factorField(page).press("Enter");
  const result = page.locator(".mode-result dd");
  await expect(result).toHaveText(["16× slower", "16× lower"]);
  // The diagram says the same as the Frequency row, not "÷16" under "× 16".
  await expect(page.locator(".fine-out-factor")).toHaveText("16×");
  await expect(page.locator(".fine-out-shift").first()).toHaveText("lower");

  await page.locator("#after-pitch").fill("2");
  await page.locator("#after-pitch").press("Enter");
  await expect(result).toHaveText(["16× slower", "32× lower"]);
  await expect(page.locator(".fine-out-factor")).toHaveText("32×");

  // With the diagram closed, the line under the settings leaves the speed to
  // the Speed row.
  await page.locator(".fine-out-head").click();
  await expect(page.locator(".freq-summary")).toContainText("is heard at");
  await expect(page.locator(".freq-summary")).not.toContainText("slower");

  // PS and ZC keep their "÷", drawn so that it is not read as "+".
  await page.keyboard.press("Escape");
  await openSection(page, "PS");
  await expect(page.locator(".fine-out-factor .fine-out-sign")).toHaveText("÷");
});

test("HET, PS and ZC have Speed and Frequency rows too", async ({ page }) => {
  await openSweep(page);
  // HET's comb has a row with the number of bands too.
  const result = page.locator(".mode-result dd:not(.comb-count)");
  await openSection(page, "PS");
  await page.locator("#ps-factor").fill("16");
  await page.locator("#ps-factor").press("Enter");
  await page.locator("#ps-offset").fill("1");
  await page.locator("#ps-offset").press("Enter");
  await expect(result).toHaveText(["unchanged", /^16× lower, \+1\.0\skHz$/]);
  await page.keyboard.press("Escape");

  await openSection(page, "ZC");
  await expect(result).toHaveText(["unchanged", "8× lower"]);
  // An added time expansion is in both rows.
  await page.locator("#after-te").fill("2");
  await page.locator("#after-te").press("Enter");
  await expect(result).toHaveText(["2× slower", "16× lower"]);
  await page.locator(".fine-out-head").click();
  await expect(page.locator(".freq-summary")).not.toContainText("slower");
  await page.keyboard.press("Escape");

  await openSection(page, "HET");
  await expect(result).toHaveText(["unchanged", "difference from nearest carrier"]);
  await page.locator("#after-pitch").fill("2");
  await page.locator("#after-pitch").press("Enter");
  await expect(result).toHaveText(["unchanged", "difference from nearest carrier, then 2× lower"]);
});

/** Drags the slider's thumb with the mouse in small steps, and gives the
 * typed field's value after each. */
async function dragSlider(page: Page, slider: ReturnType<Page["locator"]>, toShare: number) {
  await slider.scrollIntoViewIfNeeded();
  const box = (await slider.boundingBox())!;
  const max = Number(await slider.getAttribute("max"));
  const thumb = 16;
  const x = (share: number) => box.x + thumb / 2 + share * (box.width - thumb);
  const from = Number(await slider.inputValue()) / max;
  const y = box.y + box.height / 2;
  await page.mouse.move(x(from), y);
  await page.mouse.down();
  const seen: string[] = [];
  for (let i = 1; i <= 10; i++) {
    await page.mouse.move(x(from + ((toShare - from) * i) / 10), y);
    // Long enough for the panel to be drawn again, as in a real drag.
    await page.waitForTimeout(40);
    seen.push(await factorField(page).inputValue());
  }
  await page.mouse.up();
  return seen;
}

for (const [mode, sign] of [["TE", "×"], ["PS", "÷"]]) {
  test(`${mode}: the factor slider follows a drag, down to factors below 1`, async ({ page }) => {
    await openSweep(page);
    await openSection(page, mode);
    const slider = page.locator(".layer-panel .layer-panel-slider-row input[type=range]").first();
    const down = await dragSlider(page, slider, 0);
    expect(new Set(down).size).toBeGreaterThan(6);
    await expect(factorField(page)).toHaveValue("0.0625");
    const up = await dragSlider(page, slider, 1);
    expect(new Set(up).size).toBeGreaterThan(6);
    await expect(factorField(page)).toHaveValue(mode === "TE" ? "40" : "32");
    await expect(auto(page)).not.toHaveClass(/\bon\b/);
  });
}

test("TE: 0.5 plays a 384 kHz recording in half its time", async ({ page }) => {
  await page.addInitScript(() => {
    const started: { seconds: number; rate: number }[] = [];
    (window as unknown as { __started: typeof started }).__started = started;
    const start = AudioBufferSourceNode.prototype.start;
    AudioBufferSourceNode.prototype.start = function (...args) {
      if (this.buffer) {
        started.push({ seconds: this.buffer.duration, rate: this.buffer.sampleRate });
      }
      return start.apply(this, args as []);
    };
  });
  await openSweep(page);
  await openSection(page, "TE");
  await factorField(page).fill("0.5");
  await factorField(page).press("Enter");
  await expect(factorField(page)).toHaveValue("0.5");
  await expect(page.locator(".fine-out-factor")).toHaveText("2×");
  await expect(page.locator(".fine-out-shift").first()).toHaveText("higher");
  await expect(page.locator(".mode-result dd")).toHaveText(["2× faster", "2× higher"]);
  // Text that is not a factor gives way to the factor in use.
  await factorField(page).fill("fast");
  await factorField(page).press("Enter");
  await expect(factorField(page)).toHaveValue("0.5");
  await page.keyboard.press("Escape");
  await page.locator(".hearing-bar-play, .play-btn, [title^='Play']").first().click();
  const total = () =>
    page.evaluate(() =>
      (window as unknown as { __started: { seconds: number; rate: number }[] }).__started.reduce(
        (sum, b) => sum + b.seconds,
        0,
      ),
    );
  // The recording is 2 s long.
  await expect.poll(total).toBeGreaterThan(0.95);
  expect(await total()).toBeLessThan(1.05);
  const rates = await page.evaluate(() =>
    (window as unknown as { __started: { rate: number }[] }).__started.map((b) => b.rate),
  );
  expect(Math.max(...rates)).toBeLessThanOrEqual(96_000);
});

test("ZC: Reset returns the division to 8", async ({ page }) => {
  await openSweep(page);
  await openSection(page, "ZC");
  await expect(footer(page, "Reset")).toBeDisabled();
  await factorField(page).fill("20");
  await factorField(page).press("Enter");
  await expect(page.locator(".fine-out-factor")).toHaveText("÷20");
  await footer(page, "Reset").click();
  await expect(page.locator(".fine-out-factor")).toHaveText("÷8");
});

test("Play tones and Play noise each play a short sound in the heard band", async ({ page }) => {
  // Records every buffer that is started: its length and its loudest sample.
  await page.addInitScript(() => {
    const started: { seconds: number; peak: number }[] = [];
    (window as unknown as { __started: typeof started }).__started = started;
    const start = AudioBufferSourceNode.prototype.start;
    AudioBufferSourceNode.prototype.start = function (...args) {
      if (this.buffer) {
        const data = this.buffer.getChannelData(0);
        let peak = 0;
        for (const v of data) peak = Math.max(peak, Math.abs(v));
        started.push({ seconds: this.buffer.duration, peak });
      }
      return start.apply(this, args as []);
    };
  });
  await openSweep(page);
  await openSection(page, "TE");
  const started = () =>
    page.evaluate(() => (window as unknown as { __started: { seconds: number; peak: number }[] }).__started);

  await footer(page, "Play tones").click();
  await expect.poll(async () => (await started()).length).toBe(1);
  await footer(page, "Play noise").click();
  await expect.poll(async () => (await started()).length).toBe(2);
  for (const sound of await started()) {
    expect(sound.seconds).toBeGreaterThan(1);
    expect(sound.seconds).toBeLessThan(2);
    expect(sound.peak).toBeGreaterThan(0.15);
    expect(sound.peak).toBeLessThanOrEqual(0.2001);
  }
});
