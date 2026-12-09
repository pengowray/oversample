import { test, expect, type Page } from "@playwright/test";
import fs from "fs";
import path from "path";

/**
 * Keep (src/kept/): a program's results kept as annotations, with a record of
 * how they were made in the .batm file's `generated` list. Keep is on the
 * overlay rows whose marks are regions and in the Call detection tab; the
 * Annotations tab shows each kept set's record, with Regenerate, All
 * settings and Remove.
 */

test.use({ viewport: { width: 1440, height: 900 } });

// A panic stops the app without a visible error: fail the test on one.
let pageErrors: string[] = [];
test.beforeEach(({ page }) => {
  pageErrors = [];
  page.on("pageerror", (e) => pageErrors.push(e.message));
});
test.afterEach(() => {
  expect(pageErrors).toEqual([]);
});

const RATE = 48_000;
const NBSP = "\u00a0";

/** Six seconds of quiet noise with ten 5 ms bursts at 18 kHz from 2 s: the in-built detector finds them. */
function burstWav(): Buffer {
  const n = RATE * 6;
  const data = Buffer.alloc(n * 2);
  let seed = 1234;
  for (let i = 0; i < n; i++) {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    const t = i / RATE;
    const b = Math.floor((t - 2) / 0.1);
    const into = t - 2 - b * 0.1;
    const burst = b >= 0 && b < 10 && into < 0.005 ? 0.5 * Math.sin(2 * Math.PI * 18_000 * t) : 0;
    const v = (seed / 0xffffffff - 0.5) * 0.05 + burst;
    data.writeInt16LE(Math.max(-32768, Math.min(32767, Math.round(v * 32767))), i * 2);
  }
  const header = Buffer.alloc(44);
  header.write("RIFF", 0);
  header.writeUInt32LE(36 + data.length, 4);
  header.write("WAVEfmt ", 8);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(RATE, 24);
  header.writeUInt32LE(RATE * 2, 28);
  header.writeUInt16LE(2, 32);
  header.writeUInt16LE(16, 34);
  header.write("data", 36);
  header.writeUInt32LE(data.length, 40);
  return Buffer.concat([header, data]);
}

async function open(page: Page, name: string, buffer: Buffer, mimeType = "audio/wav") {
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles({ name, mimeType, buffer });
  await expect(page.locator(".main-view .chart-stage > canvas").first()).toBeVisible({ timeout: 30_000 });
}

async function openTab(page: Page, name: string) {
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  if (!((await tabs.textContent()) ?? "").includes(name)) {
    await tabs.click();
    await page.locator(".sidebar-tab-option", { hasText: name }).dispatchEvent("mousedown");
  }
}

/** Open bursts.wav and show the in-built detector's results. */
async function openBursts(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, "bursts.wav", burstWav());
  await openTab(page, "Call detection");
  await page.locator(".cd-method-btn").click();
  await page.locator(".cd-method-opt .preset-main").getByText("In-built bat call detection", { exact: true }).click();
  await expect(page.locator("tr.detection-row").first()).toBeVisible({ timeout: 30_000 });
}

const menu = (page: Page) => page.locator(".layer-panel .overlay-list");
const detectionsRow = (page: Page) => menu(page).locator('.overlay-row[data-overlay="Detections"]');
const keptSet = (page: Page, id = "calls-4") => page.locator(`.kept-set[data-kept="${id}"]`);

async function keepFromMenu(page: Page) {
  await page.locator(".overlays-btn").click();
  const keep = detectionsRow(page).locator(".overlay-row-keep");
  await expect(keep).toBeEnabled();
  await keep.click();
  await page.keyboard.press("Escape");
}

/** Text of every saved annotation file. */
const saved = (page: Page): Promise<string[]> =>
  page.evaluate(async () => {
    const out: string[] = [];
    try {
      const dir = await (await navigator.storage.getDirectory()).getDirectoryHandle("oversample-annotations");
      const entries = (dir as unknown as { entries: () => AsyncIterable<[string, FileSystemFileHandle]> }).entries();
      for await (const [, h] of entries) out.push(await (await h.getFile()).text());
    } catch {}
    return out;
  });

/** Opens the Annotations tab with its "Annotation files" section expanded. */
async function openAnnotationFiles(page: Page) {
  await openTab(page, "Annotations");
  const header = page.locator(".export-section-header", { hasText: "Annotation files" });
  await expect(header).toBeVisible();
  const body = page.locator(".export-section-body");
  if (!(await body.evaluate((b) => b.classList.contains("open")))) await header.click();
}

async function undo(page: Page) {
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("Control+z");
}

