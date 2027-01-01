import { test, expect, type Page } from "@playwright/test";
import { execFileSync } from "child_process";
import fs from "fs";
import { type Drawn, recordCanvasText, setRows, xformSwitch } from "./xform_util";
import { annotate } from "./annotate";
import { LEFT, RATE as BAT_RATE, readingOf, RIGHT, status, stayLocal, storeModels, V3_BYTES, V3_CLASSES, V3_FILE, wav as toneWav } from "./fake_classifier";

/**
 * "Waveform below" and the picture-in-picture boxes in an MP4 export
 * (src/audio/video_export/wave_pane.rs, src/components/pip/video.rs). The
 * frames are read back with ffmpeg.
 */
test.use({
  launchOptions: { args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] },
  viewport: { width: 1400, height: 850 },
});

const RATE = 192_000;
/** The size of a 720p video. */
const W = 1280;
const H = 720;

/** 16-bit mono: the samples of `at(seconds)`, -1 to 1. */
function wav(seconds: number, rate: number, at: (t: number, i: number) => number): Buffer {
  const n = Math.round(rate * seconds);
  const h = Buffer.alloc(44 + n * 2);
  h.write("RIFF", 0);
  h.writeUInt32LE(36 + n * 2, 4);
  h.write("WAVEfmt ", 8);
  h.writeUInt32LE(16, 16);
  h.writeUInt16LE(1, 20);
  h.writeUInt16LE(1, 22);
  h.writeUInt32LE(rate, 24);
  h.writeUInt32LE(rate * 2, 28);
  h.writeUInt16LE(2, 32);
  h.writeUInt16LE(16, 34);
  h.write("data", 36);
  h.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) h.writeInt16LE(Math.round(at(i / rate, i) * 32767), 44 + i * 2);
  return h;
}

/** Quiet white noise, the same on every run. */
const noise = (() => {
  let s = 1;
  return () => {
    s = (s * 1103515245 + 12345) % 2147483648;
    return 0.002 * (s / 1073741824 - 1);
  };
})();

/** A 10 ms burst at 0.25 s, 0.75 s, ...: in turn a tone of 30 kHz and a sweep
 * from 60 down to 40 kHz. */
const bursts = (seconds: number) =>
  wav(seconds, RATE, (t) => {
    const k = Math.floor(t / 0.5);
    const at = (t % 0.5) - 0.25;
    if (at < 0 || at >= 0.01) return noise();
    const edge = Math.min(1, at / 0.001, (0.01 - at) / 0.001);
    return noise() + 0.6 * edge * Math.sin(2 * Math.PI * (k % 2 ? 60_000 * at - 1e6 * at * at : 30_000 * at));
  });

/** A 120 Hz buzz through resonances at 700, 1200 and 2600 Hz for the first
 * 1.5 s, then noise. */
function vowel(): Buffer {
  const rate = 48_000;
  const y = [0, 0, 0].map(() => [0, 0]);
  const poles = [
    [700, 80],
    [1200, 90],
    [2600, 120],
  ].map(([f, b]) => {
    const r = Math.exp((-Math.PI * b) / rate);
    return [2 * r * Math.cos((2 * Math.PI * f) / rate), -r * r, 1 - r];
  });
  return wav(3, rate, (t, i) => {
    let v = t < 1.5 && i % 400 === 0 ? 1 : 0;
    poles.forEach(([a, b, g], k) => {
      v = g * v * 4 + a * y[k][0] + b * y[k][1];
      y[k] = [v, y[k][0]];
    });
    return Math.max(-0.9, Math.min(0.9, v * 0.8)) + noise();
  });
}

/** 4 s with the tone of the stand-in worker's species 0, then 4 s with the
 * tone of its species 1. */
function twoTones(): Buffer {
  const [a, b] = [toneWav([LEFT], 0x4, 4), toneWav([RIGHT], 0x4, 4)];
  const both = Buffer.concat([a, b.subarray(68)]);
  both.writeUInt32LE(both.length - 8, 4);
  both.writeUInt32LE(both.length - 68, 64);
  return both;
}

const mp4Options = (page: Page) => page.locator(".export-mp4-options");
const tick = (page: Page, name: string) =>
  mp4Options(page).locator(".export-radio", { hasText: name }).locator("input");

async function load(page: Page, name: string, buffer: Buffer) {
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer });
  await expect(page.locator(".main-view .chart-stage > canvas").first()).toBeVisible({ timeout: 30_000 });
}

async function open(page: Page, name: string, buffer: Buffer): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  await load(page, name, buffer);
  return errors;
}

async function toggleBoxes(page: Page, ...keys: string[]) {
  await page.locator(".overlays-btn").click();
  for (const key of keys) await page.locator(`[data-pip-row="${key}"] [role="switch"]`).click();
  await page.keyboard.press("Escape");
}

async function toggleWave(page: Page) {
  await page.locator(".view-radio-group button").first().click();
  await page.getByRole("switch", { name: "Waveform below" }).click();
  await page.keyboard.press("Escape");
}

async function openMp4Options(page: Page) {
  const showInfo = page.locator('button[title="Show info panel"]').first();
  if (await showInfo.count()) await showInfo.click();
  await page.locator(".sidebar-tab-dropdown").first().click();
  await page.locator(".sidebar-tab-option", { hasText: /^Export$/ }).first().click();
  await page.locator(".export-radio", { hasText: "MP4" }).locator("input").check();
  await expect(mp4Options(page)).toBeVisible();
}

