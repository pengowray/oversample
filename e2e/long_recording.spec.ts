import { test, expect, type Page } from "@playwright/test";
import fs from "node:fs";
import { closeAndDelete, undoTime } from "./close_file";
import { KEPT, MIC_ARGS, PIECE, RATE, deleteMicFile, downloads, expectAllSound, expectWholeWav, listens, openApp, runsOfSound, snap, soundInApp, starts, stops, storedFiles } from "./counting_mic";

/**
 * A long recording in the browser is written to the browser's storage in pieces
 * while it is made (src/audio/long_recording.rs). Its sound must be whole: no gap
 * and no repeat where the pieces join, also when the storage is full.
 *
 * Chromium's fake mic plays a file in which every frame says its own place. The
 * test hook makes a recording "long" from 1 s, so that a test takes some seconds.
 */

test.afterAll(deleteMicFile);
test.use({ launchOptions: { args: MIC_ARGS } });

// ── Tests ───────────────────────────────────────────────────────────────

test("a long recording is whole, in the app and in the downloaded file", async ({ page }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(6_000);
  // The page no longer has all of it.
  expect((await storedFiles(page)).length).toBeGreaterThan(5);
  await stops(page);

  const samples = await soundInApp(page);
  expectAllSound(samples, 5);
  const stored = await storedFiles(page);
  expect(new Set(stored.map((f) => f.size))).toEqual(new Set([PIECE]));

  const file = await downloads(page, ".unsaved-banner");
  const wav = expectWholeWav(file, 5);
  expect(wav.chunks.filter((c) => c !== "JUNK")).toEqual(["fmt ", "data", "guan"]);
  expect(wav.data.length / 4).toBe(samples.length);
  // The metadata has the length of all of it.
  const length = Number(/^Length: ?([\d.]+)/m.exec(wav.guano)?.[1]);
  expect(length).toBeCloseTo(samples.length / RATE, 1);
  await expect(page.locator(".file-item .file-unsaved-asterisk")).toHaveCount(0);
});

const closes = async (page: Page) => {
  await undoTime(page, 300);
  await page.locator(".file-item .file-item-close").first().click();
  await closeAndDelete(page);
};

test("closing a long recording deletes its files", async ({ page }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(3_000);
  await stops(page);
  expect((await storedFiles(page)).length).toBeGreaterThan(2);
  await closes(page);
  await expect.poll(async () => (await storedFiles(page)).length).toBe(0);
});

test("closing a long recording that is being made stops it and deletes its files", async ({ page }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(3_000);
  expect((await storedFiles(page)).length).toBeGreaterThan(2);
  await closes(page);
  await expect(page.locator(".file-item")).toHaveCount(0);
  expect((await snap(page)).recording).toBe(false);
  await expect.poll(async () => (await storedFiles(page)).length).toBe(0);
});

// The browser reads the files of a download after the page has started it.
test("the files stay for a download, also when the page is loaded again", async ({ page }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(3_000);
  await downloads(page, ".toolbar .badge-btn.unsaved");
  await closes(page);
  await expect(page.locator(".file-item")).toHaveCount(0);
  await page.waitForTimeout(1_000);
  const stored = (await storedFiles(page)).length;
  expect(stored).toBeGreaterThan(2);

  await openApp(page);
  await page.waitForTimeout(1_000);
  expect((await storedFiles(page)).length).toBe(stored);
  // The recording was closed, so it does not come back.
  await expect(page.locator(".file-item")).toHaveCount(0);

  // As if the download began 20 minutes ago.
  await page.evaluate(() => {
    for (const key of Object.keys(localStorage).filter((k) => k.startsWith("oversample-audio-")))
      localStorage.setItem(key, String(Date.now() - 20 * 60_000));
  });
  await openApp(page);
  await expect.poll(async () => (await storedFiles(page)).length).toBe(0);
  expect(await page.evaluate(() => Object.keys(localStorage).filter((k) => k.startsWith("oversample-audio-")))).toEqual([]);
});

test("Download pressed at the stop gives all of the recording", async ({ page }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(3_000);
  // In one step, so that the recording is not ready yet.
  const file = page.waitForEvent("download", { timeout: 3_000 }).catch(() => null);
  await page.evaluate(() => {
    document.querySelector<HTMLElement>('button[title="Record"]')!.click();
    document.querySelector<HTMLElement>(".unsaved-banner")!.click();
  });
  const early = await file;
  if (early) expectWholeWav(fs.readFileSync(await early.path()), 2.5);
  else {
    await expect(page.locator(".file-item .file-unsaved-asterisk")).toHaveCount(1);
    expectWholeWav(await downloads(page, ".unsaved-banner"), 2.5);
  }
});

