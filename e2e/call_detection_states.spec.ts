import { test, expect, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";
import {
  annotations,
  LEFT,
  RIGHT,
  V3_BYTES,
  V3_CLASSES,
  V3_FILE,
  status,
  storeModels,
  wav,
  type StoredFile,
  type WorkerOptions,
} from "./fake_classifier";
import { openIn } from "./streamed_util";

/**
 * What the Calls tab says in states that are easy to miss: a part that
 * was stopped or never analysed, a step that only some parts have, another
 * method's failure, no recording open. And the keyboard focus, the height of
 * the buttons and the width of the list.
 *
 * With scrollbars that take room, as on a desktop.
 */

test.use({ viewport: { width: 1280, height: 800 }, launchOptions: { ignoreDefaultArgs: ["--hide-scrollbars"] } });
test.setTimeout(150_000);

const V3 = "BirdNET+ V3.0";
const BOTH = "Birds and bats";
const STOPPED = "The analysis was stopped before it was complete.";
const NOT_ANALYSED = "This part is not analysed.";

let dir = "";
test.beforeAll(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-states-"));
});
test.afterAll(() => fs.rmSync(dir, { recursive: true, force: true }));

/** A recording of `secs` seconds at 48 kHz, where the bat models do not run. */
function recording(secs: number): string {
  const file = path.join(dir, `${secs}s.wav`);
  const b = wav([LEFT], 4, secs / 4);
  b.writeUInt32LE(48_000, 24);
  b.writeUInt32LE(96_000, 28);
  fs.writeFileSync(file, b);
  return file;
}

const V3_FILES: StoredFile[] = [
  { name: V3_FILE, bytes: V3_BYTES },
  { name: "birdbox-just-bird-v2.1.0-demo-fp16.onnx", bytes: 21_150_203 },
];
const V24_MODEL: StoredFile = { name: "birdnet-v2.4-embeddings-fp32.onnx", bytes: 66_932_350 };
const V24_LABELS: StoredFile = {
  name: "birdnet-v2.4-labels.txt",
  bytes: 259_894,
  text: Array.from({ length: 6522 }, (_, i) => `Avis ${i}_Bird ${i}`).join("\n"),
};
const OPTIONS: WorkerOptions = {
  analyse: true,
  waitMs: 60,
  tones: [LEFT.tone / 4, RIGHT.tone / 4],
  classes: V3_CLASSES,
  boxes: true,
  passes: true,
  findBoxes: true,
};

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
async function pickStep(page: Page, step: string) {
  await page.locator(".cd-gear").click();
  await page.getByRole("button", { name: `Step ${step}`, exact: true }).click();
  await page.locator(".cd-gear").click();
}
/** Open a recording of `secs` seconds under `method`. */
async function open(page: Page, method: string, secs: number, options = {}, files = V3_FILES, step?: string) {
  await storeModels(page, { ...OPTIONS, ...options }, files);
  await page.goto("/");
  await openTab(page, "Calls");
  await pickMethod(page, method);
  if (step) await pickStep(page, step);
  await openIn(page, recording(secs), null);
}

/** A button of the sidebar: the bottom bar has a Stop button too. */
const button = (page: Page, name: string) =>
  page.locator(".right-sidebar").getByRole("button", { name, exact: true });
const notes = (page: Page) => page.locator(".cd-notes").first();
const panel = (page: Page) => page.locator(".cd-panel");
const runIs = async (page: Page) => (await status(page)).run;
const runs = (page: Page) => expect.poll(() => runIs(page), { timeout: 60_000, intervals: [50] }).toMatch(/^Running/);
const ended = (page: Page) =>
  expect.poll(() => runIs(page), { timeout: 60_000, intervals: [100] }).toMatch(/^(Done|Idle|Failed)/);
