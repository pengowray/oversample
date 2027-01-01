import { test, expect, type Page } from "@playwright/test";
import fs from "fs";

/**
 * The Calls tab (src/components/file_sidebar/call_detection_panel*):
 * the method drop-down, the settings opened from the gear, the pin that
 * shows a species in a row above the spectrogram, and folds that stay open
 * across a reload. Results come from the classifier test hook's `seed`, so
 * no model is downloaded or run.
 */

function noiseWav(sampleRate: number, seconds: number, seed = 1234): Buffer {
  const n = Math.floor(sampleRate * seconds);
  const data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    data.writeInt16LE(Math.round((seed / 0xffffffff - 0.5) * 0.05 * 32767), i * 2);
  }
  const header = Buffer.alloc(44);
  header.write("RIFF", 0);
  header.writeUInt32LE(36 + data.length, 4);
  header.write("WAVEfmt ", 8);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(sampleRate, 24);
  header.writeUInt32LE(sampleRate * 2, 28);
  header.writeUInt16LE(2, 32);
  header.writeUInt16LE(16, 34);
  header.write("data", 36);
  header.writeUInt32LE(data.length, 40);
  return Buffer.concat([header, data]);
}

/** Two species over four 3 s windows: Blackbird in three, Robin in one. */
const SEED = JSON.stringify({
  method: "birdnet",
  labels: ["Turdus merula_Common Blackbird", "Erithacus rubecula_European Robin", "Engine_Engine"],
  windows: [
    [0, 3, [[0, 0.91], [1, 0.2]]],
    [3, 6, [[0, 0.62]]],
    [6, 9, [[1, 0.55], [0, 0.1]]],
    [9, 12, [[0, 0.33]]],
  ],
});

async function openFile(page: Page) {
  await page.goto("/");
  await page.waitForFunction(() => typeof (window as { __oversample_classifier?: unknown }).__oversample_classifier === "object");
  const name = "call-detection-test.wav";
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer: noiseWav(48_000, 12) });
  await expect(page.locator(".file-item", { hasText: name })).toBeVisible({ timeout: 30_000 });
  // The right sidebar's tab menu: Calls.
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  if (!((await tabs.textContent()) ?? "").includes("Calls")) {
    await tabs.click();
    await page.locator(".sidebar-tab-option", { hasText: /^Calls$/ }).dispatchEvent("mousedown");
  }
  await expect(page.locator(".cd-method-btn")).toBeVisible();
}

async function pickMethod(page: Page, name: string) {
  await page.locator(".cd-method-btn").click();
  await expect(page.locator(".cd-method-menu")).toBeVisible();
  // By the option's name only: a description can name another method.
  await page.locator(".cd-method-opt .preset-main").getByText(name, { exact: true }).click();
  await expect(page.locator(".cd-method-menu")).toBeHidden();
  await expect(page.locator(".cd-method-name")).toHaveText(name);
}

async function seed(page: Page) {
  const err = await page.evaluate(
    (s) => (window as unknown as { __oversample_classifier: { seed: (j: string) => string } }).__oversample_classifier.seed(s),
    SEED,
  );
  expect(err).toBe("");
}

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    if (!sessionStorage.getItem("cd-test-started")) {
      sessionStorage.setItem("cd-test-started", "1");
      localStorage.removeItem("oversample_score_strips");
      localStorage.removeItem("oversample_call_detection_folds");
    }
  });
});

test("the method drop-down switches methods and closes on Escape", async ({ page }) => {
  await openFile(page);
  await pickMethod(page, "BirdNET V2.4");
  await expect(page.locator(".cd-method-help")).toContainText("Bird species");
  await expect(page.locator(".cd-recording .cd-head-title")).toHaveText("In this recording");
  await pickMethod(page, "In-built bat call detection");
  await expect(page.locator(".cd-method-help")).toHaveCount(0);
  await page.locator(".cd-method-btn").click();
  await expect(page.locator(".cd-method-menu")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.locator(".cd-method-menu")).toBeHidden();
  // The menu is on top where it is drawn.
  await page.locator(".cd-method-btn").click();
  const onTop = await page.evaluate(() => {
    const opt = document.querySelectorAll(".cd-method-opt")[3] as HTMLElement;
    const r = opt.getBoundingClientRect();
    const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return !!hit && opt.contains(hit);
  });
  expect(onTop).toBe(true);
});

test("the settings open beside Analyse, inside the sidebar", async ({ page }) => {
  await openFile(page);
  await pickMethod(page, "BirdNET V2.4");
  await expect(page.locator(".cd-in-force")).toContainText("Min confidence 0.05");
  await page.locator(".cd-gear").click();
  const settings = page.locator(".cd-settings");
  await expect(settings).toBeVisible();
  await expect(settings).toContainText("Minimum confidence");
  await expect(settings).toContainText("Call detection results");
  // Not cut off: inside the sidebar and the window, and drawn on top.
  const fits = await page.evaluate(() => {
    const s = document.querySelector(".cd-settings")!.getBoundingClientRect();
    const panel = document.querySelector(".cd-panel")!.getBoundingClientRect();
    const hit = document.elementFromPoint(s.left + s.width / 2, s.top + 10);
    return {
      inside: s.left >= panel.left - 0.5 && s.right <= panel.right + 0.5 && s.right <= window.innerWidth,
      onTop: !!hit && document.querySelector(".cd-settings")!.contains(hit),
    };
  });
  expect(fits).toEqual({ inside: true, onTop: true });
  // With results, turning the results off puts a note under the settings in force.
  await seed(page);
  await settings.getByRole("switch", { name: /^Call detection results/ }).check();
  await expect(page.locator(".cd-hidden-note")).toHaveCount(0);
  await settings.getByRole("switch", { name: /^Call detection results/ }).uncheck();
  await expect(page.locator(".cd-hidden-note")).toContainText("Results hidden");
  await page.locator(".cd-in-force").click();
  await expect(settings).toBeHidden();
});

test("the rows above the spectrogram follow the Call detection results switch, and the method None hides them", async ({ page }) => {
  await openFile(page);
  await pickMethod(page, "BirdNET V2.4");
  await seed(page);
  const strips = page.locator(".score-strips-row");
  await expect(strips).toBeVisible();
  await page.locator(".cd-gear").click();
  const sw = page.locator(".cd-settings").getByRole("switch", { name: /^Call detection results/ });
  await sw.uncheck();
  await expect(strips).toBeHidden();
  const note = page.locator(".cd-hidden-note");
  await expect(note).toContainText("Results hidden");
  // The pins and the search box are off, and say why.
  await page.locator(".cd-in-force").click();
  const search = page.locator(".strip-search-input");
  await expect(search).toHaveAttribute("aria-disabled", "true");
  await expect(search).toHaveAttribute("title", '"Call detection results" is off.');
  await search.click({ force: true });
  await page.keyboard.type("engine");
  await expect(search).toHaveValue("");
  const pin = page.locator(".cd-list tr", { hasText: "Common Blackbird" }).locator(".cd-pin");
  await expect(pin).toHaveAttribute("aria-disabled", "true");
  await expect(pin).toHaveAttribute("title", /"Call detection results" is off\.$/);
  await pin.click({ force: true });
  await expect(pin).toHaveAttribute("aria-pressed", "true");
  // Show, beside the note, turns the results on again.
  await note.getByRole("button", { name: "Show" }).click();
  await expect(note).toHaveCount(0);
  await expect(strips).toBeVisible();
  await expect(pin).not.toHaveAttribute("aria-disabled", "true");
  await expect(search).not.toHaveAttribute("aria-disabled", "true");
  // None: no rows, no list of results, and nothing for the overlay in the Layers menu.
  await pickMethod(page, "None");
  await expect(strips).toBeHidden();
  await expect(page.locator(".cd-recording")).toHaveCount(0);
  await expect(page.locator(".cd-action-row")).toHaveCount(0);
  await page.locator(".overlays-btn").click();
  await expect(page.locator(".layer-panel .overlay-list").first()).toBeVisible();
  await expect(page.locator('.layer-panel .overlay-row[data-overlay="Detections"] .overlay-row-switch')).toHaveAttribute("aria-disabled", "true");
  await page.keyboard.press("Escape");
  // The results are held: they are back with the method.
  await pickMethod(page, "BirdNET V2.4");
  await expect(strips).toBeVisible();
});

