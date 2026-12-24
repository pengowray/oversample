import { test, expect, type Locator, type Page } from "@playwright/test";
import { heard, installAudioTap } from "./tone";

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
  gainDb: number;
  hfrBandLo: number;
  hfrBandHi: number;
  hfrBandMark: number | null;
  playheadTime: number;
  selection: { timeStart: number; timeEnd: number } | null;
  partKind: string | null;
  partStart: number | null;
  hetFreq: number;
  hetCutoff: number;
  streamAutoGain: { baseDb: number } | null;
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

/** 16-bit mono: the samples of `at(seconds)`, up to 32767. */
function wav(seconds: number, at: (t: number) => number): Buffer {
  const n = Math.round(RATE * seconds);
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
  for (let i = 0; i < n; i++) b.writeInt16LE(Math.round(at(i / RATE)), 44 + i * 2);
  return b;
}

const tone = (hz: number, t: number) => Math.sin(2 * Math.PI * hz * t);

/**
 * 12 s of two tones, the high one 6 dB under the low one. The first 6 s can be
 * made quieter.
 */
const twoToneWav = (high = HIGH, firstHalf = 1) =>
  wav(12, (t) => (t < 6 ? firstHalf : 1) * (8_000 * tone(LOW, t) + 4_000 * tone(high, t)));

/**
 * 12 ms calls from 80 to 30 kHz, 4 a second, loudest at 69 and at 45 kHz. The
 * pulse finder measures them against the noise between them.
 */
const callsWav = () => {
  let seed = 1;
  const noise = () => ((seed = (seed * 16_807) % 2_147_483_647) / 2_147_483_647 - 0.5) * 16;
  return wav(4, (t) => {
    const u = (t % 0.25) - 0.1;
    if (u < 0 || u > 0.012) return noise();
    const khz = 80 - (50 * u) / 0.012;
    const near = (top: number) => Math.exp(-(((khz - top) / 4) ** 2));
    const fade = Math.min(1, u / 0.0005, (0.012 - u) / 0.0005);
    const phase = 2 * Math.PI * (80_000 * u - (25_000 / 0.012) * u * u);
    return 12_000 * fade * (0.25 + near(69) + near(45)) * Math.sin(phase) + noise();
  });
};

const rows = (page: Page) => page.locator(".psd-peak-row");
const row = (page: Page, khz: string) =>
  rows(page).filter({ has: page.locator(".psd-peak-freq", { hasText: new RegExp(`^${khz}$`) }) });
const button = (r: Locator) => r.locator(".psd-listen-btn");
/** The two tones' rows as text, without the rounding noise below them. */
const table = async (page: Page) => (await rows(page).allInnerTexts()).slice(0, 2);

async function add(page: Page, name: string, wav = twoToneWav()) {
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer: wav });
  await expect.poll(async () => (await snap(page)).currentFile).toBe(name);
}

async function open(page: Page, wav = twoToneWav(), khz = "45.0"): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await add(page, "two-tones.wav", wav);
  await page.getByRole("button", { name: "Info" }).click();
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: /^Power spectrum$/ }).first().click();
  await expect(row(page, khz)).toBeVisible({ timeout: 30_000 });
  return errors;
}

const hfr = (page: Page) => page.locator(".hfr-switch .switch-btn-top");
const pass = (page: Page) => page.locator(".pass-switch .switch-btn-top");
const file = (page: Page, name: string) => page.locator(".file-item", { hasText: name }).first();
/** "Peak kHz": Auto, All, Part or Band. */
const range = (page: Page, name: string) =>
  page.getByRole("group", { name: "Peak kHz" }).getByRole("button", { name, exact: true });

/** Presses a row's button again, too late to be a double-click's second press. */
async function pressesAgain(page: Page, b: Locator) {
  await page.waitForTimeout(500);
  await b.click();
}

/** Turns HFR on with its own switch, and waits for the band the app gives it. */
async function turnsHfrOn(page: Page) {
  await hfr(page).click();
  await expect.poll(async () => (await snap(page)).hfrBandHi).toBe(96_000);
  return hearing(page);
}

