import { expect, type Browser, type Page } from "@playwright/test";
import { execFileSync } from "child_process";
import fs from "fs";
import os from "os";
import path from "path";
import { annotate, annotationCount, savedFullPeak, setSavedFullPeak } from "./saved_peak";

/**
 * Checks for a compressed file that is streamed (decoded part by part as it
 * is read) instead of held in memory.
 *
 * The test file is made with ffmpeg: a tone whose frequency names its second,
 * base + 250 × (second mod 40) Hz (base 1000 Hz unless given), at 0.3 of
 * full scale, louder (0.75) for the second starting at `LOUD_AT`. In a stereo file the right channel is
 * half the left. The same file is opened twice, in two pages: once held in
 * memory (decoded in full, the reference) and once streamed, with the
 * streaming threshold lowered through a test hook.
 */
export const LOUD_AT = 150;

/** Frequency (Hz) of the tone in second `t` of a test file made with base
 * frequency `base`. */
export const markerHz = (t: number, base = 1000) => base + 250 * (Math.floor(t) % 40);

/** Make a test file of `secs` seconds with ffmpeg, encoded with `codec`,
 * with markers from `base` Hz. */
export function makeMarkedFile(
  name: string,
  secs: number,
  rate: number,
  channels: 1 | 2,
  codec: string[],
  base = 1000,
): { dir: string; file: string } {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-streamed-"));
  const file = path.join(dir, name);
  const left = `0.3*sin(2*PI*(${base}+250*mod(floor(t)\\,40))*t)*(1+1.5*eq(floor(t)\\,${LOUD_AT}))`;
  const expr = channels === 2 ? `${left}|0.5*${left}` : left;
  execFileSync("ffmpeg", [
    "-y",
    "-loglevel",
    "error",
    "-f",
    "lavfi",
    "-i",
    `aevalsrc=${expr}:s=${rate}:d=${secs}`,
    ...codec,
    file,
  ]);
  return { dir, file };
}

type Snap = {
  currentFile: string | null;
  duration: number;
  sampleRate: number;
  scrollOffset: number;
  visibleTime: number;
  peakDb: number | null;
  fullPeakDb: number | null;
  isPlaying: boolean;
  streamChunkDecodes: number;
};
type Win = {
  __oversample_test: () => Snap;
  __oversample_set_stream_threshold: (bytes: number | null) => void;
  __oversample_read_samples: (start: number, len: number, channel: number | null) => Promise<Float32Array | null>;
  __oversample_clear_stream_cache: () => boolean;
  __oversample_tile_peak_hz: (secs: number) => number | null;
  __oversample_capture_playback: () => void;
  __oversample_playback_capture: () => Capture<Float32Array> | null;
};
/** A chunk playback made: `channel` 0 when left and right are played, else
 * null for the mono mix. */
type Capture<S> = { pos: number; rate: number; channel: number | null; samples: S };

export const snap = (page: Page): Promise<Snap> => page.evaluate(() => (window as unknown as Win).__oversample_test());

/** Samples of `channel` (null: the mono mix) from frame `start`, as
 * playback reads them. */
const readSamples = async (
  page: Page,
  start: number,
  len: number,
  channel: number | null = null,
): Promise<number[] | null> =>
  page.evaluate(
    async ([s, l, c]) => {
      const got = await (window as unknown as Win).__oversample_read_samples(s, l, c);
      return got ? Array.from(got) : null;
    },
    [start, len, channel] as const,
  );

/** Largest difference between samples `a` and `b`; `what` names them in a
 * failure. */
const largestDifference = (a: number[], b: number[], what: string) => {
  expect(a.length, `${what}: samples read`).toBe(b.length);
  return a.reduce((m, v, i) => Math.max(m, Math.abs(v - b[i])), 0);
};

/** Frequency of a tone from its zero crossings. */
function zeroCrossingHz(samples: number[], rate: number): number {
  let crossings = 0;
  for (let i = 1; i < samples.length; i++) if (samples[i - 1] < 0 !== samples[i] < 0) crossings++;
  return (crossings / 2) * (rate / samples.length);
}

