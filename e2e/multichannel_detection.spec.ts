import { test, expect, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";
import { openIn, snap } from "./streamed_util";

/**
 * Call detection and the classifiers read the channels chosen in the Ch menu
 * of a file with more than 2 channels. For a file with 1 or 2 channels they
 * read the mono mix whichever channel is chosen.
 *
 * Surround left and surround right of the test file have bat calls at
 * different frequencies and a low tone each. The other channels have noise
 * only. The classifier worker is replaced by a script that names the tone it
 * hears, so no model is downloaded or run.
 */
const RATE = 192_000;
const SECS = 7;

/** A channel's sound: calls that sweep from `from` to `to` Hz about every
 * `every` s, and a tone for the stand-in classifier. */
type Sound = { from: number; to: number; every: number; tone: number };
const LEFT: Sound = { from: 50_000, to: 34_000, every: 0.1, tone: 3000 };
const RIGHT: Sound = { from: 84_000, to: 66_000, every: 0.14, tone: 5000 };
/** Peak frequencies in kHz that a call of each can have. */
const LEFT_KHZ = [33, 51];
const RIGHT_KHZ = [65, 85];

const CALL_S = 0.005;

/** The start of each call in `secs` seconds. The gaps between calls vary, as
 * a bat's do: the detector takes an even rhythm for an electrical pulse. */
function callTimes(s: Sound, secs: number): number[] {
  const times = [];
  for (let k = 0, t = 0.05; t < secs - 0.05; k++, t += s.every * (1 + 0.3 * Math.sin(k * 2.4))) times.push(t);
  return times;
}

function wav(sounds: (Sound | null)[], mask: number, secs = SECS): Buffer {
  const channels = sounds.length;
  const frames = RATE * secs;
  const data = frames * channels * 2;
  const b = Buffer.alloc(68 + data);
  b.write("RIFF", 0);
  b.writeUInt32LE(60 + data, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(40, 16);
  b.writeUInt16LE(0xfffe, 20);
  b.writeUInt16LE(channels, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * channels * 2, 28);
  b.writeUInt16LE(channels * 2, 32);
  b.writeUInt16LE(16, 34);
  b.writeUInt16LE(22, 36);
  b.writeUInt16LE(16, 38);
  b.writeUInt32LE(mask, 40);
  b.write("0100000000001000800000aa00389b71", 44, "hex");
  b.write("data", 60);
  b.writeUInt32LE(data, 64);
  const out = new Float32Array(frames * channels);
  let seed = 1234;
  for (let i = 0; i < out.length; i++) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    out[i] = (seed / 0xffffffff - 0.5) * 0.002;
  }
  sounds.forEach((s, c) => {
    if (!s) return;
    for (let i = 0; i < frames; i++) out[i * channels + c] += 0.05 * Math.sin((2 * Math.PI * s.tone * i) / RATE);
    for (const t of callTimes(s, secs)) {
      const n = Math.round(CALL_S * RATE);
      const first = Math.round(t * RATE);
      for (let i = 0; i < n; i++) {
        const u = i / RATE;
        const phase = 2 * Math.PI * (s.from * u + ((s.to - s.from) * u * u) / (2 * CALL_S));
        out[(first + i) * channels + c] += 0.6 * Math.sin((Math.PI * u) / CALL_S) ** 2 * Math.sin(phase);
      }
    }
  });
  for (let i = 0; i < out.length; i++) b.writeInt16LE(Math.round(out[i] * 32767), 68 + i * 2);
  return b;
}

let dir: string;
const at = (name: string) => path.join(dir, name);

test.beforeAll(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-channel-calls-"));
  fs.writeFileSync(at("six.wav"), wav([null, null, null, null, LEFT, RIGHT], 0x3f));
  fs.writeFileSync(at("two.wav"), wav([LEFT, RIGHT], 0x3));
  // Long enough for a search to be going on while other channels are chosen.
  fs.writeFileSync(at("long.wav"), wav([null, null, null, null, LEFT, RIGHT], 0x3f, 20));
});
test.afterAll(() => fs.rmSync(dir, { recursive: true, force: true }));

/** Stop every request to another host, so no model is downloaded. */
const stayLocal = (page: Page) =>
  page.route((url) => url.hostname !== "127.0.0.1" && url.hostname !== "localhost", (r) => r.abort());

const chButton = (page: Page) => page.locator('button.layer-btn[title^="Channel"]');

async function choose(page: Page, name: string) {
  await chButton(page).click();
  await page.locator(".channel-menu").getByRole("option", { name, exact: true }).click();
  await expect(chButton(page)).toHaveAttribute("title", `Channels: ${name}`);
}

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

type Hook = {
  status: () => string;
  refresh: () => void;
  cancel: () => void;
  annotations: () => string;
};
type Result = { method: string; chosen: boolean; windows: number; complete: boolean; best: string | null };
type Status = { run: string; results: Result[]; downloads: string[] };