test("species found get rows above the spectrogram, and a pin removes or adds one", async ({ page }) => {
  await openFile(page);
  await pickMethod(page, "BirdNET V2.4");
  const strips = page.locator(".score-strips-row");
  await expect(strips).toBeHidden();
  await seed(page);
  const row = page.locator(".cd-list tr", { hasText: "Common Blackbird" });
  await expect(row).toBeVisible();
  await expect(page.locator(".cd-recording .cd-head-fact")).toHaveText("2 species, 4 windows");
  // Both species found have a row without a pin being pressed first.
  const pin = row.locator(".cd-pin");
  const robinPin = page.locator(".cd-list tr", { hasText: "European Robin" }).locator(".cd-pin");
  await expect(strips).toBeVisible();
  await expect(pin).toHaveAttribute("aria-pressed", "true");
  await expect(pin).toHaveAttribute("aria-label", "Remove Common Blackbird from above the spectrogram");
  await expect(robinPin).toHaveAttribute("aria-pressed", "true");
  const height = async () => (await strips.boundingBox())!.height;
  const two = await height();
  // The pin removes the row, and that is saved.
  await pin.click();
  await expect(pin).toHaveAttribute("aria-pressed", "false");
  await expect(pin).toHaveAttribute("aria-label", "Show Common Blackbird above the spectrogram");
  await expect.poll(height).toBeLessThan(two);
  const saved = () => page.evaluate(() => JSON.parse(localStorage.getItem("oversample_score_strips") ?? "{}"));
  expect(JSON.stringify((await saved()).hidden)).toContain("Turdus merula");
  // And puts it back.
  await pin.click();
  await expect(pin).toHaveAttribute("aria-pressed", "true");
  await expect.poll(height).toBe(two);
  expect((await saved()).hidden).toEqual([]);
  // A class added by the search is listed too, and its pin removes it.
  await page.locator(".strip-search-input").fill("song thr");
  await expect(page.locator(".strip-search-empty")).toHaveText("No species found");
  await page.locator(".strip-search-input").fill("engine");
  await page.locator(".strip-search-option", { hasText: "Engine" }).dispatchEvent("mousedown");
  await expect(page.locator(".cd-list tr", { hasText: "Engine" }).locator(".cd-pin")).toHaveAttribute("aria-pressed", "true");
  expect(JSON.stringify((await saved()).species)).toContain("Engine");
  await page.locator(".cd-list tr", { hasText: "Engine" }).locator(".cd-pin").click();
  await expect(page.locator(".cd-list tr", { hasText: "Engine" })).toHaveCount(0);
  // Every row removed: nothing above the spectrogram.
  await pin.click();
  await robinPin.click();
  await expect(strips).toBeHidden();
});

test("folds stay open across a reload", async ({ page }) => {
  await openFile(page);
  await pickMethod(page, "BirdNET V2.4");
  await seed(page);
  const fold = page.locator('.cd-fold[data-fold="windows"]');
  await expect(fold.locator(".cd-fold-head")).toHaveAttribute("aria-expanded", "false");
  await fold.locator(".cd-fold-head").click();
  await expect(fold.locator(".cd-fold-body")).toBeVisible();
  await expect(fold.locator(".cd-fold-body tr", { hasText: "European Robin" })).toBeVisible();
  const annotate = page.locator('.cd-fold[data-fold="annotate"] .cd-fold-head');
  await expect(annotate).toHaveText(/Keep as annotations/);
  await openFile(page);
  await pickMethod(page, "BirdNET V2.4");
  await seed(page);
  await expect(page.locator('.cd-fold[data-fold="windows"] .cd-fold-head')).toHaveAttribute("aria-expanded", "true");
  await expect(page.locator('.cd-fold[data-fold="annotate"] .cd-fold-head')).toHaveAttribute("aria-expanded", "false");
});

/** BirdNET+ V3.0 windows every 1.5 s: a robin in the one at 1.5 s. */
const V3_SEED = JSON.stringify({
  method: "birdnet-v3",
  labels: ["Turdus merula_Common Blackbird", "Erithacus rubecula_European Robin"],
  windows: [
    [0, 3, [[0, 0.8]]],
    [1.5, 4.5, [[1, 0.6], [0, 0.2]]],
    [3, 6, [[0, 0.1]]],
    [4.5, 7.5, [[1, 0.2]]],
    [6, 9, [[0, 0.4]]],
  ],
});

/** As V3_SEED, with no blackbird from 0.25, the minimum confidence. */
const LOW_SEED = V3_SEED.replace("0.8", "0.2").replace("0.4", "0.2");

/**
 * Window boxes, as BirdBox's model gives them: [window start, t0, t1, f0, f1,
 * confidence]. The robin's window names the first; the second's window
 * scores only a blackbird at 0.10, so it has no name; the third is below the
 * default minimum box confidence of 0.30.
 */
const BOX_SEED = JSON.stringify({
  raw: [
    [1.5, 2.4, 2.8, 2000, 4000, 0.7],
    [3.0, 3.9, 4.2, 5000, 7000, 0.5],
    [6.0, 7.0, 7.4, 3000, 6000, 0.2],
  ],
  samples: 12 * 32000,
});

type Hook = { seed: (j: string) => string; seedBoxes: (j: string) => string; boxes: () => string };

/** Pixels of the spectrogram in the bird boxes' lime. */
/** Pixels of the boxes' colour. `within`: how far each of red, green and blue can be
 * from it. A line between two pixels has a darker colour in both. */
async function limePixels(page: Page, within = [12, 12, 16]): Promise<number> {
  return page.evaluate((within) => {
    const c = document.querySelector(".chart-stage canvas") as HTMLCanvasElement;
    const d = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
    let n = 0;
    for (let i = 0; i < d.length; i += 4) {
      if ([180, 240, 60].every((v, c) => Math.abs(d[i + c] - v) < within[c])) n++;
    }
    return n;
  }, within);
}

