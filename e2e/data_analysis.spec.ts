import { test, expect, type Locator, type Page } from "@playwright/test";

/**
 * The Data analysis tab's bit charts, firmware rows, zero counts and peak
 * counts (src/components/file_sidebar/analysis.rs; the wording and the counting
 * are in oversample-core/src/data_report.rs and bit_charts.rs).
 *
 * - "Samples below zero" shows them in their own chart, merged with the
 *   others, or flipped. The choice stays after a reload.
 * - In every view an unused top bit is grey, not red, and its text says that its
 *   value is by definition. A tap shows the text, because touch screens have no
 *   tooltips.
 * - "Flipped" is off for 32-bit float.
 * - The number of samples at exactly zero is always there, also when it is 0.
 * - "Firmware signature" answers in a word, with the true reason in the details.
 * - The Peak row's details and the Clipping row count the same samples.
 * - "Copy report" says the same as the panel.
 *
 * The recordings are made here: noise within 900 steps of zero, so the 5 bits
 * under the sign bit of a 16-bit sample are unused.
 */
type Sound = { rate: number; samples: number[]; float?: boolean };

/** Whole numbers from -900 to 900 but 0, the same in every run. */
function noise(n: number): number[] {
  let x = 1;
  return Array.from({ length: n }, () => {
    x = (Math.imul(x, 1664525) + 1013904223) >>> 0;
    const v = ((x >>> 16) % 900) + 1;
    return x & 0x8000 ? v : -v;
  });
}

function wav({ rate, samples, float = false }: Sound): Buffer {
  const bytes = float ? 4 : 2;
  const b = Buffer.alloc(44 + samples.length * bytes);
  b.write("RIFF", 0);
  b.writeUInt32LE(b.length - 8, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(float ? 3 : 1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(rate, 24);
  b.writeUInt32LE(rate * bytes, 28);
  b.writeUInt16LE(bytes, 32);
  b.writeUInt16LE(bytes * 8, 34);
  b.write("data", 36);
  b.writeUInt32LE(samples.length * bytes, 40);
  samples.forEach((s, i) => {
    if (float) b.writeFloatLE(s / 32768 / 3, 44 + i * 4);
    else b.writeInt16LE(s, 44 + i * 2);
  });
  return b;
}

const snap = (page: Page): Promise<{ currentFile: string | null }> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => { currentFile: string | null } }).__oversample_test());

async function openFile(page: Page, name: string, sound: Sound) {
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer: wav(sound) });
  await expect.poll(async () => (await snap(page)).currentFile, { timeout: 30_000 }).toBe(name);
}

async function openTab(page: Page) {
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  await tabs.click();
  await page.locator(".sidebar-tab-option", { hasText: "Data analysis" }).dispatchEvent("mousedown");
}

async function start(page: Page, name: string, sound: Sound) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await openFile(page, name, sound);
  await openTab(page);
}

const group = (page: Page, title: string) =>
  page.locator(".data-analysis .setting-group").filter({
    has: page.locator(".setting-group-title", { hasText: new RegExp(`^${title}$`, "i") }),
  });
const row = (page: Page, title: string, label: string) =>
  group(page, title).locator(".da-row").filter({ has: page.locator(".da-label", { hasText: new RegExp(`^${label}$`) }) });
const headers = (page: Page) => page.locator(".bit-charts .bit-sign-header");
const cell = (chart: Locator, label: string) =>
  chart.locator(".bit-cell").filter({ has: chart.page().locator(".bit-label", { hasText: new RegExp(`^${label}$`) }) });
const chart = (page: Page, n: number) => page.locator(".bit-charts .bit-grid").nth(n);
const choice = (page: Page, name: string) => page.locator(".bit-view-choice button", { hasText: name });

/** 2 s at 48 kHz, with the first 4,800 samples (5%) at zero. */
function withZeros(): Sound {
  const samples = noise(96_000);
  samples.fill(0, 0, 4_800);
  return { rate: 48_000, samples };
}

