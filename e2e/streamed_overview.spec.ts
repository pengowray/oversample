import { expect, test, type Page } from "@playwright/test";
import fs from "fs";
import { LOUD_AT, makeMarkedFile, markerHz, openIn } from "./streamed_util";

/**
 * The Waveform overview of a streamed file (one over 512 MB once decoded;
 * here a 200 s file with the threshold lowered by a test hook) shows the
 * whole file at the right times. The test file is a tone at 0.3 of full
 * scale with one second at 0.75 starting at `LOUD_AT` s (150 s).
 *
 * Until 0.5.461 the overview drew the streamed file's first 30 s stretched
 * across the whole strip, so the loud second was not in it at all.
 *
 * The Spectrogram overview of a streamed file is computed from the samples
 * the whole-file reading reads, so it fills in from the left as the file is
 * read, and shows each second's tone at that second, up to the end.
 */

type Wave = { fileId: number; draws: number; columns: ([number, number] | null)[] };
type Win = {
  __oversample_test: () => {
    currentFileId: number | null;
    duration: number;
    fullPeakDb: number | null;
    overviewReady: boolean;
  };
};

const state = (page: Page) => page.evaluate(() => (window as unknown as Win).__oversample_test());
const drawnWave = (page: Page) =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => { overviewWave: Wave | null } }).__oversample_test().overviewWave);

/** The overview of the open file once it has been read in full. */
async function wholeWave(page: Page): Promise<Wave> {
  await expect
    .poll(async () => (await state(page)).fullPeakDb, { timeout: 180_000, intervals: [1000] })
    .not.toBeNull();
  const id = (await state(page)).currentFileId;
  let wave: Wave | null = null;
  await expect
    .poll(
      async () => {
        wave = await drawnWave(page);
        return wave !== null && wave.fileId === id && wave.columns.every((c) => c !== null);
      },
      { timeout: 10_000, message: "overview drawn with every column read" },
    )
    .toBe(true);
  return wave!;
}

/** Checks that the overview's loud columns are the loud second's, and the
 * rest are the quiet tone, `level` times the left channel's. `stretch` is
 * the time the app shows per second of the file as made (0.1 after a ×10
 * time-expansion correction). */
function checkLoudSecond(wave: Wave, duration: number, what: string, level = 1, stretch = 1) {
  const n = wave.columns.length;
  const secsPerColumn = duration / n;
  // A column can share a bucket with the loud second's edge.
  const slack = 2 * secsPerColumn + 0.05 * stretch;
  const from0 = LOUD_AT * stretch;
  const to0 = (LOUD_AT + 1) * stretch;
  const loud: number[] = [];
  wave.columns.forEach((c, x) => {
    const hi = Math.max(Math.abs(c![0]), Math.abs(c![1]));
    const from = x * secsPerColumn;
    const to = from + secsPerColumn;
    if (hi > 0.5 * level) loud.push(x);
    if (to < from0 - slack || from > to0 + slack) {
      expect(hi, `${what}: column ${x} (${from.toFixed(2)} s)`).toBeLessThan(0.4 * level);
      expect(hi, `${what}: column ${x} (${from.toFixed(2)} s)`).toBeGreaterThan(0.2 * level);
    }
  });
  expect(loud.length, `${what}: loud columns`).toBeGreaterThan(0);
  const first = loud[0] * secsPerColumn;
  const last = (loud[loud.length - 1] + 1) * secsPerColumn;
  expect(first, `${what}: loud from`).toBeGreaterThan(from0 - slack);
  expect(last, `${what}: loud to`).toBeLessThan(to0 + slack);
}

/** Waits until the overview of the open file has every column read and has
 * been drawn more than `draws` times. */
async function redrawnWhole(page: Page, draws: number): Promise<Wave> {
  const id = (await state(page)).currentFileId;
  let wave: Wave | null = null;
  await expect
    .poll(
      async () => {
        wave = await drawnWave(page);
        return (
          wave !== null && wave.fileId === id && wave.draws > draws && wave.columns.every((c) => c !== null)
        );
      },
      { timeout: 120_000, intervals: [500] },
    )
    .toBe(true);
  return wave!;
}