/** Birds and bats finds the bird boxes when it opens. */
const boxesFound = async (page: Page) => {
  await expect.poll(() => status(page).then((s) => s.boxes?.[0]?.samples ?? 0), { timeout: 60_000 }).toBeGreaterThan(0);
  await expect.poll(() => runIs(page)).toBe("Idle");
};
/** Press `name` and wait until what it started ends. */
async function analyse(page: Page, name: string) {
  await button(page, name).click();
  await expect(button(page, "Stop")).toBeVisible();
  await ended(page);
  await expect(button(page, "Stop")).toHaveCount(0);
}
async function analyseRange(page: Page, choice: string, from: number, to: number) {
  type RunHook = { analyseRange: (c: string, a: number, b: number) => boolean };
  await page.evaluate(
    ([c, a, b]) =>
      (window as unknown as { __oversample_classifier: RunHook }).__oversample_classifier.analyseRange(c, a, b),
    [choice, from, to] as const,
  );
  await expect.poll(() => runIs(page), { timeout: 60_000 }).toMatch(/^Done /);
}
async function choosePart(page: Page, name: string) {
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: name }).last().click();
  await expect(page.locator(".part-name")).toHaveText(name);
}
/** Move the view to `share` of the recording. */
async function goTo(page: Page, share: number) {
  const strip = (await page.locator(".overview-strip").first().boundingBox())!;
  await page.mouse.click(strip.x + strip.width * share, strip.y + strip.height / 2);
}
/** What has the keyboard focus: its text, or its name. */
const focused = (page: Page) =>
  page.evaluate(() => {
    const e = document.activeElement;
    return e === document.body ? "nothing" : (e?.getAttribute("aria-label") ?? e?.textContent ?? "").trim();
  });

/** The start and end of the annotations of each set. */
async function kept(page: Page): Promise<string[]> {
  const text = await page.evaluate(async () => {
    try {
      const root = await navigator.storage.getDirectory();
      const files = await root.getDirectoryHandle("oversample-annotations");
      let all = "";
      for await (const [, file] of (files as unknown as { entries(): AsyncIterable<[string, FileSystemFileHandle]> }).entries())
        all += await (await file.getFile()).text();
      return all;
    } catch {
      return "";
    }
  });
  const all = text.split("\ngenerated:")[0].split(/\n- id: /).slice(1);
  const value = (a: string, key: string) => a.match(new RegExp(`\\n {2}${key}: (.*)`))?.[1];
  return all.map((a) => `${a.match(/auto=([^\s'"]+)/)?.[1]} ${value(a, "time_start")} ${value(a, "time_end")}`).sort();
}

for (const [step, gap] of [
  ["1 s", "a gap of 3.8 s"],
  ["0.5 s", "a gap of 3.2 s"],
] as const) {
  test(`Regenerate gives the same annotations for two parts with ${gap} and a ${step} step`, async ({ page }) => {
    await open(page, BOTH, 21, { findBoxes: false }, V3_FILES);
    const [first, second] = step === "1 s" ? [[1, 10.4], [14.2, 21]] : [[0.1, 10], [13.2, 20.8]];
    const choice = `birdnet-v3@${parseFloat(step)}`;
    await analyseRange(page, choice, first[0], first[1]);
    await analyseRange(page, choice, second[0], second[1]);
    await pickMethod(page, V3);
    await ended(page);
    await page.locator('.cd-fold[data-fold="annotate"] .cd-fold-head').click();
    await page.locator(".cd-add-btn").click();
    const count = (await annotations(page)).length;
    expect(count).toBeGreaterThan(10);
    await expect.poll(async () => (await kept(page)).length).toBe(count);
    const before = await kept(page);
    expect(new Set(before.map((a) => a.split(" ")[0])).size).toBe(2);

    await openTab(page, "Annotations");
    const again = page.locator(".kept-set-regenerate");
    await expect(again).toHaveCount(2);
    for (const i of [0, 1]) {
      await again.nth(i).click();
      await expect(page.locator(".kept-set-progress")).toHaveCount(0, { timeout: 30_000 });
      // The .batm file is saved a moment after the change.
      await page.waitForTimeout(2500);
      expect(await kept(page)).toEqual(before);
    }
  });
}

test("the note about a longer step is not shown for a part that has the shorter one", async ({ page }) => {
  await open(page, BOTH, 21, { findBoxes: false });
  // All windows end to end are there, and not all with 1 s between them.
  await analyseRange(page, "birdnet-v3@1", 0, 10.4);
  await analyseRange(page, "birdnet-v3@1", 14.2, 21);
  await pickMethod(page, V3);
  await pickStep(page, "1 s");
  await ended(page);
  const note = "Results use a 3 s step. Analyse again for a 1 s step.";
  await expect(panel(page)).toContainText(note);
  await choosePart(page, "In view");
  const part = await page.evaluate(() => {
    const t = (window as unknown as { __oversample_test: () => { partStart: number; partEnd: number } }).__oversample_test();
    return [t.partStart, t.partEnd];
  });
  expect(part[1]).toBeLessThan(10.4);
  await expect(panel(page)).not.toContainText(note);
});