/** Chooses a species in the bat book, or with `add` adds it or takes it off. */
async function species(page: Page, name: string, add = false) {
  await page.locator(".bat-book-switch .switch-btn-value").click();
  await page.locator(".bb-search").fill(name);
  const found = page.locator(".bb-menu .bb-row", { hasText: name }).first();
  await found.click({ modifiers: add ? ["Control"] : [] });
  if (add) {
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
  }
  await expect(page.locator(".bb-menu")).toHaveCount(0);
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

  // Worked out again, the spectrum still has both peaks: "Peak kHz: Auto"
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
  await turnsHfrOn(page);
  await page.locator(".mode-radio-btn", { hasText: "TE" }).first().click();
  const own = await hearing(page);
  expect(own.playbackMode).toBe("TimeExpansion");
  // "Auto" searches HFR's band, "All" every frequency.
  await expect(row(page, "6.0")).toHaveCount(0);
  await range(page, "All").click();
  const low = button(row(page, "6.0"));
  await low.click();
  await expectBandAround(page, LOW, "TimeExpansion");
  await high.click();
  await expectBandAround(page, HIGH, "TimeExpansion");
  await expect(high).toHaveAttribute("title", /^Set HFR band back to 16\S*96\skHz$/);
  // "Auto" searches the band HFR had before, 16-96 kHz.
  await range(page, "Auto").click();
  await expect(row(page, "6.0")).toHaveCount(0);
  await expect(row(page, "45.0")).toHaveClass(/\bchosen\b/);
  await pressesAgain(page, high);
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

/** Drags a selection over nearly all frequencies of a part of the view. */
async function select(page: Page, from: number, to: number) {
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  const main = (await page.locator(".main-view .chart-stage > canvas").boundingBox())!;
  await page.mouse.move(main.x + main.width * from, main.y + main.height * 0.2);
  await page.mouse.down();
  await page.mouse.move(main.x + main.width * to, main.y + main.height * 0.99, { steps: 6 });
  await page.mouse.up();
  await expect.poll(async () => (await snap(page)).selection).not.toBe(null);
  return (await snap(page)).selection!;
}

/** Presses Play. Every time it is seen on, it is inside these seconds. */
async function expectPlays(page: Page, from: number, to: number) {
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
  expect(Math.min(...seen)).toBeGreaterThanOrEqual(from - 0.01);
  expect(Math.max(...seen)).toBeLessThanOrEqual(to + 0.01);
  expect((await snap(page)).isPlaying).toBe(false);
}

test("with a selection, Play still plays that selection after a peak is chosen", async ({ page }) => {
  await open(page);
  const { timeStart, timeEnd } = await select(page, 0.5, 0.7);
  expect(timeStart).toBeGreaterThan(0);

  await expect(page.locator(".part-name")).toHaveText(/^Selection/);
  await expect(row(page, "45.0")).toBeVisible();
  await button(row(page, "45.0")).click();
  await expectBandAround(page, HIGH, "PitchShift");
  await expectPlays(page, timeStart, timeEnd);
  expect((await snap(page)).hfrBandMark).toBe(HIGH);
});

test("a selection made after a peak was chosen is what Play plays at the next peak", async ({ page }) => {
  await open(page);
  const start = await hearing(page);
  await button(row(page, "6.0")).click();
  await expectBandAround(page, LOW, "Normal");
  const { timeStart, timeEnd } = await select(page, 0.5, 0.7);
  await expect(page.locator(".part-name")).toHaveText(/^Selection/);
  await expect(row(page, "45.0")).toBeVisible();
  await button(row(page, "45.0")).click();
  await expectBandAround(page, HIGH, "PitchShift");
  await expectPlays(page, timeStart, timeEnd);
  // Also after the peak is left.
  await button(row(page, "45.0")).click();
  await expect.poll(() => hearing(page)).toEqual(start);
  await expectPlays(page, timeStart, timeEnd);
});

test("a peak that is not in the table has a row below the others that puts everything back", async ({ page }) => {
  // The table has the 8 highest peaks: not the tone at 81 kHz.
  const loud = [18, 21, 24, 27, 30, 33, 36, 39].map((khz) => khz * 1_000);
  const sound = wav(4, (t) => loud.reduce((sum, hz) => sum + 2_000 * tone(hz, t), 200 * tone(81_000, t)));
  await open(page, sound, "39.0");
  const own = await turnsHfrOn(page);
  await expect(rows(page)).toHaveCount(8);
  const top = async (r: Locator) => (await r.boundingBox())!.y;
  const [first, eighth] = [await top(rows(page).first()), await top(rows(page).nth(7))];

  await page.mouse.dblclick(...(await onChart(page, 80_000)));
  await expectBandAround(page, 81_000, "PitchShift");
  await expect(rows(page)).toHaveCount(9);
  const last = rows(page).last();
  await expect(last.locator(".psd-peak-freq")).toHaveText("81.0");
  await expect(last).toHaveClass(/\bchosen\b/);
  await expect(button(last)).toHaveAttribute("aria-pressed", "true");
  await expect(button(last)).toHaveAttribute("title", /^Set HFR band back to 16\S*96\skHz$/);
  // The other rows have not moved.
  expect(await top(rows(page).first())).toBe(first);
  expect(await top(rows(page).nth(7))).toBe(eighth);

  await button(last).click();
  await expect.poll(() => hearing(page)).toEqual(own);
  await expect(rows(page)).toHaveCount(8);
  await expect(page.locator(".psd-peak-row.chosen")).toHaveCount(0);
});

test("a peak chosen in one part of the recording can be left in another part", async ({ page }) => {
  // 45 kHz in the first second, then 60 kHz.
  await open(page, wav(12, (t) => 4_000 * tone(t < 1 ? HIGH : 60_000, t)));
  expect((await select(page, 0.1, 0.3)).timeEnd).toBeLessThan(1);
  await expect(row(page, "60.0")).toHaveCount(0);
  await button(row(page, "45.0")).click();
  await expectBandAround(page, HIGH, "PitchShift");
  expect((await select(page, 0.6, 0.9)).timeStart).toBeGreaterThan(1);
  await expect(row(page, "60.0")).toBeVisible();
  const last = rows(page).last();
  await expect(last.locator(".psd-peak-freq")).toHaveText("45.0");
  await expect(button(last)).toHaveAttribute("title", "Turn HFR off");
  await button(last).click();
  await expect.poll(async () => (await snap(page)).hfrOn).toBe(false);
  await expect(page.locator(".psd-peak-row.chosen")).toHaveCount(0);
});

test("with a pulse as the part, the next pulse has the peaks outside the chosen one's band too", async ({ page }) => {
  await open(page, callsWav());
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: "Pulse" }).click();
  await expect.poll(async () => (await snap(page)).partKind, { timeout: 30_000 }).toBe("Pulse");
  const near = (khz: string) =>
    rows(page).filter({ has: page.locator(".psd-peak-freq", { hasText: new RegExp(`^(${khz})\\.\\d$`) }) });
  const second = near("67|68|69|70");
  const low = near("43|44|45|46");
  await expect(second).toHaveCount(1);
  await button(low).click();
  await expect.poll(async () => (await snap(page)).hfrOn).toBe(true);
  expect((await snap(page)).hfrBandHi).toBeLessThan(55_000);

  const { partStart } = await snap(page);
  await page.locator('.part-step[title="Next pulse"]').click();
  await expect.poll(async () => (await snap(page)).partStart).toBeGreaterThan(partStart!);
  await expect(page.locator(".part-result")).not.toHaveClass(/\bold\b/);
  await expect(second).toHaveCount(1);
  await expect(low).toHaveCount(1);
});

