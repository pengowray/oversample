import { test, expect, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";
import { openIn, snap } from "./streamed_util";
import {
  SECS,
  LEFT,
  RIGHT,
  LEFT_KHZ,
  RIGHT_KHZ,
  callTimes,
  wav,
  stayLocal,
  chButton,
  choose,
  status,
  annotations,
  openV3,
  openWithModels,
  starts,
  species,
  expectSpecies,
  type Sound,
  type Hook,
  V3_BYTES,
  V3_CLASSES,
  V3_CRICKET,
  V3_FILE,
} from "./fake_classifier";

/**
 * Call detection and the classifiers read the channels chosen in the Ch menu
 * of a file with 2 or more channels. With "Stereo" they read the mono mix of a
 * file with 2.
 *
 * Surround left and surround right of the test file have bat calls at
 * different frequencies and a low tone each. The other channels have noise
 * only. The classifier worker is replaced by a script that names the tone it
 * hears, so no model is downloaded or run.
 */
let dir: string;
const at = (name: string) => path.join(dir, name);

test.beforeAll(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-channel-calls-"));
  fs.writeFileSync(at("six.wav"), wav([null, null, null, null, LEFT, RIGHT], 0x3f));
  fs.writeFileSync(at("two.wav"), wav([LEFT, RIGHT], 0x3));
  // Long enough, on a slow computer, for a search to be going on while other
  // channels are chosen.
  fs.writeFileSync(at("long.wav"), wav([null, null, null, null, LEFT, RIGHT], 0x3f, 20));
});
test.afterAll(() => fs.rmSync(dir, { recursive: true, force: true }));

const tabs = (page: Page) => page.locator(".sidebar-tab-dropdown").last();

async function openTab(page: Page, name: string) {
  if (!(await tabs(page).isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  if (((await tabs(page).textContent()) ?? "").includes(name)) return;
  await tabs(page).click();
  await page.locator(".sidebar-tab-option", { hasText: name }).dispatchEvent("mousedown");
  await expect(tabs(page)).toContainText(name);
}

async function pickMethod(page: Page, name: string) {
  await page.locator(".cd-method-btn").click();
  await page.locator(".cd-method-opt .preset-main").getByText(name, { exact: true }).click();
  await expect(page.locator(".cd-method-name")).toHaveText(name);
}

/** The channels whose calls are in the table of detections. */
async function listed(page: Page): Promise<string> {
  const khz = await page.evaluate(() => {
    const table = document.querySelector(".detection-table");
    if (!table) return null;
    const col = [...table.querySelectorAll("th")].findIndex((h) => h.textContent === "kHz");
    return [...table.querySelectorAll("tr.detection-row")].map((r) => parseFloat(r.children[col]?.textContent ?? ""));
  });
  if (!khz) return "no table";
  const within = (range: number[]) => khz.filter((f) => f >= range[0] && f <= range[1]).length;
  const left = within(LEFT_KHZ);
  const right = within(RIGHT_KHZ);
  const other = khz.length - left - right;
  return [left && "left", right && "right", other && `${other} other`].filter(Boolean).join(" and ") || "none";
}

const expectListed = (page: Page, what: string) =>
  expect.poll(() => listed(page), { timeout: 60_000 }).toBe(what);

/** The heading's count of calls. */
const found = (page: Page) => page.locator(".cf-count");
const calls = (s: Sound) => `${callTimes(s, SECS).length} bat calls`;

/** The channels whose call boxes are drawn on the spectrogram, by the lime of
 * the boxes' lines at the calls' frequencies. */
async function drawn(page: Page): Promise<string> {
  const rows = await page.evaluate(() => {
    const c = document.querySelector(".chart-stage canvas") as HTMLCanvasElement;
    const d = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
    return Array.from({ length: c.height }, (_, y) => {
      let n = 0;
      for (let x = 0; x < c.width; x++) {
        const i = (y * c.width + x) * 4;
        if (Math.abs(d[i] - 180) < 14 && Math.abs(d[i + 1] - 240) < 14 && Math.abs(d[i + 2] - 60) < 24) n++;
      }
      return n;
    });
  });
  const inBand = ([lo, hi]: number[]) =>
    rows.slice(Math.floor(rows.length * (1 - hi / 96)), Math.ceil(rows.length * (1 - lo / 96))).reduce((a, b) => a + b, 0);
  return [inBand([36, 48]) > 50 && "left", inBand([68, 82]) > 50 && "right"].filter(Boolean).join(" and ") || "none";
}

const expectDrawn = (page: Page, what: string) =>
  expect.poll(() => drawn(page), { timeout: 30_000 }).toBe(what);

async function openBats(page: Page, file: string, threshold: number | null = null) {
  await page.goto("/");
  await openIn(page, at(file), threshold);
  await openTab(page, "Calls");
  await pickMethod(page, "In-built bat call detection");
  await page.locator(".cd-gear").click();
  await page.locator(".cd-settings").getByRole("switch", { name: /^Call detection results/ }).check();
  await page.locator(".cd-gear").click();
  await expect(page.locator(".cd-settings")).toBeHidden();
  // The list starts with the part in view.
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: "Whole file" }).click();
}