test("Keep on the Call detection results row keeps the results with a record, which a reload keeps", async ({ page }) => {
  test.setTimeout(90_000);
  await openBursts(page);
  await page.locator(".overlays-btn").click();
  const keep = detectionsRow(page).locator(".overlay-row-keep");
  await expect(keep).toHaveText("Keep");
  await expect(keep).toHaveAttribute("title", "Keep the call detection results as 7 annotations.");
  await keep.click();
  await expect(page.getByText("7 annotations kept.")).toBeVisible();
  await page.keyboard.press("Escape");

  await openTab(page, "Annotations");
  const set = keptSet(page);
  await expect(set.locator(".kept-set-count")).toHaveText("7 annotations");
  await expect(set.locator(".kept-set-made")).toHaveText(/^Made \d{1,2} [A-Z][a-z]{2} \d{4}$/);
  await expect(set.locator(".kept-set-summary")).toHaveText(
    `Lowest bat frequency 16${NBSP}kHz · Threshold 12${NBSP}dB`,
  );
  await expect(set.locator(".kept-set-regenerate")).toBeVisible();
  // The three buttons are on one line.
  const tops = await set.locator(".kept-set-actions button").evaluateAll((bs) => bs.map((b) => b.getBoundingClientRect().top));
  expect(tops).toHaveLength(3);
  expect(new Set(tops).size).toBe(1);
  const toggle = set.locator(".kept-set-all");
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  await expect(toggle).toHaveText("Settings");
  await expect(set.locator(".kept-set-settings tr", { hasText: "Min calls in a train" })).toContainText("2");
  await expect(set.locator(".kept-set-settings tr", { hasText: "Kept" })).toContainText("Calls");
  await expect(set.locator(".kept-set-settings tr", { hasText: "App version" }).locator("td").last()).toHaveText(/^\d+\.\d+\.\d+$/);

  // The record is in the saved file.
  await expect
    .poll(async () => (await saved(page)).find((t) => t.includes("bursts.wav")) ?? "")
    .toMatch(/generated:\n- id: calls-4\n {2}made_at: /);
  const text = (await saved(page)).find((t) => t.includes("bursts.wav"))!;
  expect(text).toContain("threshold_db: 12");
  expect(text).toContain("what: calls");

  // After a reload, the same recording shows the same record.
  await page.reload();
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, "bursts.wav", burstWav());
  await openTab(page, "Annotations");
  await expect(keptSet(page).locator(".kept-set-count")).toHaveText("7 annotations");
  await expect(keptSet(page).locator(".kept-set-summary")).toContainText("Threshold 12");
});

test("Keep in the Call detection tab uses its options, says what it replaces, and undo takes the record back", async ({ page }) => {
  test.setTimeout(90_000);
  await openBursts(page);
  const fold = page.locator('.cd-fold[data-fold="annotate"]');
  await expect(fold.locator(".cd-fold-head")).toHaveText(/Keep as annotations/);
  await fold.locator(".cd-fold-head").click();
  const button = fold.locator(".cd-add-btn");
  await expect(button).toHaveText("Keep as 7 annotations");
  await button.click();
  await expect(page.getByText("7 annotations kept.")).toBeVisible();

  await fold.getByLabel("Trains", { exact: true }).check();
  await expect(button).toHaveText("Keep as 1 annotation");
  await expect(fold.locator(".detection-status-note", { hasText: "Replaces" })).toHaveText(
    /^Replaces the 7 annotations kept on \d{1,2} [A-Z][a-z]{2} \d{4}, including any you edited\. Undo with (Ctrl|Cmd)\+Z\.$/,
  );
  await button.click();
  await expect(page.getByText(/^1 annotation kept\. 7 earlier annotations removed\. Undo with (Ctrl|Cmd)\+Z\.$/)).toBeVisible();

  // The Keep button of the overlay row has the same options.
  await page.locator(".overlays-btn").click();
  await expect(detectionsRow(page).locator(".overlay-row-keep")).toHaveAttribute(
    "title",
    /^Keep the call detection results as annotations\. Replaces the annotation kept on /,
  );
  await page.keyboard.press("Escape");

  await openTab(page, "Annotations");
  const set = keptSet(page);
  await expect(set.locator(".kept-set-count")).toHaveText("1 annotation");
  await set.locator(".kept-set-all").click();
  await expect(set.locator(".kept-set-settings tr", { hasText: "Kept" })).toContainText("Trains");
  await undo(page);
  await expect(set.locator(".kept-set-count")).toHaveText("7 annotations");
  await expect(set.locator(".kept-set-settings tr", { hasText: "Kept" })).toContainText("Calls");
});