/** Open `file` in `page`, streamed when its decoded size is `threshold`
 * bytes or more (null: the normal threshold). */
export async function openIn(page: Page, file: string, threshold: number | null) {
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.evaluate((t) => (window as unknown as Win).__oversample_set_stream_threshold(t), threshold);
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(file);
  await expect.poll(async () => (await snap(page)).currentFile, { timeout: 120_000 }).toBe(path.basename(file));
}

async function openPage(browser: Browser, file: string, threshold: number | null): Promise<Page> {
  const page = await browser.newPage();
  await page.goto("/");
  await openIn(page, file, threshold);
  return page;
}

/**
 * A wrong whole-file peak saved for a streamed `file` (as older versions
 * could save) is replaced once the file has been read, and saved again.
 */
export async function checkSavedPeakReplaced(page: Page, file: string) {
  const name = path.basename(file);
  await page.goto("/");
  await openIn(page, file, 1);
  await expect(page.locator(".chart-stage canvas").first()).toBeVisible({ timeout: 30_000 });
  await annotate(page);
  await expect
    .poll(async () => (await snap(page)).fullPeakDb, { timeout: 180_000, intervals: [1000] })
    .not.toBeNull();
  const peak = (await snap(page)).fullPeakDb!;
  await expect
    .poll(() => savedFullPeak(page, name), { timeout: 60_000, intervals: [1000] })
    .toBeCloseTo(peak, 1);

  await setSavedFullPeak(page, name, -40.0);
  await page.reload();
  await openIn(page, file, 1);
  await expect.poll(() => annotationCount(page), { timeout: 30_000 }).toBe(1);
  await expect
    .poll(async () => (await snap(page)).fullPeakDb, { timeout: 180_000, intervals: [1000] })
    .toBeCloseTo(peak, 1);
  await expect
    .poll(() => savedFullPeak(page, name), { timeout: 30_000, intervals: [500] })
    .toBeCloseTo(peak, 1);
}

/**
 * Open `file` in memory and streamed, and check that the streamed file:
 * shows the `toast` message; has the same length; gets the same whole-file
 * peak from the level pass; reads the same samples after its first 30 s, in
 * any order and after its decoded parts are dropped; draws the right tone at
 * three places in the spectrogram; plays the same samples from those places;
 * and decodes nothing more once idle.
 */