for (const [what, threshold] of [
  ["held in memory", null],
  ["streamed", 1_000_000],
] as const) {
  test(`the call search of a 6-channel file ${what} follows the Ch choice`, async ({ page }) => {
    test.setTimeout(180_000);
    await openBats(page, "six.wav", threshold);
    // The mono mix has both.
    await choose(page, "Mono mix");
    await expectListed(page, "left and right");
    await choose(page, "Surround left");
    await expectListed(page, "left");
    await expect(found(page)).toContainText(calls(LEFT));
    await choose(page, "Surround right");
    await expectListed(page, "right");
    await expect(found(page)).toContainText(calls(RIGHT));
    // A channel with noise only.
    await choose(page, "Centre");
    await expect(page.locator(".cf-panel .voice-message")).toContainText("No calls or clicks found");
    await choose(page, "Surround left");
    await expectListed(page, "left");
    await expect(found(page)).toContainText(calls(LEFT));
  });
}

test("calls of other channels are not drawn while the tab is closed", async ({ page }) => {
  test.setTimeout(120_000);
  await openBats(page, "six.wav");
  await choose(page, "Surround left");
  await expectListed(page, "left");
  await expectDrawn(page, "left");
  // Nothing is searched while the tab is closed.
  await openTab(page, "Info");
  await expectDrawn(page, "left");
  await choose(page, "Surround right");
  await expectDrawn(page, "none");
  await choose(page, "Surround left");
  await expectDrawn(page, "left");
  await choose(page, "Surround right");
  await expectDrawn(page, "none");
  await openTab(page, "Calls");
  await expectListed(page, "right");
  await expectDrawn(page, "right");
});

test("other channels chosen during a search start a search of their own", async ({ page }) => {
  test.setTimeout(180_000);
  await openBats(page, "long.wav");
  await choose(page, "Centre");
  await expect(page.locator(".cf-panel .voice-message")).toContainText("No calls or clicks found", { timeout: 60_000 });
  // Choose each in turn, the next one while the search of the last goes on. A
  // search that was stopped leaves no result, so each choice starts one. At
  // full speed a search ends in 0.1 s.
  const slow = await page.context().newCDPSession(page);
  await slow.send("Emulation.setCPUThrottlingRate", { rate: 10 });
  const searching = await page.evaluate(async () => {
    const frame = () => new Promise((r) => requestAnimationFrame(r));
    let n = 0;
    for (const name of ["Surround left", "Surround right", "Surround left", "Surround right"]) {
      (document.querySelector('button.layer-btn[title^="Channel"]') as HTMLElement).click();
      const option = () =>
        [...document.querySelectorAll<HTMLElement>('.channel-menu [role="option"]')].find((o) => o.textContent === name);
      while (!option()) await frame();
      option()!.click();
      for (let i = 0; i < 120; i++) {
        await frame();
        const done = document.querySelector<HTMLElement>(".detection-progress-fill")?.style.width;
        if (done && done !== "0%") {
          n += done === "100%" ? 0 : 1;
          break;
        }
      }
    }
    return n;
  });
  expect(searching).toBe(4);
  await slow.send("Emulation.setCPUThrottlingRate", { rate: 1 });
  await expectListed(page, "right");
  // The count grows while the calls are measured.
  const settled = async () => {
    const before = await found(page).textContent();
    await page.waitForTimeout(1500);
    return before === (await found(page).textContent());
  };
  await expect.poll(settled, { timeout: 30_000 }).toBe(true);
  const right = await found(page).textContent();
  await choose(page, "Surround left");
  await expectListed(page, "left");
  await expect(found(page)).not.toHaveText(right!);
  // The search that ended is kept.
  await choose(page, "Surround right");
  await expectListed(page, "right");
  await expect(found(page)).toHaveText(right!);
});

test("annotations already added stay when other channels are chosen", async ({ page }) => {
  test.setTimeout(120_000);
  await openBats(page, "six.wav");
  await choose(page, "Surround left");
  await expectListed(page, "left");
  await page.locator('.cd-fold[data-fold="trains"] .cd-fold-head').click();
  await page.locator(".cd-add-btn").click();
  await expect.poll(async () => (await annotations(page)).length).toBeGreaterThan(0);
  const added = await annotations(page);
  await choose(page, "Surround right");
  await expectListed(page, "right");
  expect(await annotations(page)).toEqual(added);
});

