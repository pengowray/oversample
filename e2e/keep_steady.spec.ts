import { test, expect, type Locator, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";
import { LEFT, V3_BYTES, V3_CLASSES, V3_FILE, openWithModels, status, storeModels, wav, type StoredFile } from "./fake_classifier";
import { openIn } from "./streamed_util";

/**
 * The kept sets in the Annotations tab: the part of the recording that a set is
 * of is in its heading, nothing moves while a set is being regenerated, and the
 * buttons of an annotation can be seen and have names.
 */

test.use({ viewport: { width: 1280, height: 800 } });

const SECS = 30;
let dir = "";
const file = () => path.join(dir, "sets.wav");
test.beforeAll(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-sets-"));
  fs.writeFileSync(file(), wav([LEFT], 4, SECS));
});
test.afterAll(() => fs.rmSync(dir, { recursive: true, force: true }));

/** The models that Birds and bats uses, as the catalog has them
 * (oversample-ipc/src/classifier/catalog.rs). */
const FILES: StoredFile[] = [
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
const worker = (waitMs: number) => ({ analyse: true, waitMs, tones: [LEFT.tone, 5000], classes: V3_CLASSES, boxes: true, passes: true });

async function openTab(page: Page, name: string) {
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  await tabs.click();
  await page.locator(".sidebar-tab-option", { hasText: name }).dispatchEvent("mousedown");
}

async function pickMethod(page: Page, name: string) {
  await page.locator(".cd-method-btn").click();
  await page.locator(".cd-method-opt .preset-main").getByText(name, { exact: true }).click();
  await expect(page.locator(".cd-method-name")).toHaveText(name);
}

const runIs = async (page: Page) => (await status(page)).run;

/** Opens the recording, analyses its start, middle and end with Birds and
 * bats, keeps the three sets and opens the Annotations tab. */
async function keepThree(page: Page, waitMs: number) {
  await storeModels(page, worker(waitMs), FILES);
  await page.goto("/");
  await openTab(page, "Call detection");
  await pickMethod(page, "Birds and bats");
  await openIn(page, file(), null);
  const uk = await page.locator(".detection-region option", { hasText: /^UK:/ }).getAttribute("value");
  await page.locator(".detection-region select").selectOption(uk!);
  await expect.poll(() => status(page).then((s) => s.boxes?.[0]?.samples ?? 0), { timeout: 60_000 }).toBeGreaterThan(0);
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: "In view" }).last().click();
  const strip = (await page.locator(".overview-strip").first().boundingBox())!;
  for (const at of [0.02, 0.45, 0.97]) {
    await page.mouse.click(strip.x + strip.width * at, strip.y + strip.height / 2);
    // "In view" follows the view with a delay.
    await page.waitForTimeout(1500);
    await page.getByRole("button", { name: "Analyse this part" }).click();
    await expect(page.getByRole("button", { name: "Analyse this part" })).toHaveAttribute("title", "This part is already analysed.", { timeout: 90_000 });
    await expect.poll(() => runIs(page), { timeout: 60_000 }).toMatch(/^(Idle|Done)/);
  }
  const fold = page.locator('.cd-fold[data-fold="combined-annotate"]');
  await expect(fold).toBeVisible();
  if (!(await page.locator(".cd-add-btn").isVisible())) await fold.locator(".cd-fold-head").click();
  await page.waitForTimeout(1000);
  await page.locator(".cd-add-btn").click();
  await openTab(page, "Annotations");
  await expect(page.locator(".kept-set")).toHaveCount(3);
}

test("a set whose settings differ from the tab's keeps its height, too", async ({ page }) => {
  test.setTimeout(120_000);
  await page.goto("/");
  await openTab(page, "Call detection");
  await pickMethod(page, "In-built bat call detection");
  await openIn(page, file(), null);
  await expect(page.locator("tr.detection-row").first()).toBeVisible({ timeout: 60_000 });
  const fold = page.locator('.cd-fold[data-fold="annotate"]');
  if (!(await page.locator(".cd-add-btn").isVisible())) await fold.locator(".cd-fold-head").click();
  await page.locator(".cd-add-btn").click();
  await page.locator(".cd-in-force").click();
  const lowest = page.locator('.cd-settings input[aria-label="Lowest bat frequency"]');
  await lowest.fill("20");
  await lowest.dispatchEvent("change");
  await openTab(page, "Annotations");
  const set = page.locator(".kept-set");
  // Two Regenerate buttons, one under the other.
  await expect(set.locator(".kept-set-choice button")).toHaveCount(2);
  await watch(page);
  await set.locator(".kept-set-regenerate").click();
  await expect(page.getByText(/annotations? regenerated\./)).toBeVisible({ timeout: 60_000 });
  const during = await frames(page);
  expect(during.some((f) => f.progress.includes("Regenerating"))).toBe(true);
  expect(unique(during.map((f) => f.places))).toHaveLength(1);
});

type Frame = { places: string; progress: string; waiting: number };

/** Records where each set and each list is, in every drawn frame. */
const watch = (page: Page) =>
  page.evaluate(() => {
    const w = window as unknown as { __frames: Frame[] };
    w.__frames = [];
    const step = () => {
      const all = [...document.querySelectorAll(".origin-generated .kept-set, .origin-generated .annotation-tree, .origin-generated .annotation-subgroup-title")];
      const places = all.map((e) => {
        const b = e.getBoundingClientRect();
        return `${b.top.toFixed(1)}+${b.height.toFixed(1)}`;
      });
      w.__frames.push({
        places: places.join(" "),
        progress: document.querySelector(".kept-set-progress")?.textContent ?? "",
        waiting: document.querySelectorAll(".kept-set-waiting").length,
      });
      requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  });
const frames = (page: Page): Promise<Frame[]> => page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames.splice(0));
const unique = <T>(list: T[]) => [...new Set(list)];

