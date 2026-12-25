import { test, expect, type Page } from "@playwright/test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

/**
 * A long recording in the browser is written to the browser's storage in pieces
 * while it is made (src/audio/long_recording.rs). Its sound must be whole: no gap
 * and no repeat where the pieces join, also when the storage is full.
 *
 * Chromium's fake mic plays a file in which every frame says its own place. The
 * test hook makes a recording "long" from 1 s, so that a test takes some seconds.
 */

/** The fake mic's own rate, so that nothing resamples the file. */
const RATE = 44_100;
/** Even frames hold their place in a period, from 1. Odd frames hold the
 * period's number, from 1, below zero. Silence is the only 0. */
const PERIOD = 16_000;
const FILE_FRAMES = PERIOD * 300;

function countingWav(): Buffer {
  const b = Buffer.alloc(44 + FILE_FRAMES * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + FILE_FRAMES * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(FILE_FRAMES * 2, 40);
  for (let i = 0; i < FILE_FRAMES; i++) {
    b.writeInt16LE(i % 2 ? -Math.floor(i / PERIOD) - 1 : (i % PERIOD) + 1, 44 + i * 2);
  }
  return b;
}

// The launch arguments need the path before any test runs.
const wavPath = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "long-recording-")), "counting.wav");
fs.writeFileSync(wavPath, countingWav());
test.afterAll(() => fs.rmSync(path.dirname(wavPath), { recursive: true, force: true }));