test("Birds and bats needs Analyse again for other channels", async ({ page }) => {
  test.setTimeout(120_000);
  // Analyse fails, after asking for the search.
  await stayLocal(page);
  await openBats(page, "six.wav");
  await pickMethod(page, "Birds and bats");
  await choose(page, "Surround left");
  const recording = page.locator(".cd-recording");
  const calls = recording.locator("tr.detection-row", { hasText: "Bat call" });
  await page.locator(".detection-primary-btn").click();
  await expect(calls.first()).toBeVisible({ timeout: 30_000 });
  await expectDrawn(page, "left");
  await expect(page.locator(".detection-error")).toBeVisible();
  await choose(page, "Surround right");
  await expect(calls).toHaveCount(0);
  await expectDrawn(page, "none");
  await expect(recording).toContainText("Analyse to list the species found in this recording.");
  await expect(page.locator(".detection-error")).toHaveCount(0);
  await choose(page, "Surround left");
  await expect(calls.first()).toBeVisible({ timeout: 30_000 });
  await expectDrawn(page, "left");
});

async function chooseStereo(page: Page, name: string) {
  await chButton(page).click();
  await page.locator(".layer-panel .layer-panel-opt").getByText(name, { exact: true }).click();
  // Time for a new search or run to begin, if one did.
  await page.waitForTimeout(500);
}

test("in a stereo file the list, the boxes and the trains are of the chosen channel", async ({ page }) => {
  test.setTimeout(120_000);
  await openBats(page, "two.wav");
  await expectListed(page, "left and right");
  await expectDrawn(page, "left and right");
  const counts = new Map<string, string>();
  const trains = page.locator('.cd-fold[data-fold="trains"] .cd-fold-head');
  for (const [name, has] of [
    ["Left", "left"],
    ["Right", "right"],
    ["Mono (L+R)", "left and right"],
    ["Stereo", "left and right"],
  ]) {
    await chooseStereo(page, name);
    await expectListed(page, has);
    await expectDrawn(page, has);
    counts.set(name, (await trains.textContent())!);
  }
  const nTrains = (name: string) => parseInt(counts.get(name)!);
  expect(nTrains("Mono (L+R)")).toBe(nTrains("Left") + nTrains("Right"));
});

/** The results of the channels now chosen. */
const chosen = async (page: Page) => (await status(page)).results.filter((r) => r.chosen);

test("a classifier reads the channels chosen and keeps each choice's results", async ({ page }) => {
  test.setTimeout(120_000);
  const asked = await openV3(page, at("six.wav"), true);
  await choose(page, "Mono mix");
  await openTab(page, "Calls");
  await expect(page.locator(".cd-method-name")).toHaveText("BirdNET+ V3.0");
  // Each new choice is analysed without pressing Analyse, as a new file is.
  await expectSpecies(page, "both");
  await choose(page, "Surround left");
  await expectSpecies(page, "left");
  await expect.poll(async () => (await chosen(page)).map((r) => r.complete)).toEqual([true]);
  await choose(page, "Surround right");
  await expectSpecies(page, "right");
  await expect.poll(async () => (await chosen(page)).map((r) => r.complete)).toEqual([true]);
  const runs = starts(asked);
  // Earlier choices show their results again without another run.
  for (const [name, what] of [["Surround left", "left"], ["Surround right", "right"]]) {
    await choose(page, name);
    await expectSpecies(page, what);
  }
  await page.waitForTimeout(500);
  expect(starts(asked)).toBe(runs);
});

test("other channels chosen during a classifier run stop it", async ({ page }) => {
  test.setTimeout(120_000);
  // Of more than one piece.
  const asked = await openV3(page, at("long.wav"), true, 2000);
  await choose(page, "Surround left");
  await openTab(page, "Calls");
  // The first piece's windows are in, and the run waits for the worker.
  await expectSpecies(page, "left");
  // The live view's reading of that window can be in the list before the run
  // has loaded its model.
  await expect.poll(async () => (await status(page)).run).toContain("Running");
  await choose(page, "Surround right");
  await expect.poll(() => asked).toContain("cancel");
  await expectSpecies(page, "right");
  await expect
    .poll(async () => (await chosen(page)).map((r) => r.complete), { timeout: 60_000 })
    .toEqual([true]);
  await expectSpecies(page, "right");
  // What was analysed of the first choice is kept, as when files are switched.
  await choose(page, "Surround left");
  await expectSpecies(page, "left");
  expect((await chosen(page)).map((r) => r.complete)).toEqual([false]);
});