/** Presses Play during a recording. Gives the first sound that is played: its time
 * in the recording, and its place in the mic's file. */
async function plays(page: Page): Promise<{ at: number; place: number }> {
  // Space would stop the recording.
  const button = page.locator('button[title="Play / Stop"]').first();
  await page.evaluate(() => (window as any).__oversample_capture_playback());
  await button.click();
  const captured = await page.waitForFunction(() => {
    const c = (window as any).__oversample_playback_capture();
    return c && { pos: c.pos as number, samples: Array.from(c.samples as Float32Array) };
  });
  const { samples } = (await captured.jsonValue())!;
  const pos = Math.round((await snap(page)).lastStream.startSecs * RATE);
  await button.click();
  await expect.poll(async () => (await snap(page)).isPlaying).toBe(false);
  // Whole sound from its first sample.
  const found = Array.from({ length: samples.length - 1 }, (_, i) => i).find(
    (i) => runsOfSound(samples.slice(i, i + 40))[0]?.frames === 40,
  )!;
  return { at: pos + found, place: runsOfSound(samples.slice(found, found + 40))[0].from };
}

/** Chooses where Play starts. */
async function playFrom(page: Page, option: string) {
  await page.locator('button[title="Play start position"]').first().click();
  await page.locator(".layer-panel button", { hasText: option }).click();
}

test("Play during a long recording plays each sound at its own time", async ({ page }) => {
  // 9 s, so that the selection is still in memory when it is played.
  await openApp(page, 256 * 1_550);
  await starts(page);
  await page.waitForTimeout(14_000);
  const base = (await snap(page)).liveRingBase as number;
  expect(base).toBeGreaterThan(1);

  // All of what is in memory, from the line in the view, and a selection.
  await playFrom(page, "All — Play from start");
  const all = await plays(page);
  expect(all.at / RATE).toBeGreaterThanOrEqual(base - 0.01);
  await playFrom(page, "From here — Current position");
  const here = await plays(page);
  expect(here.at / RATE).toBeGreaterThanOrEqual(base - 0.01);
  const axis = (await page.locator(".chart-stage > canvas").first().boundingBox())!;
  const y = axis.y + axis.height + 12;
  await page.mouse.move(axis.x + axis.width - 120, y);
  await page.mouse.down();
  await page.mouse.move(axis.x + axis.width - 40, y, { steps: 5 });
  await page.mouse.up();
  const selected = (await snap(page)).selection.timeStart * RATE;
  expect(selected).toBeGreaterThan(here.at);
  await playFrom(page, "Auto — Selected / Here / All");
  const selection = await plays(page);
  expect(Math.abs(selection.at - selected)).toBeLessThan(3);

  await stops(page);
  const sound = await soundInApp(page);
  for (const { at, place } of [all, here, selection]) expect(runsOfSound(sound.slice(at, at + 40))[0].from).toBe(place);
});

test("Play during an ordinary recording that was started while listening begins with sound", async ({ page }) => {
  await openApp(page, KEPT, 1e9);
  await listens(page);
  // While listening, the last 12 s are kept.
  await page.waitForTimeout(15_000);
  await starts(page);
  await page.waitForTimeout(3_000);
  const base = (await snap(page)).liveRingBase as number;
  expect(base).toBeGreaterThan(1);
  await playFrom(page, "All — Play from start");
  const all = await plays(page);
  expect(all.at / RATE).toBeGreaterThanOrEqual(base - 0.01);
  expect(all.at / RATE).toBeLessThan(base + 1);
  await stops(page);
});

// A tab that was hidden for minutes, or a page that did not run for some time.
test("the live view and its sound stay together when the page had no time for a while", async ({ page }) => {
  await openApp(page, KEPT, 1e9);
  await listens(page);
  await page.waitForTimeout(1_000);
  // Slow, so that the live view needs more than one turn for all of it.
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 8 });
  await page.evaluate(() => {
    const until = performance.now() + 25_000;
    while (performance.now() < until);
  });
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 1 });
  await page.waitForTimeout(4_000);
  const live = await snap(page);
  const sound = live.liveRingBase + live.liveRingSamples / RATE;
  expect(live.liveRingBase).toBeGreaterThan(5);
  expect(Math.abs(live.liveTotalTime - sound)).toBeLessThan(0.3);
});