test("peaks are looked for in the HFR band also in HET, and the bar has the part's kHz only when they count", async ({
  page,
}) => {
  await open(page, twoToneWav(69_000), "69.0");
  await page.locator(".mode-radio-btn", { hasText: "HET" }).first().click();
  await expect.poll(async () => (await snap(page)).hfrBandHi).toBe(96_000);
  for (const choice of ["Band", "Auto"]) {
    await range(page, choice).click();
    await expect(row(page, "6.0")).toHaveCount(0);
    await expect(row(page, "69.0")).toBeVisible();
  }

  await select(page, 0.5, 0.7);
  const facts = page.locator(".part-facts");
  await expect(facts).toHaveText(/kHz$/);
  for (const choice of ["All", "Band"]) {
    await range(page, choice).click();
    await expect(facts).not.toHaveText(/kHz/);
  }
  await range(page, "Part").click();
  await expect(facts).toHaveText(/kHz$/);
});

test("a peak that can be heard is played at 1:1 when HFR is on in the mode it starts in", async ({ page }) => {
  await open(page);
  await range(page, "All").click();
  const low = button(row(page, "6.0"));
  const own = await turnsHfrOn(page);
  expect(own.playbackMode).toBe("PitchShift");
  await low.click();
  await expectBandAround(page, LOW, "Normal");
  await pressesAgain(page, low);
  await expect.poll(() => hearing(page)).toEqual(own);

  // The same after HFR has been off, which keeps the mode for the next time.
  await hfr(page).click();
  await expect.poll(async () => (await snap(page)).hfrOn).toBe(false);
  expect(await turnsHfrOn(page)).toEqual(own);
  await pressesAgain(page, low);
  await expectBandAround(page, LOW, "Normal");
  await pressesAgain(page, low);
  await expect.poll(() => hearing(page)).toEqual(own);

  // A mode the user chooses is kept, also after a peak that was heard at 1:1
  // with HFR off before.
  await page.locator(".mode-radio-btn", { hasText: "TE" }).first().click();
  await hfr(page).click();
  await pressesAgain(page, low);
  await expectBandAround(page, LOW, "Normal");
  await pressesAgain(page, low);
  await expect.poll(async () => (await snap(page)).hfrOn).toBe(false);
  expect((await turnsHfrOn(page)).playbackMode).toBe("TimeExpansion");
  await pressesAgain(page, low);
  await expectBandAround(page, LOW, "TimeExpansion");
});