test.use({
  launchOptions: {
    args: [
      "--autoplay-policy=no-user-gesture-required",
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${wavPath}`,
    ],
  },
});

/** Bytes of sound in memory from which a recording is long: 1 s. */
const LONG_FROM = RATE * 4;
/** Bytes of a piece: a third of a second, and no whole number of analysis steps. */
const PIECE = 4 * 14_700;
/** Frames that the live view keeps in memory. */
const KEPT = 256 * 200;

// ── The app ─────────────────────────────────────────────────────────────

async function openApp(page: Page, kept = KEPT, longFrom = LONG_FROM) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => "__oversample_set_long_recording" in window);
  await page.evaluate(
    ([from, piece, kept]) => (window as any).__oversample_set_long_recording(from, piece, kept),
    [longFrom, PIECE, kept],
  );
}

const snap = (page: Page) => page.evaluate(() => (window as any).__oversample_test());

async function starts(page: Page) {
  await page.keyboard.press("r");
  // The first recording asks which mic to use, or to confirm it.
  const confirm = page.locator('.modal-dialog button:text-is("Record")').first();
  await expect
    .poll(
      async () => {
        if (await confirm.isVisible()) await confirm.click();
        return (await snap(page)).recording;
      },
      { timeout: 25_000 },
    )
    .toBe(true);
}

async function listens(page: Page) {
  await page.keyboard.press("l");
  const confirm = page.locator('.modal-dialog button:text-is("Listen")').first();
  await expect
    .poll(
      async () => {
        if (await confirm.isVisible()) await confirm.click();
        return page.locator(".file-item", { hasText: "Listening" }).count();
      },
      { timeout: 25_000 },
    )
    .toBe(1);
}

/** Stops the recording, and waits until the app reads it as a file. */
async function stops(page: Page) {
  await page.keyboard.press("r");
  await expect.poll(async () => (await snap(page)).recording).toBe(false);
  await expect(page.locator(".file-item .file-unsaved-asterisk").first()).toBeVisible();
  await page.waitForFunction(async () => (await (window as any).__oversample_read_samples(0, 1000))?.length === 1000);
}

/** The files with audio in the browser's storage, with their sizes. */
function storedFiles(page: Page): Promise<{ name: string; size: number }[]> {
  return page.evaluate(async () => {
    const out: { name: string; size: number }[] = [];
    const walk = async (dir: FileSystemDirectoryHandle) => {
      // @ts-expect-error: entries() is missing from the DOM types in use.
      for await (const [name, handle] of dir.entries()) {
        if (handle.kind === "directory") await walk(handle);
        else out.push({ name, size: (await handle.getFile()).size });
      }
    };
    try {
      const root = await navigator.storage.getDirectory();
      await walk(await root.getDirectoryHandle("oversample-audio"));
    } catch {
      // No recording has been stored.
    }
    return out.filter((f) => f.name.startsWith("recording-"));
  });
}

async function downloads(page: Page, button: string): Promise<Buffer> {
  const started = page.waitForEvent("download");
  await page.locator(button).first().click();
  return fs.readFileSync(await (await started).path());
}

// ── The sound ───────────────────────────────────────────────────────────

type Wav = { rate: number; channels: number; bits: number; format: number; data: Buffer; chunks: string[]; guano: string };

function parseWav(b: Buffer): Wav {
  expect(b.toString("latin1", 0, 4)).toBe("RIFF");
  expect(b.readUInt32LE(4) + 8).toBe(b.length);
  const wav: Wav = { rate: 0, channels: 0, bits: 0, format: 0, data: Buffer.alloc(0), chunks: [], guano: "" };
  let at = 12;
  while (at + 8 <= b.length) {
    const id = b.toString("latin1", at, at + 4);
    const size = b.readUInt32LE(at + 4);
    const body = b.subarray(at + 8, at + 8 + size);
    expect(body.length, `${id} is whole`).toBe(size);
    wav.chunks.push(id);
    if (id === "fmt ") {
      wav.format = body.readUInt16LE(0);
      wav.channels = body.readUInt16LE(2);
      wav.rate = body.readUInt32LE(4);
      wav.bits = body.readUInt16LE(14);
    }
    if (id === "data") wav.data = body;
    if (id === "guan") wav.guano = body.toString("utf8");
    at += 8 + size + (size % 2);
  }
  expect(at).toBe(b.length);
  return wav;
}

/** Unbroken sound: its first frame in the mic's file, and its length. */
type Run = { from: number; frames: number };

/** 32-bit float samples as runs of unbroken sound, without silence. */
function runsOfSound(samples: ArrayLike<number>): Run[] {
  const v = Array.from(samples, (x) => Math.round(x * 32768));
  const runs: Run[] = [];
  let next = -1;
  for (let i = 0; i < v.length; i++) {
    let place = -1;
    if (v[i] > 0 && v[i + 1] < 0) place = (-v[i + 1] - 1) * PERIOD + v[i] - 1;
    else if (v[i] < 0 && v[i - 1] > 0) place = (-v[i] - 1) * PERIOD + v[i - 1];
    if (place >= 0) {
      if (place === next) runs[runs.length - 1].frames++;
      else runs.push({ from: place, frames: 1 });
    }
    next = place < 0 ? -1 : place + 1;
  }
  // Where the browser lost sound, the frame before the gap and the one after it
  // can look like a pair with a place of its own.
  return runs.filter((run) => run.frames > 2);
}

/** The app keeps all sound that it gets, in order. A computer that is too busy to
 * run the browser's audio thread can lose a little before the app gets it. */
function expectAllSound(samples: ArrayLike<number>, atLeastSecs: number) {
  const runs = runsOfSound(samples);
  let repeated = 0;
  let missing = 0;
  let end = runs[0].from;
  for (const { from, frames } of runs) {
    if (from > end) missing += from - end;
    else repeated += Math.min(end - from, frames);
    end = Math.max(end, from + frames);
  }
  const secs = (end - runs[0].from) / RATE;
  expect(repeated, "frames repeated").toBe(0);
  expect(missing / RATE, `seconds missing of ${secs}`).toBeLessThan(0.05 * secs);
  expect(secs).toBeGreaterThan(atLeastSecs);
}

function floats(data: Buffer): Float32Array {
  return new Float32Array(data.buffer.slice(data.byteOffset, data.byteOffset + data.length));
}

/** The sound of the open file, as the app reads it. */
async function soundInApp(page: Page): Promise<number[]> {
  return page.evaluate(
    async (most) => Array.from((await (window as any).__oversample_read_samples(0, most)) as Float32Array),
    FILE_FRAMES,
  );
}

function expectWholeWav(file: Buffer, atLeastSecs: number): Wav {
  const wav = parseWav(file);
  expect([wav.format, wav.bits, wav.channels, wav.rate]).toEqual([3, 32, 1, RATE]);
  expectAllSound(floats(wav.data), atLeastSecs);
  return wav;
}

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

const closes = (page: Page) => page.locator(".file-item .file-item-close").first().click();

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
    [3, 3],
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