test("the headings tell three sets apart, and nothing moves while one is being regenerated", async ({ page }) => {
  test.setTimeout(300_000);
  await keepThree(page, 150);
  const headings = page.locator(".annotation-subgroup-title");
  const texts = await headings.allInnerTexts();
  expect(texts[0]).toMatch(/^Birds and bats\s·\s0(\.0+)?s–[\d.]+s$/);
  expect(texts[2]).toMatch(/^Birds and bats\s·\s[\d.]+s–30(\.0+)?s$/);
  expect(unique(texts)).toHaveLength(3);
  for (let i = 0; i < 3; i++) {
    await expect(headings.nth(i)).toHaveAttribute("title", /^Part of the recording: \d+\.\d{3}s–\d+\.\d{3}s$/);
    // One line of text, 11 px high.
    expect((await headings.nth(i).boundingBox())!.height).toBeLessThan(26);
  }
  for (const line of await page.locator(".kept-set-summary").allInnerTexts()) expect(line).not.toContain("–");

  const second = page.locator(".kept-set").nth(1);
  const regenerate = second.getByRole("button", { name: "Regenerate" });
  const progress = second.locator(".kept-set-progress");
  await watch(page);
  // A second click of a double click is not a Cancel.
  await regenerate.dblclick();
  await expect(progress).toBeVisible();
  // The other two say why their Regenerate is off.
  await expect(page.locator(".kept-set-waiting")).toHaveCount(2);
  await expect(page.locator(".kept-set-regenerate:disabled")).toHaveCount(2);
  await expect(progress).toHaveCount(0, { timeout: 120_000 });
  await expect(page.getByText(/annotations? regenerated\./)).toBeVisible();
  const during = await frames(page);
  // It went through its steps.
  expect(unique(during.map((f) => f.progress.replace(/[\d\s]+%/, ""))).length).toBeGreaterThan(3);
  expect(during.some((f) => f.waiting === 2)).toBe(true);
  expect(unique(during.map((f) => f.places))).toHaveLength(1);

  // Cancel, too. Regenerate is there again.
  await regenerate.click();
  await expect(progress).toBeVisible();
  await second.getByRole("button", { name: "Cancel" }).click();
  await expect(progress).toHaveCount(0);
  await expect(regenerate).toBeVisible();
  await page.waitForTimeout(500);
  expect(unique((await frames(page)).map((f) => f.places))).toEqual(unique(during.map((f) => f.places)));
});

/** The highest contrast ratio between a dot of the element's picture and the
 * colour that most of it has. */
async function contrast(page: Page, what: Locator): Promise<number> {
  const png = (await what.screenshot()).toString("base64");
  return page.evaluate(async (data) => {
    const img = new Image();
    img.src = `data:image/png;base64,${data}`;
    await img.decode();
    const canvas = Object.assign(document.createElement("canvas"), { width: img.width, height: img.height });
    const ctx = canvas.getContext("2d")!;
    ctx.drawImage(img, 0, 0);
    const px = ctx.getImageData(0, 0, img.width, img.height).data;
    const channel = (v: number) => (v / 255 <= 0.04045 ? v / 255 / 12.92 : ((v / 255 + 0.055) / 1.055) ** 2.4);
    const light: number[] = [];
    for (let i = 0; i < px.length; i += 4) light.push(0.2126 * channel(px[i]) + 0.7152 * channel(px[i + 1]) + 0.0722 * channel(px[i + 2]));
    const count = new Map<number, number>();
    for (const l of light) count.set(l, (count.get(l) ?? 0) + 1);
    const back = [...count].sort((a, b) => b[1] - a[1])[0][0];
    return Math.max(...light.map((l) => (Math.max(l, back) + 0.05) / (Math.min(l, back) + 0.05)));
  }, png);
}

test("an annotation's row has its whole name in a tooltip, and buttons that can be seen", async ({ page }) => {
  test.setTimeout(120_000);
  await openWithModels(page, file(), worker(0), [FILES[0]]);
  await openTab(page, "Call detection");
  await expect.poll(async () => (await status(page)).results.some((r) => r.complete), { timeout: 60_000 }).toBe(true);
  const fold = page.locator('.cd-fold[data-fold="annotate"]');
  if (!(await page.locator(".cd-add-btn").isVisible())) await fold.locator(".cd-fold-head").click();
  await page.locator(".cd-add-btn").click();
  await openTab(page, "Annotations");
  const row = page.locator(".annotation-tree-item").first();
  const label = row.locator(".annotation-label");
  // Cut off in the narrow sidebar.
  expect(await label.evaluate((e) => e.scrollWidth > e.clientWidth)).toBe(true);
  await expect(label).toHaveAttribute("title", /^\D+ [01]\.\d\d\n#auto=birdnet-v3$/);
  const remove = row.getByRole("button", { name: "Delete" });
  await expect(remove).toHaveAttribute("title", "Delete");
  // Nothing under the pointer.
  await page.mouse.move(600, 5);
  for (const name of [".annotation-edit", ".annotation-lock.unlocked", ".annotation-delete"]) {
    expect(await contrast(page, row.locator(name)), name).toBeGreaterThan(3);
  }
  const n = await page.locator(".annotation-tree-item").count();
  await remove.click();
  await expect(page.locator(".annotation-tree-item")).toHaveCount(n - 1);
});
