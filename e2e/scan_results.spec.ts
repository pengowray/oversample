import { test, expect, type Page } from "@playwright/test";
import { undoTime } from "./close_file";

/**
 * What the app finds by reading a whole recording (src/measure/scan.rs): the
 * levels, the waveform's envelopes, the overview's columns, the bat calls.
 *
 * - A recording read as it is needed gives the same as one held in memory.
 * - Closing a recording drops all of it.
 * - The bat calls of a recording are kept while another one is open, so going
 *   back needs no new search.
 *
 * Real recordings, before and after a change: scripts/scan-results.mjs.
 */

test.use({ viewport: { width: 1280, height: 800 } });

const RATE = 192_000;
const SECS = 4;

/** 16-bit stereo: a sweep from 60 to 40 kHz ten times a second, louder on the
 * left, in faint noise. */
function sweeps(gain: number): Buffer {
  const n = RATE * SECS;
  const b = Buffer.alloc(44 + n * 4);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n * 4, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(2, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 4, 28);
  b.writeUInt16LE(4, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(n * 4, 40);
  let seed = 7;
  for (let i = 0; i < n; i++) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    const noise = (seed / 0xffffffff - 0.5) * 0.002;
    const t = (i % (RATE / 10)) / RATE;
    const call = t < 0.005 ? gain * Math.sin(2 * Math.PI * (60_000 * t - 2_000_000 * t * t)) : 0;
    b.writeInt16LE(Math.round((call + noise) * 32767), 44 + i * 4);
    b.writeInt16LE(Math.round((call / 2 + noise) * 32767), 46 + i * 4);
  }
  return b;
}

type Results = {
  levels: { done: boolean; channels: string[]; mono: string; peak: number; ms: number } | null;
  waves: { mono: string; channels: string[]; difference: string | null } | null;
  columns: { columns: number; done: number; hash: string }[] | null;
  detected: { calls: number; hash: string } | null;
};
type Hooks = {
  __oversample_results: () => string;
  __oversample_test: () => { currentFile: string | null; measureBytes: number };
  __oversample_set_stream_threshold: (samples: number) => void;
};

const results = (page: Page): Promise<Results | null> =>
  page.evaluate(() => JSON.parse((window as unknown as Hooks).__oversample_results()));
const snap = (page: Page) => page.evaluate(() => (window as unknown as Hooks).__oversample_test());

/** Starts the app, and gives the names of the scans that have ended. */
async function start(page: Page, streamed = false): Promise<string[]> {
  const scans: string[] = [];
  page.on("console", (m) => {
    const read = /([\w -]+ of file \d+): read in/.exec(m.text());
    if (read) scans.push(read[1].trim());
  });
  page.on("pageerror", (e) => scans.push(`ERROR ${e.message}`));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  if (streamed) {
    await page.evaluate(() => (window as unknown as Hooks).__oversample_set_stream_threshold(1));
  }
  return scans;
}

/** Opens a recording and waits until it has been read. */
async function open(page: Page, name: string, gain: number): Promise<Results> {
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer: sweeps(gain) });
  await expect.poll(async () => (await snap(page)).currentFile).toBe(name);
  await expect.poll(async () => (await results(page))?.levels?.done, { timeout: 60_000 }).toBe(true);
  return (await results(page))!;
}

test("a recording read as it is needed gives the same as one in memory", async ({ page, browser }) => {
  const scans = await start(page);
  const memory = await open(page, "sweeps.wav", 0.4);
  expect(memory.waves).toBeNull();
  expect(memory.levels!.channels.length).toBe(2);
  expect(memory.levels!.peak).toBeGreaterThan(0.28);

  const other = await browser.newPage();
  const streamedScans = await start(other, true);
  const streamed = await open(other, "sweeps.wav", 0.4);
  expect({ ...streamed.levels, ms: 0 }).toEqual({ ...memory.levels, ms: 0 });
  expect(streamed.waves!.channels.length).toBe(2);
  expect(streamed.waves!.difference).not.toBeNull();
  const columns = streamed.columns![0];
  expect(columns.done).toBe(columns.columns);
  // One reading for all of it.
  expect(scans).toEqual(["levels of file 1"]);
  expect(streamedScans).toEqual(["levels of file 1"]);

  // Closing the recording drops what was found in it.
  expect((await snap(other)).measureBytes).toBeGreaterThan(100_000);
  await undoTime(other, 300);
  await other.locator(".file-item", { hasText: "sweeps.wav" }).locator(".file-item-close").click();
  await expect.poll(async () => (await snap(other)).measureBytes).toBe(0);
  await other.close();
});

test("going back to a recording needs no new search for calls", async ({ page }) => {
  const scans = await start(page);
  await open(page, "one.wav", 0.4);
  await open(page, "two.wav", 0.1);
  await page.locator(".toolbar-sidebar-tab-right").click();
  await page.locator(".sidebar-tab-dropdown").last().click();
  await page.locator(".sidebar-tab-option", { hasText: "Call detection" }).dispatchEvent("mousedown");
  await page.locator(".cd-method-btn").click();
  await page
    .locator(".cd-method-opt .preset-main")
    .getByText("In-built bat call detection", { exact: true })
    .click();
  const calls = async (name: string) => {
    await page.locator(".file-item", { hasText: name }).click();
    await expect.poll(async () => (await snap(page)).currentFile).toBe(name);
    await expect.poll(async () => (await results(page))?.detected?.calls ?? 0, { timeout: 30_000 }).toBeGreaterThan(30);
    return (await results(page))!.detected!;
  };
  const two = await calls("two.wav");
  const one = await calls("one.wav");
  expect(one.hash).not.toBe(two.hash);
  // All pieces that were searched are kept, and no others come later.
  const kept = async () => (await snap(page)).measureBytes;
  const before = await kept();
  expect(await calls("two.wav")).toEqual(two);
  expect(await calls("one.wav")).toEqual(one);
  expect(await kept()).toBe(before);
  expect(scans.filter((s) => !s.startsWith("levels"))).toEqual([]);
});