test("a recording that is being made can be downloaded with all of its sound so far", async ({ page }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(4_000);
  const file = await downloads(page, ".toolbar .badge-btn.unsaved");
  expectWholeWav(file, 3);
  await page.waitForTimeout(1_500);
  await stops(page);
  expectAllSound(await soundInApp(page), 4.5);
});

/** The browser's storage in each test: what differs in the page, in the worker that
 * writes files (`null`: it does not start), the message, and how many files are
 * stored at least and at most. */
const STORAGE: [string, () => void, string | null, string | null, [number, number]][] = [
  [
    "full",
    () => {
      FileSystemWritableFileStream.prototype.write = () => Promise.reject(new DOMException("No space", "QuotaExceededError"));
      navigator.storage.estimate = async () => ({ quota: 1e9, usage: 1e9 - 1000 });
    },
    `const writeSome = FileSystemSyncAccessHandle.prototype.write;
     let writes = 0;
     FileSystemSyncAccessHandle.prototype.write = function (...args) {
       if (++writes > 3) throw new DOMException("No space", "QuotaExceededError");
       return writeSome.apply(this, args);
     };`,
    "Browser storage is full. The rest of this recording is kept in memory.",
    // The third is the recording's description, which is written first.
    [2, 2],
  ],
  [
    "not there",
    () => {
      // @ts-expect-error: some browsers have no such function.
      delete StorageManager.prototype.getDirectory;
    },
    "",
    null,
    [0, 0],
  ],
  ["only for the page", () => {}, null, null, [5, 100]],
  [
    "only for workers",
    () => {
      // @ts-expect-error: Safari had no such function for some years.
      delete FileSystemFileHandle.prototype.createWritable;
    },
    "",
    null,
    [5, 100],
  ],
];

for (const [name, setup, worker, toast, [least, most]] of STORAGE) {
  test(`a long recording is whole when the browser's storage is ${name}`, async ({ page }) => {
    await page.addInitScript(setup);
    // The writer's worker starts from a script in the page.
    await page.addInitScript((first) => {
      const Real = window.Worker;
      window.Worker = function (url: string, options?: WorkerOptions) {
        if (!String(url).startsWith("blob:")) return new Real(url, options);
        const text = new XMLHttpRequest();
        text.open("GET", url, false);
        text.send();
        if (!text.responseText.includes("createSyncAccessHandle")) return new Real(url, options);
        (window as any).__writers = ((window as any).__writers ?? 0) + 1;
        const script = first === null ? "throw new Error('no worker')" : first + text.responseText;
        return new Real(URL.createObjectURL(new Blob([script], { type: "text/javascript" })), options);
      } as unknown as typeof Worker;
    }, worker);
    await openApp(page);
    await starts(page);
    await page.waitForTimeout(5_000);
    if (toast) await expect(page.getByText(toast)).toBeVisible();
    else await expect(page.locator(".status-toast:not(.status-toast-info)")).toHaveCount(0);
    await stops(page);
    expect(await page.evaluate(() => (window as any).__writers ?? 0)).toBe(name === "not there" ? 0 : 1);
    if (name !== "not there") {
      // A file that can't be written is there for a moment, until it is deleted.
      const count = async () => (await storedFiles(page)).length;
      await expect.poll(count).toBeLessThanOrEqual(most);
      expect(await count()).toBeGreaterThanOrEqual(least);
    }
    expectAllSound(await soundInApp(page), 4);
    expectWholeWav(await downloads(page, ".unsaved-banner"), 4);
  });
}

test("a second long recording has its own sound", async ({ page }) => {
  await openApp(page);
  for (const secs of [3, 4]) {
    await starts(page);
    await page.waitForTimeout(secs * 1_000 + 500);
    await stops(page);
    expectAllSound(await soundInApp(page), secs);
  }
  await expect(page.locator(".file-item .file-unsaved-asterisk")).toHaveCount(2);
});

test("a long recording started while listening begins with its first sound", async ({ page }) => {
  await openApp(page);
  await listens(page);
  await page.waitForTimeout(1_500);
  await starts(page);
  await page.waitForTimeout(4_000);
  await stops(page);
  expectAllSound(await soundInApp(page), 3.5);
});

test("the live view keeps going during a long recording, and the page keeps little sound", async ({ page }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(3_000);
  const before = (await snap(page)).liveTotalTime;
  await page.waitForTimeout(3_000);
  const after = (await snap(page)).liveTotalTime;
  expect(after - before).toBeGreaterThan(2);
  expect(after).toBeGreaterThan(5);
  await stops(page);
});
