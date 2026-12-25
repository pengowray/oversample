import { test, expect, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";
import { LEFT, RIGHT, V3_BYTES, V3_CLASSES, V3_FILE, status, storeModels, wav, type StoredFile } from "./fake_classifier";
import { openIn } from "./streamed_util";

/**
 * The Call detection tab while an analysis runs: nothing under the progress
 * row moves, also when the analysis starts or ends, the bar fills once, and
 * one line says what is being analysed and then what has results.
 *
 * With scrollbars that take room, as on a desktop. The browser has those only
 * when it is started without `--hide-scrollbars`.
 */

test.use({ viewport: { width: 1280, height: 800 }, launchOptions: { ignoreDefaultArgs: ["--hide-scrollbars"] } });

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

type Frame = {
  runs: boolean;
  settings: number;
  list: number;
  /** The width of the texts and lists. */
  width: number;
  scrolls: boolean;
  bar: number;
  text: string;
  note: string;
  empty: string;
};

/** Records each drawn frame of the tab. */
const watch = (page: Page) =>
  page.evaluate(() => {
    const w = window as unknown as { __frames: Frame[] };
    w.__frames = [];
    const step = () => {
      const panel = document.querySelector(".cd-panel");
      const list = document.querySelector(".cd-recording .cd-head");
      if (panel && list) {
        const row = document.querySelector(".detection-busy-row");
        const top = (e: Element | null) => Math.round((e?.getBoundingClientRect().top ?? -1) + panel.scrollTop);
        w.__frames.push({
          runs: !!row,
          settings: top(document.querySelector(".cd-in-force")),
          list: top(list),
          width: Math.round(list.getBoundingClientRect().width),
          scrolls: panel.scrollHeight > panel.clientHeight,
          bar: parseFloat(document.querySelector<HTMLElement>(".detection-progress-fill")?.style.width ?? "0"),
          text: row?.textContent ?? "",
          note: document.querySelector(".cd-notes")?.textContent ?? "",
          empty: document.querySelector(".cd-recording")!.textContent!.match(/Analyse to list|No species/)?.[0] ?? "",
        });
      }
      requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  });
const allFrames = (page: Page): Promise<Frame[]> =>
  page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames.splice(0));
/** Those with the progress row. */
const frames = async (page: Page) => (await allFrames(page)).filter((f) => f.runs);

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
  await page.waitForTimeout(500);
  const recorded = await allFrames(page);
  // From where the panel has its place: before that, the file opens.
  const fromStart = recorded.slice(recorded.findIndex((f) => f.bar > 0));
  const during = fromStart.filter((f) => f.runs);
  const texts = unique(during.map((f) => f.text.replace(/[\d,]+(%| of)/, "N$1")));
  expect(texts.length).toBeGreaterThan(1);
  expect(texts.join("\n")).toContain("Finding bird sound boxes");
  expect(texts.join("\n")).toContain("Naming bird sound boxes");
  const bars = during.map((f) => f.bar);
  expect(bars).toEqual([...bars].sort((a, b) => a - b));
  // Also when the reading at the play position comes, and at the end.
  expect(fromStart.at(-1)!.runs).toBe(false);
  expect(unique(fromStart.map((f) => `${f.settings} ${f.list} ${f.width}`))).toHaveLength(1);
  // While it runs, it is not known that there is nothing.
  expect(unique(during.map((f) => f.empty))).toEqual([""]);
});

test("Birds and bats: nothing moves when an analysis starts or ends", async ({ page }) => {
  test.setTimeout(120_000);
  await open(page, "Birds and bats", 200);
  await expect.poll(() => status(page).then((s) => s.boxes?.[0]?.samples ?? 0), { timeout: 60_000 }).toBeGreaterThan(0);
  await expect.poll(() => runIs(page)).toBe("Idle");
  // Room for what is listed now and not for more, so the results bring the
  // scrollbar.
  const spare = await page.locator(".cd-panel").evaluate((panel) => {
    const bottom = Math.max(...[...panel.children].map((e) => e.getBoundingClientRect().bottom));
    return Math.floor(panel.getBoundingClientRect().bottom - bottom);
  });
  await page.setViewportSize({ width: 1280, height: 800 - spare + 4 });
  await page.waitForTimeout(500);
  await allFrames(page);
  /** What `press` starts, with half a second before and after it. */
  const run = async (press: () => Promise<void>) => {
    await page.waitForTimeout(500);
    await press();
    // With all results there already, it can end in less than 0.1 s.
    await page.waitForFunction(() => (window as unknown as { __frames: { runs: boolean }[] }).__frames.some((f) => f.runs));
    await ended(page);
    await page.waitForTimeout(500);
    const all = await allFrames(page);
    const first = all.findIndex((f) => f.runs);
    expect(first).toBeGreaterThan(5);
    expect(all.at(-1)!.runs).toBe(false);
    return { all, fromPress: all.slice(first) };
  };
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  const places = (f: Frame[]) => unique(f.map((f) => `${f.settings} ${f.list} ${f.width}`));

  // The whole recording: with a single button, also from before it.
  const whole = await run(() => button("Analyse").click());
  expect(places(whole.all)).toHaveLength(1);
  expect(whole.all.some((f) => f.scrolls) && whole.all.some((f) => !f.scrolls)).toBe(true);

  // Again.
  const again = await run(() => button("Analyse again").click());
  expect(places(again.all)).toEqual(places(whole.all));
});

test("a double click on Stop does not start the next analysis", async ({ page }) => {
  test.setTimeout(120_000);
  await open(page, "Birds and bats", 700);
  await expect.poll(() => status(page).then((s) => s.boxes?.[0]?.samples ?? 0), { timeout: 60_000 }).toBeGreaterThan(0);
  await expect.poll(() => runIs(page)).toBe("Idle");
  await page.getByRole("button", { name: "Analyse", exact: true }).click();
  await expect.poll(() => runIs(page)).toMatch(/^Running/);
  await page.getByRole("button", { name: "Stop", exact: true }).dblclick();
  await expect.poll(() => runIs(page)).toBe("Idle");
  await page.waitForTimeout(500);
  expect(await runIs(page)).toBe("Idle");
});

test("Birds and bats: with a part chosen, nothing moves when an analysis ends", async ({ page }) => {
  test.setTimeout(120_000);
  await open(page, "Birds and bats", 200);
  await expect.poll(() => status(page).then((s) => s.boxes?.[0]?.samples ?? 0), { timeout: 60_000 }).toBeGreaterThan(0);
  await expect.poll(() => runIs(page)).toBe("Idle");
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: "In view" }).last().click();
  await page.waitForTimeout(500);
  await allFrames(page);
  // A press can take a line or a button away. The end can't.
  for (const name of ["Analyse this part", "Analyse whole file"]) {
    await page.getByRole("button", { name, exact: true }).click();
    await expect(page.locator(".detection-busy-row")).toBeVisible();
    await ended(page);
    await page.waitForTimeout(500);
    const all = await allFrames(page);
    const fromPress = all.slice(all.findIndex((f) => f.runs));
    expect(fromPress.at(-1)!.runs, name).toBe(false);
    expect(unique(fromPress.map((f) => `${f.settings} ${f.list} ${f.width}`)), name).toHaveLength(1);
  }
});