/** Exports, and gives the path of the MP4. */
async function exportMp4(page: Page): Promise<string> {
  const started = page.waitForEvent("download", { timeout: 240_000 });
  await page.locator(".export-panel button", { hasText: /^Export .*\(\./ }).first().click();
  return (await started).path();
}

type Rect = { x: number; y: number; w: number; h: number };

/** The video's picture at `t` seconds, 3 bytes for each pixel. */
class Picture {
  readonly px: Buffer;
  constructor(mp4: string, t: number) {
    this.px = execFileSync(
      "ffmpeg",
      ["-loglevel", "error", "-i", mp4, "-ss", String(t), "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"],
      { maxBuffer: 1 << 26 },
    );
    expect(this.px.length).toBe(W * H * 3);
  }

  /** Mean difference to `other` in `r`, of 255. */
  diff(other: Picture, r: Rect): number {
    let sum = 0;
    for (let y = r.y; y < r.y + r.h; y++) {
      const from = (y * W + r.x) * 3;
      for (let i = from; i < from + r.w * 3; i++) sum += Math.abs(this.px[i] - other.px[i]);
    }
    return sum / (r.w * r.h * 3);
  }

  /** How many pixels of `r` are clearly not as in `other`. Two exports of the
   * same picture differ by up to about 30 of 255, from the encoder. */
  changed(other: Picture, r: Rect): number {
    let n = 0;
    for (let y = r.y; y < r.y + r.h; y++)
      for (let x = r.x; x < r.x + r.w; x++) {
        const i = (y * W + x) * 3;
        if ([0, 1, 2].some((k) => Math.abs(this.px[i + k] - other.px[i + k]) > 60)) n++;
      }
    return n;
  }

  /** How many pixels of `r` are lighter than `level` of 255. */
  lit(r: Rect, level = 90): number {
    let n = 0;
    for (let y = r.y; y < r.y + r.h; y++)
      for (let x = r.x; x < r.x + r.w; x++) {
        const i = (y * W + x) * 3;
        if (Math.max(this.px[i], this.px[i + 1], this.px[i + 2]) > level) n++;
      }
    return n;
  }

  /** The highest place of the power spectrum's green line in `r`. */
  peak(r: Rect): { x: number; y: number } {
    for (let y = r.y; y < r.y + r.h; y++)
      for (let x = r.x; x < r.x + r.w; x++) {
        const [red, green, blue] = this.px.subarray((y * W + x) * 3);
        if (green > 140 && green > red + 60 && green > blue + 30) return { x, y };
      }
    throw new Error("no green line");
  }

  save(name: string) {
    fs.mkdirSync("test-results", { recursive: true });
    execFileSync(
      "ffmpeg",
      ["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", `${W}x${H}`, "-i", "-", `test-results/${name}.png`],
      { input: this.px },
    );
  }
}

const ALL: Rect = { x: 0, y: 0, w: W, h: H };

/** Where a box is in the video: its place on screen, scaled. */
async function boxInVideo(page: Page, key: string): Promise<Rect> {
  return page.evaluate(
    ({ key, W, H }) => {
      const layer = document.querySelector(".pip-layer")!.getBoundingClientRect();
      const b = document.querySelector(`.pip-box[data-pip="${key}"]`)!.getBoundingClientRect();
      const w = Math.round((b.width * W) / (layer.width + 57));
      const h = Math.round((b.height * H) / (layer.height + 24));
      // How far along the room it has, 8 px from each edge, the box is.
      const along = (at: number, size: number, room: number) => (at - 8) / (room - 16 - size);
      const x = 58 + along(b.left - layer.left, b.width, layer.width) * (W - 50 - 16 - w);
      const y = 8 + along(b.top - layer.top, b.height, layer.height) * (H - 22 - 16 - h);
      return { x: Math.round(x), y: Math.round(y), w, h };
    },
    { key, W, H },
  );
}

/** The box without its title bar, which has the time. */
const under = (r: Rect): Rect => ({ x: r.x + 4, y: r.y + 28, w: r.w - 8, h: r.h - 34 });

test("the ticks are offered while the main view has the thing, and follow it", async ({ page }) => {
  const errors = await open(page, "bursts.wav", bursts(2));
  await openMp4Options(page);
  const wave = tick(page, "Waveform below");
  const boxes = tick(page, "Picture in picture");
  await expect(wave).toHaveCount(0);
  await expect(boxes).toHaveCount(0);
  await toggleWave(page);
  await expect(wave).toBeChecked();
  await toggleBoxes(page, "pulse");
  await expect(boxes).toBeChecked();
  // The user's own untick stays.
  await boxes.uncheck();
  await toggleBoxes(page, "spectrum");
  await expect(boxes).not.toBeChecked();
  // The Wave view has no pane below it.
  const views = page.locator(".view-radio-group button");
  await views.filter({ hasText: "Wave" }).first().click();
  await expect(wave).toHaveCount(0);
  await views.filter({ hasText: "Spec" }).first().click();
  await page.keyboard.press("Escape");
  await expect(wave).toBeChecked();
  await toggleWave(page);
  await expect(wave).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("with both ticks off the video is the same as without the waveform and the boxes", async ({ page }) => {
  test.setTimeout(300_000);
  // The pictures given to the encoder: what comes out of it is not the same
  // from one export to the next.
  await page.addInitScript(() => {
    const seen: number[] = [];
    (window as any).__frames = seen;
    window.VideoFrame = new Proxy(window.VideoFrame, {
      construct(Frame, args: [HTMLCanvasElement, VideoFrameInit]) {
        const { width, height } = args[0];
        const px = args[0].getContext("2d")!.getImageData(0, 0, width, height).data;
        let hash = 0;
        for (let i = 0; i < px.length; i++) hash = (hash * 31 + px[i]) | 0;
        seen.push(hash);
        return new Frame(...args);
      },
    });
  });
  const frames = async () => {
    await exportMp4(page);
    return page.evaluate(() => (window as any).__frames.splice(0) as number[]);
  };
  const errors = await open(page, "bursts.wav", bursts(1));
  await openMp4Options(page);
  const plain = await frames();
  expect(plain.length).toBeGreaterThan(25);
  await toggleWave(page);
  await toggleBoxes(page, "pulse", "spectrum", "formants");
  await tick(page, "Waveform below").uncheck();
  await tick(page, "Picture in picture").uncheck();
  expect(await frames()).toEqual(plain);
  await tick(page, "Picture in picture").check();
  expect((await frames())[20]).not.toBe(plain[20]);
  expect(errors).toEqual([]);
});

test("the waveform is under the spectrogram, with its bursts at their times", async ({ page }) => {
  test.setTimeout(300_000);
  const errors = await open(page, "bursts.wav", bursts(4));
  await toggleWave(page);
  await openMp4Options(page);
  const share = await page.evaluate(() => {
    const wave = document.querySelector(".wave-below-stage")!.getBoundingClientRect().height;
    const spec = document.querySelector(".main-view .chart-stage")!.getBoundingClientRect().height;
    return wave / (wave + spec);
  });
  const paneH = Math.round(H * share);
  const top = H - paneH;
  const fixed = new Picture(await exportMp4(page), 0.1);
  fixed.save("video-wave-fixed");
  // The middle of the pane is clear of its divider and the time labels.
  const column = (t: number): Rect => ({
    x: Math.round((t / 4) * W) - 3,
    y: top + Math.round(paneH * 0.12),
    w: 8,
    h: Math.round(paneH * 0.6),
  });
  for (const t of [0.75, 1.25, 2.25, 3.75]) {
    expect(fixed.lit(column(t + 0.005)), `a burst at ${t} s`).toBeGreaterThan(3 * fixed.lit(column(t + 0.25)));
  }

  // The playhead goes through the spectrogram and the waveform.
  const later = new Picture(await exportMp4(page), 2);
  const x = Math.round((2 / 4) * W) - 2;
  for (const y of [100, top + 20]) expect(later.lit({ x, y, w: 5, h: 10 }, 200)).toBeGreaterThanOrEqual(10);

  // A scrolling video's waveform moves with the sound.
  await mp4Options(page).locator(".setting-row", { hasText: "View:" }).locator("select").selectOption("scroll");
  await page.locator(".main-view .chart-stage > canvas").first().hover();
  await page.keyboard.down("Control");
  for (let i = 0; i < 6; i++) await page.mouse.wheel(0, -200);
  await page.keyboard.up("Control");
  const scrolling = await exportMp4(page);
  const pane: Rect = { x: 0, y: top + 4, w: W, h: paneH - 30 };
  const [a, b] = [new Picture(scrolling, 1), new Picture(scrolling, 1.4)];
  b.save("video-wave-scroll");
  expect(a.diff(b, pane)).toBeGreaterThan(1);
  expect(errors).toEqual([]);
});

test("the spectrogram in a video has XForm's PASS filter, and labels for its resampled range", async ({ page }) => {
  test.setTimeout(300_000);
  await page.addInitScript(recordCanvasText);
  // 5 kHz in the even seconds, 20 kHz in the odd ones.
  const tones = wav(4, RATE, (t) => 0.5 * Math.sin(2 * Math.PI * (Math.floor(t) % 2 ? 20_000 : 5_000) * t));
  const errors = await open(page, "tones.wav", tones);
  await openMp4Options(page);
  await page
    .locator(".switch-btn", { has: page.locator(".switch-btn-name", { hasText: /^PASS$/ }) })
    .locator(".switch-btn-value")
    .click();
  await page.locator(".pass-list").getByRole("radio", { name: /^HFR band/ }).click();
  await page.keyboard.press("Escape");
  await xformSwitch(page).click();
  await setRows(page, { "PASS filter": "Off", "Playback mode": "Off", Gain: "Off", Resampling: "As heard" });
  /** The video's kHz labels: each number and the height of its line. */
  const exported = async () => {
    await page.evaluate(() => ((window as any).__canvasText as unknown[]).splice(0));
    const picture = new Picture(await exportMp4(page), 0.1);
    const drawn = await page.evaluate(() => (window as any).__canvasText as Drawn[]);
    const labels = new Map(
      drawn.filter((d) => d.where === "" && d.x < 20 && /^\d+$/.test(d.text)).map((d) => [Number(d.text), d.y]),
    );
    return { picture, labels };
  };
  /** The lightest row of the picture at `t` seconds, above the time labels. */
  const row = (p: Picture, t: number) => {
    const at = (y: number) => {
      let sum = 0;
      for (let x = Math.round((t / 4) * W) - 5; x < Math.round((t / 4) * W) + 5; x++)
        sum += p.px[(y * W + x) * 3] + p.px[(y * W + x) * 3 + 1] + p.px[(y * W + x) * 3 + 2];
      return sum;
    };
    return Array.from({ length: H - 30 }, (_, y) => y).reduce((best, y) => (at(y) > at(best) ? y : best), 0);
  };
  const raw = await exported();
  raw.picture.save("video-resampled");
  expect(Math.max(...raw.labels.keys())).toBeLessThanOrEqual(24);
  for (const [khz, t] of [[5, 2.5], [20, 1.5]]) {
    expect(Math.abs(row(raw.picture, t) - raw.labels.get(khz)!), `${khz} kHz`).toBeLessThan(10);
  }
  // The glow just above each tone, which PASS lowers by 40 dB. The tone's own
  // row has the label's line.
  const above = (t: number): Rect => {
    const x = Math.round((t / 4) * W);
    return { x: x - 20, y: row(raw.picture, t) - 8, w: 40, h: 5 };
  };
  const [low, high] = [above(2.5), above(1.5)];
  expect(raw.picture.lit(low)).toBeGreaterThan(150);
  expect(raw.picture.lit(high)).toBeGreaterThan(150);

  await setRows(page, { "PASS filter": "As heard" });
  const pass = await exported();
  pass.picture.save("video-resampled-pass");
  expect(pass.picture.lit(low)).toBe(0);
  expect(pass.picture.lit(high)).toBeGreaterThan(150);
  expect(errors).toEqual([]);
});

test("the waveform in a video is after XForm's stages", async ({ page }) => {
  test.setTimeout(300_000);
  // PASS takes out the 5 kHz of the even seconds.
  const tones = wav(4, RATE, (t) => 0.5 * Math.sin(2 * Math.PI * (Math.floor(t) % 2 ? 40_000 : 5_000) * t));
  const errors = await open(page, "tones.wav", tones);
  await toggleWave(page);
  await openMp4Options(page);
  const share = await page.evaluate(() => {
    const wave = document.querySelector(".wave-below-stage")!.getBoundingClientRect().height;
    const spec = document.querySelector(".main-view .chart-stage")!.getBoundingClientRect().height;
    return wave / (wave + spec);
  });
  const paneH = Math.round(H * share);
  const column = (t: number): Rect => ({
    x: Math.round((t / 4) * W) - 3,
    y: H - paneH + Math.round(paneH * 0.12),
    w: 8,
    h: Math.round(paneH * 0.6),
  });
  const raw = new Picture(await exportMp4(page), 0.1);
  expect(raw.lit(column(2.5))).toBeGreaterThan(0.7 * raw.lit(column(3.5)));
  await page
    .locator(".switch-btn", { has: page.locator(".switch-btn-name", { hasText: /^PASS$/ }) })
    .locator(".switch-btn-value")
    .click();
  await page.locator(".pass-list").getByRole("radio", { name: /^HFR band/ }).click();
  await page.keyboard.press("Escape");
  await xformSwitch(page).click();
  await setRows(page, { "Playback mode": "Off", Gain: "Off", Resampling: "Off" });
  const after = new Picture(await exportMp4(page), 0.1);
  after.save("video-wave-xform");
  expect(after.lit(column(2.5))).toBeLessThan(0.2 * after.lit(column(3.5)));
  expect(after.lit(column(3.5))).toBeGreaterThan(0.7 * raw.lit(column(3.5)));
  expect(errors).toEqual([]);
});

test("the pulse and power spectrum boxes show the sound at the frame's time", async ({ page }) => {
  test.setTimeout(300_000);
  const errors = await open(page, "bursts.wav", bursts(4));
  await toggleBoxes(page, "pulse", "spectrum");
  await openMp4Options(page);
  const [pulse, spectrum] = [await boxInVideo(page, "pulse"), await boxInVideo(page, "spectrum")];
  // The pointer and the main view's place do not matter to the video.
  await page.locator(".main-view .chart-stage > canvas").first().hover({ position: { x: 300, y: 300 } });
  const mp4 = await exportMp4(page);
  const at = (t: number) => new Picture(mp4, t);

  // After the bursts at 2.25 s (tone), 2.75 s (sweep) and 3.25 s (tone).
  const [low, high, low2] = [at(2.6), at(3.1), at(3.6)];
  low.save("video-pulse-tone");
  high.save("video-pulse-sweep");
  const same = low.diff(low2, under(pulse));
  const other = low.diff(high, under(pulse));
  expect(other).toBeGreaterThan(3);
  expect(same).toBeLessThan(other / 3);

  // The picture of 2.3 s stays until 2.4 s: 50 ms of sound with the burst.
  const [sLow, sHigh, sLow2, quiet] = [at(2.35), at(2.85), at(3.35), at(2.55)];
  sLow.save("video-spectrum-tone");
  // The shadow beside a box does not get darker from picture to picture.
  const beside: Rect = { x: spectrum.x - 9, y: spectrum.y + 20, w: 7, h: spectrum.h - 40 };
  expect(at(0.1).diff(at(3.9), beside)).toBeLessThan(10);
  // The line now, under the legend: at 30 kHz with the tone, at 40 kHz or
  // more with the sweep, and low without either. The axis is about 4 px a kHz.
  const chart: Rect = { ...spectrum, y: spectrum.y + 58, h: spectrum.h - 100 };
  const [low1, sweep, lowAgain, none] = [sLow, sHigh, sLow2, quiet].map((p) => p.peak(chart));
  expect(Math.abs(low1.x - lowAgain.x)).toBeLessThan(6);
  expect(sweep.x).toBeGreaterThan(low1.x + 30);
  expect(none.y).toBeGreaterThan(low1.y + 60);
  expect(errors).toEqual([]);
});

test("the formants box shows the vowel, then that there is no voice", async ({ page }) => {
  test.setTimeout(300_000);
  const errors = await open(page, "vowel.wav", vowel());
  await toggleBoxes(page, "formants");
  await openMp4Options(page);
  const r = under(await boxInVideo(page, "formants"));
  const mp4 = await exportMp4(page);
  const [a, b, none] = [new Picture(mp4, 0.9), new Picture(mp4, 1.3), new Picture(mp4, 2.6)];
  a.save("video-formants");
  none.save("video-formants-none");
  expect(a.diff(none, r)).toBeGreaterThan(2 * a.diff(b, r));
  expect(errors).toEqual([]);
});

test("the formants are in the video, as dots and as balls in 3D, and follow the main view's switch", async ({ page }) => {
  test.setTimeout(600_000);
  const errors = await open(page, "vowel.wav", vowel());
  await openMp4Options(page);
  const formants = tick(page, "Formants");
  await expect(formants).toHaveCount(0);
  const overlay = async (on: boolean) => {
    await page.locator(".overlays-btn").click();
    await page.getByRole("switch", { name: /^Pitch and formants/ }).setChecked(on);
    await page.keyboard.press("Escape");
  };
  await overlay(true);
  await expect(formants).toBeChecked();
  // The vowel is the first half of the picture, with formants up to 2600 Hz
  // of the 24 kHz.
  const low = Math.round(H * (1 - 3300 / 24_000));
  const voiced: Rect = { x: 60, y: low, w: 560, h: H - low - 30 };
  // Left of the playhead at 2.7 s.
  const noise: Rect = { ...voiced, x: 700, w: 400 };
  const pictures: Record<string, Picture> = {};
  for (const kind of ["flat", "3d"]) {
    if (kind === "3d") await tick(page, "3D").check();
    for (const on of [true, false]) {
      await formants.setChecked(on);
      const name = `video-formant-${kind}-${on ? "on" : "off"}`;
      pictures[name] = new Picture(await exportMp4(page), 2.7);
      pictures[name].save(name);
    }
  }
  const [on, off] = [pictures["video-formant-flat-on"], pictures["video-formant-flat-off"]];
  expect(on.changed(off, voiced)).toBeGreaterThan(500);
  expect(on.changed(off, noise)).toBe(0);
  const [on3d, off3d] = [pictures["video-formant-3d-on"], pictures["video-formant-3d-off"]];
  // The vowel's half of the front, and the other half.
  expect(on3d.changed(off3d, { x: 0, y: H / 2, w: 640, h: H / 2 })).toBeGreaterThan(500);
  expect(on3d.changed(off3d, { x: 660, y: H / 2, w: 400, h: H / 2 })).toBe(0);
  await overlay(false);
  await expect(formants).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("the call measurements are in the video, flat and in 3D, and follow the main view's switch", async ({ page }) => {
  test.setTimeout(600_000);
  const errors = await open(page, "bursts.wav", bursts(4));
  await openMp4Options(page);
  const calls = tick(page, "Call measurements");
  await expect(calls).toHaveCount(0);
  const overlay = async (on: boolean) => {
    await page.locator(".overlays-btn").click();
    await page.locator('.overlay-row[data-overlay="CallFigures"] [role="switch"]').first().setChecked(on);
    await page.keyboard.press("Escape");
  };
  await overlay(true);
  await expect(calls).toBeChecked();
  const marks = async (kind: string) => {
    const made: Picture[] = [];
    for (const on of [true, false]) {
      await calls.setChecked(on);
      made.push(new Picture(await exportMp4(page), 2.6));
      made[made.length - 1].save(`video-calls-${kind}-${on ? "on" : "off"}`);
    }
    return made[0].changed(made[1], { x: 0, y: 0, w: W, h: H });
  };
  expect(await marks("flat")).toBeGreaterThan(500);
  await tick(page, "3D").check();
  expect(await marks("3d")).toBeGreaterThan(300);
  await overlay(false);
  await expect(calls).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("the latent space box needs the model on the device, and is left out with a note without it", async ({ page }) => {
  test.setTimeout(400_000);
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const tones = twoTones();
  const classes = 6522;
  const worker = { analyse: false, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes, embedding: 1024 };
  await storeModels(page, worker, []);
  await load(page, "tones.wav", tones);
  await toggleBoxes(page, "map");
  await expect(page.getByRole("button", { name: "Download BirdNET (67 MB)" })).toBeVisible();
  await openMp4Options(page);
  // An export never starts the download.
  const elsewhere: string[] = [];
  page.on("request", (q) => {
    if (/^https?:/.test(q.url()) && new URL(q.url()).hostname !== "127.0.0.1") elsewhere.push(q.url());
  });
  const without = new Picture(await exportMp4(page), 3);
  expect(elsewhere).toEqual([]);
  await expect(page.locator(".export-panel")).toContainText(
    "The Latent space box is not in the video: BirdNET is not downloaded.",
  );

  const names = Array.from({ length: classes }, (_, i) => `Genus species${i}_Species ${i}`).join("\n");
  await storeModels(page, worker, [
    { name: "birdnet-v2.4-embeddings-fp32.onnx", bytes: 66_932_350 },
    { name: "birdnet-v2.4-labels.txt", bytes: 259_894, text: names },
  ]);
  await page.goto("/");
  await load(page, "tones.wav", tones);
  await openMp4Options(page);
  const r = await boxInVideo(page, "map");
  const mp4 = await exportMp4(page);
  await expect(page.locator(".export-panel")).not.toContainText("Latent space");
  const [first, still, second] = [3.2, 3.7, 7.7].map((t) => new Picture(mp4, t));
  first.save("video-map-0");
  second.save("video-map-1");
  expect(first.diff(without, r)).toBeGreaterThan(5);
  // The species and the marker, and the line of text under the map.
  const text: Rect = { x: r.x + 6, y: r.y + r.h - 26, w: r.w - 12, h: 20 };
  expect(first.lit(under(r), 60)).toBeGreaterThan(500);
  expect(first.lit(text, 120)).toBeGreaterThan(80);
  // The other species: the marker has moved and the text has its name.
  expect(first.diff(second, under(r))).toBeGreaterThan(4 * first.diff(still, under(r)));
  expect(first.diff(second, text)).toBeGreaterThan(4 * first.diff(still, text));
  expect(errors).toEqual([]);
});

test("the latent space box in a video uses stored readings, and keeps the ones it makes", async ({ page }) => {
  test.setTimeout(400_000);
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const worker = { analyse: true, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, passes: true };
  const names = Array.from({ length: 6522 }, (_, i) => `Genus species${i}_Species ${i}`).join("\n");
  const asked = await storeModels(page, worker, [
    { name: V3_FILE, bytes: V3_BYTES },
    { name: "birdnet-v2.4-embeddings-fp32.onnx", bytes: 66_932_350 },
    { name: "birdnet-v2.4-labels.txt", bytes: 259_894, text: names },
  ]);
  const live = () => asked.filter((a) => a === "live").length;
  await page.goto("/");
  await load(page, "tones.wav", twoTones());
  await toggleBoxes(page, "map");
  await openMp4Options(page);
  // No results: BirdNET V2.4 reads for the first video, not for the second.
  await exportMp4(page);
  const read = live();
  expect(read).toBeGreaterThan(5);
  await exportMp4(page);
  expect(live()).toBe(read);
  // With results of BirdNET+ V3.0 the box shows its map.
  await page.evaluate(() => (window as any).__oversample_classifier.run("birdnet-v3@1"));
  await expect.poll(async () => (await status(page)).run, { timeout: 60_000 }).toMatch(/^Done /);
  const r = await boxInVideo(page, "map");
  const mp4 = await exportMp4(page);
  expect(live()).toBe(read);
  const [first, second] = [3.2, 7.7].map((t) => new Picture(mp4, t));
  first.save("video-map-stored-0");
  second.save("video-map-stored-1");
  expect(first.lit(under(r), 60)).toBeGreaterThan(500);
  const text: Rect = { x: r.x + 6, y: r.y + r.h - 26, w: r.w - 12, h: 20 };
  expect(first.diff(second, text)).toBeGreaterThan(2);
  expect(errors).toEqual([]);
});

test("the line drawing box is in the video when BirdNET+ V3.0 is on the device", async ({ page }) => {
  test.setTimeout(400_000);
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const tones = twoTones();
  // The first tone sounds like insects, the second like people talking.
  const steps = { left: readingOf(0), right: readingOf(8), neither: readingOf(9) };
  const worker = { analyse: false, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, steps };
  await storeModels(page, worker, []);
  await load(page, "tones.wav", tones);
  await toggleBoxes(page, "drawing");
  await openMp4Options(page);
  const without = new Picture(await exportMp4(page), 2);
  await expect(page.locator(".export-panel")).toContainText(
    "The Line drawing box is not in the video: BirdNET+ V3.0 is not downloaded.",
  );

  await storeModels(page, worker, [{ name: V3_FILE, bytes: V3_BYTES }]);
  await page.goto("/");
  await load(page, "tones.wav", tones);
  await openMp4Options(page);
  const r = await boxInVideo(page, "drawing");
  // Without the parts that the box's Show menu has turned off.
  await page.locator(".line-parts-button").click();
  await page.locator(".line-parts-menu [data-part=particles] button").click();
  await page.keyboard.press("Escape");
  await page.evaluate(() => {
    const L = (window as any).oversampleLineDrawing, picture = L.picture;
    L.picture = (...a: unknown[]) => { (window as any).partsOff = a[4]; return picture(...a); };
  });
  const mp4 = await exportMp4(page);
  expect(await page.evaluate(() => (window as any).partsOff)).toBe("particles");
  await expect(page.locator(".export-panel")).not.toContainText("Line drawing");
  // Whole seconds: a ring is 1/3 s, so its start is at the same place in all three.
  const [first, still, second] = [2, 3, 6].map((t) => new Picture(mp4, t));
  first.save("video-drawing-0");
  second.save("video-drawing-1");
  expect(first.diff(without, r)).toBeGreaterThan(5);
  expect(first.lit(under(r), 60)).toBeGreaterThan(500);
  // The kind of sound changes the shape, its colour and the text.
  const text: Rect = { x: r.x + 6, y: r.y + r.h - 26, w: r.w - 12, h: 20 };
  expect(first.lit(text, 120)).toBeGreaterThan(80);
  expect(first.diff(second, under(r))).toBeGreaterThan(1.6 * first.diff(still, under(r)));
  expect(first.diff(second, text)).toBeGreaterThan(4 * first.diff(still, text));
  expect(errors).toEqual([]);
});

test("with HFR on a bat is in the video's line drawing, in real time and slowed", async ({ page }) => {
  test.setTimeout(600_000);
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  // The worker gets the calls at 5 to 3.4 kHz, and they sound like insects.
  const steps = { left: readingOf(0), right: readingOf(8), neither: readingOf(9) };
  const worker = { analyse: false, waitMs: 0, tones: [4200, 12_000], classes: V3_CLASSES, steps };
  const asked = await storeModels(page, worker, [{ name: V3_FILE, bytes: V3_BYTES }]);
  await page.goto("/");
  await load(page, "bat.wav", toneWav([LEFT], 0x4, 2));
  await toggleBoxes(page, "drawing");
  await page.locator(".hearing-bar .hfr-switch .switch-btn-top").click();
  await openMp4Options(page);
  const r = await boxInVideo(page, "drawing");
  await page.evaluate(() => {
    const L = (window as any).oversampleLineDrawing, { start, picture } = L;
    const kept = ((window as any).kept = { starts: [] as number[][], at: [] as number[] });
    L.start = (el: Element, ...a: number[]) => { if (!el.closest(".pip-box")) kept.starts.push(a.slice(4)); return start(el, ...a); };
    L.picture = (el: Element, t: number, ...a: unknown[]) => { kept.at.push(t); return picture(el, t, ...a); };
  });
  const kept = () => page.evaluate(() => { const k = (window as any).kept; return { axes: k.starts.splice(0), last: Math.max(...k.at.splice(0)) }; });
  const real = await exportMp4(page);
  const first = new Picture(real, 1);
  first.save("video-drawing-bat-real");
  expect(await kept()).toEqual({ axes: [[10, 1]], last: expect.closeTo(2, 0) });
  expect(asked).toContain(`steps-at-${BAT_RATE / 10}`);
  expect(first.lit(under(r), 60)).toBeGreaterThan(300);

  await page.locator(".hearing-bar button", { hasText: /^TE/ }).first().click();
  const slowed = await exportMp4(page);
  const second = new Picture(slowed, 10);
  second.save("video-drawing-bat-slowed");
  expect(await kept()).toEqual({ axes: [[1, 10]], last: expect.closeTo(20, 0) });
  expect(second.lit(under(r), 60)).toBeGreaterThan(300);
  await expect(page.locator(".export-panel")).not.toContainText("Line drawing");
  expect(errors).toEqual([]);
});

/** A picture of the Garden in a video: its moment, whether it has names, and its colours, small. */
type Garden = { s: number; names: boolean; px: number[] };

/** Keeps the pictures of the Garden in the next exports, for `gardens`. */
const keepGardens = (page: Page) =>
  page.evaluate(async () => {
    const w = window as any;
    const { Film } = await import(new URL("garden/film.js", document.baseURI).href);
    const picture = Film.prototype.picture;
    w.__gardens = [];
    Film.prototype.picture = function (s: number, scale: number, names: boolean) {
      const c = picture.call(this, s, scale, names);
      const small = new OffscreenCanvas(96, 60).getContext("2d")!;
      small.drawImage(c, 0, 0, 96, 60);
      w.__gardens.push({ s, names, px: [...small.getImageData(0, 0, 96, 60).data] });
      w.__film = this.g.stage.r.getContext();
      return c;
    };
  });
const gardens = (page: Page): Promise<Garden[]> => page.evaluate(() => (window as any).__gardens.splice(0));

/** Mean difference of two pictures, of 255. */
const apart = (a: Garden, b: Garden) => a.px.reduce((sum, v, i) => sum + Math.abs(v - b.px[i]), 0) / a.px.length;

/** A note every half second, of 0.4 s, with an overtone. */
const tune = (seconds: number) =>
  wav(seconds, 32_000, (t) => {
    const k = Math.floor(t * 2);
    const u = t * 2 - k;
    const hz = 400 * 2 ** (((k * 5) % 12) / 12);
    const loud = u < 0.8 ? 0.4 * Math.min(1, u * 40) * (1 - u) : 0;
    return noise() + loud * (Math.sin(2 * Math.PI * hz * t) + 0.4 * Math.sin(4 * Math.PI * hz * t));
  });

test("the line drawing box is in the video without BirdNET, with a note", async ({ page }) => {
  test.setTimeout(400_000);
  await stayLocal(page);
  // 2 s of a piano, then 2 s of speech.
  const errors = await open(page, "test.wav", fs.readFileSync("research/small-models/app/test.wav"));
  await openMp4Options(page);
  const without = new Picture(await exportMp4(page), 1.5);
  await toggleBoxes(page, "drawing");
  const r = await boxInVideo(page, "drawing");
  const mp4 = await exportMp4(page);
  await expect(page.locator(".export-panel")).toContainText(
    "The Line drawing box has fewer kinds of lines in the whole video: BirdNET+ V3.0 is not downloaded.",
  );
  const [piano, voice] = [1.5, 3.5].map((t) => new Picture(mp4, t));
  piano.save("video-drawing-alone-0");
  voice.save("video-drawing-alone-1");
  expect(piano.diff(without, r)).toBeGreaterThan(2);
  expect(piano.diff(voice, r)).toBeGreaterThan(2);
  expect(errors).toEqual([]);
});

test("the garden box is in the video, also without BirdNET, with the sound of each frame", async ({ page }) => {
  test.setTimeout(600_000);
  await stayLocal(page);
  // A piano for 1 s, then a voice for 1 s: the ends of a sound that has 2 s of each.
  const both = fs.readFileSync("research/small-models/app/test.wav");
  const rate = both.readUInt32LE(24);
  const sound = wav(2, rate, (_, i) => both.readInt16LE(44 + 2 * (i + (i < rate ? 1 : 2) * rate)) / 32767);
  const errors = await open(page, "test.wav", sound);
  await openMp4Options(page);
  const without = new Picture(await exportMp4(page), 0.7);
  await toggleBoxes(page, "garden");
  await expect(page.locator('.pip-box[data-pip="garden"] .pip-garden-host canvas')).toBeVisible({ timeout: 30_000 });
  const r = await boxInVideo(page, "garden");
  await keepGardens(page);
  const models: string[] = [];
  page.on("request", (q) => { if (/birdnet-v3.*onnx/i.test(q.url())) models.push(q.url()); });
  const mp4 = await exportMp4(page);
  // The model is not on the device, and an export downloads nothing.
  expect(models).toEqual([]);
  await expect(page.locator(".export-panel")).not.toContainText("Garden");
  const [piano, voice] = [0.7, 1.7].map((t) => new Picture(mp4, t));
  piano.save("video-garden-0");
  voice.save("video-garden-1");
  expect(piano.diff(without, r)).toBeGreaterThan(5);
  expect(piano.lit(under(r), 60)).toBeGreaterThan(500);
  expect(piano.diff(voice, under(r))).toBeGreaterThan(5);
  const named = await gardens(page);
  expect(named.length).toBeGreaterThan(50);
  expect(named.every((g) => g.names)).toBe(true);
  for (const [i, g] of named.entries()) expect(g.s).toBeCloseTo(i / 30, 3);

  // The garden on screen goes on, and the video's own is gone.
  await expect(page.locator(".pip-garden")).toHaveCount(1);
  expect(await page.evaluate(() => (window as any).__film.isContextLost())).toBe(true);
  expect(await page.evaluate(() => (window as any).__oversample_garden.g.stage.r.getContext().isContextLost())).toBe(false);

  // With "Labels" off the plants are the same, without the names.
  const box = page.locator('.pip-box[data-pip="garden"]');
  await box.getByRole("button", { name: "Fill the window" }).click();
  await box.getByRole("button", { name: "Show", exact: true }).click();
  await page.getByRole("menuitemcheckbox", { name: "Labels" }).click();
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await expect(box).not.toHaveClass(/large/);
  await exportMp4(page);
  const bare = await gardens(page);
  expect(bare.length).toBe(named.length);
  expect(bare.some((g) => g.names)).toBe(false);
  expect(apart(named[20], bare[20])).toBeGreaterThan(0.1);
  expect(apart(named[20], bare[20])).toBeLessThan(apart(named[20], named[50]) / 3);
  expect(errors).toEqual([]);
});

test("the garden in a video of a part has the picture of the same moment in another part", async ({ page }) => {
  test.setTimeout(600_000);
  await stayLocal(page);
  const sound = tune(40);
  const errors = await open(page, "tune.wav", sound);
  await annotate(page, 0.3, 0.4);
  const saved = (text?: string) =>
    page.evaluate(
      async ([name, text]) => {
        const root = await navigator.storage.getDirectory();
        const dir = await root.getDirectoryHandle("oversample-annotations", { create: true });
        for await (const file of (dir as any).values()) {
          const was = await (await file.getFile()).text();
          if (text) await dir.removeEntry(file.name);
          else return was as string;
        }
        if (!text) return "";
        const w = await (await dir.getFileHandle(name!, { create: true })).createWritable();
        await w.write(text);
        await w.close();
        return text;
      },
      [`tune.wav_${sound.length}.batm`, text],
    );
  await expect.poll(() => saved(), { timeout: 20_000 }).toContain("time_start");
  const made = await saved();
  // It stays when the page is loaded again.
  await toggleBoxes(page, "garden");

  /** The gardens of a video of `from` to `to` seconds. */
  const part = async (from: number, to: number) => {
    await saved(made.replace(/time_start: \S+/, `time_start: ${from}`).replace(/time_end: \S+/, `time_end: ${to}`));
    await page.reload();
    await load(page, "tune.wav", sound);
    await expect(page.locator('.pip-box[data-pip="garden"]')).toBeVisible();
    const showInfo = page.locator('button[title="Show info panel"]').first();
    if (await showInfo.count()) await showInfo.click();
    await page.locator(".sidebar-tab-dropdown").first().click();
    await page.locator(".sidebar-tab-option", { hasText: /^Annotations$/ }).first().click();
    await page.locator(".annotation-tree-item").first().click();
    await openMp4Options(page);
    await keepGardens(page);
    await exportMp4(page);
    return gardens(page);
  };
  const [first, second] = [await part(30, 30.6), await part(30.4, 30.8)];
  expect(first[0].s).toBeCloseTo(30, 3);
  expect(second[0].s).toBeCloseTo(30.4, 3);
  // Compared before the encoder. Both videos listen from 16 s on. With another start of the
  // listening there can be other names and places (research/salience/README.md, "After a jump"),
  // which this test does not cover.
  for (const g of second.slice(0, 5)) {
    const same = first.find((f) => Math.abs(f.s - g.s) < 1e-3)!;
    expect(apart(same, g), `at ${g.s} s`).toBeLessThan(0.01);
  }
  // A new note begins at 30.5 s.
  expect(apart(first[0], first[17])).toBeGreaterThan(1);
  expect(errors).toEqual([]);
});

test("cancelling an export with the garden frees its canvas", async ({ page }) => {
  test.setTimeout(300_000);
  await stayLocal(page);
  const errors = await open(page, "tune.wav", tune(20));
  await toggleBoxes(page, "garden");
  await openMp4Options(page);
  await keepGardens(page);
  await page.locator(".export-panel button", { hasText: /^Export .*\(\./ }).first().click();
  await expect.poll(() => page.evaluate(() => (window as any).__gardens.length), { timeout: 120_000 }).toBeGreaterThan(2);
  await page.locator(".export-panel button", { hasText: "Cancel" }).first().click();
  await expect.poll(() => page.evaluate(() => (window as any).__film.isContextLost()), { timeout: 30_000 }).toBe(true);
  await expect(page.locator(".pip-garden")).toHaveCount(1);
  expect(errors).toEqual([]);
});

test("Fast source layers are in the video", async ({ page }) => {
  test.setTimeout(300_000);
  const errors = await open(page, "tones.wav", twoTones());
  await openMp4Options(page);
  // Pixels in the colour of Lines half a second into the video: the spectrogram has no such blue.
  const cyan = async () => {
    const { px } = new Picture(await exportMp4(page), 0.5);
    let n = 0;
    for (let i = 0; i < px.length; i += 3) if (px[i + 2] > 170 && px[i + 1] > 150 && px[i] < 90) n++;
    return n;
  };
  const before = await cyan();
  await page.locator(".export-source-layers input").check();
  const after = await cyan();
  expect(after).toBeGreaterThan(before + 200);
  expect(errors).toEqual([]);
});

test("the Echo separation tick follows the main view until it is changed", async ({ page }) => {
  const errors = await open(page, "tones.wav", twoTones());
  await openMp4Options(page);
  const tick = page.locator(".export-source-layers input");
  const spec = page.locator(".view-radio-group button", { hasText: "Spec" });
  const layers = page.locator(".source-layers-switch [role=switch]");
  await expect(tick).not.toBeChecked();
  await spec.click();
  await layers.check();
  await expect(tick).toBeChecked();
  // The Wave view does not show the layers.
  await page.locator(".view-radio-group button", { hasText: "Wave" }).click();
  await expect(tick).not.toBeChecked();
  await spec.click();
  await expect(tick).toBeChecked();
  await tick.uncheck();
  await expect(tick).not.toBeChecked();
  // The user's own untick is for what was on the screen then.
  if (!(await layers.isVisible())) await spec.click();
  await layers.uncheck();
  await layers.check();
  await expect(tick).not.toBeChecked();
  await layers.uncheck();
  await tick.check();
  await expect(tick).toBeChecked();
  expect(errors).toEqual([]);
});

test("turning Source layers off during an export leaves them in the video", async ({ page }) => {
  test.setTimeout(300_000);
  const errors = await open(page, "tones.wav", twoTones());
  // Held back until the switch is off, so that the export still needs the network then.
  let go = () => {};
  const held = new Promise<void>((done) => (go = done));
  await page.route("**/source-layers-fast*.onnx", async (route) => {
    await held;
    await route.continue();
  });
  const spec = page.locator(".view-radio-group button", { hasText: "Spec" });
  const layers = page.locator(".source-layers-switch [role=switch]");
  await spec.click();
  await layers.check();
  await openMp4Options(page);
  await expect(page.locator(".export-source-layers input")).toBeChecked();
  const video = exportMp4(page);
  await page.waitForTimeout(500);
  if (!(await layers.isVisible())) await spec.click();
  await layers.uncheck();
  go();
  const { px } = new Picture(await video, 0.5);
  let cyan = 0;
  for (let i = 0; i < px.length; i += 3) if (px[i + 2] > 170 && px[i + 1] > 150 && px[i] < 90) cyan++;
  expect(cyan).toBeGreaterThan(200);
  expect(errors).toEqual([]);
});