test("PASS that is Off is on only at the peak", async ({ page }) => {
  await open(page);
  await turnsHfrOn(page);
  await pass(page).click();
  await expect(pass(page)).toHaveAttribute("aria-checked", "false");
  await hfr(page).click();
  await button(row(page, "6.0")).click();
  await expectBandAround(page, LOW, "Normal");
  await expect(pass(page)).toHaveAttribute("aria-checked", "true");

  // Another file has no peak chosen.
  await add(page, "other.wav");
  await expect.poll(async () => (await snap(page)).hfrBandMark).toBe(null);
  await expect(pass(page)).toHaveAttribute("aria-checked", "false");
  await file(page, "two-tones.wav").click();
  await expectBandAround(page, LOW, "Normal");
  await expect(pass(page)).toHaveAttribute("aria-checked", "true");

  // A scene opened and closed.
  await page.locator(".scenes-btn").click();
  await page.locator(".scene-menu").getByRole("button", { name: "Save these settings as a scene", exact: true }).click();
  await expect(page.locator(".scene-name-field")).toBeFocused();
  await page.keyboard.press("Enter");
  const bar = page.locator(".scene-bar");
  await expect(bar).toBeVisible();
  await page.waitForTimeout(500);
  await bar.getByRole("button", { name: "Close scene", exact: true }).click();
  await expect(bar).toHaveCount(0);
  await page.waitForTimeout(500);
  await expectBandAround(page, LOW, "Normal");
  await expect(pass(page)).toHaveAttribute("aria-checked", "true");

  // The user's own PASS is still Off.
  await button(row(page, "6.0")).click();
  await expect.poll(async () => (await snap(page)).hfrOn).toBe(false);
  await turnsHfrOn(page);
  await expect(pass(page)).toHaveAttribute("aria-checked", "false");
});

