import { test, expect, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";
import { LEFT, RIGHT, V3_BYTES, V3_CLASSES, V3_FILE, status, storeModels, wav, type StoredFile } from "./fake_classifier";
import { openIn } from "./streamed_util";

/**
 * The Call detection tab while an analysis runs: nothing under the progress
 * row moves, the bar fills once, and one line says what is being analysed and
 * then what has results.
 */

test.use({ viewport: { width: 1280, height: 800 } });

const SECS = 21;
let dir = "";
const file = () => path.join(dir, "steady.wav");
test.beforeAll(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-steady-"));
  // 48 kHz, so BattyBirdNET and the bat call detector do not run.
  const b = wav([LEFT], 4, SECS / 4 + 0.75);
  b.writeUInt32LE(48_000, 24);
  b.writeUInt32LE(96_000, 28);
  fs.writeFileSync(file(), b);
});
test.afterAll(() => fs.rmSync(dir, { recursive: true, force: true }));

const FILES: StoredFile[] = [
  { name: V3_FILE, bytes: V3_BYTES },
  { name: "birdbox-just-bird-v2.1.0-demo-fp16.onnx", bytes: 21_150_203 },
];

async function pickMethod(page: Page, name: string) {
  await page.locator(".cd-method-btn").click();
  await page.locator(".cd-method-opt .preset-main").getByText(name, { exact: true }).click();
  await expect(page.locator(".cd-method-name")).toHaveText(name);
}

/** Open the recording under `method`, with "Find bird boxes" on. */
async function open(page: Page, method: string, waitMs: number) {
  const tones = [LEFT.tone / 4, RIGHT.tone / 4];
  await storeModels(page, { analyse: true, waitMs, tones, classes: V3_CLASSES, boxes: true, passes: true, findBoxes: true }, FILES);
  await page.goto("/");
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  await tabs.click();
  await page.locator(".sidebar-tab-option", { hasText: "Call detection" }).dispatchEvent("mousedown");
  await pickMethod(page, method);
  await watch(page);
  await openIn(page, file(), null);
}

type Frame = { settings: number; list: number; bar: number; text: string; note: string };

/** Records each drawn frame that has the progress row. */
const watch = (page: Page) =>
  page.evaluate(() => {
    const w = window as unknown as { __frames: Frame[] };
    w.__frames = [];
    const top = (s: string) => Math.round(document.querySelector(s)?.getBoundingClientRect().top ?? -1);
    const step = () => {
      const row = document.querySelector(".detection-busy-row");
      if (row) {
        w.__frames.push({
          settings: top(".cd-in-force"),
          list: top(".cd-recording .cd-head"),
          bar: parseFloat(document.querySelector<HTMLElement>(".detection-progress-fill")?.style.width ?? "0"),
          text: row.querySelector("span")!.textContent!,
          note: document.querySelector(".cd-notes")?.textContent ?? "",
        });
      }
      requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  });
const frames = (page: Page): Promise<Frame[]> =>
  page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames.splice(0));

const runIs = async (page: Page) => (await status(page)).run;
const ended = (page: Page) => expect.poll(() => runIs(page), { timeout: 60_000, intervals: [100] }).toMatch(/^(Done|Idle)/);
const unique = <T>(list: T[]) => [...new Set(list)];

test("Birds and bats: nothing moves during a part's analysis, and one line says what has results", async ({ page }) => {
  test.setTimeout(120_000);
  await open(page, "Birds and bats", 350);
  await expect.poll(() => status(page).then((s) => s.boxes?.[0]?.samples ?? 0), { timeout: 60_000 }).toBeGreaterThan(0);
  await expect.poll(() => runIs(page)).toBe("Idle");
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: "In view" }).last().click();
  await expect(page.locator(".part-name")).toHaveText("In view");
  await page.waitForTimeout(500);
  await frames(page);

  await page.getByRole("button", { name: "Analyse this part" }).click();
  await expect(page.locator(".cd-notes")).toHaveText(/^Analysing [\d.]+ s of the 24 s recording\.$/);
  await ended(page);
  const during = await frames(page);
  expect(unique(during.map((f) => f.text)).length).toBeGreaterThan(2);
  expect(unique(during.map((f) => f.settings))).toHaveLength(1);
  expect(unique(during.map((f) => f.list))).toHaveLength(1);
  expect(unique(during.map((f) => f.note))).toHaveLength(1);
  // The bar goes from the left to the right once.
  const bars = during.map((f) => f.bar);
  expect(bars).toEqual([...bars].sort((a, b) => a - b));

  // The same line says what has results. It has the same height.
  const note = page.locator(".cd-notes");
  const some = during[0].note.match(/^Analysing (.*)$/)![1];
  await expect(note).toHaveText(`Results for ${some}`);
  const top = (s: string) => page.locator(s).evaluate((e) => Math.round(e.getBoundingClientRect().top));
  expect((await top(".cd-recording .cd-head")) - (await top(".cd-in-force"))).toBe(during[0].list - during[0].settings);

  // BirdNET+ V3.0 alone has the same line and the same main button.
  const whole = page.getByRole("button", { name: "Analyse whole file" });
  await expect(whole).toHaveClass(/detection-primary-btn/);
  await pickMethod(page, "BirdNET+ V3.0");
  await expect(note).toHaveText(`Results for ${some}`);
  await expect(whole).toHaveClass(/detection-primary-btn/);
  const order = await page.evaluate(() => {
    const [facts, notes] = [document.querySelector(".cd-in-force")!, document.querySelector(".cd-notes")!];
    return !!(facts.compareDocumentPosition(notes) & Node.DOCUMENT_POSITION_FOLLOWING);
  });
  expect(order).toBe(true);

  // With more of the recording in view, only some of the part has results.
  await page.locator(".main-view .chart-stage > canvas").first().hover();
  await page.keyboard.down("Control");
  for (let i = 0; i < 6; i++) {
    await page.mouse.wheel(0, 100);
    await page.waitForTimeout(100);
  }
  await page.keyboard.up("Control");
  const ofPart = new RegExp(`^${some.split(" of ")[0].replace(".", "\\.")} of this [\\d.]+ s part\\.$`.replace("^", "^Results for "));
  await expect(note).toHaveText(ofPart);
  await pickMethod(page, "Birds and bats");
  await expect(note).toHaveText(ofPart);
});

test("BirdNET+ V3.0 with bird boxes: the bar fills once, and nothing moves", async ({ page }) => {
  test.setTimeout(120_000);
  // It analyses the recording by itself.
  await open(page, "BirdNET+ V3.0", 350);
  await expect.poll(() => runIs(page), { timeout: 60_000 }).toMatch(/^Done .*BirdNetV3$/);
  const all = await frames(page);
  // From where the panel has its place: before that, the file opens.
  const during = all.slice(all.findIndex((f) => f.bar > 0));
  const texts = unique(during.map((f) => f.text.replace(/[\d,]+(%| of)/, "N$1")));
  expect(texts.length).toBeGreaterThan(1);
  expect(texts.join("\n")).toContain("Finding bird sound boxes");
  expect(texts.join("\n")).toContain("Naming bird sound boxes");
  const bars = during.map((f) => f.bar);
  expect(bars).toEqual([...bars].sort((a, b) => a - b));
  expect(unique(during.map((f) => f.settings))).toHaveLength(1);
});