const status = (page: Page): Promise<Status> =>
  page.evaluate(() =>
    JSON.parse((window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.status()),
  );
const annotations = (page: Page): Promise<[string | null, string[]][]> =>
  page.evaluate(() =>
    JSON.parse((window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.annotations()),
  );

/** The channels whose calls are in the table of detections. */
async function listed(page: Page): Promise<string> {
  const khz = await page.evaluate(() => {
    const table = document.querySelector(".detection-table");
    if (!table) return null;
    const col = [...table.querySelectorAll("th")].findIndex((h) => h.textContent === "kHz");
    return [...table.querySelectorAll("tbody tr")].map((r) => parseFloat(r.children[col]?.textContent ?? ""));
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

/** The heading's count of calls and trains. */
const found = (page: Page) => page.locator(".cd-head-fact").first();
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
  await openTab(page, "Call detection");
  await pickMethod(page, "In-built bat call detection");
  await page.locator(".cd-gear").click();
  await page.locator(".cd-settings").getByRole("switch", { name: /^Call detection results/ }).check();
  await page.locator(".cd-in-force").click();
  await expect(page.locator(".cd-settings")).toBeHidden();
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
    await expect(found(page)).toHaveText("Nothing detected");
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
  await openTab(page, "Call detection");
  await expectListed(page, "right");
  await expectDrawn(page, "right");
});

test("other channels chosen during a search start a search of their own", async ({ page }) => {
  test.setTimeout(180_000);
  await openBats(page, "long.wav");
  await choose(page, "Surround right");
  await expectListed(page, "right");
  const right = await found(page).textContent();
  await choose(page, "Surround left");
  await expectListed(page, "left");
  const left = await found(page).textContent();
  expect(left).not.toBe(right);
  await choose(page, "Centre");
  await expect(found(page)).toHaveText("Nothing detected", { timeout: 60_000 });
  // Choose each in turn, the next one while the search of the last goes on.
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
          n++;
          break;
        }
      }
    }
    return n;
  });
  expect(searching).toBe(4);
  await expectListed(page, "right");
  await expect(found(page)).toHaveText(right!);
});