test("with HFR left on and PASS Off, a low peak is played at 1:1 with PASS on", async ({ page }) => {
  await open(page);
  await range(page, "All").click();
  const low = button(row(page, "6.0"));
  const own = await turnsHfrOn(page);
  expect(own.playbackMode).toBe("PitchShift");
  await pass(page).click();
  await expect(pass(page)).toHaveAttribute("aria-checked", "false");
  await low.click();
  await expectBandAround(page, LOW, "Normal");
  await expect(pass(page)).toHaveAttribute("aria-checked", "true");

  await pressesAgain(page, low);
  await expect.poll(() => hearing(page)).toEqual(own);
  await expect(pass(page)).toHaveAttribute("aria-checked", "false");
  // Also the next time.
  await hfr(page).click();
  await expect.poll(async () => (await snap(page)).hfrOn).toBe(false);
  expect(await turnsHfrOn(page)).toEqual(own);
  await expect(pass(page)).toHaveAttribute("aria-checked", "false");
});

test("leaving a peak goes back to the mode the user chose since, in another file", async ({ page }) => {
  test.setTimeout(120_000);
  await open(page);
  await range(page, "All").click();
  const low = button(row(page, "6.0"));
  const own = await turnsHfrOn(page);
  expect(own.playbackMode).toBe("PitchShift");
  await low.click();
  await expectBandAround(page, LOW, "Normal");

  await add(page, "other.wav");
  await expect.poll(async () => (await snap(page)).playbackMode).toBe("PitchShift");
  await page.locator(".mode-radio-btn", { hasText: "HET" }).first().click();
  await hfr(page).click();
  await expect.poll(async () => (await snap(page)).hfrOn).toBe(false);
  await pressesAgain(page, low);
  await expectBandAround(page, LOW, "Normal");

  await file(page, "two-tones.wav").click();
  await expect.poll(async () => (await snap(page)).currentFile).toBe("two-tones.wav");
  await expectBandAround(page, LOW, "Normal");
  await expect(low).toBeVisible();
  await pressesAgain(page, low);
  await expect.poll(() => hearing(page)).toEqual({ ...own, playbackMode: "Heterodyne" });
});

test("1:1 as a second mode is still there after it has played", async ({ page }) => {
  await open(page);
  await turnsHfrOn(page);
  const extra = page.locator(".play-mode-extra");
  await page.locator(".mode-radio-btn", { hasText: "1:1" }).first().click({ modifiers: ["Control"] });
  await expect(extra).toHaveText(/1:1/);
  await extra.click();
  await expect.poll(async () => (await snap(page)).isPlaying).toBe(true);
  await expect.poll(() => hearing(page)).toMatchObject({ hfrOn: false, playbackMode: "Normal" });
  await expect(extra).toHaveText(/PS/);
  await page.locator(".play-main-btn").first().click();
  await expect.poll(async () => (await snap(page)).isPlaying).toBe(false);
  await expect.poll(() => hearing(page)).toMatchObject({ hfrOn: true, playbackMode: "Normal" });
  await expect(extra).toHaveText(/PS/);
});

test("in a scene at 1:1 with HFR on, HFR comes back at 1:1", async ({ page }) => {
  await open(page);
  await turnsHfrOn(page);
  await page.locator(".mode-radio-btn", { hasText: "1:1" }).first().click();
  const saved = await hearing(page);
  expect(saved).toMatchObject({ hfrOn: true, playbackMode: "Normal" });
  await page.locator(".scenes-btn").click();
  await page.locator(".scene-menu").getByRole("button", { name: "Save these settings as a scene", exact: true }).click();
  await expect(page.locator(".scene-name-field")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.locator(".scene-bar")).toBeVisible();
  // Longer than the rounds of write, wait and check in scenes/apply.rs.
  await page.waitForTimeout(500);
  await hfr(page).click();
  await expect.poll(async () => (await snap(page)).hfrOn).toBe(false);
  await hfr(page).click();
  await expect.poll(() => hearing(page)).toEqual(saved);
});