test("BirdNET+ V3.0: a reading at the play position does not make a part analysed", async ({ page }) => {
  // Longer than 10 minutes, so it does not start by itself.
  await open(page, V3, 640);
  await expect(button(page, "Analyse")).toBeVisible();
  await choosePart(page, "In view");
  await analyse(page, "Analyse this part");
  // It has not looked for bird boxes there.
  const list = page.locator(".cd-recording");
  await expect(list).toContainText("Analyse whole file to add bird sound boxes.");
  await expect(list).not.toContainText("Bird sounds");
  const readings = () => status(page).then((s) => s.results[0].windows);
  const before = await readings();
  await goTo(page, 0.8);
  await expect.poll(readings).toBeGreaterThan(before);
  await page.waitForTimeout(500);
  await expect(notes(page)).toHaveText(NOT_ANALYSED);
  await expect(button(page, "Analyse this part")).not.toHaveAttribute("aria-disabled", "true");
});

test("BirdNET+ V3.0 with a 1 s step says that some of it has a 3 s step after a Stop", async ({ page }) => {
  await open(page, V3, 60, { waitMs: 700 }, V3_FILES, "1 s");
  const naming = page.locator(".detection-busy-row", { hasText: "Naming bird sound boxes" });
  await expect(naming).toBeVisible({ timeout: 60_000 });
  // The windows end to end are scored first.
  await expect.poll(() => status(page).then((s) => s.results[0]?.windows ?? 0), { timeout: 60_000 }).toBeGreaterThan(20);
  await button(page, "Stop").click();
  await expect(panel(page)).toContainText("Results use a 3 s step. Analyse again for a 1 s step.");
});

test("Birds and bats does not show the failure of a method it does not use", async ({ page }) => {
  await open(page, BOTH, 24, { waitMs: 1200 }, [...V3_FILES, V24_MODEL]);
  await boxesFound(page);
  await button(page, "Analyse").click();
  await runs(page);
  await expect.poll(() => status(page).then((s) => s.results.length), { timeout: 60_000 }).toBeGreaterThan(0);
  await button(page, "Stop").click();
  await expect(panel(page)).toContainText(STOPPED);
  // Its file of names is not on this device, and there is no network.
  await pickMethod(page, "BirdNET V2.4");
  const retry = page.locator(".detection-primary-btn");
  await retry.click();
  await expect(page.locator(".detection-error")).toHaveCount(1);
  await pickMethod(page, BOTH);
  await expect(panel(page)).toContainText(STOPPED);
  await expect(page.locator(".detection-error")).toHaveCount(0);
});

test("a part beside one that was stopped before it had results is not analysed", async ({ page }) => {
  await open(page, BOTH, 60, { waitMs: 900 });
  await boxesFound(page);
  await choosePart(page, "In view");
  await button(page, "Analyse this part").click();
  await runs(page);
  await button(page, "Stop").click();
  await expect(panel(page)).toContainText(STOPPED);
  await goTo(page, 0.95);
  await expect(notes(page)).toHaveText(NOT_ANALYSED);
  await expect(panel(page)).not.toContainText(STOPPED);
});

for (const method of [BOTH, V3]) {
  test(`${method}: the keyboard focus goes to Stop and back, and a mouse click leaves it alone`, async ({ page }) => {
    await open(page, method, 24, { waitMs: 1000 });
    // BirdNET+ V3.0 starts by itself.
    if (method === BOTH) await boxesFound(page);
    else {
      await runs(page);
      await button(page, "Stop").click();
    }
    await expect(button(page, "Stop")).toHaveCount(0);
    const first = page.locator(".cd-action button").first();
    const name = (await first.textContent())!;

    // The space bar plays the recording after a click.
    await first.click();
    await expect(button(page, "Stop")).toBeVisible();
    await page.waitForTimeout(300);
    expect(await focused(page)).not.toBe("Stop");
    await button(page, "Stop").click();
    await expect(button(page, "Stop")).toHaveCount(0);
    await page.waitForTimeout(300);
    expect(await focused(page)).not.toMatch(/^Analyse/);

    await first.focus();
    await page.keyboard.press("Enter");
    await expect.poll(() => focused(page)).toBe("Stop");
    await page.keyboard.press("Enter");
    await expect(button(page, "Stop")).toHaveCount(0);
    await expect.poll(() => focused(page)).toMatch(new RegExp(`^(${name}|Analyse again)$`));

    // Stop has the focus from the keyboard, and is clicked with the mouse.
    await page.keyboard.press("Enter");
    await expect.poll(() => focused(page)).toBe("Stop");
    await button(page, "Stop").click();
    await expect(button(page, "Stop")).toHaveCount(0);
    await page.waitForTimeout(300);
    expect(await focused(page)).not.toMatch(/^Analyse/);
    await first.focus();

    // Held down longer than the time until a key repeats: Enter does not press
    // Stop too. The analysis ends by itself, while the user reads further down.
    await page.setViewportSize({ width: 1280, height: 420 });
    for (let i = 0; i < 8; i++) {
      await page.keyboard.down("Enter");
      await page.waitForTimeout(i === 0 ? 400 : 40);
    }
    await page.keyboard.up("Enter");
    await runs(page);
    await expect.poll(() => focused(page)).toBe("Stop");
    const scrolled = () => panel(page).evaluate((e) => e.scrollTop);
    await panel(page).evaluate((e) => (e.scrollTop = 80));
    expect(await scrolled()).toBe(80);
    await ended(page);
    await expect.poll(() => focused(page)).toBe("Analyse again");
    expect(await scrolled()).toBe(80);
  });
}