test("bird sound boxes are drawn and named from BirdNET+ V3.0", async ({ page }) => {
  await page.addInitScript(() => localStorage.removeItem("oversample_bird_boxes"));
  await openFile(page);
  await pickMethod(page, "BirdNET+ V3.0");
  const errs = await page.evaluate(
    ([a, b]) => {
      const h = (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier;
      return [h.seed(a), h.seedBoxes(b)];
    },
    [V3_SEED, BOX_SEED],
  );
  expect(errs).toEqual(["", ""]);
  const hook = () =>
    page.evaluate(() => JSON.parse((window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.boxes()));
  // On by default.
  await page.locator(".cd-gear").click();
  const settings = page.locator(".cd-settings");
  await expect(settings.getByLabel("Draw a box round each bird sound")).toBeChecked();
  await settings.getByRole("switch", { name: /^Call detection results/ }).check();
  await expect(page.locator(".cd-in-force")).toContainText("One box per phrase");
  await expect(page.locator(".cd-in-force")).toContainText("Min box confidence 0.30");
  await expect(settings).toContainText("Minimum box confidence");
  const row = page.locator(".cd-list tr", { hasText: "Bird sounds" });
  await expect(row).toContainText("Bird sounds: 2 boxes");
  await expect(row).toContainText("0.70");
  const boxes = await hook();
  expect(boxes.map((b: { name: string | null }) => b.name)).toEqual(["European Robin", null]);
  expect(boxes[0].species.map((s: [string, number]) => s[0])).toEqual(["European Robin", "Common Blackbird"]);
  expect(boxes[1].species.map((s: [string, number]) => s[0])).toEqual(["Common Blackbird"]);
  await expect.poll(() => limePixels(page)).toBeGreaterThan(50);
  // A lower minimum keeps the third box.
  await settings.getByLabel("Minimum box confidence").fill("0.15");
  await expect(row).toContainText("Bird sounds: 3 boxes");
  await settings.getByRole("button", { name: "Call", exact: true }).click();
  await expect(page.locator(".cd-in-force")).toContainText("One box per call");
  await expect(page.locator(".cd-in-force")).toContainText("Min box confidence 0.15");
  // The row shows the best box and opens its card.
  await row.click();
  await expect.poll(() => limePixels(page)).toBeGreaterThan(50);
  // Turning it off hides the boxes, and the setting is saved.
  await settings.getByLabel("Draw a box round each bird sound").uncheck();
  await expect(row).toHaveCount(0);
  await expect.poll(() => limePixels(page)).toBe(0);
  expect(await page.evaluate(() => localStorage.getItem("oversample_bird_boxes"))).toBe("false");
});

/** The Layers menu's row of Call detection, and its overlay button. */
async function layersRow(page: Page) {
  await page.locator(".overlays-btn").click();
  const row = page.locator('.layer-panel .overlay-row[data-overlay="Detections"]');
  await expect(row).toBeVisible();
  return { row, overlay: row.locator(".overlay-row-switch") };
}

for (const method of ["BirdNET+ V3.0", "Birds and bats"]) {
  test(`${method}: the Layers menu hides bird boxes that are not named yet`, async ({ page }) => {
    await page.addInitScript(() => localStorage.removeItem("oversample_bird_boxes"));
    await openFile(page);
    await pickMethod(page, method);
    // As after an Analyse that was stopped: BirdBox has found boxes, and BirdNET+
    // V3.0 has no scores.
    const err = await page.evaluate(
      (b) => (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.seedBoxes(b),
      BOX_SEED,
    );
    expect(err).toBe("");
    await expect.poll(() => limePixels(page)).toBeGreaterThan(50);
    const { row, overlay } = await layersRow(page);
    await expect(overlay).toHaveAttribute("aria-checked", "true");
    await expect(overlay).not.toHaveAttribute("aria-disabled", "true");
    await expect(row).not.toContainText("no results yet");
    await overlay.click();
    await expect(overlay).toHaveAttribute("aria-checked", "false");
    await expect.poll(() => limePixels(page)).toBe(0);
    await overlay.click();
    await expect.poll(() => limePixels(page)).toBeGreaterThan(50);
  });
}

test("BirdNET+ V3.0: the Layers menu's button is off when no box reaches the minimum confidence", async ({ page }) => {
  await openFile(page);
  await pickMethod(page, "BirdNET+ V3.0");
  await page.evaluate(
    () => (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.seedBoxes('{"raw":[[1.5,2.4,2.8,2000,4000,0.2]],"samples":384000}'),
  );
  const { row, overlay } = await layersRow(page);
  await expect(overlay).toHaveAttribute("aria-disabled", "true");
  await expect(row).toContainText("BirdNET+ V3.0: no results yet");
});

test("Birds and bats lists the birds that BirdNET+ V3.0 names and no bird box has", async ({ page }) => {
  await openFile(page);
  await pickMethod(page, "Birds and bats");
  const seeds = (windows: unknown[], boxes: string) =>
    page.evaluate(
      ([a, b]) => {
        const h = (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier;
        return [h.seed(a), h.seedBoxes(b)];
      },
      [
        JSON.stringify({
          method: "birdnet-v3",
          labels: ["Turdus merula_Common Blackbird", "Erithacus rubecula_European Robin", "Strix aluco_Tawny Owl"],
          birds: [true, true, true],
          windows,
        }),
        boxes,
      ],
    );
  const list = page.locator(".cd-recording .cd-list");
  const row = (name: string) => list.locator("tr", { hasText: name });
  const heading = page.locator(".cd-recording .cd-head");

  // No box at all: from the minimum confidence, 0.25, a bird is still listed.
  const none = JSON.stringify({ raw: [], samples: 12 * 32000 });
  const windows = [
    [0, 3, [[2, 0.3]]],
    [1.5, 4.5, [[0, 0.1]]],
    [3, 6, []],
    [4.5, 7.5, []],
    [6, 9, []],
    [9, 12, []],
  ];
  expect(await seeds(windows, none)).toEqual(["", ""]);
  await expect(row("Tawny Owl")).toContainText("no box");
  await expect(row("Tawny Owl").locator("td").last()).toHaveText("0.30");
  await expect(row("Tawny Owl")).not.toHaveClass(/detection-row-other/);
  await expect(heading).toContainText("1 species");
  await expect(page.locator(".cd-recording")).not.toContainText(/No birds|Nothing|no species/i);
  await expect(row("Common Blackbird")).toHaveCount(0);

  // The robin has a box. The owl, at the same time as it, has not, and the
  // blackbird scores 0.10 for a box and 0.40 at another time.
  windows[1] = [1.5, 4.5, [[1, 0.6], [2, 0.3], [0, 0.2]]];
  windows[2] = [3, 6, [[0, 0.1]]];
  windows[4] = [6, 9, [[0, 0.4]]];
  expect(await seeds(windows, BOX_SEED)).toEqual(["", ""]);
  await expect(row("European Robin")).toContainText("1 box");
  await expect(row("Tawny Owl")).toContainText("no box");
  await expect(row("Common Blackbird")).toHaveCount(1);
  await expect(row("Common Blackbird")).toContainText("no box");
  await expect(row("Common Blackbird").locator("td").last()).toHaveText("0.40");
  await expect(heading).toContainText("3 species");
  // Which limit is which.
  await expect(page.locator(".cd-in-force")).toContainText("Min confidence 0.25, bird box names 0.35");
});

test("a bird whose box is just outside the part is not listed in it", async ({ page }) => {
  await openFile(page);
  await pickMethod(page, "Birds and bats");
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: "In view" }).last().click();
  await expect(page.locator(".part-name")).toHaveText("In view");
  const end = await page.evaluate(() => (window as unknown as { __oversample_test: () => { partEnd: number } }).__oversample_test().partEnd);
  expect(end).toBeLessThan(9);
  // The robin calls from 0.1 to 0.5 s after the part, and the owl in it,
  // without a box. The windows that have the robin begin in the part.
  const [t0, t1] = [end + 0.1, end + 0.5];
  const clip = 1.5 * Math.round((end + 0.3 - 1.5) / 1.5);
  const seed = (knownWhen: boolean) => {
    const windows = Array.from({ length: 7 }, (_, i) => {
      const from = i * 1.5;
      if (from === 0) return [0, 3, [[1, 0.5]]];
      if (from >= t1 || from + 3 <= t0) return [from, from + 3, []];
      // A bit for each third of a second in which it is heard.
      const steps = Array.from({ length: 9 }, (_, k) => from + k / 3);
      const heard = steps.reduce((bits, at, k) => (at >= end && at < t1 ? bits | (1 << k) : bits), 0);
      return [from, from + 3, [[0, 0.6, knownWhen ? heard : 0]]];
    });
    return page.evaluate(
      ([a, b]) => {
        const h = (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier;
        return [h.seed(a), h.seedBoxes(b)];
      },
      [
        JSON.stringify({ method: "birdnet-v3", labels: ["Erithacus rubecula_European Robin", "Strix aluco_Tawny Owl"], birds: [true, true], windows }),
        JSON.stringify({ raw: [[clip, t0, t1, 2000, 4000, 0.7]], samples: 12 * 32000 }),
      ],
    );
  };
  const row = (name: string) => page.locator(".cd-recording .cd-list tr", { hasText: name });
  const part = async (name: string) => {
    await page.locator(".part-button").click();
    await page.locator(".part-menu .part-opt", { hasText: name }).last().click();
  };
  for (const knownWhen of [true, false]) {
    expect(await seed(knownWhen)).toEqual(["", ""]);
    await expect(row("Tawny Owl")).toContainText("no box");
    await expect(row("Tawny Owl")).toHaveAttribute("title", /^No bird box in this part has this name\. /);
    await expect(row("European Robin")).toHaveCount(0);
    await part("Whole file");
    await expect(row("European Robin")).toContainText("1 box");
    await expect(row("Tawny Owl")).toHaveAttribute("title", /^No bird box has this name\. /);
    await part("In view");
  }
});

test("the confidences of Birds and bats are readable in the sidebar's first width", async ({ page }) => {
  await openFile(page);
  await pickMethod(page, "Birds and bats");
  const names = ["Myotis myotis_Greater Mouse-eared Bat", "Tettigonia viridissima_Great Green Bush-cricket", "Turdus merula_Common Blackbird"];
  const seed = {
    method: "birdnet-v3",
    labels: [...names, "Hyla arborea_European Tree Frog"],
    birds: [false, false, true, false],
    // 120 windows of each, and one of the frog.
    windows: Array.from({ length: 361 }, (_, i) => [i / 40, i / 40 + 3, [i < 360 ? [i % 3, [0.88, 0.67, 0.5][i % 3]] : [3, 0.09]]]),
  };
  const errs = await page.evaluate(
    ([a, b]) => {
      const h = (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier;
      return [h.seed(a), h.seedBoxes(b)];
    },
    [JSON.stringify(seed), JSON.stringify({ raw: [], samples: 12 * 32000 })],
  );
  expect(errs).toEqual(["", ""]);
  await expect(page.locator(".cd-recording tr", { hasText: "Bush-cricket" })).toContainText("120 windows");
  const cells = await page.evaluate(() => {
    const side = document.querySelector(".right-sidebar .cd-recording")!;
    const right = side.getBoundingClientRect().left + side.clientWidth;
    return [...side.querySelectorAll(".cd-list tr")]
      .map((r) => r.lastElementChild as HTMLElement)
      .filter((c) => /\d/.test(c.textContent!))
      .map((c) => {
        const text = document.createRange();
        text.selectNodeContents(c);
        return { text: c.textContent, inside: text.getBoundingClientRect().right <= right };
      });
  });
  expect(await page.locator(".right-sidebar").evaluate((e) => (e as HTMLElement).offsetWidth)).toBeLessThan(230);
  expect(cells.map((c) => c.text)).toEqual(["0.50", "0.88", "0.67", "low 0.09"]);
  expect(cells.filter((c) => !c.inside)).toEqual([]);
});

test("a bird box without a name is left out where BirdNET+ V3.0 names a frog", async ({ page }) => {
  await openFile(page);
  await pickMethod(page, "Birds and bats");
  // As LOW_SEED, with a frog in the window of the second box.
  const seed = {
    method: "birdnet-v3",
    labels: ["Turdus merula_Common Blackbird", "Erithacus rubecula_European Robin", "Hyla arborea_European Tree Frog"],
    birds: [true, true, false],
    windows: [
      [0, 3, [[0, 0.2]]],
      [1.5, 4.5, [[1, 0.6], [0, 0.2]]],
      [3, 6, [[2, 0.5], [0, 0.1]]],
      [4.5, 7.5, [[2, 0.4]]],
      [6, 9, [[0, 0.2]]],
    ],
  };
  const errs = await page.evaluate(
    ([a, b]) => {
      const h = (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier;
      return [h.seed(a), h.seedBoxes(b)];
    },
    [JSON.stringify(seed), BOX_SEED],
  );
  expect(errs).toEqual(["", ""]);
  const drawn = () =>
    page.evaluate(() =>
      JSON.parse((window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.boxes()).map(
        (b: { name: string | null }) => b.name,
      ),
    );
  const list = page.locator(".cd-recording .cd-list");
  await expect(list.locator("tr", { hasText: "European Tree Frog" })).toContainText("2 windows");
  await expect(list.locator("tr", { hasText: "European Robin" })).toContainText("1 box");
  await expect(list.locator("tr", { hasText: "Bird sp." })).toHaveCount(0);
  // The bird that the box matched best is still listed, as a low match.
  const blackbird = list.locator("tr.detection-row-other", { hasText: "Common Blackbird" });
  await expect(blackbird).toContainText("no box");
  await expect(blackbird.locator("td").last()).toHaveText("low 0.10");
  expect(await drawn()).toEqual(["European Robin"]);
  await pickMethod(page, "BirdNET+ V3.0");
  await expect(page.locator(".cd-list tr", { hasText: "Bird sounds" })).toContainText("Bird sounds: 1 box");
  expect(await drawn()).toEqual(["European Robin"]);
});

test("a file analysed without bird boxes asks for another Analyse", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("oversample_bird_boxes", "true"));
  await openFile(page);
  await pickMethod(page, "BirdNET+ V3.0");
  // With the box model missing, the download includes it: 72 MB + 21 MB.
  await expect(page.locator(".detection-primary-btn")).toHaveText("Download model (93 MB)");
  const seedErr = await page.evaluate(
    (a) => (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.seed(a),
    V3_SEED,
  );
  expect(seedErr).toBe("");
  await expect(page.locator(".cd-recording")).toContainText("Analyse again to add bird sound boxes.");
  // No boxes found: the row says so and has no best confidence.
  const err = await page.evaluate(
    () => (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.seedBoxes('{"raw":[],"samples":384000}'),
  );
  expect(err).toBe("");
  await expect(page.locator(".cd-recording")).not.toContainText("Analyse again to add bird sound boxes");
  const row = page.locator(".cd-list tr", { hasText: "Bird sounds" });
  await expect(row).toContainText("Bird sounds: 0 boxes");
  await expect(row.locator(".detection-col-num")).toHaveText("–");
});

test("BirdNET+ V3.0 is the method a session starts with", async ({ page }) => {
  await page.addInitScript(() => localStorage.removeItem("oversample_bird_boxes"));
  await openFile(page);
  await expect(page.locator(".cd-method-name")).toHaveText("BirdNET+ V3.0");
  // With bird boxes, so the download includes BirdBox's model: 72 MB + 21 MB.
  await expect(page.locator(".detection-primary-btn")).toHaveText("Download model (93 MB)");
});

test("Birds and bats lists bird boxes by species, whatever Find bird boxes is set to", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("oversample_bird_boxes", "false"));
  await openFile(page);
  await pickMethod(page, "Birds and bats");
  // A 48 kHz file: BirdNET+ V3.0 and BirdBox only, no BattyBirdNET.
  await expect(page.locator(".cd-in-force")).toContainText("BirdNET+ V3.0 with BirdBox");
  await expect(page.locator(".cd-in-force")).not.toContainText("BattyBirdNET");
  await expect(page.locator(".detection-region")).toHaveCount(0);
  await expect(page.locator(".detection-primary-btn")).toHaveText("Download models (93 MB)");
  const errs = await page.evaluate(
    ([a, b]) => {
      const h = (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier;
      return [h.seed(a), h.seedBoxes(b)];
    },
    [LOW_SEED, BOX_SEED],
  );
  expect(errs).toEqual(["", ""]);
  const list = page.locator(".cd-recording .cd-list");
  await expect(list.locator("tr.cd-group-row").first()).toHaveText("Birds");
  const robin = list.locator("tr", { hasText: "European Robin" });
  await expect(robin).toContainText("1 box");
  await expect(robin).toContainText("0.60");
  await expect(list.locator("tr", { hasText: "Bird sp." })).toContainText("1 box");
  // The box without a name: its best match is listed below, as a low one that
  // the heading does not count.
  const blackbird = list.locator("tr.detection-row-other", { hasText: "Common Blackbird" });
  await expect(blackbird).toContainText("1 box");
  await expect(blackbird.locator("td").last()).toHaveText("low 0.10");
  await expect(blackbird.locator(".low-tag")).toHaveAttribute("title", "Below 0.35, the minimum for naming a box");
  await expect(page.locator(".cd-recording .cd-head-fact")).toHaveText("1 species, 1 low");
  await expect.poll(() => limePixels(page)).toBeGreaterThan(50);
  // The boxes become annotations.
  const fold = page.locator('.cd-fold[data-fold="combined-annotate"] .cd-fold-head');
  await expect(fold).toHaveText(/Keep as annotations/);
  await fold.click();
  await expect(page.locator(".cd-add-btn")).toHaveText("Keep as 2 annotations");
  await page.locator(".cd-add-btn").click();
  await expect(page.getByText("2 annotations kept.")).toBeVisible();
  // The same results in full under BirdNET+ V3.0.
  await pickMethod(page, "BirdNET+ V3.0");
  await expect(page.locator(".cd-list tr", { hasText: "European Robin" })).toBeVisible();
});

test("Birds and bats lists BirdNET+ V3.0's birds by window when no boxes were looked for", async ({ page }) => {
  await openFile(page);
  await pickMethod(page, "Birds and bats");
  const err = await page.evaluate(
    (a) => (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.seed(a),
    V3_SEED,
  );
  expect(err).toBe("");
  const list = page.locator(".cd-recording .cd-list");
  await expect(list.locator("tr", { hasText: "Common Blackbird" })).toContainText("2 windows");
  await expect(list.locator("tr", { hasText: "European Robin" })).toContainText("1 window");
  // Not analysed for boxes yet, so Analyse is still the main action.
  await expect(page.locator(".detection-primary-btn")).toHaveText("Download models (93 MB)");
});

test("Birds and bats lists what BirdNET+ V3.0 heard below the minimum confidence", async ({ page }) => {
  await openFile(page);
  await pickMethod(page, "Birds and bats");
  // A cricket at 0.60, and 7 frogs that are never above the minimum of 0.25.
  const labels = ["Gryllus campestris_Field Cricket", ...Array.from({ length: 7 }, (_, i) => `Rana number${i}_Frog ${i}`)];
  const err = await page.evaluate(
    (a) => (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.seed(a),
    JSON.stringify({
      method: "birdnet-v3",
      labels,
      birds: labels.map(() => false),
      windows: labels.map((_, i) => [i, i + 3, [[i, i === 0 ? 0.6 : 0.05 + i * 0.02]]]),
    }),
  );
  expect(err).toBe("");
  const list = page.locator(".cd-recording .cd-list");
  const names = list.locator("tr.detection-row .cd-name-line");
  // The best 5 of the low ones, best first, after what is above the minimum.
  await expect(names).toHaveText(["Field Cricket", "Frog 6", "Frog 5", "Frog 4", "Frog 3", "Frog 2"]);
  await expect(list.locator("tr.detection-row-other")).toHaveCount(5);
  await expect(list.locator("tr", { hasText: "Frog 6" }).locator("td").last()).toHaveText("low 0.19");
  await expect(page.locator(".cd-recording .cd-head-fact")).toHaveText("1 species, 7 low");
  // A box like those on the spectrogram is beside the group's name, not in each row.
  await expect(list.locator("tr.cd-group-row .cd-swatch-box")).toHaveCount(1);
  await expect(list.locator("tr.detection-row .cd-swatch")).toHaveCount(0);
  await expect(list.locator("th", { hasText: "Found" })).toHaveAttribute("title", /^Boxes, calls, or windows where the species is the top match\. A window is 3 s for BirdNET\+ V3\.0/);
  await page.screenshot({ path: "test-results/birds-and-bats-low.png" });
  await list.getByRole("button", { name: "Show all (8)" }).click();
  await expect(names).toHaveCount(8);
  await list.getByRole("button", { name: "Show less" }).click();
  await expect(names).toHaveCount(6);
});

/** Noise with a 4.5 kHz tone from 3 s to 9 s, like a field cricket's song. */
function toneWav(): Buffer {
  const rate = 48_000;
  const wav = noiseWav(rate, 12);
  for (let i = 3 * rate; i < 9 * rate; i++) {
    const v = wav.readInt16LE(44 + i * 2) + Math.round(0.3 * 32767 * Math.sin((2 * Math.PI * 4500 * i) / rate));
    wav.writeInt16LE(Math.max(-32768, Math.min(32767, v)), 44 + i * 2);
  }
  return wav;
}

/** Opens `buffer` as the only file, with the Calls tab on Birds and bats. */
async function openSound(page: Page, name: string, buffer: Buffer) {
  await page.goto("/");
  await page.waitForFunction(() => typeof (window as { __oversample_classifier?: unknown }).__oversample_classifier === "object");
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer });
  await expect(page.locator(".file-item", { hasText: name })).toBeVisible({ timeout: 30_000 });
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  if (!((await tabs.textContent()) ?? "").includes("Calls")) {
    await tabs.click();
    await page.locator(".sidebar-tab-option", { hasText: /^Calls$/ }).dispatchEvent("mousedown");
  }
  await pickMethod(page, "Birds and bats");
}

/** Results of BirdNET+ V3.0; a score can have a third number, a bit for each
 * step of 1/3 s in which its class is heard. */
async function seedV3(page: Page, labels: string[], windows: [number, number, number[][]][]) {
  const err = await page.evaluate(
    (a) => (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.seed(a),
    JSON.stringify({ method: "birdnet-v3", labels, birds: labels.map((l) => l.startsWith("Turdus")), windows }),
  );
  expect(err).toBe("");
}

/** The columns of the first row above the spectrogram that are filled in lime
 * (heard), and those that are not. */
const rowColumns = (page: Page) =>
  page.evaluate(() => {
    const c = document.querySelector(".chart-stage canvas") as HTMLCanvasElement;
    // The bar along the row's bottom, under the label's letters.
    const d = c.getContext("2d")!.getImageData(0, 13, c.width, 1).data;
    let [filled, plain] = [0, 0];
    for (let i = 0; i < d.length; i += 4) if (d[i + 1] - d[i + 2] > 40) filled++; else if (d[i] < 45 && d[i + 1] < 45) plain++;
    return { filled, plain };
  });

test("a cricket's boxes and its row show when BirdNET+ V3.0 heard it, to 1/3 s", async ({ page }) => {
  // Two quiet 4.5 kHz songs, and a louder 2 kHz tone in between.
  const rate = 48_000, wav = noiseWav(rate, 12);
  for (const [from, to, hz, amp] of [[1, 1.7, 4500, 0.15], [3, 4, 2000, 0.6], [5, 5.7, 4500, 0.15]]) {
    for (let i = Math.round(from * rate); i < to * rate; i++) {
      const v = wav.readInt16LE(44 + i * 2) + Math.round(amp * 32767 * Math.sin((2 * Math.PI * hz * i) / rate));
      wav.writeInt16LE(Math.max(-32768, Math.min(32767, v)), 44 + i * 2);
    }
  }
  await openSound(page, "two-songs.wav", wav);
  await page.locator(".cd-gear").click();
  await page.locator(".cd-settings").getByRole("switch", { name: /^Call detection results/ }).check();
  const cricket = ["Gryllus campestris_Field Cricket"];
  const boxes = async (): Promise<[string, number, number, number, number][]> =>
    JSON.parse(await page.evaluate(() => (window as unknown as { __oversample_classifier: { soundBoxes(): string } }).__oversample_classifier.soundBoxes()));
  // Steps 3 and 4 of the first window (1 to 1.67 s) and 6 and 7 of the second.
  await seedV3(page, cricket, [[0, 3, [[0, 0.7, 0b000011000]]], [3, 6, [[0, 0.6, 0b011000000]]]]);
  await expect.poll(async () => (await boxes()).length).toBe(2);
  const found = await boxes();
  for (const [k, at] of [1, 5].entries()) {
    const [name, from, to, low, high] = found[k];
    expect(name).toBe("Field Cricket 0.70");
    expect(Math.abs(from - at)).toBeLessThan(0.12);
    expect(Math.abs(to - at - 0.7)).toBeLessThan(0.12);
    expect(low).toBeGreaterThan(4000);
    expect(high).toBeLessThan(5000);
  }
  await expect.poll(async () => (await rowColumns(page)).filled).toBeGreaterThan(20);
  const { filled, plain } = await rowColumns(page);
  expect(plain).toBeGreaterThan(filled);
  await page.screenshot({ path: "test-results/heard-steps.png" });
});

test("without the times it is heard, a species has one box round the most prominent sound", async ({ page }) => {
  await openSound(page, "cricket.wav", toneWav());
  await seedV3(page, ["Gryllus campestris_Field Cricket"], [[3, 6, [[0, 0.7]]], [6, 9, [[0, 0.6]]]]);
  await page.locator(".cd-gear").click();
  await page.locator(".cd-settings").getByRole("switch", { name: /^Call detection results/ }).check();
  await expect.poll(async () => (await rowColumns(page)).plain).toBeGreaterThan(20);
  expect((await rowColumns(page)).filled).toBeLessThan(6);
});

test("Birds and bats shows the minimum confidence, and a listed species' low windows", async ({ page }) => {
  await openSound(page, "cricket.wav", toneWav());
  await expect(page.locator(".cd-in-force")).toContainText("Min confidence 0.25");
  await seedV3(page, ["Gryllus campestris_Field Cricket"], [[0, 3, [[0, 0.1]]], [3, 6, [[0, 0.7]]], [6, 9, [[0, 0.12]]], [9, 12, [[0, 0.2]]]]);
  const cricket = page.locator(".cd-recording .cd-list tr", { hasText: "Field Cricket" });
  await expect(cricket).toHaveCount(1);
  await expect(cricket.locator("td").nth(1)).toHaveText(/^1 window\s*3 low$/);
  // Inside the panel, with the longest counts.
  const [table, panel] = [(await page.locator(".cd-list").boundingBox())!, (await page.locator(".cd-recording").boundingBox())!];
  expect(table.x + table.width).toBeLessThanOrEqual(panel.x + panel.width);
  await page.screenshot({ path: "test-results/birds-and-bats-listed-low.png" });
});

test("Birds and bats draws a box round an insect BirdNET+ V3.0 names", async ({ page }) => {
  await openSound(page, "cricket.wav", toneWav());
  const err = await page.evaluate(
    (a) => (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.seed(a),
    JSON.stringify({
      method: "birdnet-v3",
      labels: ["Gryllus campestris_Field Cricket", "Turdus merula_Common Blackbird"],
      birds: [false, true],
      windows: [
        [3, 6, [[0, 0.7]]],
        [6, 9, [[0, 0.6]]],
      ],
    }),
  );
  expect(err).toBe("");
  const list = page.locator(".cd-recording .cd-list");
  await expect(list.locator("tr", { hasText: "Field Cricket" })).toContainText("2 windows");
  // The box is measured from the audio, then offered as an annotation.
  const fold = page.locator('.cd-fold[data-fold="combined-annotate"] .cd-fold-head');
  await expect(fold).toHaveText(/Keep as annotations/, { timeout: 15_000 });
  await fold.click();
  await expect(page.locator(".cd-add-btn")).toHaveText("Keep as 1 annotation");
  await page.locator(".cd-add-btn").click();
  await expect(page.getByText("1 annotation kept.")).toBeVisible();
});

/** Noise with ten 5 ms bursts of a tone (18 kHz by default), which the call detector finds. */
function burstWav(rate = 48_000, freq = 18_000): Buffer {
  const wav = noiseWav(rate, 12);
  for (let b = 0; b < 10; b++) {
    const start = Math.round((2 + b * 0.1) * rate);
    for (let i = 0; i < 0.005 * rate; i++) {
      const at = 44 + (start + i) * 2;
      const v = wav.readInt16LE(at) + Math.round(0.5 * 32767 * Math.sin((2 * Math.PI * freq * i) / rate));
      wav.writeInt16LE(Math.max(-32768, Math.min(32767, v)), at);
    }
  }
  return wav;
}

/** Load `buffer` as `name` and open the Calls tab. */
/** `picked`: the method picked before the file is opened. */
async function openWav(page: Page, name: string, buffer: Buffer, picked?: string) {
  await page.goto("/");
  await page.waitForFunction(() => typeof (window as { __oversample_classifier?: unknown }).__oversample_classifier === "object");
  if (picked) {
    await page.evaluate(
      (m) => (window as unknown as { __oversample_classifier: { pick(choice: string): string } }).__oversample_classifier.pick(m),
      picked,
    );
  }
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles({ name, mimeType: "audio/wav", buffer });
  await expect(page.locator(".file-item", { hasText: name })).toBeVisible({ timeout: 30_000 });
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  if (!((await tabs.textContent()) ?? "").includes("Calls")) {
    await tabs.click();
    await page.locator(".sidebar-tab-option", { hasText: /^Calls$/ }).dispatchEvent("mousedown");
  }
}

const runStatus = (page: Page) =>
  page.evaluate(() => JSON.parse((window as unknown as { __oversample_classifier: { status: () => string } }).__oversample_classifier.status()).run as string);

test("Birds and bats searches for nothing until Analyse is pressed", async ({ page }) => {
  // No model can be downloaded: Analyse fails at once, after asking for the scan.
  await page.route((url) => url.hostname !== "127.0.0.1" && url.hostname !== "localhost", (r) => r.abort());
  // The in-built method, which the tab would start with, searches at once.
  await openWav(page, "bursts-192k.wav", burstWav(192_000, 40_000), "birdnet-v3");
  await pickMethod(page, "Birds and bats");
  // From 96 kHz the bat call detector is one of the methods used.
  await expect(page.locator(".cd-in-force")).toContainText("Bat call detector");
  await expect(page.locator(".cd-recording")).toContainText("Analyse to list the species found in this recording.");
  // Long enough for a search of 12 s to have finished, had one started.
  await page.waitForTimeout(2000);
  await expect(page.locator(".cd-recording tr.detection-row")).toHaveCount(0);
  // Bird boxes found before Analyse: Analyse is offered for the rest.
  const err = await page.evaluate(
    (b) => (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.seedBoxes(b),
    BOX_SEED,
  );
  expect(err).toBe("");
  await expect(page.locator(".cd-recording")).toContainText("Analyse to name the sounds and find bats and other animals.");
  // Analyse starts the call detector, even when the models cannot be downloaded.
  await page.locator(".detection-primary-btn").click();
  await expect(page.locator(".cd-recording tr.detection-row", { hasText: "Bat call" }).first()).toBeVisible({ timeout: 15_000 });
  await expect(page.locator(".cd-recording")).not.toContainText("Analyse to name the sounds");
});

test("Birds and bats leaves out the bat call detector below 96 kHz", async ({ page }) => {
  await page.route((url) => url.hostname !== "127.0.0.1" && url.hostname !== "localhost", (r) => r.abort());
  await openWav(page, "bursts.wav", burstWav());
  await pickMethod(page, "Birds and bats");
  await expect(page.locator(".cd-in-force")).toHaveText(/^BirdNET\+ V3\.0 with BirdBox\W*Min\sconfidence\s0\.25,\sbird\sbox\snames\s0\.35$/);
  // The in-built method on its own still searches a 48 kHz file, and draws the bursts' boxes.
  await pickMethod(page, "In-built bat call detection");
  await expect(page.locator("tr.detection-row").first()).toBeVisible({ timeout: 15_000 });
  await page.locator(".cd-gear").click();
  await page.locator(".cd-settings").getByRole("switch", { name: /^Call detection results/ }).check();
  await page.locator(".cd-gear").click();
  // The bursts have a few pixels of nearly the same colour.
  const boxed = () => limePixels(page, [36, 40, 20]);
  await expect.poll(boxed).toBeGreaterThan(100);
  const drawn = await boxed();
  // Back under Birds and bats, its results are dropped, and Analyse does not search again.
  await pickMethod(page, "Birds and bats");
  await expect.poll(boxed).toBeLessThan(drawn / 4);
  await expect(page.locator(".cd-recording")).toContainText("Analyse to list the species found in this recording.");
  await page.locator(".detection-primary-btn").click();
  await page.waitForTimeout(2000);
  await expect(page.locator(".cd-recording tr.detection-row")).toHaveCount(0);
  await expect(page.locator(".cd-in-force")).not.toContainText("Bat call detector");
  // And the in-built method finds them again.
  await pickMethod(page, "In-built bat call detection");
  await expect(page.locator("tr.detection-row").first()).toBeVisible({ timeout: 15_000 });
});

const BIRDBOX_URL = "https://raw.githubusercontent.com/birdnet-team/BirdBox/v2.1.0/docs/models/Just-Bird_fp16.onnx";
const BIRDBOX_ID = "birdbox-just-bird-v2.1.0-demo-fp16.onnx";

test("opening Birds and bats without BirdBox's model downloads and runs nothing", async ({ page }) => {
  const asked: string[] = [];
  await page.route((url) => url.hostname !== "127.0.0.1" && url.hostname !== "localhost", (r) => {
    asked.push(r.request().url());
    return r.abort();
  });
  await openFile(page);
  await pickMethod(page, "Birds and bats");
  await expect(page.locator(".detection-primary-btn")).toHaveText("Download models (93 MB)");
  await page.waitForTimeout(2000);
  expect(await runStatus(page)).toBe("Idle");
  expect(asked.filter((u) => u.endsWith(".onnx") || u.includes("BattyBirdNET"))).toEqual([]);
});

test("boxes found before Analyse are listed as Sound, not birds, and Analyse is still offered", async ({ page }) => {
  await openFile(page);
  await pickMethod(page, "Birds and bats");
  const err = await page.evaluate(
    (b) => (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.seedBoxes(b),
    BOX_SEED,
  );
  expect(err).toBe("");
  const list = page.locator(".cd-recording .cd-list");
  await expect(list.locator("tr.cd-group-row")).toHaveText(["Not named yet"]);
  await expect(list.locator("tr", { hasText: "Sound" })).toContainText("2 boxes");
  await expect(list).not.toContainText("Bird");
  await expect(page.locator(".cd-recording .cd-head-fact")).toHaveText("");
  await expect(page.locator(".cd-recording")).toContainText("Analyse to name the sounds and find other animals.");
  await expect(page.locator(".cd-recording")).not.toContainText("Analyse to list the species");
  await expect(page.locator(".detection-primary-btn")).toHaveText("Download models (93 MB)");
  await expect.poll(() => limePixels(page)).toBeGreaterThan(50);
  const hook = () =>
    page.evaluate(() => JSON.parse((window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.boxes()));
  // The label drawn on each box, and its card.
  expect((await hook()).map((b: { label: string; card: string }) => [b.label, b.card])).toEqual([
    ["Sound", "Analyse to name this sound"],
    ["Sound", "Analyse to name this sound"],
  ]);
  // The annotations made from them are labelled the same, tagged only with the method.
  const fold = page.locator('.cd-fold[data-fold="combined-annotate"] .cd-fold-head');
  await expect(fold).toHaveText(/Keep as annotations/);
  await fold.click();
  await expect(page.locator(".cd-add-btn")).toHaveText("Keep as 2 annotations");
  await page.locator(".cd-add-btn").click();
  await expect(page.getByText("2 annotations kept.")).toBeVisible();
  expect(
    await page.evaluate(() => JSON.parse((window as unknown as { __oversample_classifier: { annotations: () => string } }).__oversample_classifier.annotations())),
  ).toEqual([
    ["Sound", ["auto=birds-and-bats"]],
    ["Sound", ["auto=birds-and-bats"]],
  ]);
  // Once BirdNET+ V3.0 has named them, the note goes, and they are birds.
  const seedErr = await page.evaluate(
    (a) => (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.seed(a),
    V3_SEED,
  );
  expect(seedErr).toBe("");
  await expect(list.locator("tr", { hasText: "European Robin" })).toBeVisible();
  await expect(list.locator("tr", { hasText: "Bird sp." })).toContainText("1 box");
  await expect(list.locator("tr.cd-group-row")).toHaveText(["Birds"]);
  expect((await hook()).map((b: { label: string; card: string | null }) => [b.label, b.card])).toEqual([
    ["European Robin", null],
    ["Bird sp.", null],
  ]);
  await expect(page.locator(".cd-recording")).not.toContainText("Analyse to name the sounds");
});

const nonLocal = (url: URL) => url.hostname !== "127.0.0.1" && url.hostname !== "localhost";

test("a failed BirdBox run on opening is shown in the panel and not started again", async ({ page }) => {
  await page.route(nonLocal, (r) => r.abort());
  const failures: string[] = [];
  page.on("console", (m) => {
    if (m.text().includes("bird boxes of file")) failures.push(m.text());
  });
  await openFile(page);
  await pickMethod(page, "Birds and bats");
  await expect(page.locator(".detection-primary-btn")).toHaveText("Download models (93 MB)");
  // Listed as downloaded, but not stored: the run fails as with a lost file.
  const mark = () =>
    page.evaluate(
      (id) => (window as unknown as { __oversample_classifier: { markDownloaded: (i: string) => boolean } }).__oversample_classifier.markDownloaded(id),
      BIRDBOX_ID,
    );
  expect(await mark()).toBe(true);
  const error = page.locator(".cd-notes .detection-error");
  await expect(error).toHaveText(`BirdBox: ${BIRDBOX_ID} is not downloaded.`);
  expect(await runStatus(page)).toMatch(/^FindingBoxesFailed /);
  // Not shown as a failed Analyse under BirdNET+ V3.0.
  await pickMethod(page, "BirdNET+ V3.0");
  await expect(page.locator(".detection-error")).toHaveCount(0);
  // Back under Birds and bats, with the model listed again: no second run.
  await pickMethod(page, "Birds and bats");
  await expect(page.locator(".detection-primary-btn")).toHaveText("Download models (93 MB)");
  expect(await mark()).toBe(true);
  await expect(page.locator(".detection-primary-btn")).toHaveText("Download models (72 MB)");
  await page.waitForTimeout(1500);
  expect(failures.length).toBe(1);
  await expect(error).toHaveText(`BirdBox: ${BIRDBOX_ID} is not downloaded.`);
});

test("Stop stays in reach under another method while Birds and bats runs", async ({ page }) => {
  // Model downloads that never finish, so the run stays busy.
  await page.route(nonLocal, () => {});
  await openFile(page);
  await pickMethod(page, "Birds and bats");
  await expect(page.locator(".detection-primary-btn")).toHaveText("Download models (93 MB)");
  await page.locator(".detection-primary-btn").click();
  const busy = page.locator(".detection-busy-row");
  await expect(busy).toBeVisible();
  // Nothing found yet, and nothing asks for an Analyse while one runs.
  await expect(page.locator(".cd-recording")).not.toContainText("Analyse to list the species");
  await pickMethod(page, "In-built bat call detection");
  await expect(busy.getByRole("button", { name: "Stop" })).toBeVisible();
  await pickMethod(page, "BirdNET V2.4");
  await expect(busy).toContainText("Birds and bats, step 1 of 1, loading BirdNET+ V3.0");
  // The button is not here while a run goes, so the list does not name it.
  await expect(page.locator(".cd-recording")).not.toContainText("Analyse to list the species");
  await page.locator(".detection-stop-btn").click();
  await expect(busy).toHaveCount(0);
  expect(await runStatus(page)).toBe("Idle");
  await expect(page.locator(".detection-primary-btn")).toBeVisible();
});

/**
 * BirdBox's real model on a real recording, when both are on this machine:
 * BIRDBOX_MODEL (the catalog's demo fp16 file, whose SHA-256 the app checks)
 * and BIRDBOX_AUDIO (a WAV file with birds, as for the worker's tests).
 */
test("opening Birds and bats runs BirdBox alone when its model is stored", async ({ page }) => {
  const model = process.env.BIRDBOX_MODEL;
  const audio = process.env.BIRDBOX_AUDIO;
  test.skip(!model || !audio || !fs.existsSync(model) || !fs.existsSync(audio), "BIRDBOX_MODEL or BIRDBOX_AUDIO not set");
  test.setTimeout(240_000);
  await page.route((url) => url.hostname !== "127.0.0.1" && url.hostname !== "localhost", (r) =>
    r.request().url() === BIRDBOX_URL ? r.fulfill({ body: fs.readFileSync(model!) }) : r.abort(),
  );
  await page.goto("/");
  await page.waitForFunction(() => typeof (window as { __oversample_classifier?: unknown }).__oversample_classifier === "object");
  // As if downloaded on an earlier visit.
  await page.evaluate((id) => (window as unknown as { __oversample_classifier: { downloadFile: (i: string) => boolean } }).__oversample_classifier.downloadFile(id), BIRDBOX_ID);
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __oversample_classifier: { status: () => string } }).__oversample_classifier.status()))
    .toContain(`${BIRDBOX_ID}: Downloaded`);
  await openWav(page, "birds.wav", fs.readFileSync(audio!));
  await pickMethod(page, "Birds and bats");
  await expect(page.locator(".detection-busy-row")).toContainText("Finding sounds with BirdBox");
  await expect(page.locator(".cd-recording")).not.toContainText("Analyse to list the species");
  await expect.poll(() => runStatus(page), { timeout: 200_000 }).toBe("Idle");
  await expect(page.locator(".cd-recording .cd-list tr.cd-group-row")).toHaveText(["Not named yet"]);
  await expect(page.locator(".cd-recording .cd-list tr", { hasText: "Sound" })).toBeVisible();
  // Nothing else ran: no BirdNET+ V3.0 windows, and the main action is still the download.
  const status = JSON.parse(await page.evaluate(() => (window as unknown as { __oversample_classifier: { status: () => string } }).__oversample_classifier.status()));
  expect(status.results).toEqual([]);
  expect(status.boxes[0].samples).toBeGreaterThan(0);
  await expect(page.locator(".detection-primary-btn")).toHaveText("Download models (72 MB)");
});