test("the gains with HFR on and off are not mixed up by a species and a peak", async ({ page }) => {
  test.setTimeout(120_000);
  await open(page);
  const gain = async () => {
    const { hfrOn, gainDb } = await snap(page);
    return { hfrOn, gainDb };
  };
  const off = { hfrOn: false, gainDb: 12 };
  const on = { hfrOn: true, gainDb: 0 };
  await page.locator(".gain-switch .switch-btn-value").click();
  await page.locator('.layer-panel input[type="range"][max="60"]').fill("12");
  await page.keyboard.press("Escape");
  await expect.poll(gain).toEqual(off);
  const [low, high] = [button(row(page, "6.0")), button(row(page, "45.0"))];

  // The peak turns HFR on, and taking the species off turns it off.
  await low.click();
  await expect.poll(gain).toEqual(on);
  await species(page, "Hoary Bat");
  await range(page, "All").click();
  await high.click();
  await expectBandAround(page, HIGH, "PitchShift");
  await species(page, "Hoary Bat", true);
  await pressesAgain(page, high);
  await expect.poll(gain).toEqual(off);

  // The same, with the peak left first.
  await pressesAgain(page, low);
  await species(page, "Hoary Bat");
  await pressesAgain(page, high);
  await expectBandAround(page, HIGH, "PitchShift");
  await pressesAgain(page, high);
  await expect.poll(async () => (await snap(page)).hfrBandMark).toBe(null);
  await expect.poll(gain).toEqual(on);
  await species(page, "Hoary Bat", true);
  await expect.poll(gain).toEqual(off);

  // The species turns HFR on, and the switch turns it off.
  await species(page, "Hoary Bat");
  await expect.poll(gain).toEqual(on);
  await hfr(page).click();
  await expect.poll(gain).toEqual(off);
});

test("the mode does not change while an edge of the band is dragged", async ({ page }) => {
  await open(page);
  await button(row(page, "6.0")).click();
  await expectBandAround(page, LOW, "Normal");
  const strip = (await page.locator(".band-gutter canvas").first().boundingBox())!;
  const x = strip.x + strip.width - 5;
  const y = (hz: number) => strip.y + strip.height * (1 - hz / (RATE / 2));
  await page.keyboard.down("Shift");
  await page.mouse.move(x, y(12_000));
  await page.mouse.down();
  await page.mouse.move(x, y(50_000), { steps: 5 });
  await expect.poll(async () => (await snap(page)).hfrBandHi).toBeGreaterThan(45_000);
  // Longer than the Effects take that follow the band.
  await page.waitForTimeout(200);
  expect(await hearing(page)).toMatchObject({ playbackMode: "Normal", hfrBandMark: LOW });
  await page.mouse.up();
  await page.keyboard.up("Shift");
  await expect.poll(async () => (await snap(page)).playbackMode).toBe("PitchShift");
  expect((await snap(page)).hfrBandMark).toBe(LOW);
});

test("a species chosen or taken off at a peak is not mixed up with the band from before", async ({ page }) => {
  await open(page);
  const start = await hearing(page);
  const high = button(row(page, "45.0"));
  await species(page, "Hoary Bat");
  await expect.poll(async () => (await snap(page)).hfrOn).toBe(true);
  const first = await hearing(page);
  await range(page, "All").click();
  await high.click();
  await expectBandAround(page, HIGH, "PitchShift");

  // Another species: its band is what the next peak is left for.
  await species(page, "Serotine");
  await expect.poll(async () => (await snap(page)).hfrBandMark).toBe(null);
  const second = await hearing(page);
  expect(second).not.toEqual(first);
  await pressesAgain(page, high);
  await expectBandAround(page, HIGH, "PitchShift");
  await pressesAgain(page, high);
  await expect.poll(() => hearing(page)).toEqual(second);

  // Taken off at the peak, it leaves nothing to go back to: HFR was on for
  // the species only.
  await pressesAgain(page, high);
  await expectBandAround(page, HIGH, "PitchShift");
  await species(page, "Serotine", true);
  await expectBandAround(page, HIGH, "PitchShift");
  await expect(high).toHaveAttribute("title", "Turn HFR off");
  await pressesAgain(page, high);
  await expect.poll(() => hearing(page)).toEqual(start);
  await page.waitForTimeout(200);
  expect(await hearing(page)).toEqual(start);
});