export async function checkStreamedFile(browser: Browser, file: string, toast: RegExp) {
  const memory = await openPage(browser, file, null);
  const streamed = await openPage(browser, file, 1);
  await expect(streamed.getByText(toast).first()).toBeVisible({ timeout: 30_000 });
  await expect(memory.getByText(/Streaming large/)).toHaveCount(0);

  const ref = await snap(memory);
  const got = await snap(streamed);
  const rate = ref.sampleRate;
  expect(got.sampleRate).toBe(rate);
  expect(got.duration).toBe(ref.duration);

  // The level pass reads the whole streamed file: same peak as the full decode.
  for (const page of [memory, streamed]) {
    await expect
      .poll(async () => (await snap(page)).fullPeakDb, { timeout: 180_000, intervals: [1000] })
      .not.toBeNull();
  }
  const fullPeak = (await snap(streamed)).fullPeakDb!;
  expect(fullPeak).toBeCloseTo((await snap(memory)).fullPeakDb!, 3);
  // The second at LOUD_AT s is 2.5 times (8 dB) louder than the first 30 s.
  expect(fullPeak - (await snap(streamed)).peakDb!).toBeGreaterThan(6);

  // Samples after the first 30 s, read from the end backward, then again
  // after the decoded parts are dropped.
  const frames = Math.round(ref.duration * rate);
  const places = [frames - 5000, Math.round(frames / 2) + 77, 60 * rate + 1234, 31 * rate];
  const want = new Map<number, number[]>();
  for (const at of places) want.set(at, (await readSamples(memory, at, 4096))!);
  const compare = async (what: string) => {
    for (const at of places) {
      const samples = await readSamples(streamed, at, 4096);
      expect(samples, `${what}: frame ${at} not loaded`).not.toBeNull();
      expect(largestDifference(samples!, want.get(at)!, `${what}: frame ${at}`), `${what}: frame ${at}`).toBeLessThan(1e-6);
    }
  };
  await compare("first read");
  expect(await streamed.evaluate(() => (window as unknown as Win).__oversample_clear_stream_cache())).toBe(true);
  await compare("after the decoded parts were dropped");

  // Spectrogram and playback at three places.
  const overview = streamed.locator(".overview-strip").first();
  const box = (await overview.boundingBox())!;
  for (const frac of [60 / ref.duration, 0.5, 0.93]) {
    await streamed.mouse.click(box.x + box.width * frac, box.y + box.height / 2);
    await expect.poll(async () => (await snap(streamed)).scrollOffset, { timeout: 10_000 }).toBeGreaterThan(30);
    const view = await snap(streamed);
    const t = Math.floor(view.scrollOffset + view.visibleTime / 2) + 0.5;
    await expect
      .poll(() => streamed.evaluate((s) => (window as unknown as Win).__oversample_tile_peak_hz(s), t), {
        timeout: 30_000,
        message: `spectrogram at ${t} s`,
      })
      .toBeGreaterThan(0);
    const hz = (await streamed.evaluate((s) => (window as unknown as Win).__oversample_tile_peak_hz(s), t))!;
    expect(Math.abs(hz - markerHz(t)), `spectrogram peak at ${t} s: ${hz} Hz`).toBeLessThan(60);

    await streamed.evaluate(() => (window as unknown as Win).__oversample_capture_playback());
    await streamed.locator(".play-main-btn").click();
    await expect.poll(async () => (await snap(streamed)).isPlaying, { timeout: 10_000 }).toBe(true);
    let captured: Capture<number[]> | null = null;
    await expect
      .poll(
        async () => {
          captured = await streamed.evaluate(() => {
            const c = (window as unknown as Win).__oversample_playback_capture();
            return c ? { ...c, samples: Array.from(c.samples) } : null;
          });
          return captured !== null;
        },
        { timeout: 10_000 },
      )
      .toBe(true);
    await streamed.locator(".play-main-btn").click();
    await expect.poll(async () => (await snap(streamed)).isPlaying, { timeout: 10_000 }).toBe(false);
    const c = captured as unknown as Capture<number[]>;
    expect(c.pos / rate, "playback starts in the view").toBeGreaterThan(30);
    const len = Math.min(c.samples.length, 4096);
    const inMemory = (await readSamples(memory, c.pos, len, c.channel))!;
    expect(largestDifference(c.samples.slice(0, len), inMemory, `playback from ${c.pos}`), `playback from ${c.pos}`).toBeLessThan(1e-6);
    // The tone in the next whole second played is that second's.
    const second = Math.ceil(c.pos / rate);
    const from = second * rate + Math.round(0.1 * rate) - c.pos;
    const window_ = c.samples.slice(from, from + Math.round(0.2 * rate));
    if (window_.length === Math.round(0.2 * rate)) {
      const played = zeroCrossingHz(window_, rate);
      expect(Math.abs(played - markerHz(second)), `tone played in second ${second}: ${played} Hz`).toBeLessThan(30);
    }
  }

  // Decoding stops once nothing reads the file: the view's tiles finish,
  // then the count stays the same.
  const decodes = () => snap(streamed).then((s) => s.streamChunkDecodes);
  let last = -1;
  await expect
    .poll(
      async () => {
        const now = await decodes();
        const same = now === last;
        last = now;
        return same;
      },
      { timeout: 30_000, intervals: [2000] },
    )
    .toBe(true);
  expect(last).toBeGreaterThan(0);
  await streamed.waitForTimeout(5000);
  expect(await decodes()).toBe(last);

  await memory.close();
  await streamed.close();
}