test("the bit charts have three views, and the choice stays after a reload", async ({ page }) => {
  await start(page, "zeros.wav", withZeros());
  const sign = row(page, "Sample values", "Above and below zero");
  await expect(sign.locator(".da-value")).toHaveText(/^\d\d\.\d% above, \d\d\.\d% below, 5\.0% exactly zero$/, {
    timeout: 30_000,
  });

  // Two charts, without the samples at zero.
  await expect(headers(page)).toHaveText([
    /^Above zero: 4\d,\d{3} samples$/,
    /^Below zero: 4\d,\d{3} samples$/,
    "Exactly zero: 4,800 samples, in neither chart",
  ]);
  await expect(choice(page, "Separate")).toHaveAttribute("aria-pressed", "true");
  for (const [n, percent] of [
    [0, "0%"],
    [1, "100%"],
  ] as const) {
    for (const bit of ["14", "13", "12", "11", "10"]) {
      const unused = cell(chart(page, n), bit);
      await expect(unused).toHaveClass("bit-cell unused");
      await expect(unused.locator(".bit-value")).toHaveText(percent);
      await expect(unused).toHaveAttribute("title", /by definition/);
    }
    await expect(cell(chart(page, n), "9")).toHaveClass("bit-cell used");
    await expect(cell(chart(page, n), "0")).toHaveClass("bit-cell used");
  }

  // One chart: an unused top bit is 1 as often as the sign bit.
  await choice(page, "Merged").click();
  await expect(headers(page)).toHaveText(["All 96,000 samples", "Exactly zero: 4,800 samples, counted in the chart"]);
  const share = await cell(chart(page, 0), "S").locator(".bit-value").innerText();
  expect(share).toMatch(/^4\d%$/);
  await expect(cell(chart(page, 0), "14").locator(".bit-value")).toHaveText(share);

  // Flipped: 0% whatever the sign.
  const buttons = await page.locator(".bit-view-choice").boundingBox();
  await choice(page, "Flipped").click();
  await expect(headers(page).first()).toHaveText("All 96,000 samples, below zero flipped");
  await expect(cell(chart(page, 0), "14").locator(".bit-value")).toHaveText("0%");
  await expect(cell(chart(page, 0), "14")).toHaveClass("bit-cell unused");
  await expect(cell(chart(page, 0), "S").locator(".bit-value")).toHaveText(share);
  expect(await page.locator(".bit-view-choice").boundingBox()).toEqual(buttons);

  await page.reload();
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  // No sample at zero: the count is still there.
  await openFile(page, "none.wav", { rate: 48_000, samples: noise(96_000) });
  await openTab(page);
  await expect(choice(page, "Flipped")).toHaveAttribute("aria-pressed", "true", { timeout: 30_000 });
  await expect(sign.locator(".da-value")).toHaveText(/, 0% exactly zero$/);
  await expect(headers(page).last()).toHaveText("Exactly zero: 0 samples");
});

test("32-bit float has no flipped view and no red exponent bits", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("oversample_bit_charts", "flipped"));
  await start(page, "float.wav", { rate: 48_000, samples: noise(96_000), float: true });
  await expect(headers(page)).toHaveText(["All 96,000 samples", "Exactly zero: 0 samples"], { timeout: 30_000 });
  await expect(choice(page, "Merged")).toHaveAttribute("aria-pressed", "true");
  const flipped = choice(page, "Flipped");
  await expect(flipped).toHaveAttribute("aria-disabled", "true");
  await expect(flipped).toHaveAttribute("title", /Not needed for 32-bit float/);
  await flipped.click({ force: true });
  await expect(choice(page, "Merged")).toHaveAttribute("aria-pressed", "true");
  for (const bit of ["E7", "E6", "E5", "E4", "E3", "E2", "E1", "E0"]) {
    await expect(cell(chart(page, 0), bit)).toHaveClass(/^bit-cell (unused|used)$/);
  }
  await expect(page.locator(".data-analysis")).not.toContainText("two's complement");
  // The stored choice is kept for files that have the view.
  expect(await page.evaluate(() => localStorage.getItem("oversample_bit_charts"))).toBe("flipped");
});

