import { test, expect, type Locator, type Page } from "@playwright/test";

/**
 * The Power spectrum tab: a double-click on a peak, or a row's button, sets
 * the HFR band around that peak, marks the peak and turns HFR on
 * (src/listen.rs, src/components/file_sidebar/psd_panel/).
 */

type Snap = {
  currentFile: string | null;
  isPlaying: boolean;
  playbackMode: string;
  hfrOn: boolean;
  hfrBandLo: number;
  hfrBandHi: number;
  hfrBandMark: number | null;
  playheadTime: number;
  selection: { timeStart: number; timeEnd: number } | null;
};

const RATE = 192_000;
// Both on a bin of the 1024-point FFT.
const LOW = 6_000;
const HIGH = 45_000;

const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

/** What hearing a peak changes. */
const hearing = async (page: Page) => {
  const { playbackMode, hfrOn, hfrBandLo, hfrBandHi, hfrBandMark } = await snap(page);
  return { playbackMode, hfrOn, hfrBandLo, hfrBandHi, hfrBandMark };
};

/** 12 s of two tones, the high one 6 dB under the low one. */
function twoToneWav(): Buffer {
  const n = RATE * 12;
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
    const v =
      8_000 * Math.sin((2 * Math.PI * LOW * i) / RATE) + 4_000 * Math.sin((2 * Math.PI * HIGH * i) / RATE);
    b.writeInt16LE(Math.round(v), 44 + i * 2);
  }
  return b;
}

const rows = (page: Page) => page.locator(".psd-peak-row");
const row = (page: Page, khz: string) =>
  rows(page).filter({ has: page.locator(".psd-peak-freq", { hasText: new RegExp(`^${khz}$`) }) });
const button = (r: Locator) => r.locator(".psd-listen-btn");
/** The two tones' rows as text, without the rounding noise below them. */
const table = async (page: Page) => (await rows(page).allInnerTexts()).slice(0, 2);

async function add(page: Page, name: string) {
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer: twoToneWav() });
  await expect.poll(async () => (await snap(page)).currentFile).toBe(name);
}

async function open(page: Page): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await add(page, "two-tones.wav");
  await page.getByRole("button", { name: "Info" }).click();
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: /^Power spectrum$/ }).first().click();
  await expect(row(page, "45.0")).toBeVisible({ timeout: 30_000 });
  return errors;
}

/** The page position of a frequency on the chart, with its linear axis. */
async function onChart(page: Page, hz: number): Promise<[number, number]> {
  const box = (await page.locator(".psd-chart-stage canvas").boundingBox())!;
  return [box.x + 36 + (hz / (RATE / 2)) * (box.width - 44), box.y + 100];
}

async function expectBandAround(page: Page, hz: number, mode: string) {
  await expect.poll(async () => (await snap(page)).hfrBandMark).toBe(hz);
  const s = await snap(page);
  expect(s.hfrOn).toBe(true);
  expect(s.playbackMode).toBe(mode);
  // A steady tone's -10 dB range is under 1 kHz, so the band is 1 kHz.
  expect(s.hfrBandHi - s.hfrBandLo).toBeCloseTo(1_000, 0);
  expect(s.hfrBandLo).toBeGreaterThan(hz - 700);
  expect(s.hfrBandHi).toBeLessThan(hz + 700);
}

