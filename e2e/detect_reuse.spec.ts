import { resolve } from "path";
import { test, expect, type Page } from "@playwright/test";
import { openSettings, typeInto } from "./tone";
import { LEFT, RIGHT, V3_BYTES, V3_CLASSES, V3_FILE, status, storeModels, type Hook, type StoredFile } from "./fake_classifier";

/**
 * No part of a recording is read by a model twice (src/classifier/played.rs):
 * the views of the play position show the windows of an Analyse, or the
 * readings of an earlier play, and the results of an Analyse do not change
 * while the recording plays. A stand-in for the worker counts what it is
 * asked: "live" for a reading at the play position, "window" for a window of
 * an Analyse.
 */

test.use({
  viewport: { width: 1280, height: 800 },
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${resolve(process.cwd(), "e2e", "fixtures", "fake-audio.wav")}`,
    ],
  },
});

let pageErrors: string[] = [];
test.beforeEach(({ page }) => {
  pageErrors = [];
  page.on("pageerror", (e) => pageErrors.push(e.message));
});
test.afterEach(() => {
  expect(pageErrors).toEqual([]);
});

const RATE = 48_000;
/** Long enough for a padded last window at 12 s. */
const SECS = 13.4;

/** 16-bit mono: the left tone, from 4.5 s the right tone, and digital silence
 * from 7.5 to 11 s. Both have a little noise. */
function recording(secs = SECS): Buffer {
  const n = Math.round(RATE * secs);
  const b = Buffer.alloc(44 + n * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(n * 2, 40);
  let seed = 7;
  for (let i = 0; i < n; i++) {
    const t = i / RATE;
    if (t >= 7.5 && t < 11) continue;
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    const hz = t < 4.5 ? LEFT.tone : RIGHT.tone;
    const v = 0.1 * Math.sin(2 * Math.PI * hz * t) + (seed / 0xffffffff - 0.5) * 0.002;
    b.writeInt16LE(Math.round(v * 32767), 44 + i * 2);
  }
  return b;
}

const V3: StoredFile[] = [{ name: V3_FILE, bytes: V3_BYTES }];
const V2: StoredFile[] = [
  { name: "birdnet-v2.4-embeddings-fp32.onnx", bytes: 66_932_350 },
  {
    name: "birdnet-v2.4-labels.txt",
    bytes: 259_894,
    text: Array.from({ length: 6522 }, (_, i) => `Genus species${i}_Species ${i}`).join("\n"),
  },
];

type Snap = { currentFile: string | null; isPlaying: boolean; playheadTime: number };
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

type RunHook = Hook & {
  run: (choice: string) => boolean;
  analyseRange: (choice: string, start: number, end: number) => boolean;
};
type Run = {
  method: string;
  windows: number;
  liveWindows: number;
  wholeFile: boolean;
  complete: boolean;
  sourceRate: number;
  stepSecs: number;
};

/** The current file's results with `method`. */
const run = async (page: Page, method = "BirdNetV3") =>
  ((await status(page)).results as unknown as Run[]).find((r) => r.method === method);
const runDone = (page: Page) => expect.poll(async () => (await status(page)).run, { timeout: 60_000 }).toMatch(/^Done /);
const analyse = async (page: Page, choice: string) => {
  await page.evaluate((c) => (window as unknown as { __oversample_classifier: RunHook }).__oversample_classifier.run(c), choice);
  await runDone(page);
};
const analyseRange = async (page: Page, choice: string, start: number, end: number) => {
  await page.evaluate(
    ([c, a, b]) =>
      (window as unknown as { __oversample_classifier: RunHook }).__oversample_classifier.analyseRange(
        c as string,
        a as number,
        b as number,
      ),
    [choice, start, end],
  );
  await runDone(page);
};

/** Opens the recording with the stand-in worker, and gives what the worker is
 * asked. With `analyse` false an Analyse gets no answers. */
async function open(page: Page, files: StoredFile[], options: { analyse?: boolean; step?: string; secs?: number; loadMs?: number } = {}) {
  const asked = await storeModels(
    page,
    { analyse: options.analyse ?? true, waitMs: 0, loadMs: options.loadMs, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, passes: true },
    files,
  );
  await page.evaluate((step) => localStorage.setItem("oversample_classifier_step", step), options.step ?? "window");
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "tones.wav", mimeType: "audio/wav", buffer: recording(options.secs) });
  await expect.poll(async () => (await snap(page)).currentFile).toBe("tones.wav");
  await expect(page.locator(".main-view .chart-stage > canvas").first()).toBeVisible({ timeout: 30_000 });
  // At 1:1: a file at 48 kHz can open in another mode.
  await page.locator('button[title^="1:1"]').first().click();
  return asked;
}

async function openTab(page: Page, name: string) {
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  if (!((await tabs.textContent()) ?? "").includes(name)) {
    await tabs.click();
    await page.locator(".sidebar-tab-option", { hasText: name }).dispatchEvent("mousedown");
  }
  await expect(tabs).toContainText(name);
}

const count = (asked: string[], what: string) => asked.filter((a) => a === what).length;
/** The windows scored so far are `n`. The log of the last ones takes a moment. */
const expectScored = async (page: Page, asked: string[], n: number) => {
  await expect.poll(() => count(asked, "window")).toBeGreaterThanOrEqual(n);
  await page.waitForTimeout(300);
  expect(count(asked, "window")).toBe(n);
};

/** Waits until nothing more is asked of the worker for `ms`. */
async function settled(page: Page, asked: string[], ms = 1500) {
  for (let last = -1; last !== asked.length; ) {
    last = asked.length;
    await page.waitForTimeout(ms);
  }
}

async function playToEnd(page: Page) {
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("Space");
  await expect.poll(async () => (await snap(page)).isPlaying, { timeout: 10_000 }).toBe(true);
  await expect.poll(async () => (await snap(page)).isPlaying, { timeout: 40_000 }).toBe(false);
}

/** From now on, every state the page has of the element's text at `selector`
 * ("" when it is not there): `seen` gives those since the last call. */
async function watch(page: Page, name: string, selector: string) {
  await page.evaluate(
    ({ name, selector }) => {
      const w = window as unknown as { __seen: Record<string, Set<string>> };
      w.__seen ??= {};
      w.__seen[name] = new Set();
      const look = () => {
        w.__seen[name].add((document.querySelector(selector) as HTMLElement | null)?.innerText ?? "");
        requestAnimationFrame(look);
      };
      look();
    },
    { name, selector },
  );
}
const seen = (page: Page, name: string): Promise<string[]> =>
  page.evaluate((name) => {
    const w = window as unknown as { __seen: Record<string, Set<string>> };
    const out = [...w.__seen[name]];
    w.__seen[name].clear();
    return out;
  }, name);

const LIST = ".cd-list:not(.cd-live-rows)";
const box = (page: Page) => page.locator('.pip-box[data-pip="map"]');
const boxFacts = (page: Page) => box(page).locator(".pip-facts");
async function toggleBox(page: Page) {
  await page.locator(".overlays-btn").click();
  await page.locator('[data-pip-row="map"] [role="switch"]').click();
  await page.keyboard.press("Escape");
}
/** Clicks the overview at `t` seconds, which moves the view and the play start. */
async function scrubTo(page: Page, t: number) {
  const strip = page.locator(".overview-strip").first();
  const r = (await strip.boundingBox())!;
  await page.mouse.click(r.x + (r.width * t) / SECS, r.y + r.height / 2);
}

for (const [step, windows] of [
  ["window", 5],
  ["1", 12],
  ["0.5", 22],
] as const) {
  test(`nothing is read again after an Analyse with step ${step}`, async ({ page }) => {
    test.setTimeout(150_000);
    const asked = await open(page, V3, { step });
    await openTab(page, "Call detection");
    await runDone(page);
    expect(await run(page)).toMatchObject({ windows, liveWindows: 0, wholeFile: true, complete: true });
    await expectScored(page, asked, windows);
    await expect(page.locator(".cd-live-readout")).toContainText("Emerald-chinned Hummingbird");

    await watch(page, "list", LIST);
    await watch(page, "times", ".live-emb");
    await playToEnd(page);
    await page.waitForTimeout(500);
    // The list and its "Windows" or "Time" heading stay as they were.
    expect(await seen(page, "list")).toHaveLength(1);
    // The readout went from window to window, with their times.
    const readouts = await seen(page, "times");
    const times = new Set(readouts.flatMap((t) => t.match(/[\d.:]+ ?s to [\d.:]+ ?s/g) ?? []));
    expect(times.size).toBeGreaterThanOrEqual(step === "window" ? 4 : 9);
    // The window from 8 to 11 s is digital silence.
    expect(readouts.some((t) => t.includes("Digital silence"))).toBe(step !== "window");

    for (const t of [6, 2, 9.5, 12.8, 0.4]) {
      await scrubTo(page, t);
      await page.waitForTimeout(700);
    }
    await page.keyboard.press("Space");
    await page.waitForTimeout(1500);
    await page.keyboard.press("Space");
    await page.waitForTimeout(700);
    await playToEnd(page);
    await page.waitForTimeout(700);
    expect(await seen(page, "list")).toHaveLength(1);
    expect(count(asked, "live")).toBe(0);
    await expectScored(page, asked, windows);
    // The live readings' worker was never started: this is Analyse's.
    expect(page.workers().filter((w) => w.url().includes("birdnet-worker"))).toHaveLength(1);
    expect(await run(page)).toMatchObject({ windows, liveWindows: 0, complete: true });
  });
}

test("the play position waits for an Analyse whose model takes long to load", async ({ page }) => {
  test.setTimeout(120_000);
  const asked = await open(page, V3, { loadMs: 7000 });
  await openTab(page, "Call detection");
  await runDone(page);
  await expect(page.locator(".cd-live-readout")).toContainText("Emerald-chinned Hummingbird");
  await expectScored(page, asked, 5);
  expect(count(asked, "live")).toBe(0);
  expect(page.workers().filter((w) => w.url().includes("birdnet-worker"))).toHaveLength(1);
});

test("without an Analyse, playing twice reads each part once", async ({ page }) => {
  test.setTimeout(150_000);
  const asked = await open(page, V3, { analyse: false });
  await openTab(page, "Call detection");
  await expect.poll(() => count(asked, "start")).toBe(1);
  await page.evaluate(() => (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.cancel());
  // The paused reading.
  await expect(page.locator(".cd-live-readout")).toContainText("Emerald-chinned Hummingbird", { timeout: 20_000 });
  await playToEnd(page);
  await settled(page, asked);
  const first = count(asked, "live");
  expect(first).toBeGreaterThan(8);
  const kept = await run(page);
  expect(kept!.liveWindows).toBeGreaterThan(8);
  // The part with digital silence and the reading after the last play too.
  await playToEnd(page);
  await settled(page, asked);
  expect(count(asked, "live")).toBe(first);
  expect(await run(page)).toEqual(kept);
});

// Faster than the model can read all of the sound.
for (const [factor, secs] of [
  ["0.2", 60],
  ["0.0625", 100],
] as const) {
  test(`playing twice with time expansion ×${factor} reads each part once`, async ({ page }) => {
    test.setTimeout(150_000);
    const asked = await open(page, V3, { analyse: false, secs });
    await openSettings(page, "TE");
    await typeInto(page, "#te-factor", factor);
    await page.keyboard.press("Escape");
    await openTab(page, "Call detection");
    await expect.poll(() => count(asked, "start")).toBe(1);
    await page.evaluate(() => (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.cancel());
    await expect(page.locator(".cd-live-readout")).toContainText("Emerald-chinned Hummingbird", { timeout: 20_000 });
    await playToEnd(page);
    await settled(page, asked);
    const first = count(asked, "live");
    expect(first).toBeGreaterThan(4);
    for (let i = 0; i < 2; i++) {
      await playToEnd(page);
      await settled(page, asked);
      expect(count(asked, "live")).toBe(first);
    }
  });
}

test("the paused reading of a stored window says so", async ({ page }) => {
  test.setTimeout(60_000);
  await open(page, V3);
  await openTab(page, "Call detection");
  await runDone(page);
  const times = page.locator(".live-emb .cd-head-fact");
  await expect(times).toHaveText(/^0\.?0?s to 3\.?0?s$/);
  await expect(times).toHaveAttribute("title", "The 3 s from where Play starts (blue triangle on the map)");
  // The start of the view is where Play starts.
  await scrubTo(page, 6);
  await expect(times).toHaveText(/^3\.?0?s to 6\.?0?s$/);
  await expect(times).toHaveAttribute(
    "title",
    "The analysed window nearest to where Play starts (blue triangle on the map)",
  );
});

for (const [shown, step, until] of [
  ["a stored window", "window", 4],
  ["digital silence", "0.5", 10.9],
] as const) {
  test(`listening after ${shown} was shown says that the model loads`, async ({ page }) => {
    test.setTimeout(120_000);
    const asked = await open(page, V3, { step, loadMs: 5000 });
    await openTab(page, "Call detection");
    await runDone(page);
    await page.keyboard.press("Space");
    await expect.poll(async () => (await snap(page)).playheadTime, { intervals: [100], timeout: 30_000 }).toBeGreaterThan(until);
    await page.keyboard.press("Space");
    await expect.poll(async () => (await snap(page)).isPlaying).toBe(false);
    const live = page.locator(".live-emb");
    const ofTheFile = /[\d.]+s to|Digital silence|Warbler|Hummingbird/;
    await expect(live).toContainText(ofTheFile);
    expect(count(asked, "live")).toBe(0);

    await page.locator('button[title="Toggle live listening (L)"]').first().click();
    await expect(live).toContainText("Loading BirdNET+ V3.0", { timeout: 3000 });
    await watch(page, "listening", ".live-emb");
    // The stand-in has no name for what the test microphone plays.
    await expect.poll(() => count(asked, "live"), { timeout: 20_000 }).toBeGreaterThan(1);
    await expect(live).not.toContainText("Loading");
    await page.waitForTimeout(1000);
    // Neither the file's reading nor its times.
    expect((await seen(page, "listening")).filter((t) => /[\d.]+s to|Digital silence/.test(t))).toEqual([]);
  });
}

test("Analyse again with a finer step scores only the windows it does not have", async ({ page }) => {
  test.setTimeout(90_000);
  const asked = await open(page, V3);
  await analyse(page, "birdnet-v3");
  await expectScored(page, asked, 5);
  await analyse(page, "birdnet-v3@1");
  expect(await run(page)).toMatchObject({ windows: 12, stepSecs: 1, complete: true });
  await expectScored(page, asked, 12);
  await analyse(page, "birdnet-v3@0.5");
  expect(await run(page)).toMatchObject({ windows: 22, stepSecs: 0.5, complete: true });
  await expectScored(page, asked, 22);
  // The same step again: nothing to score. A longer one drops windows only.
  await analyse(page, "birdnet-v3@0.5");
  await analyse(page, "birdnet-v3");
  expect(await run(page)).toMatchObject({ windows: 5, stepSecs: 3, complete: true });
  await expectScored(page, asked, 22);
});

test("a part of the recording is analysed on the whole one's grid", async ({ page }) => {
  test.setTimeout(90_000);
  const asked = await open(page, V3);
  // Windows with a part of 4 to 5 s: from 2, 3 and 4 s.
  await analyseRange(page, "birdnet-v3@1", 4, 5);
  expect(await run(page)).toMatchObject({ windows: 3, liveWindows: 0, wholeFile: false, complete: false });
  await expectScored(page, asked, 3);
  await analyseRange(page, "birdnet-v3@1", 4, 5);
  await expectScored(page, asked, 3);
  // From 4 (stored), 5, 6 and 7 s.
  await analyseRange(page, "birdnet-v3@1", 6.5, 7.5);
  await expectScored(page, asked, 6);
  await analyseRange(page, "birdnet-v3@1", 0, SECS);
  expect(await run(page)).toMatchObject({ windows: 12, wholeFile: true });
  await analyse(page, "birdnet-v3@1");
  expect(await run(page)).toMatchObject({ windows: 12, wholeFile: true, complete: true });
  await expectScored(page, asked, 12);
});

test("Analyse this part scores the part chosen in the bar", async ({ page }) => {
  test.setTimeout(90_000);
  const asked = await open(page, V3, { step: "1" });
  // A reading at the play position can be one of the windows: it is kept, and
  // not scored again.
  const expectRead = async (n: number) => {
    const read = () => count(asked, "window") + count(asked, "live");
    await expect.poll(read).toBeGreaterThanOrEqual(n);
    await page.waitForTimeout(300);
    expect(read()).toBe(n);
  };
  // With some results, Analyse does not start by itself. Windows from 10 and 12 s.
  await analyseRange(page, "birdnet-v3@1", 12.5, 13);
  await openTab(page, "Call detection");
  const part = page.getByRole("button", { name: "Analyse this part" });
  const whole = page.locator(".cd-analyse button").first();
  await expect(whole).toHaveText("Analyse again");
  await expect(part).toHaveCount(0);
  await expect(page.locator(".right-sidebar")).toContainText("of the 13 s recording.");
  await expectScored(page, asked, 2);

  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: "In view" }).last().click();
  await expect(page.locator(".part-name")).toHaveText("In view");
  const { partStart, partEnd } = (await snap(page)) as Snap & { partStart: number; partEnd: number };
  expect(partEnd).toBeLessThan(9);
  await expect(whole).toHaveText("Analyse whole file");
  await part.click();
  // Windows of 3 s, one each second.
  const inPart = Array.from({ length: 12 }, (_, i) => i).filter((t) => t < 10 && t < partEnd && t + 3 > partStart).length;
  await expectRead(2 + inPart);
  await runDone(page);
  expect(await run(page)).toMatchObject({ windows: 2 + inPart, wholeFile: false });
  await expect(part).toHaveAttribute("title", "This part is already analysed.");
  // A finer step has windows left to score in the part.
  const step = (name: string) => page.getByRole("button", { name: `Step ${name}`, exact: true });
  await page.locator(".cd-gear").first().click();
  await step("0.5 s").click();
  await expect(part).not.toHaveAttribute("aria-disabled", "true");
  await step("1 s").click();
  await expect(part).toHaveAttribute("aria-disabled", "true");

  await whole.click();
  await expectRead(12);
  await expect.poll(async () => (await run(page))!.wholeFile).toBe(true);
  await expect(part).toHaveCount(0);
  await expect(whole).toHaveText("Analyse again");
});

test("a part without results says so, and parts can make up the whole recording", async ({ page }) => {
  test.setTimeout(90_000);
  // The reading at the play position is in this part too. The slow model gives
  // time to see the part before it.
  await open(page, V3, { loadMs: 7000 });
  await analyseRange(page, "birdnet-v3", 9.5, 13);
  await openTab(page, "Call detection");
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: "In view" }).last().click();
  const { partEnd } = (await snap(page)) as Snap & { partEnd: number };
  expect(partEnd).toBeLessThan(9);
  const sidebar = page.locator(".right-sidebar");
  await expect(sidebar).toContainText("Analyse to list the species found in this part.");
  await expect(sidebar).not.toContainText("No species");
  await analyseRange(page, "birdnet-v3", 1, 10);
  // All windows of 3 s are done, so there is nothing left to say about the step.
  expect(await run(page)).toMatchObject({ windows: 5, wholeFile: true, complete: true });
  await expect(sidebar).not.toContainText("step. Analyse again");
  await expect(sidebar).not.toContainText("Analyse to list");
});

test("results from before a time expansion correction are dropped", async ({ page }) => {
  test.setTimeout(90_000);
  const asked = await open(page, V3);
  await analyse(page, "birdnet-v3");
  expect(await run(page)).toMatchObject({ windows: 5, sourceRate: RATE });
  const showInfo = page.locator('button[title="Show info panel"]').first();
  if (await showInfo.count()) await showInfo.click();
  const factor = async (x: string) => {
    await page.locator(".te-factor-input").fill(x);
    await page.locator(".te-factor-input").press("Enter");
  };
  await factor("2");
  await expect.poll(async () => (await status(page)).results).toEqual([]);
  await analyse(page, "birdnet-v3");
  // 6.7 s at twice the rate.
  expect(await run(page)).toMatchObject({ windows: 2, sourceRate: 2 * RATE });
  await expectScored(page, asked, 7);
  await factor("1");
  await expect.poll(async () => (await status(page)).results).toEqual([]);
});

test("the latent space box alone shows the model that has results", async ({ page }) => {
  test.setTimeout(120_000);
  const asked = await open(page, [...V3, ...V2]);
  await analyse(page, "birdnet-v3");
  await toggleBox(page);
  await watch(page, "facts", '.pip-box[data-pip="map"] .pip-facts');
  await playToEnd(page);
  const facts = await seen(page, "facts");
  expect(facts).toContain("Best match: Emerald-chinned Hummingbird, 0.90");
  expect(facts).toContain("Best match: Rufous-faced Warbler, 0.90");
  expect(count(asked, "live")).toBe(0);
  expect(page.workers().filter((w) => w.url().includes("birdnet-worker"))).toHaveLength(1);
});

for (const playing of [false, true]) {
  test(`the latent space box forgets a reading from before a correction${playing ? " during playback" : ""}`, async ({ page }) => {
    test.setTimeout(90_000);
    const asked = await open(page, V3, { secs: 40 });
    await analyse(page, "birdnet-v3");
    await toggleBox(page);
    const showInfo = page.locator('button[title="Show info panel"]').first();
    if (await showInfo.count()) await showInfo.click();
    await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
    await page.keyboard.press("Space");
    await expect.poll(async () => (await snap(page)).playheadTime).toBeGreaterThan(2);
    if (!playing) await page.keyboard.press("Space");
    await expect(boxFacts(page)).toHaveText("Best match: Emerald-chinned Hummingbird, 0.90");
    await page.locator(".te-factor-input").fill("2");
    await page.locator(".te-factor-input").press("Enter");
    await expect.poll(async () => (await status(page)).results).toEqual([]);
    await expect(boxFacts(page)).not.toContainText("Best match", { timeout: 2000 });
    // The marker and trail that the chart was given last.
    const chart = box(page).locator(".pip-map-host");
    const last = await chart.evaluate((el) => JSON.stringify((el as unknown as { __last?: unknown }).__last ?? null));
    expect(last).not.toContain("Hummingbird");
    expect(count(asked, "live")).toBe(0);
  });
}

test("the latent space box alone loads its model once while paused", async ({ page }) => {
  test.setTimeout(60_000);
  let workers = 0;
  page.on("worker", (w) => {
    if (w.url().includes("birdnet-worker")) workers++;
  });
  await open(page, [...V3, ...V2]);
  await toggleBox(page);
  await expect(box(page)).toContainText("Loading BirdNET");
  await expect(box(page)).toContainText("Press Play, or listen with the microphone", { timeout: 20_000 });
  await watch(page, "box", '.pip-box[data-pip="map"] .pip-empty');
  await page.waitForTimeout(3000);
  expect(await seen(page, "box")).toEqual(["Press Play, or listen with the microphone"]);
  expect(workers).toBe(1);
});

test("the latent space box offers the model that its map needs", async ({ page }) => {
  test.setTimeout(120_000);
  const asked = await open(page, V3, { secs: 40 });
  await analyseRange(page, "birdnet-v3", 0, 2);
  const forget = () =>
    page.evaluate(async () => {
      const root = await navigator.storage.getDirectory();
      await root.removeEntry("oversample-models", { recursive: true });
      const hook = (window as unknown as { __oversample_classifier: Hook & { unload: () => void } }).__oversample_classifier;
      hook.unload();
      hook.refresh();
    });
  // The box is open when the model is deleted: it has not been loaded for it.
  await toggleBox(page);
  await expect(boxFacts(page)).toHaveCount(1);
  await page.waitForTimeout(500);
  await forget();
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("Space");
  // The stored window first, then a part without results.
  await expect(boxFacts(page)).toHaveText("Best match: Emerald-chinned Hummingbird, 0.90");
  await expect(box(page).getByRole("button", { name: "Download BirdNET+ V3.0 (72 MB)" })).toBeVisible({ timeout: 20_000 });
  await expect(box(page)).toContainText(
    "Needs an AI model. It uses sound up to 15 kHz; most bat calls are higher.",
  );
  await expect(box(page)).not.toContainText("Best match");
  await expect(box(page).locator(".pip-map-host")).toBeHidden();
  await page.screenshot({ path: "test-results/pip-map-download.png" });
  expect(count(asked, "live")).toBe(0);
  // BirdNET V2.4 on this device can read all of the file.
  await page.evaluate(async (files) => {
    const root = await navigator.storage.getDirectory();
    const models = await root.getDirectoryHandle("oversample-models", { create: true });
    for (const { name, bytes, text } of files) {
      const w = await (await models.getFileHandle(name, { create: true })).createWritable();
      if (text) await w.write(text.padEnd(bytes, "\n"));
      await w.truncate(bytes);
      await w.close();
    }
    (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.refresh();
  }, V2);
  await expect(boxFacts(page)).toHaveText(/^Best match: Species \d/, { timeout: 20_000 });
  await expect(box(page).locator(".pip-map-host")).toBeVisible();
});

test("the latent space box changes to another model's map without going empty", async ({ page }) => {
  test.setTimeout(150_000);
  // Long enough to still play when the Analyse ends.
  const asked = await open(page, [...V3, ...V2], { secs: 90 });
  await toggleBox(page);
  // No results: BirdNET V2.4 reads.
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("Space");
  await expect(boxFacts(page)).toHaveText(/^Best match: Species 0, 0\.90$/, { timeout: 20_000 });
  expect(count(asked, "live")).toBeGreaterThan(0);
  await watch(page, "empty", '.pip-box[data-pip="map"] .pip-empty');
  await watch(page, "facts", '.pip-box[data-pip="map"] .pip-facts');
  // The chart's own number, which a new chart would not have.
  const chart = box(page).locator("[_echarts_instance_]").first();
  const number = await chart.getAttribute("_echarts_instance_");
  await analyse(page, "birdnet-v3");
  await expect(boxFacts(page)).toHaveText(/Hummingbird|Warbler/, { timeout: 10_000 });
  expect((await snap(page)).isPlaying).toBe(true);
  expect(await seen(page, "empty")).toEqual([""]);
  expect(await seen(page, "facts")).not.toContain("");
  // The same chart, with the other model's species.
  expect(await chart.getAttribute("_echarts_instance_")).toBe(number);
  await page.screenshot({ path: "test-results/pip-map-changed.png" });
});

test("the live explorer shows BirdNET's stored results", async ({ page }) => {
  test.setTimeout(120_000);
  const asked = await open(page, V2);
  await analyse(page, "birdnet@1");
  await openTab(page, "Live explorer");
  await playToEnd(page);
  // The charts are drawn on canvases: the data they were given last.
  const shown = await page.evaluate(() =>
    JSON.stringify((document.querySelector(".live-exp-chart") as unknown as { __last: unknown }).__last),
  );
  expect(shown).toContain("Species 1");
  expect(count(asked, "live")).toBe(0);
  await expectScored(page, asked, 12);
});