test("firmware rows answer in a word and keep the reason in the details", async ({ page }) => {
  await start(page, "rate.wav", { rate: 375_000, samples: noise(80_000).map((v) => v * 20) });
  const title = "Firmware signature";
  const pip = row(page, title, "Pipistrelle");
  await expect(pip.locator(".da-value")).toHaveText("Not applicable", { timeout: 30_000 });
  await expect(pip.locator("summary")).not.toContainText("384");
  await pip.locator("summary").click();
  await expect(pip.locator(".da-detail")).toContainText(
    /The test needs a sample rate within 1% of 384\skHz. This file's sample rate is 375\skHz./,
  );
  const moth = row(page, title, "AudioMoth");
  await expect(moth.locator(".da-value")).toHaveText("No match");
  await expect(page.locator(".data-analysis")).not.toContainText("app's list");
});

test("the peak's counts and the clipping row cover the whole file, and are copied", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  // 35 s, clipped only after the first 30 s, which some other tests read.
  const samples = noise(35 * 48_000);
  samples.fill(32_767, 32 * 48_000, 32 * 48_000 + 70);
  samples.fill(-32_768, 33 * 48_000, 33 * 48_000 + 30);
  await start(page, "late.wav", { rate: 48_000, samples });
  await expect(row(page, "Level", "Clipping").locator(".da-value")).toHaveText("100 samples at full scale", {
    timeout: 45_000,
  });
  // The bar says which part it is. Only a group of another part repeats it.
  await expect(page.locator(".part-facts")).toHaveText(/^Auto\s\u00b7 35\.0s$/);
  await expect(group(page, "Level").locator(".da-group-note")).toHaveCount(0);
  await expect(row(page, "Level", "Clipping")).toHaveClass(/da-warning/);
  const peak = row(page, "Level", "Peak");
  await peak.locator("summary").click();
  await expect(peak.locator(".da-numbers")).toContainText("Lowest sample\u22121.0000 of full scale, in 30 samples");
  await expect(peak.locator(".da-numbers")).toContainText("Highest sample+1.0000 of full scale, in 70 samples");

  await choice(page, "Merged").click();
  await expect(headers(page).first()).toHaveText("All 1,680,000 samples");
  await page.locator(".copy-report-btn").click();
  const text = () => page.evaluate(() => navigator.clipboard.readText());
  await expect.poll(text).toContain("Highest sample: +1.0000 of full scale, in 70 samples");
  const copied = await text();
  for (const shown of await headers(page).allInnerTexts()) expect(copied).toContain(shown);
  expect(copied).toContain("Samples: 1,680,000");
  expect(copied).toMatch(/Pipistrelle: Not applicable\n\s+The test needs a sample rate within 1%/);
  const s = await cell(chart(page, 0), "S").locator(".bit-value").innerText();
  expect(copied).toContain(`S ${s}, 14 ${s}, `);
});

test.describe("on a phone", () => {
  test.use({ hasTouch: true, viewport: { width: 375, height: 812 } });

  test("a tap on a bit shows its figures", async ({ page }) => {
    await start(page, "tap.wav", withZeros());
    const unused = cell(chart(page, 1), "14");
    await expect(unused).toBeVisible({ timeout: 30_000 });
    await unused.scrollIntoViewIfNeeded();
    await unused.tap();
    await expect(page.locator(".off-bubble.shown")).toContainText(
      "An unused top bit is 0 in samples above zero and 1 in samples below zero, by definition (two's complement).",
    );
  });

  test("a tap on Flipped says why it is off for 32-bit float", async ({ page }) => {
    await start(page, "float.wav", { rate: 48_000, samples: noise(96_000), float: true });
    const flipped = choice(page, "Flipped");
    await expect(flipped).toHaveAttribute("aria-disabled", "true", { timeout: 30_000 });
    await flipped.scrollIntoViewIfNeeded();
    await flipped.tap({ force: true });
    await expect(page.locator(".off-bubble.shown")).toContainText(
      "Not needed for 32-bit float, which stores the sign separately.",
    );
  });
});