test("the chart shows the frequency and level under the pointer", async ({ page }) => {
  await open(page);
  const tip = page.locator(".psd-chart-tip");
  await expect(tip).toHaveCount(0);
  await page.mouse.move(...(await onChart(page, HIGH)));
  await expect(tip).toHaveText(/^4[45]\.\d\d\skHz · −\d+\.\d\sdB$/);
  await page.mouse.move(...(await onChart(page, 80_000)));
  await expect(tip).toHaveText(/^(79|80)\.\d\d\skHz/);

  // All of it can be read, wherever the pointer is.
  const stage = (await page.locator(".psd-chart-stage").boundingBox())!;
  for (let x = 0; x < stage.width; x += 6) {
    await page.mouse.move(stage.x + x, stage.y + 100);
    const box = (await tip.boundingBox())!;
    expect(box.x, `at ${x} px`).toBeGreaterThanOrEqual(stage.x - 0.5);
    expect(box.x + box.width, `at ${x} px`).toBeLessThanOrEqual(stage.x + stage.width + 0.5);
  }
  await page.mouse.move(400, 300);
  await expect(tip).toHaveCount(0);
});

test("a double-click on a row's button sets the band once", async ({ page }) => {
  await open(page);
  await button(row(page, "45.0")).dblclick();
  await expectBandAround(page, HIGH, "PitchShift");
  await page.waitForTimeout(500);
  await expectBandAround(page, HIGH, "PitchShift");
  // Two separate presses still turn it on and off, also with the keyboard.
  await button(row(page, "45.0")).click();
  await expect.poll(async () => (await snap(page)).hfrOn).toBe(false);
  await button(row(page, "45.0")).focus();
  await page.keyboard.press("Enter");
  await expectBandAround(page, HIGH, "PitchShift");
  await page.keyboard.press("Enter");
  await expect.poll(async () => (await snap(page)).hfrOn).toBe(false);
});

test("1:1, chosen for a low peak, is not left on for the next file", async ({ page }) => {
  await open(page);
  const mode = async () => {
    const { hfrOn, playbackMode, hfrBandLo, hfrBandHi, hfrBandMark } = await snap(page);
    return [hfrOn, playbackMode, hfrBandLo, hfrBandHi, hfrBandMark];
  };
  await button(row(page, "6.0")).click();
  await expectBandAround(page, LOW, "Normal");

  // HFR stays on, with the next file's own band and the usual mode.
  await add(page, "other.wav");
  await expect.poll(mode).toEqual([true, "PitchShift", 16_000, 96_000, null]);
  await file(page, "two-tones.wav").click();
  await expectBandAround(page, LOW, "Normal");

  // The same with HFR turned off and on by its own switch.
  await hfr(page).click();
  await expect.poll(async () => (await snap(page)).hfrOn).toBe(false);
  await hfr(page).click();
  await expectBandAround(page, LOW, "Normal");
  await hfr(page).click();
  await file(page, "other.wav").click();
  await expect.poll(async () => (await snap(page)).currentFile).toBe("other.wav");
  await hfr(page).click();
  await expect.poll(mode).toEqual([true, "PitchShift", 16_000, 96_000, null]);

  // A mode that the user chooses at the peak is kept.
  await file(page, "two-tones.wav").click();
  await expectBandAround(page, LOW, "Normal");
  await page.locator(".mode-radio-btn", { hasText: "TE" }).first().click();
  await file(page, "other.wav").click();
  await expect.poll(mode).toEqual([true, "TimeExpansion", 16_000, 96_000, null]);
});