test("a double-click on a peak in the chart plays the band around it", async ({ page }) => {
  const errors = await open(page);
  const before = await table(page);
  expect(before[0]).toMatch(/^\s*6\.0\s/);
  expect(before[1]).toMatch(/^\s*45\.0\s/);

  await page.locator(".play-main-btn").first().click();
  await expect.poll(async () => (await snap(page)).isPlaying).toBe(true);

  // 45 kHz can't be heard at 1:1, 6 kHz can.
  await page.mouse.dblclick(...(await onChart(page, HIGH + 1_500)));
  await expectBandAround(page, HIGH, "PitchShift");
  await expect(row(page, "45.0")).toHaveClass(/\bchosen\b/);
  await page.mouse.dblclick(...(await onChart(page, LOW)));
  await expectBandAround(page, LOW, "Normal");
  await expect(row(page, "6.0")).toHaveClass(/\bchosen\b/);
  await expect(row(page, "45.0")).not.toHaveClass(/\bchosen\b/);
  expect((await snap(page)).isPlaying).toBe(true);
  expect(await table(page)).toEqual(before);

  // Worked out again, the spectrum still has both peaks: "Freq range: Auto"
  // does not follow a band set around one of them.
  await page.locator(".psd-nfft-select").selectOption("2048");
  await expect(page.locator(".psd-meta-text")).toContainText("93.8 Hz/bin");
  await expect(row(page, "45.0")).toBeVisible();
  await expect(row(page, "6.0")).toHaveClass(/\bchosen\b/);
  expect(errors).toEqual([]);
});

test("a row's double-click and button set the band, and the button takes it back", async ({ page }) => {
  await open(page);
  const start = await hearing(page);
  expect(start.hfrOn).toBe(false);

  await row(page, "45.0").locator(".psd-peak-bw").first().dblclick();
  await expectBandAround(page, HIGH, "PitchShift");
  expect(await page.evaluate(() => String(window.getSelection()))).toBe("");

  const high = button(row(page, "45.0"));
  await expect(high).toHaveAttribute("aria-pressed", "true");
  await expect(high).toHaveAttribute("title", "Turn HFR off");
  await high.click();
  await expect.poll(() => hearing(page)).toEqual(start);
  await expect(high).toHaveAttribute("aria-pressed", "false");
  await expect(high).toHaveAttribute("title", /^Set HFR band to 44\.5\S*45\.5\skHz/);

  // With HFR on already, its mode stays and its band comes back.
  await page.locator(".hfr-switch .switch-btn-top").click();
  await expect.poll(async () => (await snap(page)).hfrBandHi).toBe(96_000);
  await page.locator(".mode-radio-btn", { hasText: "TE" }).first().click();
  const own = await hearing(page);
  expect(own.playbackMode).toBe("TimeExpansion");
  const low = button(row(page, "6.0"));
  await low.click();
  await expectBandAround(page, LOW, "TimeExpansion");
  await high.click();
  await expectBandAround(page, HIGH, "TimeExpansion");
  await expect(high).toHaveAttribute("title", /^Set HFR band back to 16\S*96\skHz$/);
  // "Auto" searches the band HFR had before, 16-96 kHz.
  await page.locator(".psd-nfft-select").selectOption("2048");
  await expect(row(page, "6.0")).toHaveCount(0);
  await expect(row(page, "45.0")).toHaveClass(/\bchosen\b/);
  await high.click();
  await expect.poll(() => hearing(page)).toEqual(own);
});

test("the marked peak stays with its file and goes when another band is chosen", async ({ page }) => {
  await open(page);
  await button(row(page, "45.0")).click();
  await expectBandAround(page, HIGH, "PitchShift");

  await add(page, "other.wav");
  await expect.poll(async () => (await snap(page)).hfrBandMark).toBe(null);
  await page.locator(".file-item", { hasText: "two-tones.wav" }).first().click();
  await expect.poll(async () => (await snap(page)).currentFile).toBe("two-tones.wav");
  await expect.poll(async () => (await snap(page)).hfrBandMark).toBe(HIGH);
  await expect(button(row(page, "45.0"))).toHaveAttribute("title", "Turn HFR off");

  // Shift+click moves the nearest edge and keeps the peak in the band.
  const strip = (await page.locator(".band-gutter canvas").first().boundingBox())!;
  const y = (hz: number) => strip.y + strip.height * (1 - hz / (RATE / 2));
  await page.keyboard.down("Shift");
  await page.mouse.click(strip.x + strip.width - 5, y(60_000));
  await page.keyboard.up("Shift");
  await expect.poll(async () => (await snap(page)).hfrBandHi).toBeGreaterThan(58_000);
  expect((await snap(page)).hfrBandMark).toBe(HIGH);

  // A new band dragged on the strip has no marked peak.
  await page.mouse.move(strip.x + strip.width - 5, y(30_000));
  await page.mouse.down();
  await page.mouse.move(strip.x + strip.width - 5, y(70_000), { steps: 5 });
  await page.mouse.up();
  await expect.poll(async () => (await snap(page)).hfrBandMark).toBe(null);
  await expect(row(page, "45.0")).not.toHaveClass(/\bchosen\b/);
});

