import { test, expect, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";
import {
  LEFT,
  RIGHT,
  V3_FILE,
  annotations,
  chButton,
  choose,
  expectSpecies,
  openV3,
  starts,
  status,
  wav,
  type Hook,
} from "./fake_classifier";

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
  await expect(set.locator(".kept-set-made")).toHaveText(/^Made \d{1,2} [A-Z][a-z]{2} \d{4}, \d\d:\d\d$/);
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
    /^Replaces the 7 annotations kept on \d{1,2} [A-Z][a-z]{2} \d{4} at \d\d:\d\d, including any you edited\. Undo with (Ctrl|Cmd)\+Z\.$/,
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
  // The two Regenerate buttons say which value each uses.
  await expect(set.locator(".kept-set-regenerate")).toHaveText(`Regenerate with 16${NBSP}kHz`);
  await expect(set.locator(".kept-set-regenerate-tab")).toHaveText(`Regenerate with 20${NBSP}kHz`);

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

test("Regenerate with the tab's setting makes the set with it, and the buttons go back to one", async ({ page }) => {
  test.setTimeout(120_000);
  await openBursts(page);
  await keepFromMenu(page);
  await expect(page.getByText("7 annotations kept.")).toBeVisible();
  await page.locator(".cd-in-force").click();
  const threshold = page.locator('.cd-settings input[aria-label="Threshold"]');
  await threshold.fill("13");
  await threshold.dispatchEvent("change");

  await openTab(page, "Annotations");
  const set = keptSet(page);
  await expect(set.locator(".kept-set-differs")).toHaveText(`Threshold is now 13${NBSP}dB in the Call detection tab`);
  const tab = set.locator(".kept-set-regenerate-tab");
  await expect(tab).toHaveText(`Regenerate with 13${NBSP}dB`);
  await expect(set.locator(".kept-set-regenerate")).toHaveText(`Regenerate with 12${NBSP}dB`);
  await tab.click();
  await expect(page.getByText(/^7 annotations regenerated\. 7 earlier annotations removed\./)).toBeVisible({
    timeout: 30_000,
  });
  await expect(set.locator(".kept-set-summary")).toContainText(`Threshold 13${NBSP}dB`);
  await expect(set.locator(".kept-set-differs")).toHaveCount(0);
  await expect(set.locator(".kept-set-regenerate-tab")).toHaveCount(0);
  await expect(set.locator(".kept-set-regenerate")).toHaveText("Regenerate");
});

test.describe("on a touch screen", () => {
  test.use({ hasTouch: true });

  test("the undo hint names the menu, not a keyboard shortcut", async ({ page }) => {
    test.setTimeout(90_000);
    expect(await page.evaluate(() => matchMedia("(pointer: coarse)").matches)).toBe(true);
    await openBursts(page);
    await keepFromMenu(page);
    await openTab(page, "Annotations");
    await keptSet(page).locator(".kept-set-remove").click();
    await expect(page.getByText("7 annotations removed. Undo is in the … menu.")).toBeVisible();
    // The … menu is the toolbar's, and its Undo puts the set back.
    await page.locator(".toolbar-overflow-btn").tap();
    const undo = page.locator(".toolbar-overflow-item", { hasText: "Undo" });
    await expect(undo).toBeEnabled();
    await undo.tap();
    await expect(keptSet(page).locator(".kept-set-count")).toHaveText("7 annotations");
  });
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
  await field.fill("10");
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

test("what is typed in the Time expansion field is kept when the Info panel is built again", async ({ page }) => {
  test.setTimeout(90_000);
  // The Info panel is built again when the file list changes: here when the
  // overview finishes, about 2 s after the file opens. That set the field's
  // value again and moved the caret after the selected text.
  let overviewDone = false;
  page.on("console", (m) => {
    if (m.text().startsWith("Background overview complete")) overviewDone = true;
  });
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, "bursts.wav", burstWav());
  await openTab(page, "Info");
  const field = page.locator(".te-factor-input");
  await expect(field).toHaveValue("1");
  await field.focus();
  await field.selectText();
  expect(overviewDone).toBe(false);
  await expect.poll(() => overviewDone, { timeout: 30_000 }).toBe(true);
  await page.waitForTimeout(300);
  await page.keyboard.type("10");
  await expect(field).toHaveValue("10");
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

// ── Classifiers ─────────────────────────────────────────────────────────

/** The six-channel recording of fake_classifier.ts. */
let classifierDir = "";
const sixWav = () => path.join(classifierDir, "six.wav");

test.describe("a classifier set", () => {
  test.beforeAll(() => {
    classifierDir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-keep-classifier-"));
    fs.writeFileSync(sixWav(), wav([null, null, null, null, LEFT, RIGHT], 0x3f));
  });
  test.afterAll(() => fs.rmSync(classifierDir, { recursive: true, force: true }));

  /** The labels of the set tagged `auto=<id>`, in order. */
  const setAnnotations = async (page: Page, id: string) =>
    (await annotations(page)).filter(([, tags]) => tags.includes(`auto=${id}`)).map(([label]) => label);

  const chosenComplete = async (page: Page) =>
    (await status(page)).results.filter((r) => r.chosen).map((r) => r.complete);

  /** Open the recording with the stand-in worker, analyse surround left with
   * BirdNET+ V3.0 and keep its results. Returns what the worker was asked. */
  async function keepLeft(page: Page, waitMs = 0): Promise<string[]> {
    const asked = await openV3(page, sixWav(), true, waitMs);
    await choose(page, "Surround left");
    await openTab(page, "Call detection");
    await expect(page.locator(".cd-method-name")).toHaveText("BirdNET+ V3.0");
    await expectSpecies(page, "left");
    await expect.poll(() => chosenComplete(page), { timeout: 60_000 }).toEqual([true]);
    await keepFromMenu(page);
    await expect(page.getByText(/^\d+ annotations? kept\./)).toBeVisible();
    return asked;
  }

  test("Regenerate runs on the set's channels and leaves the tab's results and run alone", async ({ page }) => {
    test.setTimeout(180_000);
    const asked = await keepLeft(page);
    const kept = await setAnnotations(page, "birdnet-v3");
    expect(kept.length).toBeGreaterThan(0);
    // The tab now shows surround right.
    await choose(page, "Surround right");
    await expectSpecies(page, "right");
    await expect.poll(() => chosenComplete(page), { timeout: 60_000 }).toEqual([true]);
    // And a Step of 1 s for its next Analyse.
    await page.locator(".cd-gear").click();
    await page.getByRole("button", { name: "Step 1 s", exact: true }).click();
    await page.locator(".cd-gear").click();
    const before = await status(page);
    const askedBefore = asked.length;

    await openTab(page, "Annotations");
    const set = keptSet(page, "birdnet-v3");
    await expect(set.locator(".kept-set-summary")).toContainText("Step 3 s");
    await set.locator(".kept-set-regenerate").click();
    await expect(page.getByText(/annotations? regenerated\./)).toBeVisible({ timeout: 60_000 });
    // Surround left's species again, at the set's step, not the tab's.
    expect(await setAnnotations(page, "birdnet-v3")).toEqual(kept);
    await expect(set.locator(".kept-set-summary")).toContainText("Step 3 s");
    // A worker of its own ran it; the tab's run was not cancelled.
    expect(asked.slice(askedBefore)).toContain("start");
    expect(asked.slice(askedBefore)).not.toContain("cancel");
    expect(await status(page)).toEqual(before);
    // The tab's settings are as they were.
    await expect(chButton(page)).toHaveAttribute("title", "Channels: Surround right");
    await openTab(page, "Call detection");
    await expect(page.locator(".cd-method-name")).toHaveText("BirdNET+ V3.0");
    await expectSpecies(page, "right");
    await page.locator(".cd-gear").click();
    await expect(page.getByRole("button", { name: "Step 1 s", exact: true })).toHaveAttribute("aria-pressed", "true");
  });

  /** Start a Regenerate of the kept surround-left set, and while it runs,
   * choose surround right in the Call detection tab, which starts the tab's
   * own run. Ends with the Annotations tab open. */
  async function regenerateWhileTabRuns(page: Page, asked: string[]) {
    const n = starts(asked);
    await openTab(page, "Annotations");
    const set = keptSet(page, "birdnet-v3");
    await set.locator(".kept-set-regenerate").click();
    await expect(set.locator(".kept-set-progress")).toContainText("Regenerating");
    await expect.poll(() => starts(asked)).toBe(n + 1);
    await openTab(page, "Call detection");
    await choose(page, "Surround right");
    await expect.poll(() => starts(asked)).toBe(n + 2);
    await openTab(page, "Annotations");
    await expect(set.locator(".kept-set-progress")).toBeVisible();
    return set;
  }

  test("a Regenerate and the tab's run at the same time both finish", async ({ page }) => {
    test.setTimeout(180_000);
    const asked = await keepLeft(page, 1000);
    const kept = await setAnnotations(page, "birdnet-v3");
    await regenerateWhileTabRuns(page, asked);
    await expect(page.getByText(/annotations? regenerated\./)).toBeVisible({ timeout: 90_000 });
    expect(await setAnnotations(page, "birdnet-v3")).toEqual(kept);
    // (The tab's worker is sent a Cancel when its new run starts, for its
    // run before; that is not counted here.)
    await expect.poll(() => chosenComplete(page), { timeout: 90_000 }).toEqual([true]);
    await openTab(page, "Call detection");
    await expectSpecies(page, "right");
  });

  test("cancelling a Regenerate leaves the tab's run going", async ({ page }) => {
    test.setTimeout(180_000);
    const asked = await keepLeft(page, 1000);
    const kept = await setAnnotations(page, "birdnet-v3");
    const set = await regenerateWhileTabRuns(page, asked);
    await set.locator(".kept-set-progress").getByRole("button", { name: "Cancel" }).click();
    await expect(set.locator(".kept-set-progress")).toHaveCount(0);
    await expect.poll(() => chosenComplete(page), { timeout: 90_000 }).toEqual([true]);
    expect(await setAnnotations(page, "birdnet-v3")).toEqual(kept);
    await openTab(page, "Call detection");
    await expectSpecies(page, "right");
  });

  test("a model not on this device is named, and nothing is started", async ({ page }) => {
    test.setTimeout(180_000);
    const asked = await keepLeft(page);
    await page.evaluate(async (name) => {
      const root = await navigator.storage.getDirectory();
      const models = await root.getDirectoryHandle("oversample-models");
      await models.removeEntry(name);
      (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.refresh();
    }, V3_FILE);
    await openTab(page, "Annotations");
    const set = keptSet(page, "birdnet-v3");
    await expect(set.locator(".kept-set-cannot")).toHaveText(
      "Can't regenerate: the BirdNET+ V3.0 model is not on this device. Download it in the Call detection tab.",
    );
    await expect(set.locator(".kept-set-regenerate")).toHaveCount(0);
    const n = starts(asked);
    await page.waitForTimeout(500);
    expect(starts(asked)).toBe(n);
    expect((await status(page)).downloads.join(" ")).not.toContain("Downloading");
  });

  test("Cancel stops a Regenerate and the set stays as it was", async ({ page }) => {
    test.setTimeout(180_000);
    const asked = await keepLeft(page, 3000);
    const kept = await setAnnotations(page, "birdnet-v3");
    const before = await status(page);
    const n = starts(asked);
    await openTab(page, "Annotations");
    const set = keptSet(page, "birdnet-v3");
    await set.locator(".kept-set-regenerate").click();
    const progress = set.locator(".kept-set-progress");
    await expect(progress).toContainText("Regenerating");
    await expect.poll(() => starts(asked)).toBe(n + 1);
    await progress.getByRole("button", { name: "Cancel" }).click();
    await expect(progress).toHaveCount(0);
    await expect(set.locator(".kept-set-regenerate")).toBeVisible();
    await page.waitForTimeout(4000);
    expect(await setAnnotations(page, "birdnet-v3")).toEqual(kept);
    await expect(page.getByText(/regenerated\./)).toHaveCount(0);
    expect(await status(page)).toEqual(before);
  });
});
