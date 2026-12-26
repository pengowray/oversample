import { expect, type Page } from "@playwright/test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

// A fake mic in which every frame says its own place, and what the tests of long
// browser recordings do with it (long_recording.spec.ts, recover_recording.spec.ts).

/** The fake mic's own rate, so that nothing resamples the file. */
export const RATE = 44_100;
/** Even frames hold their place in a period, from 1. Odd frames hold the
 * period's number, from 1, below zero. Silence is the only 0. */
export const PERIOD = 16_000;
export const FILE_FRAMES = PERIOD * 300;

export function countingWav(): Buffer {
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

/** Where the mic's file is. The launch arguments need it before any test runs. */
const wavPath = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "counting-mic-")), "counting.wav");
fs.writeFileSync(wavPath, countingWav());
export const deleteMicFile = () => fs.rmSync(path.dirname(wavPath), { recursive: true, force: true });

export const MIC_ARGS = [
  "--autoplay-policy=no-user-gesture-required",
  "--use-fake-device-for-media-stream",
  "--use-fake-ui-for-media-stream",
  `--use-file-for-fake-audio-capture=${wavPath}`,
];

/** Bytes of sound in memory from which a recording is long: 1 s. */
export const LONG_FROM = RATE * 4;
/** Bytes of a piece: a third of a second, and no whole number of analysis steps. */
export const PIECE = 4 * 14_700;
/** Frames that the live view keeps in memory. */
export const KEPT = 256 * 200;
/** For a recording that is never long: all of it stays in memory too. */
export const NEVER_LONG = 1e12;

// ── The app ─────────────────────────────────────────────────────────────

export async function openApp(page: Page, kept = KEPT, longFrom = LONG_FROM, piece = PIECE) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => "__oversample_set_long_recording" in window);
  await page.evaluate(
    ([from, piece, kept]) => (window as any).__oversample_set_long_recording(from, piece, kept),
    [longFrom, piece, kept],
  );
}

export const snap = (page: Page) => page.evaluate(() => (window as any).__oversample_test());

export async function starts(page: Page) {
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

export async function listens(page: Page) {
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
export async function stops(page: Page) {
  await page.keyboard.press("r");
  await expect.poll(async () => (await snap(page)).recording).toBe(false);
  await expect(page.locator(".file-item .file-unsaved-asterisk").first()).toBeVisible();
  await page.waitForFunction(async () => (await (window as any).__oversample_read_samples(0, 1000))?.length === 1000);
}

/** The files with audio in the browser's storage, with their sizes. */
/** Answers the question that × asks for a recording that is not saved. */
export const closeAndDelete = (page: Page) => page.getByRole("button", { name: "Close and delete" }).click();

export function storedFiles(page: Page): Promise<{ name: string; size: number }[]> {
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

export async function downloads(page: Page, button: string): Promise<Buffer> {
  const started = page.waitForEvent("download");
  await page.locator(button).first().click();
  return fs.readFileSync(await (await started).path());
}

// ── The sound ───────────────────────────────────────────────────────────

export type Wav = { rate: number; channels: number; bits: number; format: number; data: Buffer; chunks: string[]; guano: string };

export function parseWav(b: Buffer): Wav {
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
export type Run = { from: number; frames: number };

/** 32-bit float samples as runs of unbroken sound, without silence. */
export function runsOfSound(samples: ArrayLike<number>): Run[] {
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
export function expectAllSound(samples: ArrayLike<number>, atLeastSecs: number) {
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

export function floats(data: Buffer): Float32Array {
  return new Float32Array(data.buffer.slice(data.byteOffset, data.byteOffset + data.length));
}

/** The sound of the open file, as the app reads it. */
export async function soundInApp(page: Page): Promise<number[]> {
  return page.evaluate(
    async (most) => Array.from((await (window as any).__oversample_read_samples(0, most)) as Float32Array),
    FILE_FRAMES,
  );
}

export function expectWholeWav(file: Buffer, atLeastSecs: number): Wav {
  const wav = parseWav(file);
  expect([wav.format, wav.bits, wav.channels, wav.rate]).toEqual([3, 32, 1, RATE]);
  expectAllSound(floats(wav.data), atLeastSecs);
  return wav;
}