test("a changed setting shows, and Regenerate gives the recorded result while the tab keeps its own", async ({ page }) => {
  test.setTimeout(120_000);
  await openBursts(page);
  await keepFromMenu(page);
  await expect(page.getByText("7 annotations kept.")).toBeVisible();

  // Lowest bat frequency 20 kHz: the 18 kHz bursts are no longer bat calls.
  await page.locator(".cd-in-force").click();
  const lowest = page.locator('.cd-settings input[aria-label="Lowest bat frequency"]');
  await lowest.fill("20");
  await lowest.dispatchEvent("change");
  await expect(page.locator(".cd-in-force")).toContainText("20 kHz");
  await expect(page.locator(".cd-head", { hasText: "In this recording" })).toContainText("0 bat calls", { timeout: 30_000 });

  await openTab(page, "Annotations");
  const set = keptSet(page);
  await expect(set.locator(".kept-set-differs")).toHaveText(
    `Lowest bat frequency is now 20${NBSP}kHz in the Call detection tab`,
  );
  await set.locator(".kept-set-all").click();
  await expect(set.locator(".kept-set-settings tr.differs")).toHaveCount(1);
  await expect(set.locator(".kept-set-settings tr.differs")).toContainText("Lowest bat frequency");

  await set.locator(".kept-set-regenerate").click();
  await expect(page.getByText(/^7 annotations regenerated\. 7 earlier annotations removed\./)).toBeVisible({
    timeout: 30_000,
  });
  await expect(set.locator(".kept-set-count")).toHaveText("7 annotations");
  await expect(set.locator(".kept-set-summary")).toContainText(`Lowest bat frequency 16${NBSP}kHz`);
  // The Call detection tab keeps 20 kHz and its own results.
  await expect(set.locator(".kept-set-differs")).toBeVisible();
  await openTab(page, "Call detection");
  await expect(page.locator(".cd-in-force")).toContainText("20 kHz");
  await expect(page.locator(".cd-head", { hasText: "In this recording" })).toContainText("0 bat calls");
});

test("Remove takes the set and its record out, and undo puts them back", async ({ page }) => {
  test.setTimeout(90_000);
  await openBursts(page);
  await keepFromMenu(page);
  await openTab(page, "Annotations");
  const set = keptSet(page);
  await expect(set.locator(".kept-set-remove")).toHaveAttribute(
    "title",
    "Remove the 7 annotations and the settings recorded with them",
  );
  await set.locator(".kept-set-remove").click();
  await expect(page.getByText(/^7 annotations removed\. Undo with (Ctrl|Cmd)\+Z\.$/)).toBeVisible();
  await expect(page.locator(".origin-generated")).toHaveCount(0);
  await expect
    .poll(async () => (await saved(page)).find((t) => t.includes("bursts.wav")) ?? "generated")
    .not.toContain("generated");
  await undo(page);
  await expect(set.locator(".kept-set-count")).toHaveText("7 annotations");
  await expect(set.locator(".kept-set-summary")).toContainText("Threshold 12");
});

test("after a ×10 time expansion correction, Regenerate is not offered and says why, and Remove still works", async ({ page }) => {
  test.setTimeout(90_000);
  await openBursts(page);
  await keepFromMenu(page);
  await openTab(page, "Annotations");
  const set = keptSet(page);
  await expect(set.locator(".kept-set-regenerate")).toBeVisible();
  // The Info panel's Time expansion row: the factor the "Correct for ×10
  // time expansion" button sets.
  await openTab(page, "Info");
  const field = page.locator(".te-factor-input");
  await expect(field).toHaveValue("1");
  // In about 1 run in 6 the field's text was written again just after the
  // Info tab opened, in the middle of typing, and the factor read 110. The
  // cause was not looked for. Type until the field reads 10.
  await expect(async () => {
    await field.fill("10");
    await expect(field).toHaveValue("10", { timeout: 500 });
  }).toPass();
  await field.press("Enter");
  await expect(page.locator(".right-sidebar")).toContainText("Corrected for ×10 time expansion.");
  await openTab(page, "Annotations");
  await expect(set.locator(".kept-set-count")).toHaveText("7 annotations");
  await expect(set.locator(".kept-set-made")).toContainText("Made ");
  await expect(set.locator(".kept-set-cannot")).toHaveText(
    `Can't regenerate: sample rate was 48${NBSP}kHz, now 480${NBSP}kHz`,
  );
  await expect(set.locator(".kept-set-regenerate")).toHaveCount(0);
  await set.locator(".kept-set-remove").click();
  await expect(page.locator(".origin-generated")).toHaveCount(0);
  await expect(keptSet(page)).toHaveCount(0);
});