test("a scene saved at a low peak keeps 1:1, and the next file does not get it", async ({ page }) => {
  await open(page);
  await button(row(page, "6.0")).click();
  await expectBandAround(page, LOW, "Normal");
  const bar = page.locator(".scene-bar");
  await page.locator(".scenes-btn").click();
  await page.locator(".scene-menu").getByRole("button", { name: "Save these settings as a scene", exact: true }).click();
  await expect(page.locator(".scene-name-field")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(bar).toBeVisible();
  // Longer than the rounds of write, wait and check in scenes/apply.rs.
  await page.waitForTimeout(500);
  await expectBandAround(page, LOW, "Normal");
  await bar.getByRole("button", { name: "Close scene", exact: true }).click();
  await expect(bar).toHaveCount(0);
  await page.waitForTimeout(500);
  await expectBandAround(page, LOW, "Normal");

  await add(page, "other.wav");
  await expect.poll(async () => (await snap(page)).playbackMode).toBe("PitchShift");
  expect((await snap(page)).hfrBandMark).toBeNull();
});

test("the last file's peaks go when another file is opened", async ({ page }) => {
  await open(page);
  await add(page, "other.wav", twoToneWav(30_000));
  await expect(row(page, "30.0")).toBeVisible({ timeout: 30_000 });

  // Each frame in which the table has the other file's peak.
  await page.evaluate(() => {
    const read = (window as unknown as { __oversample_test: () => Snap }).__oversample_test;
    const w = window as any;
    w.__old = 0;
    const look = () => {
      const old = [...document.querySelectorAll(".psd-peak-freq")].some((f) => f.textContent === "30.0");
      if (old && read().currentFile === "two-tones.wav") w.__old += 1;
      requestAnimationFrame(look);
    };
    look();
  });
  await page.locator(".file-item", { hasText: "two-tones.wav" }).first().click();
  await expect(row(page, "45.0")).toBeVisible({ timeout: 30_000 });
  expect(await page.evaluate(() => (window as any).__old)).toBe(0);
  await button(row(page, "45.0")).click();
  await expectBandAround(page, HIGH, "PitchShift");
});

test.describe("what is played", () => {
  test("HET is tuned beside the peak, so a steady tone is heard", async ({ page }) => {
    await page.addInitScript(installAudioTap);
    await open(page);
    await page.locator(".mode-radio-btn", { hasText: "HET" }).first().click();
    await expect.poll(async () => (await snap(page)).playbackMode).toBe("Heterodyne");
    // HET turns HFR on. The row of the peak below its band goes, and the others
    // move up.
    await expect(row(page, "6.0")).toHaveCount(0);
    await button(row(page, "45.0")).click();
    await expectBandAround(page, HIGH, "Heterodyne");
    await expect.poll(async () => (await snap(page)).hetFreq).toBe(HIGH - 1_000);
    expect((await snap(page)).hetCutoff).toBeGreaterThanOrEqual(1_500);
    const tone = await heard(page);
    expect(tone.hz).toBeGreaterThan(950);
    expect(tone.hz).toBeLessThan(1_050);
    // Half of the tone's 4000 / 32768.
    expect(tone.peak).toBeGreaterThan(0.05);
  });

  test("Peak gain from DSP is measured on the selection that plays", async ({ page }) => {
    await open(page, twoToneWav(HIGH, 0.25));
    const { timeEnd } = await select(page, 0.7, 0.8);
    expect(timeEnd, "in the quiet half").toBeLessThan(6);
    await expect(page.locator(".part-name")).toHaveText(/^Selection/);
    await button(row(page, "45.0")).click();
    await expectBandAround(page, HIGH, "PitchShift");

    const settings = page.getByTitle("Gain settings");
    await settings.click();
    await page.getByRole("button", { name: "Peak \u2014 Normalize to peak" }).click();
    await settings.click();
    await page.locator(".peak-src-btn", { hasText: "DSP" }).click();
    await expect(page.locator(".peak-source-status")).toHaveCount(0);
    await page.keyboard.press("Escape");
    await page.locator(".play-main-btn").first().click();
    await expect.poll(async () => (await snap(page)).streamAutoGain).not.toBe(null);
    // The tone there is 1000 / 32768, -30.3 dBFS, so Peak adds 27.3 dB. In the
    // loud half it would add 15.3 dB.
    const gain = (await snap(page)).streamAutoGain!.baseDb;
    expect(gain).toBeGreaterThan(24);
    expect(gain).toBeLessThan(31);
  });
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