test("the keyboard focus comes back to the button for the part", async ({ page }) => {
  await open(page, BOTH, 60, { waitMs: 500 });
  await boxesFound(page);
  await choosePart(page, "In view");
  const part = button(page, "Analyse this part");
  for (const stop of [true, false]) {
    await part.focus();
    await page.keyboard.press("Enter");
    await expect.poll(() => focused(page)).toBe("Stop");
    if (stop) await page.keyboard.press("Enter");
    await ended(page);
    await expect(button(page, "Stop")).toHaveCount(0);
    await expect.poll(() => focused(page)).toBe("Analyse this part");
  }
  // It is analysed now, so another press starts nothing.
  const before = await runIs(page);
  await page.keyboard.press("Enter");
  await page.waitForTimeout(500);
  expect(await runIs(page)).toBe(before);
});

test("the tab can be closed right after a key has started an analysis", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.text().includes("panicked") && errors.push(m.text()));
  await open(page, BOTH, 24, { waitMs: 500 });
  await boxesFound(page);
  await page.locator(".cd-method-btn").click();
  await page.evaluate(async () => {
    const later = () => new Promise((r) => setTimeout(r, 0));
    // The next frame comes after the method is changed.
    const frames: FrameRequestCallback[] = [];
    const frame = window.requestAnimationFrame;
    window.requestAnimationFrame = (f) => frames.push(f);
    document.querySelector<HTMLElement>(".cd-action button")!.click();
    for (let i = 0; i < 20; i++) await later();
    const other = [...document.querySelectorAll<HTMLElement>(".cd-method-opt .preset-main")];
    other.find((e) => e.textContent!.includes("BirdNET V2.4"))!.click();
    for (let i = 0; i < 20; i++) await later();
    window.requestAnimationFrame = frame;
    for (const f of frames) f(performance.now());
  });
  await expect(page.locator(".cd-method-name")).toHaveText("BirdNET V2.4");
  await page.waitForTimeout(500);
  expect(errors).toEqual([]);
});

test("the note about bird boxes goes while they are being found", async ({ page }) => {
  await open(page, V3, 640, { waitMs: 150 });
  await expect(button(page, "Analyse")).toBeVisible();
  // Near the end, because BirdBox reads the recording from its start, and the
  // note goes when it has read the part.
  await goTo(page, 0.9);
  await choosePart(page, "In view");
  await analyse(page, "Analyse this part");
  const list = page.locator(".cd-recording");
  await expect(list).toContainText("Analyse whole file to add bird sound boxes.");
  await button(page, "Analyse whole file").click();
  await runs(page);
  await expect(list).not.toContainText("to add bird sound boxes", { timeout: 3_000 });
  await button(page, "Stop").click();
});

test("a Stop while the file of names downloads is final", async ({ page }) => {
  await open(page, V3, 24, { waitMs: 400 }, [...V3_FILES, V24_MODEL]);
  await ended(page);
  let answer = () => {};
  const held = new Promise<void>((done) => (answer = done));
  let asked = 0;
  await page.route("**/BirdNET-v2.4/**/labels.txt", async (route) => {
    asked++;
    await held;
    await route.abort();
  });
  // It starts by itself.
  await pickMethod(page, "BirdNET V2.4");
  await expect.poll(() => asked).toBe(1);
  await button(page, "Stop").click();
  await expect(button(page, "Stop")).toHaveCount(0);
  // Another analysis goes on when the answer comes.
  await pickMethod(page, V3);
  await pickStep(page, "1 s");
  await button(page, "Analyse again").click();
  await runs(page);
  answer();
  await expect.poll(() => runIs(page), { timeout: 60_000, intervals: [50] }).not.toMatch(/^(Running|LoadingModel)/);
  expect(await runIs(page)).toMatch(/^Done .*BirdNetV3$/);
  await expect(page.locator(".detection-error")).toHaveCount(0);
});