/** Checks that the finished Spectrogram overview of the open file, read at
 * `rate`, shows each second's tone in that second over the last 30 s of the
 * file as made. `stretch` is the time the app shows per second of the file as
 * made (0.1 after a ×10 time-expansion correction, which also multiplies the
 * rate and the tones' frequencies by 10). */
async function checkSpectrogramTones(page: Page, rate: number, what: string, stretch = 1) {
  type Image = { width: number; height: number; pixels: Uint8Array };
  const image = (await page.evaluate(() => {
    const r = (window as unknown as { __oversample_overview_image: () => Image | null }).__oversample_overview_image();
    return r && { width: r.width, height: r.height, pixels: Array.from(r.pixels) };
  })) as { width: number; height: number; pixels: number[] } | null;
  expect(image, `${what}: overview image`).not.toBeNull();
  const { width, height, pixels } = image!;
  const { duration } = await state(page);
  // Pixel column x shows the spectrum of the 512 frames from column
  // floor(x * columns / width) times the hop.
  const total = Math.round(duration * rate);
  const hop = Math.max(Math.floor(total / 1024), 512);
  const columns = Math.floor((total - 512) / hop) + 1;
  const bins = 257;
  let checked = 0;
  for (let x = 0; x < width; x++) {
    // The second of the file as made.
    const t = (Math.floor((x * columns) / width) * hop + 256) / rate / stretch;
    // The last 30 s, away from the changes of tone between seconds.
    if (t < duration / stretch - 30 || t % 1 < 0.1 || t % 1 > 0.9) continue;
    let best = 0;
    let bestRow = 0;
    for (let y = 0; y < height; y++) {
      const v = pixels[(y * width + x) * 4];
      if (v > best) {
        best = v;
        bestRow = y;
      }
    }
    const bin = bins - 1 - Math.min(Math.floor((bestRow * bins) / height), bins - 1);
    const hz = ((bin * rate) / 512) * stretch;
    // Neighbouring seconds' tones are 250 Hz apart; a bin is 187.5 Hz for
    // the file as made at 96 kHz.
    expect(Math.abs(hz - markerHz(t)), `${what}: column ${x} at ${t.toFixed(2)} s: ${hz} Hz`).toBeLessThan(125);
    checked++;
  }
  expect(checked, `${what}: columns checked`).toBeGreaterThan(30);
}

const formats: [string, string, number, string[]][] = [
  ["WAV", "overview.wav", 96_000, ["-c:a", "pcm_s16le"]],
  ["FLAC", "overview.flac", 96_000, ["-c:a", "flac", "-sample_fmt", "s16"]],
  ["MP3", "overview.mp3", 48_000, ["-c:a", "libmp3lame", "-q:a", "2"]],
];