test("with a selection, Play still plays that selection after a peak is chosen", async ({ page }) => {
  await open(page);
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  const main = (await page.locator(".main-view .chart-stage > canvas").boundingBox())!;
  await page.mouse.move(main.x + main.width * 0.5, main.y + main.height * 0.2);
  await page.mouse.down();
  await page.mouse.move(main.x + main.width * 0.7, main.y + main.height * 0.99, { steps: 6 });
  await page.mouse.up();
  await expect.poll(async () => (await snap(page)).selection).not.toBe(null);
  const { timeStart, timeEnd } = (await snap(page)).selection!;
  expect(timeStart).toBeGreaterThan(0);

  await expect(page.locator(".analysis-scope-badge", { hasText: "Selection" })).toBeVisible();
  await expect(row(page, "45.0")).toBeVisible();
  await button(row(page, "45.0")).click();
  await expectBandAround(page, HIGH, "PitchShift");
  // Every time Play is seen on, it is inside the selection.
  const seen = await page.evaluate(async () => {
    const read = (window as unknown as { __oversample_test: () => Snap }).__oversample_test;
    const times: number[] = [];
    document.querySelector<HTMLElement>(".play-main-btn")!.click();
    for (let i = 0; i < 200 && (read().isPlaying || times.length === 0); i++) {
      if (read().isPlaying) times.push(read().playheadTime);
      await new Promise((done) => setTimeout(done, 10));
    }
    return times;
  });
  expect(seen.length).toBeGreaterThan(0);
  expect(Math.min(...seen)).toBeGreaterThanOrEqual(timeStart - 0.01);
  expect(Math.max(...seen)).toBeLessThanOrEqual(timeEnd + 0.01);
  expect((await snap(page)).isPlaying).toBe(false);
  expect((await snap(page)).hfrBandMark).toBe(HIGH);
});

test("the chart shows the frequency and level under the pointer", async ({ page }) => {
  await open(page);
  const tip = page.locator(".psd-chart-tip");
  await expect(tip).toHaveCount(0);
  await page.mouse.move(...(await onChart(page, HIGH)));
  await expect(tip).toHaveText(/^4[45]\.\d\d\skHz · −\d+\.\d\sdB$/);
  await page.mouse.move(...(await onChart(page, 80_000)));
  await expect(tip).toHaveText(/^(79|80)\.\d\d\skHz/);
  await page.mouse.move(400, 300);
  await expect(tip).toHaveCount(0);
});

test.describe("on a phone", () => {
  test.use({ hasTouch: true, viewport: { width: 375, height: 812 } });

  test("a double-tap on the chart sets the band", async ({ page }) => {
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    await add(page, "two-tones.wav");
    await page.getByRole("button", { name: "Info" }).tap();
    await page.locator(".right-sidebar .sidebar-tab-dropdown").tap();
    await page.locator(".sidebar-tab-option", { hasText: /^Power spectrum$/ }).first().tap();
    await expect(row(page, "45.0")).toBeVisible({ timeout: 30_000 });
    const [x, y] = await onChart(page, HIGH);
    await page.touchscreen.tap(x, y);
    await page.waitForTimeout(600);
    expect((await snap(page)).hfrOn).toBe(false);
    await page.touchscreen.tap(x, y);
    await page.touchscreen.tap(x + 3, y);
    await expectBandAround(page, HIGH, "PitchShift");
  });
});
