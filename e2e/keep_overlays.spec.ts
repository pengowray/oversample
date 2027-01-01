import { test, expect, type Page } from "@playwright/test";
import { execSync } from "child_process";
import fs from "fs";
import os from "os";
import path from "path";
import {
  fakeWorker,
  LEFT,
  RIGHT,
  V3_BYTES,
  V3_CLASSES,
  V3_CRICKET,
  V3_FILE,
  annotations,
  chButton,
  choose,
  expectSpecies,
  openV3,
  openWithModels,
  starts,
  status,
  storeModels,
  wav,
  type Hook,
  type StoredFile,
  type WorkerOptions,
} from "./fake_classifier";
import { openIn } from "./streamed_util";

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

const menu = (page: Page) => page.locator(".layer-panel .overlay-list").first();
const detectionsRow = (page: Page) => menu(page).locator('.overlay-row[data-overlay="Detections"]');
const keptSet = (page: Page, id = "calls-6") => page.locator(`.kept-set[data-kept="${id}"]`);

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
    .toMatch(/generated:\n- id: calls-6\n {2}made_at: /);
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

/** Where the screenshots for review go. */
const SHOTS = path.join(__dirname, "..", "target", "keep-shots");

test("with two settings changed, the buttons are Regenerate as before and with new settings", async ({ page }) => {
  test.setTimeout(120_000);
  await openBursts(page);
  await keepFromMenu(page);
  await expect(page.getByText("7 annotations kept.")).toBeVisible();
  await page.locator(".cd-in-force").click();
  for (const [label, value] of [
    ["Lowest bat frequency", "20"],
    ["Threshold", "13"],
    ["Min duration", "2"],
  ]) {
    const field = page.locator(`.cd-settings input[aria-label="${label}"]`);
    await field.fill(value);
    await field.dispatchEvent("change");
  }
  await openTab(page, "Annotations");
  const set = keptSet(page);
  await expect(set.locator(".kept-set-differs")).toHaveText("3 settings are now different in the Call detection tab");
  await expect(set.locator(".kept-set-regenerate")).toHaveText("Regenerate as before");
  await expect(set.locator(".kept-set-regenerate-tab")).toHaveText("Regenerate with new settings");
  await expect(set.locator(".kept-set-regenerate-tab")).toHaveAttribute(
    "title",
    "Run call detection again with the Call detection tab's settings and this set's channels, and replace the 7 annotations.",
  );
  await set.locator(".kept-set-all").click();
  await expect(set.locator(".kept-set-settings tr.differs")).toHaveCount(3);
  await page.locator(".right-sidebar").screenshot({ path: path.join(SHOTS, "settings-differ-several.png") });
  await set.locator(".kept-set-regenerate").click();
  await expect(page.getByText(/^7 annotations regenerated\./)).toBeVisible({ timeout: 30_000 });
  await expect(set.locator(".kept-set-summary")).toContainText(`Lowest bat frequency 16${NBSP}kHz`);
});

test("a BattyBirdNET set names each model file, and its region once", async ({ page }) => {
  test.setTimeout(90_000);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, "bursts.wav", burstWav());
  await openAnnotationFiles(page);
  const made = "2026-12-10T01:02:03.000Z";
  const hf = "https://huggingface.co/tphakala/BattyBirdNET-onnx/resolve/f685d7f7de1805ef83f71ffaad7440a8f40b4e10";
  const batm = (region: string, urls: string[]) =>
    [
      "version: 4",
      "id: batty",
      "app_version: 0.5.511",
      "file_identity:",
      "  filename: bursts.wav",
      "  file_size: 576044",
      "annotations:",
      "- id: b1",
      "  type: Region",
      "  time_start: 2.0",
      "  time_end: 3.0",
      "  label: Common Pipistrelle 0.80",
      `  tags: [auto=battybirdnet-${region}]`,
      `  created_at: ${made}`,
      `  modified_at: ${made}`,
      "generated:",
      `- id: battybirdnet-${region}`,
      `  made_at: ${made}`,
      "  app_version: 0.5.511",
      "  sample_rate_hz: 48000",
      "  channels: [1]",
      "  kept: {min_confidence: 0.25, merge_neighbours: true}",
      "  settings:",
      "    method: battybirdnet",
      `    model_urls: [${urls.map((u) => `'${u}'`).join(", ")}]`,
      "    step_s: 0.5625",
      `    region: ${region}`,
      "",
    ].join("\n");
  const importBatm = async (text: string) => {
    const [chooser] = await Promise.all([
      page.waitForEvent("filechooser"),
      page.locator(".export-section-body button", { hasText: "Import .batm/.json" }).click(),
    ]);
    await chooser.setFiles({ name: "bursts.wav.batm", mimeType: "text/yaml", buffer: Buffer.from(text) });
  };
  await importBatm(batm("UK", [`${hf}/birdnet-v2.4-embeddings-fp32.onnx`, `${hf}/fp32/BattyBirdNET-UK-256kHz_fp32.onnx`]));
  const set = keptSet(page, "battybirdnet-UK");
  await expect(set.locator(".kept-set-summary")).toHaveText("Minimum confidence 0.25 · Step 0.5625 s · Region UK");
  await set.locator(".kept-set-all").click();
  const row = (label: string) => set.locator(".kept-set-settings tr").filter({ has: page.getByRole("cell", { name: label, exact: true }) });
  await expect(row("BirdNET V2.4 model")).toContainText("birdnet-v2.4-embeddings-fp32.onnx");
  await expect(row("Bat classifier")).toContainText("BattyBirdNET-UK-256kHz_fp32.onnx");
  await expect(row("Region")).toContainText("UK");
  await expect(row("Model")).toHaveCount(0);
  await page.locator(".right-sidebar").screenshot({ path: path.join(SHOTS, "battybirdnet-settings.png") });

  // All regions: one model file, and the region is "All".
  await set.locator(".kept-set-remove").click();
  await importBatm(batm("all", [`${hf}/birdnet-v2.4-embeddings-fp32.onnx`]));
  const all = keptSet(page, "battybirdnet-all");
  await expect(all.locator(".kept-set-summary")).toHaveText("Minimum confidence 0.25 · Step 0.5625 s · All regions");
  await all.locator(".kept-set-all").click();
  const allRow = (label: string) => all.locator(".kept-set-settings tr").filter({ has: page.getByRole("cell", { name: label, exact: true }) });
  await expect(allRow("Model")).toContainText("birdnet-v2.4-embeddings-fp32.onnx");
  await expect(allRow("Region").locator("td").last()).toHaveText("All");
});

test("a set of an earlier version of Call measurements says why it can't be made again", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, "bursts.wav", burstWav());
  await openAnnotationFiles(page);
  const made = "2026-12-31T01:02:03.000Z";
  const text = [
    "version: 4",
    "id: older",
    "app_version: 0.5.645",
    "file_identity:",
    "  filename: bursts.wav",
    "  file_size: 576044",
    "annotations:",
    "- id: c1",
    "  type: Region",
    "  time_start: 2.0",
    "  time_end: 2.01",
    "  label: FM",
    "  tags: [auto=call-figures-2]",
    `  created_at: ${made}`,
    `  modified_at: ${made}`,
    "generated:",
    "- id: call-figures-2",
    `  made_at: ${made}`,
    "  app_version: 0.5.645",
    "  sample_rate_hz: 48000",
    "  channels: [1]",
    "  kept: {what: calls}",
    "  settings: {}",
    "",
  ].join("\n");
  const [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    page.locator(".export-section-body button", { hasText: "Import .batm/.json" }).click(),
  ]);
  await chooser.setFiles({ name: "bursts.wav.batm", mimeType: "text/yaml", buffer: Buffer.from(text) });
  const set = keptSet(page, "call-figures-2");
  await expect(set).toContainText("Call measurements");
  await expect(set).toContainText(
    "made by an earlier version of Call measurements. Press Keep in the Call measurements tab for a new set.",
  );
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
  expect(text).toMatch(/generated:\n- id: calls-6\n/);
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

/** How often the stand-in worker was asked for `what`. */
const count = (asked: string[], what: string) => asked.filter((a) => a === what).length;

/** Seconds of the recording in the tests of a part, on one channel. */
const PART_SECS = 30;
const partWav = () => wav([LEFT], 4, PART_SECS);

/** The part shown in the bar over the tabs, in seconds. */
const chosenPart = (page: Page): Promise<{ partStart: number; partEnd: number }> =>
  page.evaluate(() => {
    const { partStart, partEnd } = (
      window as unknown as { __oversample_test: () => { partStart: number; partEnd: number } }
    ).__oversample_test();
    return { partStart, partEnd };
  });