for (const [label, name, rate, codec] of formats) {
  test(`the Waveform overview of a streamed ${label} file shows the whole file`, async ({ page }) => {
    test.setTimeout(300_000);
    const { dir, file } = makeMarkedFile(name, 200, rate, 2, codec);
    try {
      await page.goto("/");
      await openIn(page, file, 1);
      const { duration } = await state(page);
      checkLoudSecond(await wholeWave(page), duration, `${label} streamed`);

      if (label === "WAV") {
        // The right channel is half the left, and so is left minus right.
        for (const [option, what] of [
          ["Right", "right channel"],
          ["Diff (L-R)", "left minus right"],
        ]) {
          const draws = (await drawnWave(page))!.draws;
          await page.locator(".layer-btn", { hasText: "Ch" }).click();
          await page.locator(".layer-panel button", { hasText: option }).click();
          await expect.poll(async () => (await drawnWave(page))!.draws, { timeout: 10_000 }).toBeGreaterThan(draws);
          checkLoudSecond((await drawnWave(page))!, duration, `${label} ${what}`, 0.5);
        }
        await page.locator(".layer-btn", { hasText: "Ch" }).click();
        await page.locator(".layer-panel button", { hasText: "Stereo" }).click();

        // Playing does not redraw the overview: it is drawn when the file's
        // figures change, not on each animation frame.
        await expect.poll(async () => (await drawnWave(page))!.draws, { timeout: 10_000 }).toBeGreaterThan(0);
        await page.waitForTimeout(1000);
        const before = (await drawnWave(page))!.draws;
        await page.locator(".play-main-btn").click();
        await page.waitForTimeout(3000);
        await page.locator(".play-main-btn").click();
        expect((await drawnWave(page))!.draws - before, "overview draws while playing 3 s").toBeLessThan(4);

        // A ×10 time-expansion correction changes the sample rate: the file
        // is read again at the new rate and the overview follows it.
        const draws = (await drawnWave(page))!.draws;
        const showInfo = page.locator('button[title="Show info panel"]');
        if (await showInfo.count()) await showInfo.first().click();
        const field = page.locator(".te-factor-input");
        await field.fill("10");
        await field.press("Enter");
        await expect.poll(async () => (await state(page)).duration, { timeout: 10_000 }).toBeCloseTo(duration / 10, 1);
        checkLoudSecond(await redrawnWhole(page, draws), duration / 10, `${label} corrected ×10`, 1, 0.1);
        // The Spectrogram overview is built again at the new rate.
        await expect
          .poll(async () => (await state(page)).overviewReady, { timeout: 60_000, intervals: [250] })
          .toBe(true);
        await checkSpectrogramTones(page, rate * 10, `${label} corrected ×10`, 0.1);
      }
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
}

test("the overview of the same file held in memory has the loud second in the same place", async ({ page }) => {
  test.setTimeout(300_000);
  const { dir, file } = makeMarkedFile("overview-memory.wav", 200, 96_000, 2, ["-c:a", "pcm_s16le"]);
  try {
    await page.goto("/");
    await openIn(page, file, null);
    const { duration } = await state(page);
    checkLoudSecond(await wholeWave(page), duration, "WAV in memory");
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("the Spectrogram overview of a streamed file fills in from the left and shows the tone of each second", async ({ page }) => {
  test.setTimeout(300_000);
  const rate = 96_000;
  const { dir, file } = makeMarkedFile("overview-spect.flac", 600, rate, 2, ["-c:a", "flac", "-sample_fmt", "s16"]);
  type Read = { fileId: number; read: number } | null;
  try {
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    // The part drawn from the file as read, sampled while the file is read.
    await page.evaluate(() => {
      const w = window as unknown as { __reads: number[]; __oversample_test: () => { overviewSpectRead: Read } };
      w.__reads = [];
      setInterval(() => {
        const r = w.__oversample_test().overviewSpectRead;
        if (r) w.__reads.push(r.read);
      }, 20);
    });
    await page.evaluate(() =>
      (window as unknown as { __oversample_set_stream_threshold: (b: number) => void }).__oversample_set_stream_threshold(1),
    );
    await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(file);
    // The overview's buttons appear once a file is open.
    await page.getByTitle("Show spectrogram overview").click({ timeout: 60_000 });
    await expect
      .poll(async () => (await state(page)).overviewReady, { timeout: 180_000, intervals: [250] })
      .toBe(true);
    const reads: number[] = await page.evaluate(() => (window as unknown as { __reads: number[] }).__reads);
    expect(reads.some((r) => r > 0 && r < 1), `parts drawn while reading: ${reads.slice(0, 40)}`).toBe(true);
    for (let i = 1; i < reads.length; i++) expect(reads[i], "the part drawn only grows").toBeGreaterThanOrEqual(reads[i - 1]);

    await checkSpectrogramTones(page, rate, "FLAC streamed");
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