test("annotations already added stay when other channels are chosen", async ({ page }) => {
  test.setTimeout(120_000);
  await openBats(page, "six.wav");
  await choose(page, "Surround left");
  await expectListed(page, "left");
  await page.locator('.cd-fold[data-fold="annotate"] .cd-fold-head').click();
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

test("a stereo file is searched once, whichever channel is chosen", async ({ page }) => {
  test.setTimeout(120_000);
  await openBats(page, "two.wav");
  await expectListed(page, "left and right");
  const before = await found(page).textContent();
  // A new search makes a new table.
  await page.locator(".detection-table").evaluate((t) => t.setAttribute("data-first", ""));
  for (const name of ["Left", "Right", "Diff (L-R)", "Mono (L+R)", "Stereo"]) {
    await chooseStereo(page, name);
    await expect(page.locator(".detection-table[data-first]")).toHaveCount(1);
    expect(await listed(page)).toBe("left and right");
    await expect(found(page)).toHaveText(before!);
  }
});

/** BirdNET+ V3.0's file in the app's catalog: its name and size. */
const V3_FILE = "birdnet-v3.0-global-12k-fp16-pruned.onnx";
const V3_BYTES = 72_317_224;
const V3_CLASSES = 11_725;
/** The names of classes 0 to 2, which the stand-in worker gives to a window
 * with the left tone, with the right tone and with both. */
const HEARS = {
  left: "Emerald-chinned Hummingbird",
  right: "Rufous-faced Warbler",
  both: "Black-faced Warbler",
};

type WorkerOptions = { analyse: boolean; waitMs: number; tones: number[]; classes: number };

/**
 * Stands in for `birdnet-worker_loader.js`. With `analyse` false it never
 * answers a piece of a recording. `waitMs` is how long it takes over each
 * piece, after sending its windows.
 */
function fakeWorker(options: WorkerOptions) {
  type Msg = { cmd: string; key?: string; run?: number; seq?: number; req?: number; source_rate?: number; offsets?: number[] };
  const scope = globalThis as unknown as {
    onmessage: (e: { data: { msg: Msg; samples?: Float32Array } }) => void;
    postMessage: (m: unknown) => void;
  };
  const log = (what: string) => void fetch(`/fake-worker/${what}`);
  const level = (x: Float32Array, rate: number, hz: number) => {
    let re = 0;
    let im = 0;
    for (let i = 0; i < x.length; i++) {
      const a = (2 * Math.PI * hz * i) / rate;
      re += x[i] * Math.cos(a);
      im += x[i] * Math.sin(a);
    }
    return (2 * Math.hypot(re, im)) / x.length;
  };
  const top = (x: Float32Array, rate: number) => {
    const [left, right] = options.tones.map((hz) => level(x, rate, hz) > 0.002);
    return left || right ? [{ class: left && right ? 2 : right ? 1 : 0, confidence: 0.9 }] : [];
  };
  let run = -1;
  let rate = 0;
  let endToEnd = false;
  let index = 0;
  let held = new Float32Array(0);
  const post = (msg: unknown, embedding?: Float32Array) => scope.postMessage({ msg, embedding });
  scope.onmessage = ({ data: { msg, samples } }) => {
    if (msg.cmd === "Load") {
      post({ type: "Loaded", key: msg.key, ms: 1 });
    } else if (msg.cmd === "Start") {
      log("start");
      run = msg.run!;
      rate = msg.source_rate!;
      // Only the windows end to end are answered, not those between them.
      endToEnd = !msg.offsets?.some((o) => o > 0);
      index = 0;
      held = new Float32Array(0);
    } else if (msg.cmd === "Chunk") {
      if (!options.analyse) return;
      const all = new Float32Array(held.length + samples!.length);
      all.set(held);
      all.set(samples!, held.length);
      const len = rate * 3;
      let at = 0;
      for (; endToEnd && at + len <= all.length; at += len) {
        post(
          { type: "Window", run: msg.run, index, start_s: index * 3, end_s: index * 3 + 3, top: top(all.subarray(at, at + len), rate) },
          new Float32Array(1280).fill(0.1),
        );
        index++;
      }
      held = all.slice(at);
      setTimeout(() => run === msg.run && post({ type: "ChunkDone", run: msg.run, seq: msg.seq }), options.waitMs);
    } else if (msg.cmd === "Finish") {
      post({ type: "Done", run: msg.run, windows: index });
    } else if (msg.cmd === "Cancel") {
      log("cancel");
      run = -1;
    } else if (msg.cmd === "Live") {
      log("live");
      const scores = top(samples!, msg.source_rate!);
      const payload = new Float32Array(1280 + options.classes).fill(0.1, 0, 1280);
      for (const s of scores) payload[1280 + s.class] = s.confidence;
      post({ type: "Live", req: msg.req, ms: 1, top: scores }, payload);
    }
  };
  post({ type: "Ready" });
}

/** Open `file` with the stand-in worker and BirdNET+ V3.0 on this device.
 * Returns what the worker was asked to do, in order. */
async function openV3(page: Page, file: string, analyse: boolean, waitMs = 0): Promise<string[]> {
  const asked: string[] = [];
  const options: WorkerOptions = { analyse, waitMs, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES };
  await stayLocal(page);
  await page.route("**/birdnet-worker_loader.js", (route) =>
    route.fulfill({ contentType: "text/javascript", body: `(${fakeWorker.toString()})(${JSON.stringify(options)});` }),
  );
  await page.route("**/fake-worker/*", (route) => {
    asked.push(route.request().url().split("/").pop()!);
    return route.fulfill({ body: "" });
  });
  await page.addInitScript(() => localStorage.setItem("oversample_bird_boxes", "false"));
  await page.goto("/");
  // Only the size of a stored model is checked when it is read.
  await page.evaluate(
    async ([name, bytes]) => {
      const root = await navigator.storage.getDirectory();
      const models = await root.getDirectoryHandle("oversample-models", { create: true });
      const w = await (await models.getFileHandle(name, { create: true })).createWritable();
      await w.truncate(bytes);
      await w.close();
    },
    [V3_FILE, V3_BYTES] as const,
  );
  await page.goto("/");
  await openIn(page, at(file), null);
  return asked;
}

const starts = (asked: string[]) => asked.filter((a) => a === "start").length;

/** The names in the list of species found in the recording. */
const species = (page: Page) =>
  page.evaluate((names) => {
    const text = document.querySelector(".cd-list")?.textContent ?? "";
    return Object.entries(names).flatMap(([k, n]) => (text.includes(n) ? [k] : [])).join(" and ") || "none";
  }, HEARS);

const expectSpecies = (page: Page, what: string) =>
  expect.poll(() => species(page), { timeout: 30_000 }).toBe(what);

/** The results of the channels now chosen. */
const chosen = async (page: Page) => (await status(page)).results.filter((r) => r.chosen);

test("a classifier reads the channels chosen and keeps each choice's results", async ({ page }) => {
  test.setTimeout(120_000);
  const asked = await openV3(page, "six.wav", true);
  await choose(page, "Mono mix");
  await openTab(page, "Call detection");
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
  const asked = await openV3(page, "six.wav", true, 3000);
  await choose(page, "Surround left");
  await openTab(page, "Call detection");
  // The first piece's windows are in, and the run waits for the worker.
  await expectSpecies(page, "left");
  expect((await status(page)).run).toContain("Running");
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
  const asked = await openV3(page, "six.wav", false);
  const stop = () =>
    page.evaluate(() => (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier.cancel());
  await choose(page, "Surround left");
  await openTab(page, "Call detection");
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

test("a stereo file is analysed once, whichever channel is chosen", async ({ page }) => {
  test.setTimeout(120_000);
  const asked = await openV3(page, "two.wav", true);
  await openTab(page, "Call detection");
  await expectSpecies(page, "both");
  await expect.poll(async () => (await status(page)).results.map((r) => r.complete)).toEqual([true]);
  const runs = starts(asked);
  for (const name of ["Left", "Right", "Stereo"]) {
    await chooseStereo(page, name);
    expect(await species(page)).toBe("both");
  }
  expect((await status(page)).results).toHaveLength(1);
  expect(starts(asked)).toBe(runs);
});