async function choosePart(page: Page, name: string) {
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: name }).last().click();
  await expect(page.locator(".part-name")).toHaveText(name);
}

/** The ids in the saved `generated` list of the recording `file`. */
async function savedIds(page: Page, file: string): Promise<string[]> {
  const text = (await saved(page)).find((t) => t.includes(file)) ?? "";
  return [...(text.split("\ngenerated:")[1] ?? "").matchAll(/^- id: (.*)$/gm)].map((m) => m[1]);
}

test.describe("a classifier set", () => {
  test.beforeAll(() => {
    classifierDir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-keep-classifier-"));
    fs.writeFileSync(path.join(classifierDir, "part.wav"), partWav());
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

  test("a set of a part says which, is regenerated from that part, and is replaced by the whole's", async ({ page }) => {
    test.setTimeout(180_000);
    const asked = await openWithModels(
      page,
      path.join(classifierDir, "part.wav"),
      { analyse: true, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, passes: true },
      [{ name: V3_FILE, bytes: V3_BYTES }],
    );
    /** The windows scored so far are `n`, with the reading at the play position,
     * 0 to 3 s, which the open tab asks for. An Analyse does not score it again. */
    const scored = async (n: number) => {
      const read = () => count(asked, "window") + count(asked, "live");
      await expect.poll(read, { timeout: 60_000 }).toBeGreaterThanOrEqual(n);
      await page.waitForTimeout(500);
      expect(read()).toBe(n);
    };
    const analyseRange = async (start: number, end: number) => {
      await page.evaluate(
        ([a, b]) =>
          (
            window as unknown as { __oversample_classifier: { analyseRange: (c: string, a: number, b: number) => boolean } }
          ).__oversample_classifier.analyseRange("birdnet-v3", a, b),
        [start, end],
      );
      await expect.poll(async () => (await status(page)).run, { timeout: 60_000 }).toMatch(/^Done /);
    };
    await analyseRange(6, 12);
    await openTab(page, "Call detection");
    await scored(3);
    await expect(page.locator(".right-sidebar")).toContainText("Results for 6 s of the 30 s recording.");
    await page.locator('.cd-fold[data-fold="annotate"] .cd-fold-head').click();
    await expect(page.locator(".right-sidebar")).toContainText("Keeps only the results of the analysed part.");
    await page.locator(".cd-add-btn").click();
    await expect(page.getByText(/^\d+ annotations? kept\./)).toBeVisible();
    const id = (from: number, to: number) => `birdnet-v3@${from * 192_000}-${to * 192_000}`;
    await expect.poll(() => savedIds(page, "part.wav")).toEqual([id(6, 12)]);
    const kept = await setAnnotations(page, id(6, 12));
    expect(kept.length).toBeGreaterThan(0);

    await openTab(page, "Annotations");
    const set = keptSet(page, id(6, 12));
    // The part is in the heading, with the exact times in its tooltip.
    const heading = page.locator(".annotation-subgroup-title");
    await expect(heading).toHaveText("BirdNET+ V3.0 \u00b7 6s\u201312s");
    await expect(heading).toHaveAttribute("title", "Part of the recording: 6.000s\u201312.000s");
    await expect(set.locator(".kept-set-summary")).toHaveText("Minimum confidence 0.25 \u00b7 Step 3 s");
    const again = set.locator(".kept-set-regenerate");
    await expect(again).toHaveAttribute("title", /^Run BirdNET\+ V3\.0 again on the same part with this set's settings and channels/);
    const before = await status(page);
    await again.click();
    await expect(page.getByText(/annotations? regenerated\./)).toBeVisible({ timeout: 60_000 });
    await scored(5);
    expect(await setAnnotations(page, id(6, 12))).toEqual(kept);
    expect(await savedIds(page, "part.wav")).toEqual([id(6, 12)]);
    expect(await status(page)).toEqual(before);

    // The part after it: one set of both, in place of the first.
    await openTab(page, "Call detection");
    await analyseRange(12, 18);
    await scored(7);
    await expect(page.locator(".right-sidebar")).toContainText(/Replaces the \d+ annotations? kept on /);
    await page.locator(".cd-add-btn").click();
    await expect.poll(() => savedIds(page, "part.wav")).toEqual([id(6, 18)]);
    expect(await setAnnotations(page, id(6, 12))).toEqual([]);

    // The rest of the recording: a plain set, and no window scored again.
    await page.evaluate(() => (window as unknown as { __oversample_classifier: { run: (c: string) => boolean } }).__oversample_classifier.run("birdnet-v3"));
    await expect.poll(() => chosenComplete(page), { timeout: 60_000 }).toEqual([true]);
    // Those of the recording, and the two that Regenerate scored.
    await scored(PART_SECS / 3 + 2);
    await expect(page.locator(".right-sidebar")).not.toContainText("of the 30 s recording");
    await page.locator(".cd-add-btn").click();
    await expect.poll(() => savedIds(page, "part.wav")).toEqual(["birdnet-v3"]);
    expect(await setAnnotations(page, id(6, 18))).toEqual([]);
    expect((await setAnnotations(page, "birdnet-v3")).length).toBeGreaterThan(0);
  });

  test("a stopped part is kept as that part", async ({ page }) => {
    test.setTimeout(120_000);
    await openWithModels(
      page,
      path.join(classifierDir, "part.wav"),
      { analyse: true, waitMs: 1500, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, passes: true },
      [{ name: V3_FILE, bytes: V3_BYTES }],
    );
    type Runs = { analyseRange: (c: string, a: number, b: number) => boolean; cancel: () => void };
    const runs = (from: number, to: number) =>
      page.evaluate(
        ([a, b]) => (window as unknown as { __oversample_classifier: Runs }).__oversample_classifier.analyseRange("birdnet-v3", a, b),
        [from, to],
      );
    const windows = async () => (await status(page)).results[0]?.windows ?? 0;
    const id = (from: number, to: number) => `birdnet-v3@${from * 192_000}-${to * 192_000}`;
    await runs(2, 28);
    await expect.poll(windows, { timeout: 60_000 }).toBeGreaterThan(0);
    await page.evaluate(() => (window as unknown as { __oversample_classifier: Runs }).__oversample_classifier.cancel());
    await expect.poll(async () => (await status(page)).run).toBe("Idle");
    expect(await windows()).toBeLessThan(PART_SECS / 3);
    await openTab(page, "Call detection");
    await page.locator('.cd-fold[data-fold="annotate"] .cd-fold-head').click();
    // Regenerate is offered for it, and scores all of the part.
    await expect(page.locator('.cd-fold[data-fold="annotate"]')).toContainText("The analysis is not complete. Regenerate may find more.");
    await page.locator(".cd-add-btn").click();
    await expect.poll(() => savedIds(page, "part.wav")).toEqual([id(2, 28)]);
    await openTab(page, "Annotations");
    await expect(keptSet(page, id(2, 28)).locator(".kept-set-regenerate")).toBeVisible();
  });

  test("Keep with only the reading at the play position says that it replaces the whole recording's set", async ({ page }) => {
    test.setTimeout(120_000);
    const file = path.join(classifierDir, "part.wav");
    await openWithModels(
      page,
      file,
      { analyse: true, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, passes: true },
      [{ name: V3_FILE, bytes: V3_BYTES }],
    );
    // Analyse starts by itself.
    await openTab(page, "Call detection");
    await expect.poll(() => chosenComplete(page), { timeout: 60_000 }).toEqual([true]);
    const fold = page.locator('.cd-fold[data-fold="annotate"]');
    await fold.locator(".cd-fold-head").click();
    await expect(fold).not.toContainText("not complete");
    await page.locator(".cd-add-btn").click();
    await expect.poll(() => savedIds(page, "part.wav")).toEqual(["birdnet-v3"]);
    const kept = (await setAnnotations(page, "birdnet-v3")).length;
    expect(kept).toBeGreaterThan(1);
    // The same results: nothing is outside them.
    await expect(fold).toContainText(new RegExp(`Replaces the ${kept} annotations kept on [^.]*, including any you edited\\.`));

    // Opened again. The analysis does not get as far as a first window, so only
    // the one at the play position is scored.
    const stuck = { analyse: false, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, passes: true };
    await page.route("**/birdnet-worker_loader.js", (route) =>
      route.fulfill({ contentType: "text/javascript", body: `(${fakeWorker.toString()})(${JSON.stringify(stuck)});` }),
    );
    await page.goto("/");
    await openIn(page, file, null);
    await openTab(page, "Call detection");
    await expect(page.locator(".cd-recording")).toContainText("1 species, 1 window", { timeout: 30_000 });
    await page.locator(".detection-stop-btn").click();
    await expect.poll(async () => (await status(page)).run).toBe("Idle");
    await expect(page.locator(".cd-add-btn")).toHaveText("Keep as 1 annotation");
    await expect(fold).toContainText("including those outside the analysed part and any you edited.");
    await expect(fold).toContainText("The analysis is not complete. Regenerate may find more.");
  });

  test("a part kept beside an earlier one leaves out the window that the earlier one has", async ({ page }) => {
    test.setTimeout(120_000);
    const file = path.join(classifierDir, "part.wav");
    await openWithModels(
      page,
      file,
      { analyse: true, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, passes: true },
      [{ name: V3_FILE, bytes: V3_BYTES }],
    );
    const id = (from: number, to: number) => `birdnet-v3@${from * 192_000}-${to * 192_000}`;
    /** The sets, and the start and end of the annotations of each. */
    const times = async () => {
      const text = (await saved(page)).find((t) => t.includes("part.wav")) ?? "";
      const all = text.split("\ngenerated:")[0].split(/\n- id: /).slice(1);
      const value = (a: string, key: string) => Number(a.match(new RegExp(`\\n {2}${key}: (.*)`))![1]);
      return all.map((a) => [a.match(/auto=([^\s'"]+)/)![1], value(a, "time_start"), value(a, "time_end")]);
    };
    const keep = async (from: number, to: number) => {
      await page.evaluate(
        ([a, b]) =>
          (
            window as unknown as { __oversample_classifier: { analyseRange: (c: string, a: number, b: number) => boolean } }
          ).__oversample_classifier.analyseRange("birdnet-v3", a, b),
        [from, to],
      );
      await expect.poll(async () => (await status(page)).run, { timeout: 60_000 }).toMatch(/^Done /);
      await openTab(page, "Call detection");
      // The fold stays open after a reload.
      const fold = page.locator('.cd-fold[data-fold="annotate"]');
      await expect(fold).toBeVisible();
      if (!(await page.locator(".cd-add-btn").isVisible())) await fold.locator(".cd-fold-head").click();
      await page.locator(".cd-add-btn").click();
      await expect.poll(() => savedIds(page, "part.wav")).toContain(id(from, to));
    };
    // The window from 9 to 12 s has some of both parts.
    await keep(3, 10);
    expect(await times()).toEqual([3, 6, 9].map((t) => [id(3, 10), t, t + 3]));
    // The results are gone after a reload, the annotations are not.
    await page.goto("/");
    await openIn(page, file, null);
    await expect.poll(async () => (await annotations(page)).length).toBe(3);
    await keep(10, 18);
    expect(await times()).toEqual([
      ...[3, 6, 9].map((t) => [id(3, 10), t, t + 3]),
      ...[12, 15].map((t) => [id(10, 18), t, t + 3]),
    ]);
  });

  test("another BattyBirdNET region for a second part scores the first part's windows again", async ({ page }) => {
    test.setTimeout(120_000);
    const labels = (region: string, bytes: number) => ({
      name: `BattyBirdNET-${region}-256kHz_Labels.txt`,
      bytes,
      text: "Barbastella barbastellus_Western Barbastelle\nMyotis daubentonii_Daubenton's Bat\nPipistrellus pipistrellus_Common Pipistrelle\n",
    });
    const asked = await openWithModels(
      page,
      path.join(classifierDir, "part.wav"),
      { analyse: true, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, passes: true },
      [
        { name: "birdnet-v2.4-embeddings-fp32.onnx", bytes: 66_932_350 },
        { name: "BattyBirdNET-UK-256kHz_fp32.onnx", bytes: 82_625 },
        labels("UK", 649),
        { name: "BattyBirdNET-EU-256kHz_fp32.onnx", bytes: 123626 },
        labels("EU", 1081),
      ],
    );
    const analyse = async (region: string, start: number, end: number) => {
      await page.evaluate(
        ([r, a, b]) =>
          (
            window as unknown as { __oversample_classifier: { analyseRange: (c: string, a: number, b: number) => boolean } }
          ).__oversample_classifier.analyseRange(`bats:${r}`, a as number, b as number),
        [region, start, end],
      );
      await expect.poll(async () => (await status(page)).run, { timeout: 60_000 }).toMatch(/^Done /);
    };
    const results = async () => (await status(page)).results as unknown as { region: string; windows: number }[];
    // Windows of 0.5625 s: 5 to 8 have some of 3 to 5 s, and 21 to 24 some of 12 to 14 s.
    await analyse("UK", 3, 5);
    expect(await results()).toMatchObject([{ region: "UK", windows: 4 }]);
    await analyse("EU", 12, 14);
    expect(await results()).toMatchObject([{ region: "EU", windows: 8 }]);
    await expect.poll(() => count(asked, "bat-window")).toBe(8);
    expect(count(asked, "rescore")).toBe(1);
  });

  /** How long the stand-in worker takes over each piece of the recording in the
   * two tests that run a Regenerate and the tab's run at the same time. With
   * 1000 ms the Regenerate could end before the test was back in the
   * Annotations tab. */
  const BOTH_RUN_MS = 5000;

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
    const asked = await keepLeft(page, BOTH_RUN_MS);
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
    const asked = await keepLeft(page, BOTH_RUN_MS);
    const kept = await setAnnotations(page, "birdnet-v3");
    const set = await regenerateWhileTabRuns(page, asked);
    await set.getByRole("button", { name: "Cancel" }).click();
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
    await set.getByRole("button", { name: "Cancel" }).click();
    await expect(progress).toHaveCount(0);
    await expect(set.locator(".kept-set-regenerate")).toBeVisible();
    await page.waitForTimeout(4000);
    expect(await setAnnotations(page, "birdnet-v3")).toEqual(kept);
    await expect(page.getByText(/regenerated\./)).toHaveCount(0);
    expect(await status(page)).toEqual(before);
  });
});

// ── Birds and bats ──────────────────────────────────────────────────────

/** The model files Birds and bats uses on six.wav with the UK's bats, as
 * the catalog has them (oversample-ipc/src/classifier/catalog.rs). Only
 * their sizes are checked when they are read; the labels are read too. */
const COMBINED_FILES: StoredFile[] = [
  { name: V3_FILE, bytes: V3_BYTES },
  { name: "birdbox-just-bird-v2.1.0-demo-fp16.onnx", bytes: 21_150_203 },
  { name: "birdnet-v2.4-embeddings-fp32.onnx", bytes: 66_932_350 },
  { name: "BattyBirdNET-UK-256kHz_fp32.onnx", bytes: 82_625 },
  {
    name: "BattyBirdNET-UK-256kHz_Labels.txt",
    bytes: 649,
    text: "Barbastella barbastellus_Western Barbastelle\nMyotis daubentonii_Daubenton's Bat\nPipistrellus pipistrellus_Common Pipistrelle\n",
  },
];

test.describe("a Birds and bats set", () => {
  let dir = "";
  const six = () => path.join(dir, "six.wav");
  test.beforeAll(() => {
    dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-keep-combined-"));
    fs.writeFileSync(six(), wav([null, null, null, null, LEFT, RIGHT], 0x3f));
  });
  test.afterAll(() => fs.rmSync(dir, { recursive: true, force: true }));

  const runIs = async (page: Page) => (await status(page)).run;

  async function pickMethod(page: Page, name: string) {
    await page.locator(".cd-method-btn").click();
    await page.locator(".cd-method-opt .preset-main").getByText(name, { exact: true }).click();
    await expect(page.locator(".cd-method-name")).toHaveText(name);
  }

  /** Open `file` with Birds and bats already chosen. The method that a session
   * starts with, BirdNET+ V3.0, analyses a recording by itself when its tab
   * is open. */
  async function openCombined(page: Page, file: string, options: WorkerOptions, files: StoredFile[]): Promise<string[]> {
    const asked = await storeModels(page, options, files);
    await page.goto("/");
    await openTab(page, "Call detection");
    await pickMethod(page, "Birds and bats");
    await openIn(page, file, null);
    return asked;
  }

  /** The number on the Keep button, once it has stopped changing. */
  async function settledCount(page: Page): Promise<string> {
    const fold = page.locator('.cd-fold[data-fold="combined-annotate"]');
    await expect(fold).toBeVisible({ timeout: 60_000 });
    if (!(await page.locator(".cd-add-btn").isVisible())) await fold.locator(".cd-fold-head").click();
    let last = "";
    await expect
      .poll(
        async () => {
          const now = (await page.locator(".cd-add-btn").textContent()) ?? "";
          const same = now === last;
          last = now;
          return same;
        },
        { intervals: [1000], timeout: 30_000 },
      )
      .toBe(true);
    return last;
  }

  /** Open six.wav with the stand-in worker and every model on this device,
   * analyse surround left with Birds and bats and the UK's bats, and keep
   * the results with the noise. Returns what the worker was asked. */
  async function keepCombined(page: Page, waitMs = 0): Promise<string[]> {
    const asked = await openWithModels(
      page,
      six(),
      { analyse: true, waitMs, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, boxes: true, extra: V3_CRICKET, passes: true },
      COMBINED_FILES,
    );
    await choose(page, "Surround left");
    await openTab(page, "Call detection");
    await pickMethod(page, "Birds and bats");
    const uk = await page.locator(".detection-region option", { hasText: /^UK:/ }).getAttribute("value");
    await page.locator(".detection-region select").selectOption(uk!);
    await page.locator(".detection-primary-btn", { hasText: "Analyse" }).click();
    await expect.poll(() => runIs(page), { timeout: 90_000 }).toMatch(/^(Idle|Done \d+ Bats)$/);
    await settledCount(page);
    await page.locator('.cd-fold[data-fold="combined-annotate"] input[type="checkbox"]').check();
    await settledCount(page);
    await page.locator(".cd-add-btn").click();
    await expect(page.getByText(/^\d+ annotations? kept\./)).toBeVisible();
    return asked;
  }

  /** The saved Birds and bats annotations: label, times and band. */
  async function savedSet(page: Page): Promise<string[]> {
    const text = (await saved(page)).find((t) => t.includes("six.wav")) ?? "";
    return text
      .split("\ngenerated:")[0]
      .split(/\n- id: /)
      .slice(1)
      .filter((a) => a.includes("auto=birds-and-bats"))
      .map((a) => {
        const v = (k: string) => a.match(new RegExp(`\\n {2}${k}: (.*)`))?.[1] ?? "";
        return `${v("label")} ${v("time_start")}-${v("time_end")} ${v("freq_low")}-${v("freq_high")}`;
      });
  }

  /** The saved record of the Birds and bats set, without when it was made. */
  async function savedRecord(page: Page): Promise<string> {
    const text = (await saved(page)).find((t) => t.includes("six.wav")) ?? "";
    const records = text.split("\ngenerated:")[1] ?? "";
    const mine = records.split(/\n- /).find((r) => r.includes("id: birds-and-bats")) ?? "";
    return mine
      .split("\n")
      .filter((l) => !/made_at:|app_version:/.test(l))
      .join("\n");
  }

  test("Regenerate gives the kept set again from the set's channels and settings, and the tab stays as it was", async ({ page }) => {
    test.setTimeout(300_000);
    const asked = await keepCombined(page);
    await expect.poll(() => savedSet(page).then((s) => s.length)).toBeGreaterThan(0);
    const kept = await savedSet(page);
    const record = await savedRecord(page);
    const labels = kept.join("\n");
    // Each stage's boxes are in the set: bird boxes, the cricket's sound box
    // and the detector's bat calls named by BattyBirdNET. (The noise scan
    // finds nothing in this recording.)
    expect(labels).toContain("Emerald-chinned Hummingbird");
    expect(labels).toContain("Western Barbastelle");
    expect(labels).toContain("House Cricket");
    expect(record).toContain("detector: calls-");
    expect(record).toContain("one_box_per:");
    expect(record).toContain("finished: true");
    expect(record).not.toContain("unfinished");

    // The tab moves on: other channels, and other settings for BirdNET+ V3.0
    // and its boxes.
    await choose(page, "Surround right");
    await pickMethod(page, "BirdNET+ V3.0");
    await page.locator(".cd-gear").click();
    await page.locator('input[aria-label="Minimum confidence"]').fill("0.9");
    await page.getByText("Draw a box round each bird sound").click();
    await page.locator('input[aria-label="Minimum box confidence"]').fill("0.9");
    await page.locator('[aria-label="One box per"]').getByRole("button", { name: "Call" }).click();
    await page.locator(".cd-gear").click();
    await pickMethod(page, "Birds and bats");
    await expect.poll(() => runIs(page), { timeout: 90_000 }).toMatch(/^(Idle|Done)/);
    await page.waitForTimeout(2000);
    const before = await status(page);
    const n = starts(asked);

    await openTab(page, "Annotations");
    const set = keptSet(page, "birds-and-bats");
    await expect(set.locator(".kept-set-regenerate")).toHaveAttribute("title", /^Run every step of Birds and bats again/);
    await set.locator(".kept-set-regenerate").click();
    await expect(set.locator(".kept-set-progress")).toContainText(/Regenerating step \d of \d/);
    await expect(page.getByText(/annotations? regenerated\./)).toBeVisible({ timeout: 120_000 });
    expect(starts(asked)).toBeGreaterThan(n);
    await expect.poll(() => savedRecord(page)).toBe(record);
    expect(await savedSet(page)).toEqual(kept);
    // The tab's results, run and settings are as they were.
    expect(await status(page)).toEqual(before);
    await expect(chButton(page)).toHaveAttribute("title", "Channels: Surround right");

    // The new record holds everything a Regenerate needs: once more.
    const made = async () => (await saved(page)).find((t) => t.includes("six.wav"))?.match(/made_at: (.*)/)?.[1];
    const first = await made();
    await set.locator(".kept-set-regenerate").click();
    await expect(set.locator(".kept-set-progress")).toBeVisible();
    await expect(set.locator(".kept-set-progress")).toHaveCount(0, { timeout: 120_000 });
    await expect.poll(made).not.toBe(first);
    expect(await savedSet(page)).toEqual(kept);
    expect(await savedRecord(page)).toBe(record);

    // The settings changed in the tab are still the tab's.
    await openTab(page, "Call detection");
    await pickMethod(page, "BirdNET+ V3.0");
    await page.locator(".cd-gear").click();
    await expect(page.locator('input[aria-label="Minimum confidence"]')).toHaveValue("0.9");
    await expect(page.locator('input[aria-label="Minimum box confidence"]')).toHaveValue("0.9");
    await expect(page.locator('[aria-label="One box per"]').getByRole("button", { name: "Call" })).toHaveAttribute("aria-pressed", "true");
  });

  test("Analyse this part keeps every step to the part, and Regenerate reads that part again", async ({ page }) => {
    test.setTimeout(300_000);
    const file = path.join(dir, "part.wav");
    fs.writeFileSync(file, partWav());
    const asked = await openCombined(
      page,
      file,
      { analyse: true, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, boxes: true, passes: true, extra: V3_CRICKET },
      COMBINED_FILES,
    );
    const uk = await page.locator(".detection-region option", { hasText: /^UK:/ }).getAttribute("value");
    await page.locator(".detection-region select").selectOption(uk!);
    // Opening it runs BirdBox alone, on the whole recording.
    await expect.poll(() => status(page).then((s) => s.boxes?.[0]?.samples ?? 0), { timeout: 60_000 }).toBeGreaterThan(0);
    const clips = count(asked, "clip");
    expect(clips).toBe(PART_SECS / 1.5 - 1);
    await choosePart(page, "In view");
    // Wide enough for two of BirdNET+ V3.0's windows.
    await page.locator(".main-view .chart-stage > canvas").first().hover();
    await page.keyboard.down("Control");
    for (let i = 0; i < 20 && (await chosenPart(page)).partEnd < 7; i++) {
      await page.mouse.wheel(0, 100);
      await page.waitForTimeout(150);
    }
    await page.keyboard.up("Control");
    await page.keyboard.press("Control+Home");
    await expect.poll(async () => (await chosenPart(page)).partStart).toBe(0);
    // "In view" follows the zoom with a delay.
    let part = await chosenPart(page);
    await expect
      .poll(
        async () => {
          const before = part.partEnd;
          await page.waitForTimeout(1000);
          part = await chosenPart(page);
          return part.partEnd === before;
        },
        { timeout: 20_000 },
      )
      .toBe(true);
    expect(part.partEnd).toBeGreaterThan(6);
    const secs = part.partEnd - part.partStart;
    expect(secs).toBeLessThan(PART_SECS / 2);
    const sidebar = page.locator(".right-sidebar");
    await expect(page.getByRole("button", { name: "Analyse whole file" })).toBeVisible();
    const analysePart = page.getByRole("button", { name: "Analyse this part" });
    await analysePart.click();
    await expect.poll(() => runIs(page), { timeout: 90_000 }).toMatch(/^Done \d+ Bats$/);
    await expect(sidebar).toContainText(/Results for [\d.]+ s of the 30 s recording\./);
    expect(await chosenPart(page)).toEqual(part);
    await expect(analysePart).toHaveAttribute("title", "This part is already analysed.");
    /** Windows of `win` s, one each `step` s, with some of the part in them. */
    const windowsIn = (win: number, step: number) =>
      Array.from({ length: Math.ceil(PART_SECS / step) }, (_, i) => i * step).filter((t) => t < part.partEnd && t + win > part.partStart).length;
    // BirdNET+ V3.0 also scores the windows that name a bird box, one each 1.5 s.
    // The last box can reach out of the part, into one more.
    expect(count(asked, "window")).toBeGreaterThan(windowsIn(3, 3));
    expect(count(asked, "window")).toBeLessThanOrEqual(windowsIn(3, 1.5) + 1);
    expect(count(asked, "bat-window")).toBe(windowsIn(0.5625, 0.5625));
    expect(count(asked, "clip")).toBe(clips);

    await settledCount(page);
    await page.locator('.cd-fold[data-fold="combined-annotate"] input[type="checkbox"]').check();
    await settledCount(page);
    await expect(sidebar).toContainText("Keeps only the results of the analysed part.");
    await page.screenshot({ path: path.join(SHOTS, "birds-and-bats-part.png") });
    await page.locator(".cd-add-btn").click();
    await expect(page.getByText(/^\d+ annotations? kept\./)).toBeVisible();
    await expect.poll(() => savedIds(page, "part.wav").then((s) => s.length)).toBe(1);
    const [id] = await savedIds(page, "part.wav");
    expect(id).toMatch(/^birds-and-bats@\d+-\d+$/);
    const [from, to] = id.split("@")[1].split("-").map((n) => Number(n) / 192_000);
    expect(Math.abs(from - part.partStart)).toBeLessThan(0.001);
    expect(Math.abs(to - part.partEnd)).toBeLessThan(0.001);
    const text = async () => (await saved(page)).find((t) => t.includes("part.wav")) ?? "";
    /** Label and times of each annotation. */
    const made = async () =>
      (await text())
        .split("\ngenerated:")[0]
        .split(/\n- id: /)
        .slice(1)
        .map((a) => ["label", "time_start", "time_end"].map((k) => a.match(new RegExp(`\\n {2}${k}: (.*)`))?.[1] ?? ""));
    const record = async () => (await text()).split("\ngenerated:")[1].replace(/made_at: .*/, "");
    const kept = await made();
    const labels = kept.map((a) => a[0]).join("\n");
    expect(labels).toContain("Emerald-chinned Hummingbird");
    expect(labels).toContain("Western Barbastelle");
    expect(labels).toContain("House Cricket");
    for (const [label, start, end] of kept) {
      expect(Number(start), label).toBeLessThan(to);
      expect(Number(end), label).toBeGreaterThan(from);
    }
    const firstRecord = await record();
    expect(firstRecord).toMatch(/samples:/);
    expect(firstRecord).not.toContain("unfinished");
    expect(firstRecord).toContain("low_gain: false");

    await openTab(page, "Annotations");
    const set = keptSet(page, id);
    await page.locator(".right-sidebar").screenshot({ path: path.join(SHOTS, "birds-and-bats-part-kept.png") });
    const again = set.locator(".kept-set-regenerate");
    await expect(again).toHaveAttribute("title", /^Run every step of Birds and bats again on the same part/);
    const before = await status(page);
    const n = { window: count(asked, "window"), bats: count(asked, "bat-window") };
    await again.click();
    await expect(page.getByText(/annotations? regenerated\./)).toBeVisible({ timeout: 120_000 });
    expect(count(asked, "window") - n.window).toBe(n.window);
    expect(count(asked, "bat-window") - n.bats).toBe(n.bats);
    // BirdBox reads the clips of the part, not all of them again.
    const clipsAgain = count(asked, "clip") - clips;
    expect(clipsAgain).toBeGreaterThan(0);
    expect(clipsAgain).toBeLessThan(clips * 0.75);
    expect(await made()).toEqual(kept);
    expect(await record()).toBe(firstRecord);
    expect(await status(page)).toEqual(before);

    // The end of the recording is not analysed yet. Its results come beside the first part's.
    await openTab(page, "Call detection");
    await page.keyboard.press("Control+End");
    await expect.poll(async () => (await chosenPart(page)).partEnd).toBeGreaterThan(PART_SECS - 0.1);
    await expect(analysePart).not.toHaveAttribute("aria-disabled", "true");
    await expect(page.locator("tr.detection-row", { hasText: "Bat call" })).toHaveCount(0);
    await analysePart.click();
    await expect.poll(() => runIs(page), { timeout: 90_000 }).toMatch(/^Done \d+ Bats$/);
    await expect(analysePart).toHaveAttribute("title", "This part is already analysed.");
    await expect(page.locator("tr.detection-row", { hasText: "Bat call" })).toBeVisible();
    await page.keyboard.press("Control+Home");
    await expect(analysePart).toHaveAttribute("title", "This part is already analysed.");
    await expect(page.locator("tr.detection-row", { hasText: "Bat call" })).toBeVisible();

    // The whole recording: only what is left is scored, and one set takes the place of both.
    const scored = count(asked, "window") - n.window;
    await page.getByRole("button", { name: "Analyse whole file" }).click();
    await expect(page.getByRole("button", { name: "Analyse again" })).toBeVisible({ timeout: 90_000 });
    await expect(analysePart).toHaveCount(0);
    await expect(sidebar).not.toContainText("of the 30 s recording");
    // Each window end to end, and those that name a bird box, once.
    await expect.poll(() => count(asked, "window") - n.window).toBeGreaterThanOrEqual(PART_SECS / 3);
    expect(count(asked, "window") - n.window).toBeLessThanOrEqual(PART_SECS / 1.5);
    expect(count(asked, "window") - n.window).toBeGreaterThan(scored);
    await settledCount(page);
    await expect(sidebar).toContainText(/Replaces the \d+ annotations? kept on /);
    await page.locator(".cd-add-btn").click();
    await expect.poll(() => savedIds(page, "part.wav")).toEqual(["birds-and-bats"]);
  });

  test("Analyse this part finds the bird boxes of the part alone, to the end of the recording", async ({ page }) => {
    test.setTimeout(180_000);
    const file = path.join(dir, "part.wav");
    fs.writeFileSync(file, partWav());
    const asked = await openCombined(
      page,
      file,
      { analyse: true, waitMs: 2000, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, boxes: true, passes: true },
      COMBINED_FILES,
    );
    // BirdBox starts by itself: stop it in the first piece of the recording.
    await expect.poll(() => count(asked, "clip")).toBeGreaterThan(0);
    await page.locator(".detection-stop-btn").click();
    await expect.poll(() => runIs(page)).toBe("Idle");
    const uk = await page.locator(".detection-region option", { hasText: /^UK:/ }).getAttribute("value");
    await page.locator(".detection-region select").selectOption(uk!);
    await choosePart(page, "In view");
    // The last 2.5 s: BirdBox's last clip starts at 27 s, and the stand-in's
    // box in it is from 27.5 to 28 s.
    const strip = (await page.locator(".overview-strip").first().boundingBox())!;
    await page.mouse.click(strip.x + (strip.width * 28.8) / PART_SECS, strip.y + strip.height / 2);
    await expect.poll(async () => (await chosenPart(page)).partEnd).toBe(PART_SECS);
    await page.waitForTimeout(1000);
    const part = await chosenPart(page);
    expect(part.partStart).toBeGreaterThan(27);
    expect(part.partStart).toBeLessThan(28);
    const clips = count(asked, "clip");
    expect(clips).toBeLessThan(PART_SECS / 1.5);
    const analysePart = page.getByRole("button", { name: "Analyse this part" });
    await analysePart.click();
    await expect.poll(() => runIs(page), { timeout: 90_000 }).toMatch(/^Done \d+ Bats$/);
    await expect(analysePart).toHaveAttribute("title", "This part is already analysed.");
    // One clip more on each side of those with some of the part in them.
    const [first, last] = [Math.floor((part.partStart - 3) / 1.5), PART_SECS / 1.5 - 2];
    expect(count(asked, "clip") - clips).toBe(last - first + 1);
    await settledCount(page);
    await page.locator(".cd-add-btn").click();
    await expect(page.getByText(/^\d+ annotations? kept\./)).toBeVisible();
    await expect.poll(async () => (await annotations(page)).map(([label]) => label).join()).toContain("Emerald-chinned Hummingbird");
    const text = (await saved(page)).find((t) => t.includes("part.wav"))!;
    expect(text.split("\ngenerated:")[1]).not.toContain("unfinished");
  });

  /** `partWav` at 48 kHz, 2 minutes: only BirdNET+ V3.0, BirdBox and the
   * noise scan run on it. */
  function slowWav(): string {
    const file = path.join(dir, "slow.wav");
    const slow = partWav();
    slow.writeUInt32LE(48_000, 24);
    slow.writeUInt32LE(96_000, 28);
    fs.writeFileSync(file, slow);
    return file;
  }

  test("a part whose analysis was stopped is not analysed, and is kept as that part", async ({ page }) => {
    test.setTimeout(180_000);
    const file = slowWav();
    const secs = PART_SECS * 4;
    const asked = await openCombined(
      page,
      file,
      { analyse: true, waitMs: 1500, tones: [LEFT.tone / 4, RIGHT.tone / 4], classes: V3_CLASSES, boxes: true, passes: true },
      COMBINED_FILES.slice(0, 2),
    );
    // BirdBox starts by itself, on the whole recording.
    await expect.poll(() => status(page).then((s) => s.boxes?.[0]?.samples ?? 0), { timeout: 60_000 }).toBeGreaterThan(0);
    await expect.poll(() => runIs(page)).not.toMatch(/^Running/);
    await choosePart(page, "In view");
    const part = await chosenPart(page);
    expect(part.partEnd - part.partStart).toBeLessThan(secs / 2);
    const sidebar = page.locator(".right-sidebar");
    const analysePart = page.getByRole("button", { name: "Analyse this part" });
    await analysePart.click();
    await expect.poll(() => count(asked, "window"), { timeout: 60_000 }).toBeGreaterThan(0);
    await page.locator(".detection-stop-btn").click();
    await expect.poll(() => runIs(page)).toBe("Idle");
    const stopped = "The analysis was stopped before it was complete.";
    await expect(sidebar).toContainText(stopped);
    await expect(page.getByRole("button", { name: "Analyse whole file" })).toBeVisible();
    await expect(analysePart).not.toHaveAttribute("aria-disabled", "true");
    await settledCount(page);
    const fold = page.locator('.cd-fold[data-fold="combined-annotate"]');
    await expect(fold).toContainText("The analysis is not complete, so annotations kept now can't be regenerated.");
    await page.screenshot({ path: path.join(SHOTS, "birds-and-bats-stopped.png") });
    await page.locator(".cd-add-btn").click();
    await expect.poll(() => savedIds(page, "slow.wav").then((s) => s.length)).toBe(1);
    const [id] = await savedIds(page, "slow.wav");
    expect(id).toMatch(/^birds-and-bats@\d+-\d+$/);
    const ends = id.split("@")[1].split("-").map((n) => Number(n) / 48_000);
    expect(ends[0]).toBeCloseTo(part.partStart, 2);
    expect(ends[1]).toBeCloseTo(part.partEnd, 2);
    const record = (await saved(page)).find((t) => t.includes("slow.wav"))!.split("\ngenerated:")[1];
    expect(record).toContain("unfinished: true");

    await analysePart.click();
    await expect(analysePart).toHaveAttribute("title", "This part is already analysed.", { timeout: 60_000 });
    await expect(sidebar).not.toContainText(stopped);
    await expect(fold).not.toContainText("not complete");
    await expect(page.getByRole("button", { name: "Analyse whole file" })).toBeVisible();
  });

  test("a finished part is not called stopped because another one was, and a part without results says so", async ({ page }) => {
    test.setTimeout(180_000);
    const asked = await openCombined(
      page,
      slowWav(),
      { analyse: true, waitMs: 700, tones: [LEFT.tone / 4, RIGHT.tone / 4], classes: V3_CLASSES, boxes: true, passes: true },
      COMBINED_FILES.slice(0, 2),
    );
    await expect.poll(() => status(page).then((s) => s.boxes?.[0]?.samples ?? 0), { timeout: 60_000 }).toBeGreaterThan(0);
    await expect.poll(() => runIs(page)).not.toMatch(/^Running/);
    await choosePart(page, "In view");
    const { partEnd: firstEnd } = await chosenPart(page);
    const sidebar = page.locator(".right-sidebar");
    const notes = page.locator(".cd-notes").first();
    const analysePart = page.getByRole("button", { name: "Analyse this part" });
    const strip = (await page.locator(".overview-strip").first().boundingBox())!;
    const goTo = async (share: number) => {
      await page.mouse.click(strip.x + strip.width * share, strip.y + strip.height / 2);
      await page.waitForTimeout(500);
    };
    const stopped = "The analysis was stopped before it was complete.";
    const done = async () => {
      await analysePart.click();
      await expect(analysePart).toHaveAttribute("title", "This part is already analysed.", { timeout: 60_000 });
      await expect.poll(() => runIs(page)).not.toMatch(/^Running|^Loading/);
    };
    const results = /^Results for [\d.]+ s of the 2 min recording\.$/;

    // The first part is stopped, the last one is not.
    await analysePart.click();
    await expect.poll(() => count(asked, "window"), { timeout: 60_000 }).toBeGreaterThan(0);
    await page.locator(".detection-stop-btn").click();
    await expect.poll(() => runIs(page)).toBe("Idle");
    await expect(notes).toHaveText(stopped);
    await goTo(0.97);
    expect((await chosenPart(page)).partStart).toBeGreaterThan(firstEnd);
    await expect(sidebar).not.toContainText(stopped);
    await done();
    await expect(notes).toHaveText(results);
    await expect(sidebar).not.toContainText(stopped);
    const fold = page.locator('.cd-fold[data-fold="combined-annotate"]');
    await fold.locator(".cd-fold-head").click();
    await expect(fold).toContainText("The analysis of some parts is not complete, so annotations kept from them now can't be regenerated.");
    // The recording has one that was.
    await choosePart(page, "Whole file");
    await expect(sidebar).toContainText(stopped);
    await choosePart(page, "In view");
    await expect(sidebar).not.toContainText(stopped);

    // Between the two, nothing is analysed.
    await goTo(0.5);
    await expect(notes).toHaveText("This part is not analysed.");
    // BirdBox found sounds there when the tab opened. No model has named them.
    await expect(page.locator(".cd-found")).toContainText("Not named yet");
    await expect(analysePart).not.toHaveAttribute("aria-disabled", "true");
    await goTo(0.03);
    await expect(notes).toHaveText(stopped);

    // BirdNET+ V3.0 alone has all of its windows of both parts. What the Stop
    // left out were the windows that name the bird boxes.
    await pickMethod(page, "BirdNET+ V3.0");
    for (const share of [0.03, 0.97]) {
      await goTo(share);
      await expect(notes).toHaveText(results);
      await expect(analysePart).toHaveAttribute("title", "This part is already analysed.");
      await expect(sidebar).not.toContainText(stopped);
    }
    await goTo(0.5);
    await expect(notes).toHaveText("This part is not analysed.");
  });

  test("a part analysed to its end is not called stopped when BirdNET+ V3.0 had the whole recording", async ({ page }) => {
    test.setTimeout(180_000);
    const asked = await openWithModels(
      page,
      slowWav(),
      { analyse: true, waitMs: 0, tones: [LEFT.tone / 4, RIGHT.tone / 4], classes: V3_CLASSES, boxes: true, passes: true },
      COMBINED_FILES.slice(0, 2),
    );
    await openTab(page, "Call detection");
    // BirdNET+ V3.0 starts by itself.
    await expect.poll(() => runIs(page), { timeout: 60_000 }).toBe("Done 1 BirdNetV3");
    const windows = count(asked, "window");
    expect(windows).toBe((PART_SECS * 4) / 3);
    await pickMethod(page, "Birds and bats");
    await expect.poll(() => status(page).then((s) => s.boxes?.[0]?.samples ?? 0), { timeout: 60_000 }).toBeGreaterThan(0);
    await choosePart(page, "In view");
    const analysePart = page.getByRole("button", { name: "Analyse this part" });
    await analysePart.click();
    await expect(analysePart).toHaveAttribute("title", "This part is already analysed.", { timeout: 60_000 });
    await expect.poll(() => runIs(page)).toBe("Done 1 BirdNetV3");
    expect(count(asked, "window")).toBeGreaterThan(windows);
    await settledCount(page);
    await expect(page.locator(".right-sidebar")).not.toContainText("The analysis was stopped");
  });

  test("a set with bird boxes found before Analyse is regenerated with BirdBox alone", async ({ page }) => {
    test.setTimeout(240_000);
    await openWithModels(
      page,
      six(),
      { analyse: true, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, boxes: true },
      COMBINED_FILES.filter((f) => f.name.startsWith("birdbox")),
    );
    await choose(page, "Surround left");
    await openTab(page, "Call detection");
    // Opening Birds and bats runs BirdBox alone, as its model is stored.
    await pickMethod(page, "Birds and bats");
    await expect.poll(() => status(page).then((s) => s.boxes?.[0]?.samples ?? 0), { timeout: 60_000 }).toBeGreaterThan(0);
    await expect.poll(() => runIs(page), { timeout: 60_000 }).toBe("Idle");
    await settledCount(page);
    await page.locator(".cd-add-btn").click();
    await expect(page.getByText(/^\d+ annotations? kept\./)).toBeVisible();
    await expect.poll(() => savedSet(page).then((s) => s.length)).toBeGreaterThan(0);
    const kept = await savedSet(page);
    const record = await savedRecord(page);
    expect(kept.join("\n")).toContain("Sound");
    expect(record).toContain("bird_boxes:");
    expect(record).not.toContain("birdnet_v3:");
    expect(record).not.toContain("unfinished");

    await choose(page, "Surround right");
    await openTab(page, "Annotations");
    const set = keptSet(page, "birds-and-bats");
    await set.locator(".kept-set-regenerate").click();
    await expect(set.locator(".kept-set-progress")).toContainText(/finding sounds with BirdBox|bat call detector|noise scan/);
    await expect(page.getByText(/annotations? regenerated\./)).toBeVisible({ timeout: 120_000 });
    await expect.poll(() => savedRecord(page)).toBe(record);
    expect(await savedSet(page)).toEqual(kept);
  });

  test("a model not on this device is named, and nothing is started", async ({ page }) => {
    test.setTimeout(240_000);
    const asked = await keepCombined(page);
    await page.evaluate(async (name) => {
      const root = await navigator.storage.getDirectory();
      const models = await root.getDirectoryHandle("oversample-models");
      await models.removeEntry(name);
      (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.refresh();
    }, "birdbox-just-bird-v2.1.0-demo-fp16.onnx");
    await openTab(page, "Annotations");
    const set = keptSet(page, "birds-and-bats");
    await expect(set.locator(".kept-set-cannot")).toHaveText(
      "Can't regenerate: the BirdBox model is not on this device. Download it in the Call detection tab.",
    );
    await expect(set.locator(".kept-set-regenerate")).toHaveCount(0);
    const n = asked.length;
    await page.waitForTimeout(500);
    expect(asked.length).toBe(n);
  });

  test("Cancel stops a Regenerate partway and the set stays as it was", async ({ page }) => {
    test.setTimeout(240_000);
    const asked = await keepCombined(page, 1500);
    await expect.poll(() => savedSet(page).then((s) => s.length)).toBeGreaterThan(0);
    const kept = await savedSet(page);
    const record = await savedRecord(page);
    const before = await status(page);
    const n = starts(asked);
    await openTab(page, "Annotations");
    const set = keptSet(page, "birds-and-bats");
    await set.locator(".kept-set-regenerate").click();
    const progress = set.locator(".kept-set-progress");
    // Into BirdNET+ V3.0's step, after the detector and the noise scan.
    await expect(progress).toContainText(/step \d of \d, BirdNET\+ V3\.0/, { timeout: 60_000 });
    await page.locator(".right-sidebar").screenshot({ path: path.join(SHOTS, "birds-and-bats-progress.png") });
    await expect.poll(() => starts(asked)).toBe(n + 1);
    await set.getByRole("button", { name: "Cancel" }).click();
    await expect(progress).toHaveCount(0);
    await expect(set.locator(".kept-set-regenerate")).toBeVisible();
    await page.waitForTimeout(4000);
    expect(await savedSet(page)).toEqual(kept);
    expect(await savedRecord(page)).toBe(record);
    await expect(page.getByText(/regenerated\./)).toHaveCount(0);
    expect(await status(page)).toEqual(before);
  });

  test("a set kept by an earlier version names the settings it is missing", async ({ page }) => {
    test.setTimeout(90_000);
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    await open(page, "bursts.wav", burstWav());
    await openAnnotationFiles(page);
    const MADE = "2026-12-10T01:02:03.000Z";
    const hf = "https://huggingface.co/x";
    const importBatm = async (text: string) => {
      const [chooser] = await Promise.all([
        page.waitForEvent("filechooser"),
        page.locator(".export-section-body button", { hasText: "Import .batm/.json" }).click(),
      ]);
      await chooser.setFiles({ name: "bursts.wav.batm", mimeType: "text/yaml", buffer: Buffer.from(text) });
    };
    const batm = (settings: string) =>
      [
        "version: 4",
        "id: set",
        "app_version: 0.5.511",
        "file_identity:",
        "  filename: bursts.wav",
        "  file_size: 576044",
        "annotations:",
        "- id: a1",
        "  type: Region",
        "  time_start: 1.0",
        "  time_end: 1.5",
        "  label: Bat calls",
        "  tags: [auto=birds-and-bats]",
        `  created_at: ${MADE}`,
        `  modified_at: ${MADE}`,
        "generated:",
        "- id: birds-and-bats",
        `  made_at: ${MADE}`,
        "  app_version: 0.5.511",
        "  sample_rate_hz: 48000",
        "  channels: [1]",
        "  kept: {include_noise: false}",
        `  settings: ${settings}`,
        "",
      ].join("\n");
    await importBatm(batm(`{birdnet_v3: {method: birdnet-v3, model_urls: ['${hf}/v3.onnx'], step_s: 3.0}, bird_boxes: {model_urls: ['${hf}/jb.onnx']}}`));
    const set = keptSet(page, "birds-and-bats");
    await expect(set.locator(".kept-set-cannot")).toHaveText(
      "Can't regenerate: settings missing (Noise scan, BirdNET+ V3.0 minimum confidence, Bird box settings). Analyse and Keep Birds and bats again in the Call detection tab to replace this set.",
    );
    await expect(set.locator(".kept-set-regenerate")).toHaveCount(0);
  });
});

// ── The real BirdNET+ V3.0 model ────────────────────────────────────────

/** The catalog's BirdNET+ V3.0 file (oversample-ipc/src/classifier/catalog.rs). */
const V3_URL =
  "https://huggingface.co/pengowray/birdnet-plus-v3.0-pruned/resolve/034628824d8f0762c2b37c14825654693f83dbde/birdnet-v3.0-global-12k-fp16-pruned.onnx";

/** A recording with birds in it: 30 s of a Northern Screamer, 192 kHz stereo,
 * from ../batchi-extras/no-bat-sounds, when it is there. */
function birdFile(): string | null {
  let dir = __dirname;
  for (let i = 0; i < 8; i++) {
    const p = path.join(dir, "batchi-extras", "no-bat-sounds", "sounds", "XC1078076 - Northern Screamer - Chauna chavaria.wav");
    if (fs.existsSync(p)) return p;
    dir = path.dirname(dir);
  }
  return null;
}

/** The regions of the saved annotation file of `name` tagged `auto=<id>`:
 * label, start and end. */
async function savedRegions(page: Page, name: string, id: string): Promise<string[]> {
  const text = (await saved(page)).find((t) => t.includes(name)) ?? "";
  const list = text.split("\ngenerated:")[0];
  return list
    .split(/\n- id: /)
    .slice(1)
    .filter((a) => a.includes(`auto=${id}`))
    .map((a) => {
      const v = (k: string) => a.match(new RegExp(`\\n {2}${k}: (.*)`))?.[1] ?? "";
      return `${v("label")} ${v("time_start")}-${v("time_end")}`;
    });
}

/** The resident memory of the test browser's largest renderer process, in
 * MB: the page and its workers run in one. 0 where `ps` is missing. */
function rendererMb(): number {
  try {
    const each = execSync("ps -eo rss,args", { encoding: "utf8" })
      .split("\n")
      .filter((l) => l.includes("--type=renderer") && l.includes("ms-playwright"))
      .map((l) => Math.round(parseInt(l.trim(), 10) / 1024));
    return Math.max(0, ...each);
  } catch {
    return 0;
  }
}

/** Samples `rendererMb` every 100 ms until the function it returns is
 * called, which gives the highest. */
function peakMb(): () => number {
  let peak = rendererMb();
  const timer = setInterval(() => (peak = Math.max(peak, rendererMb())), 100);
  return () => {
    clearInterval(timer);
    return peak;
  };
}

/**
 * BirdNET+ V3.0's real model, served from the file in BIRDNET_V3_MODEL (the
 * catalog's file, whose SHA-256 the app checks). Every other request to
 * another host is stopped and listed. Skipped without it.
 */
test("Regenerate with the real BirdNET+ V3.0 model gives the kept results again", async ({ page, browser }) => {
  const model = process.env.BIRDNET_V3_MODEL;
  const audio = birdFile();
  test.skip(!model || !fs.existsSync(model) || !audio, "BIRDNET_V3_MODEL not set, or the bird recording is not here");
  test.setTimeout(900_000);
  const bytes = fs.readFileSync(model!);
  const wavBytes = fs.readFileSync(audio!);
  const name = "screamer.wav";
  const log = (what: string) => console.log(`[real model] ${what}`);
  const stopped: string[] = [];
  let modelRequests = 0;
  const serve = async (p: Page) => {
    await p.addInitScript(() => localStorage.setItem("oversample_bird_boxes", "false"));
    await p.route((url) => url.hostname !== "127.0.0.1" && url.hostname !== "localhost", (r) => {
      const url = r.request().url();
      if (url === V3_URL) {
        modelRequests++;
        return r.fulfill({ body: bytes, headers: { "Access-Control-Allow-Origin": "*" }, contentType: "application/octet-stream" });
      }
      stopped.push(url);
      return r.abort();
    });
    p.on("console", (m) => {
      if (/birdnet worker|regenerat|classifier/i.test(m.text())) log(`console: ${m.text()}`);
    });
  };
  const heap = (p: Page) =>
    p.evaluate(() => {
      const m = (performance as unknown as { memory?: { usedJSHeapSize: number } }).memory;
      return m ? Math.round(m.usedJSHeapSize / 1048576) : -1;
    });
  const memory = async (p: Page, when: string) => log(`memory ${when}: page's JS heap ${await heap(p)} MB, renderer ${rendererMb()} MB`);
  const chosen = async (p: Page) => (await status(p)).results.filter((r) => r.chosen);
  const complete = async (p: Page) => (await chosen(p)).map((r) => r.complete);

  // 1. Download the model with the tab's button, run it and keep the results.
  await serve(page);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(page, name, wavBytes);
  await memory(page, "after opening the file");
  await openTab(page, "Call detection");
  await expect(page.locator(".cd-method-name")).toHaveText("BirdNET+ V3.0");
  const download = page.locator(".detection-primary-btn");
  await expect(download).toHaveText("Download model (72 MB)");
  let t = Date.now();
  await download.click();
  await expect.poll(async () => (await status(page)).downloads.join(" "), { timeout: 120_000 }).toContain(`${V3_FILE}: Downloaded`);
  log(`download and check: ${Date.now() - t} ms`);
  t = Date.now();
  let peak = peakMb();
  if (await page.locator(".detection-primary-btn", { hasText: "Analyse" }).isVisible()) {
    await page.locator(".detection-primary-btn", { hasText: "Analyse" }).click();
  }
  await expect.poll(() => complete(page), { timeout: 300_000 }).toEqual([true]);
  log(`first run (model load and analyse): ${Date.now() - t} ms, highest renderer ${peak()} MB, ${JSON.stringify(await chosen(page))}`);
  await memory(page, "after the tab's run");
  await keepFromMenu(page);
  await expect(page.getByText(/^\d+ annotations? kept\./)).toBeVisible();
  await expect.poll(() => savedRegions(page, name, "birdnet-v3").then((r) => r.length)).toBeGreaterThan(0);
  const kept = await savedRegions(page, name, "birdnet-v3");
  log(`kept: ${kept.join(" | ")}`);

  // 2. Regenerate gives the same species at the same times.
  await openTab(page, "Annotations");
  const set = keptSet(page, "birdnet-v3");
  await expect(set.locator(".kept-set-regenerate")).toBeVisible();
  t = Date.now();
  peak = peakMb();
  await set.locator(".kept-set-regenerate").click();
  await expect(page.getByText(/annotations? regenerated\./)).toBeVisible({ timeout: 300_000 });
  log(`Regenerate: ${Date.now() - t} ms, highest renderer ${peak()} MB`);
  await memory(page, "after Regenerate");
  await expect.poll(() => savedRegions(page, name, "birdnet-v3")).toEqual(kept);

  // 3. A Regenerate and the tab's own run at the same time.
  t = Date.now();
  peak = peakMb();
  await set.locator(".kept-set-regenerate").click();
  await expect(set.locator(".kept-set-progress")).toBeVisible();
  await openTab(page, "Call detection");
  // Windows are scored once, so each run of the tab's here needs a finer step.
  await page.locator(".cd-gear").first().click();
  await page.getByRole("button", { name: "Step 1 s", exact: true }).click();
  await page.locator(".cd-again-btn").click();
  await expect.poll(async () => (await status(page)).run).toContain("Running");
  await memory(page, "with both running");
  await expect.poll(() => complete(page), { timeout: 300_000 }).toEqual([true]);
  log(`tab's run beside a Regenerate: ${Date.now() - t} ms`);
  await openTab(page, "Annotations");
  await expect(set.locator(".kept-set-progress")).toHaveCount(0, { timeout: 300_000 });
  log(`both done: ${Date.now() - t} ms, highest renderer ${peak()} MB`);
  await memory(page, "after both");
  await expect.poll(() => savedRegions(page, name, "birdnet-v3")).toEqual(kept);

  // 5. Cancel a Regenerate partway.
  await set.locator(".kept-set-regenerate").click();
  const progress = set.locator(".kept-set-progress");
  await expect(progress).toContainText(/Regenerating… [1-9]\d?%/, { timeout: 120_000 });
  log(`cancelled at: ${await progress.textContent()}`);
  await set.getByRole("button", { name: "Cancel" }).click();
  await expect(progress).toHaveCount(0);
  await page.waitForTimeout(3000);
  expect(await savedRegions(page, name, "birdnet-v3")).toEqual(kept);
  await expect(set.locator(".kept-set-regenerate")).toBeVisible();

  // The tab's own run stopped partway.
  await openTab(page, "Call detection");
  const halfSecond = page.getByRole("button", { name: "Step 0.5 s", exact: true });
  if (!(await halfSecond.isVisible())) await page.locator(".cd-gear").first().click();
  await halfSecond.click();
  await page.locator(".cd-again-btn").click();
  const busy = page.locator(".detection-busy-row");
  await expect(busy).toContainText(/Refining/, { timeout: 120_000 });
  await page.locator(".detection-stop-btn").click();
  await expect(busy).toHaveCount(0);
  expect((await status(page)).run).toBe("Idle");

  // The .batm for step 4.
  await openAnnotationFiles(page);
  const [exported] = await Promise.all([
    page.waitForEvent("download"),
    page.locator(".export-section-body button", { hasText: "Export .batm" }).click(),
  ]);
  const batm = fs.readFileSync((await exported.path())!, "utf8");
  expect(modelRequests).toBe(1);

  // 4. A fresh page, where the model was never downloaded: the set says so, and nothing is fetched.
  const fresh = await (await browser.newContext({ viewport: { width: 1440, height: 900 } })).newPage();
  await serve(fresh);
  await fresh.goto("/");
  await expect(fresh.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await open(fresh, name, wavBytes);
  await openAnnotationFiles(fresh);
  const [chooser] = await Promise.all([
    fresh.waitForEvent("filechooser"),
    fresh.locator(".export-section-body button", { hasText: "Import .batm/.json" }).click(),
  ]);
  await chooser.setFiles({ name: `${name}.batm`, mimeType: "text/yaml", buffer: Buffer.from(batm) });
  const freshSet = keptSet(fresh, "birdnet-v3");
  await expect(freshSet.locator(".kept-set-cannot")).toHaveText(
    "Can't regenerate: the BirdNET+ V3.0 model is not on this device. Download it in the Call detection tab.",
  );
  await expect(freshSet.locator(".kept-set-regenerate")).toHaveCount(0);
  await fresh.waitForTimeout(1000);
  expect(modelRequests).toBe(1);
  await fresh.context().close();
  log(`requests stopped: ${JSON.stringify(stopped)}`);
  // No other model file or labels were asked for.
  expect(stopped.filter((u) => /huggingface|githubusercontent|zenodo/.test(u))).toEqual([]);
});