test("the live view's readings are of the channels chosen", async ({ page }) => {
  test.setTimeout(120_000);
  // Analyse never finishes a piece, so every window comes from the live view.
  const asked = await openV3(page, at("six.wav"), false);
  const stop = () =>
    page.evaluate(() => (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.cancel());
  await choose(page, "Surround left");
  await openTab(page, "Calls");
  await expect.poll(() => starts(asked)).toBe(1);
  await stop();
  // Paused: the reading at the play position.
  await expectSpecies(page, "left");
  await choose(page, "Surround right");
  await expect.poll(() => starts(asked)).toBe(2);
  await stop();
  await expectSpecies(page, "right");
  // Playing: other channels are chosen on the way.
  const windows = async () => (await chosen(page))[0]?.windows ?? 0;
  const paused = await windows();
  await page.locator('button[title^="1:1"]').first().click();
  await page.keyboard.press("Space");
  await expect.poll(windows, { timeout: 30_000 }).toBeGreaterThan(paused);
  await choose(page, "Surround left");
  await expect.poll(async () => (await snap(page)).isPlaying, { timeout: 30_000 }).toBe(false);
  await expectSpecies(page, "left");
  await choose(page, "Surround right");
  await expectSpecies(page, "right");
});

test("in a stereo file a classifier reads the channel chosen, and keeps each choice's results", async ({ page }) => {
  test.setTimeout(120_000);
  const asked = await openV3(page, at("two.wav"), true);
  await openTab(page, "Calls");
  await expectSpecies(page, "both");
  await expect.poll(async () => (await status(page)).results.map((r) => r.complete)).toEqual([true]);
  const runs = starts(asked);
  for (const [name, has] of [["Left", "left"], ["Right", "right"]]) {
    await chooseStereo(page, name);
    await expectSpecies(page, has);
    await expect.poll(async () => (await chosen(page)).map((r) => r.complete)).toEqual([true]);
  }
  expect((await status(page)).results).toHaveLength(3);
  expect(starts(asked)).toBe(runs + 2);
  // Both are read mixed: the results are still there.
  for (const name of ["Stereo", "Mono (L+R)"]) {
    await chooseStereo(page, name);
    expect(await species(page)).toBe("both");
  }
  expect(starts(asked)).toBe(runs + 2);
});

test("a match below the minimum confidence is listed in grey, marked low", async ({ page }) => {
  test.setTimeout(120_000);
  // 0 to 3 s: Black-faced Warbler at 0.90. 3 to 6 s: House Cricket at 0.12.
  await openWithModels(
    page,
    at("two.wav"),
    {
      analyse: true,
      waitMs: 0,
      tones: [LEFT.tone, RIGHT.tone],
      classes: V3_CLASSES,
      extra: V3_CRICKET,
      extraConfidence: 0.12,
    },
    [{ name: V3_FILE, bytes: V3_BYTES }],
  );
  await openTab(page, "Calls");
  const rows = page.locator(".cd-list tbody tr.detection-row");
  await expect(rows).toHaveCount(2, { timeout: 30_000 });
  await expect(rows.nth(0)).toContainText("Black-faced Warbler");
  await expect(rows.nth(0).locator(".low-tag")).toHaveCount(0);
  await expect(rows.nth(1)).toContainText("House Cricket");
  await expect(rows.nth(1)).toContainText("0.12");
  await expect(rows.nth(1).locator(".low-tag")).toHaveText("low");
  await expect(rows.nth(1).locator(".low-tag")).toHaveAttribute("title", "Below the minimum confidence");

  await page.getByText("Every window", { exact: true }).click();
  const windows = page.locator(".detection-list tbody tr.detection-row", { hasText: "0.12" });
  await expect(windows.last().locator(".low-tag")).toHaveText("low");
  await page.screenshot({ path: "test-results/low-match.png" });

  // Its grey label above the spectrogram is a press like the others.
  await expect(page.locator(".detection-top3")).toHaveCount(0);
  await page.locator(".main-view .zoom-half-time button").dblclick();
  await expect.poll(async () => (await snap(page)).visibleTime).toBeCloseTo(SECS, 1);
  await expect(page.locator(".zoom-popup")).toHaveCount(0);
  const chart = (await page.locator(".main-view .chart-stage > canvas").first().boundingBox())!;
  const x = await page.evaluate(() => {
    const s = (window as any).__oversample_test();
    // The second window, 3 to 6 s.
    return ((4.5 - s.scrollOffset) * s.zoom) / s.timeRes;
  });
  expect(x).toBeLessThan(chart.width);
  await page.mouse.click(chart.x + x, chart.y + 8);
  await expect(page.locator(".detection-top3")).toContainText("Top 3 in window");
  await expect(page.locator(".detection-top3 tr").first()).toContainText("low 0.12");

  // At a minimum of 0.1 it is a match like the others.
  const minimum = page.getByRole("slider", { name: "Minimum confidence" });
  if (!(await minimum.isVisible())) await page.locator(".cd-gear").click();
  await minimum.fill("0.1");
  await expect(rows).toHaveCount(2);
  await expect(page.locator(".cd-list .low-tag")).toHaveCount(0);
});