test("BirdNET V2.4: nothing moves when an analysis starts or ends", async ({ page }) => {
  const options = { waitMs: 300, findBoxes: false, embedding: 1024 };
  await open(page, "BirdNET V2.4", 24, options, [V24_MODEL, V24_LABELS]);
  await ended(page);
  await pickStep(page, "1 s");
  await page.evaluate(() => {
    const w = window as unknown as { __places: Set<string> };
    w.__places = new Set();
    const step = () => {
      const top = (s: string) => Math.round(document.querySelector(s)?.getBoundingClientRect().top ?? -1);
      w.__places.add(`${top(".live-emb")} ${top(".cd-recording .cd-head")}`);
      requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  });
  await page.waitForTimeout(300);
  await analyse(page, "Analyse again");
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => [...(window as unknown as { __places: Set<string> }).__places])).toHaveLength(1);
});

test("BirdNET+ V3.0: the list fits the sidebar in a recording of 2 min 30 s", async ({ page }) => {
  await open(page, V3, 150);
  await expect.poll(() => runIs(page), { timeout: 90_000 }).toMatch(/^Done .*BirdNetV3$/);
  await expect(page.locator(".cd-recording .cd-list")).toContainText("2 min 30 s");
  const size = await panel(page).evaluate((e) => [e.scrollWidth, e.clientWidth]);
  expect(size[0]).toBe(size[1]);
});

test("the tab starts with the in-built method in a recording of 96 kHz or more, until a method is picked", async ({ page }) => {
  const bats = (name: string) => {
    const file = path.join(dir, name);
    fs.writeFileSync(file, wav([LEFT], 4, 3));
    return file;
  };
  const method = page.locator(".cd-method-name");
  await storeModels(page, OPTIONS, V3_FILES);
  await page.goto("/");
  await openTab(page, "Calls");
  await expect(method).toHaveText(V3);
  await openIn(page, bats("bats.wav"), null);
  await expect(method).toHaveText("In-built bat call detection");
  await expect(page.locator(".detection-row").first()).toBeVisible({ timeout: 30_000 });
  await openIn(page, recording(20), null);
  await expect(method).toHaveText(V3);
  await openIn(page, bats("bats2.wav"), null);
  await expect(method).toHaveText("In-built bat call detection");
  await pickMethod(page, V3);
  await openIn(page, bats("bats3.wav"), null);
  await page.waitForTimeout(500);
  await expect(method).toHaveText(V3);
});

test("without a recording the tab says so, and does not ask for an Analyse", async ({ page }) => {
  await storeModels(page, OPTIONS, V3_FILES);
  await page.goto("/");
  await openTab(page, "Calls");
  await pickMethod(page, BOTH);
  // With the results switched off.
  await page.locator(".cd-gear").click();
  await page.locator('.cd-settings [data-overlay="Detections"]').locator("input, button").first().click();
  await page.locator(".cd-gear").click();
  for (const method of [BOTH, V3]) {
    await pickMethod(page, method);
    await expect(page.locator(".cd-action")).toHaveText("No recording is open.");
    await expect(panel(page)).not.toContainText("Analyse to list");
    await expect(panel(page)).not.toContainText("Results hidden");
  }
  await openIn(page, recording(24), null);
  await expect(panel(page)).toContainText("Results hidden");
});

test("with a timeline open the tab says that it needs one of its recordings", async ({ page }) => {
  await open(page, BOTH, 24);
  await openIn(page, recording(20), null);
  await page.getByRole("button", { name: /^Project/ }).first().click();
  await page.getByRole("button", { name: "Create project" }).click();
  const row = (name: string) => page.locator(".project-file-item", { hasText: name });
  await expect(row("20s.wav")).toBeVisible({ timeout: 30_000 });
  await row("24s.wav").click();
  await row("20s.wav").click({ modifiers: ["Control"] });
  await page.getByRole("button", { name: "Create Timeline" }).click();
  for (const method of [BOTH, V3, "BirdNET V2.4"]) {
    await pickMethod(page, method);
    const text = "Not available for a timeline. Open one of its recordings.";
    await expect(page.locator(".cd-action")).toHaveText(text);
    await expect(page.locator(".cd-recording")).toBeHidden();
  }
  await pickMethod(page, "In-built bat call detection");
  await expect(page.locator(".part-bar")).toContainText("Not available for a timeline. Open one of its recordings.");
  await expect(page.locator(".cf-panel")).toHaveCount(0);
});