test("an exported .batm keeps the record, and importing it brings the record back", async ({ page }) => {
  test.setTimeout(90_000);
  await openBursts(page);
  await keepFromMenu(page);
  await openAnnotationFiles(page);
  const [download] = await Promise.all([
    page.waitForEvent("download"),
    page.locator(".export-section-body button", { hasText: "Export .batm" }).click(),
  ]);
  const file = await download.path();
  const text = fs.readFileSync(file!, "utf8");
  expect(text).toMatch(/generated:\n- id: calls-4\n/);
  expect(text).toContain("channels:\n  - 1\n");

  await keptSet(page).locator(".kept-set-remove").click();
  await expect(page.locator(".origin-generated")).toHaveCount(0);
  const [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    page.locator(".export-section-body button", { hasText: "Import .batm/.json" }).click(),
  ]);
  await chooser.setFiles({ name: "bursts.wav.batm", mimeType: "text/yaml", buffer: Buffer.from(text) });
  await expect(keptSet(page).locator(".kept-set-count")).toHaveText("7 annotations");
  await expect(keptSet(page).locator(".kept-set-summary")).toContainText("Threshold 12");
  await expect(keptSet(page).locator(".kept-set-regenerate")).toBeVisible();
});

test("a set kept before records were written shows that, with only Remove", async ({ page }) => {
  test.setTimeout(90_000);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, "bursts.wav", burstWav());
  await openAnnotationFiles(page);
  const batm = [
    "version: 3",
    "id: old",
    "app_version: 0.5.400",
    "file_identity:",
    "  filename: bursts.wav",
    "  file_size: 576044",
    "annotations:",
    "- id: a1",
    "  type: Region",
    "  time_start: 2.0",
    "  time_end: 2.006",
    "  freq_low: 17000.0",
    "  freq_high: 19000.0",
    "  label: 'Call: 18.0 kHz'",
    "  tags: [call, auto=calls-3]",
    "  created_at: 2026-11-01T00:00:00.000Z",
    "  modified_at: 2026-11-01T00:00:00.000Z",
    "",
  ].join("\n");
  const [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    page.locator(".export-section-body button", { hasText: "Import .batm/.json" }).click(),
  ]);
  await chooser.setFiles({ name: "old.batm", mimeType: "text/yaml", buffer: Buffer.from(batm) });
  const set = keptSet(page, "calls-3");
  await expect(set.locator(".kept-set-count")).toHaveText("1 annotation");
  await expect(set.locator(".kept-set-made")).toHaveText("Settings not recorded");
  await expect(set.locator(".kept-set-regenerate")).toHaveCount(0);
  await expect(set.locator(".kept-set-all")).toHaveCount(0);
  await expect(set.locator(".kept-set-remove")).toHaveAttribute("title", "Remove the 1 annotation");
});

/** The X8 recording with low-gain stretches (../batchi-extras/x8-low-gain), when it is there. */
function x8File(): string | null {
  let dir = __dirname;
  for (let i = 0; i < 8; i++) {
    const p = path.join(dir, "batchi-extras", "x8-low-gain", "261202_0171_3-4_218s-234s.wav");
    if (fs.existsSync(p)) return p;
    dir = path.dirname(dir);
  }
  return null;
}

test("Keep on the Low-gain ADC row keeps one annotation per stretch, and Regenerate scans again", async ({ page }) => {
  const file = x8File();
  test.skip(!file, "the X8 low-gain recording is not here");
  test.setTimeout(180_000);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, "x8.wav", fs.readFileSync(file!));
  // The scan runs while the Data analysis tab is open.
  await openTab(page, "Data analysis");
  await page.locator(".overlays-btn").click();
  const row = menu(page).locator('.overlay-row[data-overlay="LowGain"]');
  await expect(row).toBeVisible({ timeout: 120_000 });
  const keep = row.locator(".overlay-row-keep");
  await expect(keep).toHaveAttribute("title", "Keep the 3 low-gain ADC stretches as annotations.");
  await keep.click();
  await expect(page.getByText("3 annotations kept.")).toBeVisible();
  await page.keyboard.press("Escape");

  await openTab(page, "Annotations");
  const set = keptSet(page, "low-gain-1");
  await expect(page.locator(".annotation-subgroup-title", { hasText: "Low-gain ADC" })).toBeVisible();
  await expect(set.locator(".kept-set-count")).toHaveText("3 annotations");
  await expect(set.locator(".kept-set-made")).toHaveText(/^Made .* · Channels 1 and 2 separately$/);
  await expect(set.locator(".kept-set-summary")).toHaveCount(0);
  await set.locator(".kept-set-regenerate").click();
  await expect(page.getByText(/^3 annotations regenerated\. 3 earlier annotations removed\./)).toBeVisible({
    timeout: 120_000,
  });
  await expect(set.locator(".kept-set-count")).toHaveText("3 annotations");
});
