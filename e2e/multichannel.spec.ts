import { test, expect, type Page } from "@playwright/test";
import { execFileSync } from "child_process";
import fs from "fs";
import os from "os";
import path from "path";
import { openIn, snap } from "./streamed_util";

/**
 * The Ch menu for a file with more than 2 channels. Each channel of the test
 * files has its own tone, so the tones that are played, shown and exported
 * name the channels they came from. The LFE tone is the loudest in the file
 * and the centre the loudest in the stereo mix, which leaves the LFE out.
 */
const RATE = 48_000;
const NAMES = ["FL", "FR", "C", "LFE", "SL", "SR", "7", "8"];
const HZ = [3000, 5000, 7000, 9000, 11000, 13000, 15000, 17000];
const LEVEL = [0.3, 0.2, 0.4, 0.7, 0.25, 0.15, 0.1, 0.1];

/** A 16-bit WAVE_FORMAT_EXTENSIBLE file. `mask` 0 is a file without a layout. */
function wav(channels: number, secs: number, mask: number): Buffer {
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
  for (let i = 0; i < frames; i++)
    for (let c = 0; c < channels; c++)
      b.writeInt16LE(
        Math.round(LEVEL[c] * Math.sin((2 * Math.PI * HZ[c] * i) / RATE) * 32767),
        68 + (i * channels + c) * 2,
      );
  return b;
}

let dir: string;
const at = (name: string) => path.join(dir, name);

test.beforeAll(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-channels-"));
  fs.writeFileSync(at("six.wav"), wav(6, 8, 0x3f));
  fs.writeFileSync(at("eight.wav"), wav(8, 8, 0));
  fs.writeFileSync(at("two.wav"), wav(2, 8, 0x3));
  fs.writeFileSync(at("long.wav"), wav(6, 70, 0x3f));
  execFileSync("ffmpeg", ["-y", "-loglevel", "error", "-i", at("long.wav"), at("long.flac")]);
});
test.afterAll(() => fs.rmSync(dir, { recursive: true, force: true }));

type Played = { __played: number[][] | null };

/** Keeps the tones of the last buffer sent to each speaker. */
function installTap(hz: number[]) {
  const tones = (d: Float32Array, rate: number) => {
    // Away from the ends of the buffer, where playback fades in and out.
    const n = Math.min(4800, d.length);
    const from = (d.length - n) >> 1;
    return hz.map((f) => {
      let re = 0;
      let im = 0;
      for (let i = 0; i < n; i++) {
        const a = (2 * Math.PI * f * i) / rate;
        re += d[from + i] * Math.cos(a);
        im += d[from + i] * Math.sin(a);
      }
      return (2 * Math.hypot(re, im)) / n;
    });
  };
  const w = window as unknown as Played;
  w.__played = null;
  const start = AudioBufferSourceNode.prototype.start;
  AudioBufferSourceNode.prototype.start = function (...args: Parameters<typeof start>) {
    const b = this.buffer;
    if (b && b.length >= 4800) {
      const right = b.numberOfChannels > 1 ? 1 : 0;
      w.__played = [0, right].map((c) => tones(b.getChannelData(c), b.sampleRate));
    }
    return start.apply(this, args);
  };
}

/** The channels heard on the left and right, such as "FL C SL / FR C SR". */
async function played(page: Page): Promise<string> {
  const sides = await page.evaluate(() => (window as unknown as Played).__played);
  if (!sides) return "nothing";
  return sides
    .map((levels) => {
      const max = Math.max(...levels);
      if (max < 1e-3) return "silence";
      return levels.flatMap((v, i) => (v > max * 0.1 ? [NAMES[i]] : [])).join(" ");
    })
    .join(" / ");
}

const expectPlayed = (page: Page, what: string) =>
  expect.poll(() => played(page), { timeout: 20_000 }).toBe(what);

const nameOfHz = (f: number | null) => {
  if (f === null) return "not ready";
  return NAMES[HZ.findIndex((h) => Math.abs(h - f) < 250)] ?? `${Math.round(f)} Hz`;
};

/** The loudest channel of the spectrogram at 2 s, and of the whole-file
 * overview. */
async function shown(page: Page): Promise<string> {
  const { hz, height } = await page.evaluate(() => {
    const w = window as unknown as {
      __oversample_tile_peak_hz: (t: number) => number | null;
      __oversample_overview_image: () => { width: number; height: number; pixels: Uint8Array } | null;
    };
    const image = w.__oversample_overview_image();
    let height: number | null = null;
    if (image) {
      const rows = Array.from({ length: image.height }, (_, y) => {
        let sum = 0;
        for (let x = 0; x < image.width; x++) sum += image.pixels[(y * image.width + x) * 4];
        return sum;
      });
      height = 1 - rows.indexOf(Math.max(...rows)) / (image.height - 1);
    }
    return { hz: w.__oversample_tile_peak_hz(2), height };
  });
  return `${nameOfHz(hz)} / ${nameOfHz(height === null ? null : (height * RATE) / 2)}`;
}

const expectShown = (page: Page, channel: string) =>
  expect.poll(() => shown(page), { timeout: 30_000 }).toBe(`${channel} / ${channel}`);

const button = (page: Page) => page.locator('button.layer-btn[title^="Channel"]');
const menu = (page: Page) => page.locator(".channel-menu");
const value = (page: Page) => button(page).locator(".layer-btn-value");

async function choose(page: Page, name: string) {
  await button(page).click();
  await menu(page).getByRole("option", { name, exact: true }).click();
  await expect(menu(page)).toBeHidden();
  await expect(button(page)).toHaveAttribute("title", `Channels: ${name}`);
}

async function open(page: Page, file: string, threshold: number | null = null) {
  await page.addInitScript(installTap, HZ);
  await page.goto("/");
  await openIn(page, at(file), threshold);
  await page.locator('button[title^="1:1"]').first().click();
}

/** Each option of a 5.1 file: its name, the button's text, what is played
 * left and right, and the loudest channel shown. */
const CHOICES = [
  ["Front left and right", "L, R", "FL / FR", "FL"],
  ["L: Centre, R: LFE (bass)", "C, LFE", "C / LFE", "LFE"],
  ["Surround left and right", "SL, SR", "SL / SR", "SL"],
  ["Mono mix", "Mono", "FL FR C LFE SL SR / FL FR C LFE SL SR", "LFE"],
  ["Surround right", "SR", "SR / SR", "SR"],
  ["Stereo mix", "St mix", "FL C SL / FR C SR", "C"],
];

for (const [what, file, threshold] of [
  ["a WAV held in memory", "six.wav", null],
  ["a streamed WAV", "long.wav", 1_000_000],
  ["a streamed FLAC", "long.flac", 1_000_000],
] as const) {
  test(`${what}: the sound, the spectrogram and the overview follow the choice`, async ({ page }) => {
    test.setTimeout(180_000);
    await open(page, file, threshold);
    await expect(value(page)).toHaveText("St mix");
    await expectShown(page, "C");
    for (const [name, short, sound, loudest] of CHOICES) {
      await choose(page, name);
      await expect(value(page)).toHaveText(short);
      await expectShown(page, loudest);
      await page.keyboard.press("Space");
      await expectPlayed(page, sound);
      await page.keyboard.press("Space");
      await expect.poll(async () => (await snap(page)).isPlaying).toBe(false);
    }
  });
}

test("a choice made while playing is heard, and playback goes on", async ({ page }) => {
  await open(page, "long.flac", 1_000_000);
  await page.keyboard.press("Space");
  await expectPlayed(page, "FL C SL / FR C SR");
  for (const [name, , sound, loudestShown] of CHOICES.slice(0, 5)) {
    await choose(page, name);
    await expectPlayed(page, sound);
    expect((await snap(page)).isPlaying).toBe(true);
    // Every tile in view is of the channels chosen last.
    await expect
      .poll(
        async () => {
          const { scrollOffset, visibleTime } = await snap(page);
          const loudest = await page.evaluate(
            ([from, length]) =>
              [0.05, 0.25, 0.45, 0.65, 0.85].map((part) =>
                (
                  window as unknown as { __oversample_tile_peak_hz: (t: number) => number | null }
                ).__oversample_tile_peak_hz(from + part * length),
              ),
            [scrollOffset, visibleTime],
          );
          return [...new Set(loudest.map(nameOfHz))].join(" ");
        },
        { timeout: 20_000 },
      )
      .toBe(loudestShown);
  }
});

type Column = [number, number] | null;

test("a streamed file: the Wave view and the overview wave show the chosen channels", async ({ page }) => {
  await open(page, "long.flac", 1_000_000);
  await page.getByRole("button", { name: "Wave", exact: true }).first().click();
  /** The highest value drawn in the Wave view and in the overview. */
  const peaks = () =>
    page.evaluate(() => {
      const w = window as unknown as {
        __oversample_test: () => {
          waveView: { bands: Column[][] } | null;
          overviewWave: { columns: Column[] } | null;
        };
      };
      const s = w.__oversample_test();
      const top = (c: Column[] = []) => Math.max(0, ...c.map((v) => (v ? v[1] : 0))).toFixed(1);
      return `${top(s.waveView?.bands[0])} / ${top(s.overviewWave?.columns)}`;
    });
  for (const [name, peak] of [
    ["LFE (bass)", "0.7"],
    ["Front right", "0.2"],
    ["Centre", "0.4"],
  ]) {
    await choose(page, name);
    await expect.poll(peaks, { timeout: 20_000 }).toBe(`${peak} / ${peak}`);
  }
});

test("a file in memory: the Wave view shows the chosen channels", async ({ page }) => {
  await open(page, "six.wav");
  await page.getByRole("button", { name: "Wave", exact: true }).first().click();
  /** The level of the wave drawn. Full scale covers 90% of the view's height. */
  const level = () =>
    page.evaluate(() => {
      // The container also has the canvases of the axes, which are smaller.
      const all = [...document.querySelectorAll<HTMLCanvasElement>(".waveform-container canvas")];
      const c = all.sort((a, b) => b.width * b.height - a.width * a.height)[0];
      const { data } = c.getContext("2d")!.getImageData(c.width >> 2, 0, 1, c.height);
      let drawn = 0;
      for (let y = 0; y < c.height; y++) if (data[y * 4 + 2] > 120) drawn++;
      return drawn / c.height / 0.9;
    });
  for (const [name, expected] of [
    ["LFE (bass)", 0.7],
    ["Front right", 0.2],
    ["Centre", 0.4],
  ] as const) {
    await choose(page, name);
    await expect.poll(async () => Math.abs((await level()) - expected)).toBeLessThan(0.05);
  }
});

test("the Stereo image tab plots the chosen channels", async ({ page }) => {
  await open(page, "six.wav");
  await page.locator('button[title="Show info panel"]').first().click();
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: /^Stereo image$/ }).click();
  const panel = page.locator(".right-sidebar");
  await expect(page.locator(".stereo-image-canvas")).toBeVisible();
  const channels = panel.locator(".part-channels-name");
  await expect(channels).toHaveText("Stereo mix");
  await choose(page, "L: Centre, R: LFE (bass)");
  await expect(channels).toHaveText("L: Centre, R: LFE (bass)");
  // A mono choice has no left and right: the tab uses the stereo mix, and its
  // own channel menu can choose another pair.
  await choose(page, "Centre");
  await expect(channels).toHaveText("Stereo mix");
  await panel.locator(".part-channels").click();
  await page.locator(".part-channel-menu [role=option]", { hasText: "Surround left and right" }).click();
  await expect(channels).toHaveText("Surround left and right");
  await expect(page.locator(".stereo-image-canvas")).toBeVisible();
});

test("the menu of a 5.1 file", async ({ page }) => {
  await open(page, "six.wav");
  await button(page).click();
  await expect(menu(page).locator(".layer-panel-title")).toHaveText(["Stereo", "Mono"]);
  await expect(menu(page).getByRole("option")).toHaveText([
    "Stereo mix",
    "Front left and right",
    "L: Centre, R: LFE (bass)",
    "Surround left and right",
    "Mono mix",
    "Front left",
    "Front right",
    "Centre",
    "LFE (bass)",
    "Surround left",
    "Surround right",
  ]);
  await expect(menu(page).locator('[aria-selected="true"]')).toHaveText(["Stereo mix"]);
  await page.keyboard.press("Escape");
  await expect(menu(page)).toBeHidden();
});

test("a file with 8 channels and no layout has numbers and opens with channels 1 and 2", async ({ page }) => {
  await open(page, "eight.wav");
  await expect(value(page)).toHaveText("1, 2");
  await page.keyboard.press("Space");
  await expectPlayed(page, "FL / FR");
  await expectShown(page, "FL");
  await button(page).click();
  await expect(menu(page).getByRole("option")).toHaveText([
    "Stereo mix",
    "Channels 1 and 2",
    "Channels 3 and 4",
    "Channels 5 and 6",
    "Channels 7 and 8",
    "Mono mix",
    ...Array.from({ length: 8 }, (_, i) => `Channel ${i + 1}`),
  ]);
  await page.keyboard.press("Escape");
  // Odd channels left, even channels right.
  await choose(page, "Stereo mix");
  await expect.poll(async () => (await snap(page)).isPlaying).toBe(true);
  await expectPlayed(page, "FL C SL 7 / FR LFE SR 8");
});

test("a channel that a stereo file does not have plays as stereo there", async ({ page }) => {
  await open(page, "six.wav");
  await choose(page, "Surround right");
  await openIn(page, at("two.wav"), null);
  await expect(value(page)).toHaveText("Stereo");
  await page.keyboard.press("Space");
  await expectPlayed(page, "FL / FR");
  await expectShown(page, "FL");
  await button(page).click();
  await expect(menu(page)).toBeHidden();
  await expect(page.locator(".layer-panel .layer-panel-opt")).toHaveText([
    "Stereo",
    "Mono (L+R)",
    "Left",
    "Right",
    "Diff (L-R)",
  ]);
  await page.keyboard.press("Escape");
  await page.locator(".file-item", { hasText: "six" }).first().click();
  await expect(button(page)).toHaveAttribute("title", "Channels: Surround right");
  await expectShown(page, "SR");
});

test("a WAV export has the chosen channels and names them", async ({ page }) => {
  await open(page, "six.wav");
  const showInfo = page.locator('button[title="Show info panel"]').first();
  if (await showInfo.count()) await showInfo.click();
  await page.locator(".sidebar-tab-dropdown").first().click();
  await page.locator(".sidebar-tab-option", { hasText: /^Export$/ }).first().click();
  for (const [name, file, channels, sound] of [
    ["Stereo mix", "six_export_stereo-mix.wav", 2, "FL C SL / FR C SR"],
    ["L: Centre, R: LFE (bass)", "six_export_ch3-4.wav", 2, "C / LFE"],
    ["Centre", "six_export_ch3.wav", 1, "C"],
  ] as const) {
    await choose(page, name);
    await expect(page.locator(".export-file-name").first()).toHaveText(file);
    const started = page.waitForEvent("download", { timeout: 60_000 });
    await page.locator(".export-panel button", { hasText: /^Export .*\(\./ }).first().click();
    const buf = fs.readFileSync(await (await started).path());
    expect(buf.readUInt16LE(buf.indexOf("fmt ") + 10)).toBe(channels);
    const start = buf.indexOf("data") + 8;
    const heard = Array.from({ length: channels }, (_, c) => {
      const levels = HZ.map((hz) => {
        let re = 0;
        let im = 0;
        for (let i = 0; i < 4800; i++) {
          const v = buf.readInt16LE(start + ((RATE + i) * channels + c) * 2) / 32768;
          re += v * Math.cos((2 * Math.PI * hz * i) / RATE);
          im += v * Math.sin((2 * Math.PI * hz * i) / RATE);
        }
        return Math.hypot(re, im);
      });
      const max = Math.max(...levels);
      return NAMES.filter((_, i) => levels[i] > max * 0.1).join(" ");
    });
    expect(heard.join(" / ")).toBe(sound);
  }
});

test("an MP4 export has the chosen channels and names them", async ({ page }) => {
  test.setTimeout(120_000);
  await open(page, "six.wav");
  await page.locator('button[title="Show info panel"]').first().click();
  await page.locator(".sidebar-tab-dropdown").first().click();
  await page.locator(".sidebar-tab-option", { hasText: /^Export$/ }).first().click();
  await page.locator(".export-radio", { hasText: "MP4" }).locator("input").check();
  for (const [name, file, channels, sound] of [
    ["Surround left and right", "six_ch5-6.mp4", 2, "SL / SR"],
    ["Centre", "six_ch3.mp4", 1, "C"],
  ] as const) {
    await choose(page, name);
    await expect(page.locator(".export-file-name").first()).toHaveText(file);
    const started = page.waitForEvent("download", { timeout: 60_000 });
    await page.locator(".export-panel button", { hasText: /^Export .*\(\./ }).first().click();
    const saved = at(file);
    await (await started).saveAs(saved);
    // One second of the sound from 1 s, as 32-bit float samples.
    const args = ["-loglevel", "error", "-ss", "1", "-t", "1", "-i", saved, "-vn", "-ar", String(RATE)];
    const raw = execFileSync("ffmpeg", [...args, "-f", "f32le", "-"], { maxBuffer: 1 << 24 });
    const frames = raw.length / 4 / channels;
    expect(frames).toBe(RATE);
    const heard = Array.from({ length: channels }, (_, c) => {
      const levels = HZ.map((hz) => {
        let re = 0;
        let im = 0;
        for (let i = 0; i < 4800; i++) {
          const v = raw.readFloatLE((i * channels + c) * 4);
          re += v * Math.cos((2 * Math.PI * hz * i) / RATE);
          im += v * Math.sin((2 * Math.PI * hz * i) / RATE);
        }
        return Math.hypot(re, im);
      });
      const max = Math.max(...levels);
      return NAMES.filter((_, i) => levels[i] > max * 0.1).join(" ");
    });
    expect(heard.join(" / ")).toBe(sound);
  }
});

/** The browser decodes AAC with more than 2 channels. Its order is the order
 * Web Audio defines, whatever order the file has. */
test("an AAC 5.1 file has its channels by name", async ({ page }) => {
  // AAC leaves out most of a high LFE tone, so only the other five are checked.
  execFileSync("ffmpeg", ["-y", "-loglevel", "error", "-i", at("six.wav"), "-c:a", "aac", "-b:a", "512k", at("six.m4a")]);
  await open(page, "six.m4a");
  await expect(value(page)).toHaveText("St mix");
  for (const [name, sound] of [
    ["Front left and right", "FL / FR"],
    ["Centre", "C / C"],
    ["Surround left and right", "SL / SR"],
  ]) {
    await choose(page, name);
    await page.keyboard.press("Space");
    await expectPlayed(page, sound);
    await page.keyboard.press("Space");
    await expect.poll(async () => (await snap(page)).isPlaying).toBe(false);
  }
});

test("on a phone every option is on the screen and can be pressed", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 });
  await page.goto("/");
  await expect(page.locator(".app.mobile")).toBeVisible({ timeout: 30_000 });
  await openIn(page, at("eight.wav"), null);
  const sidebar = page.locator("button.toolbar-sidebar-tab-left");
  if (await page.locator(".sidebar:not(.collapsed)").count()) await sidebar.click();
  await button(page).click();
  const options = menu(page).getByRole("option");
  await expect(options).toHaveCount(14);
  for (const i of [0, 13]) {
    await options.nth(i).scrollIntoViewIfNeeded();
    const box = (await options.nth(i).boundingBox())!;
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(375);
    expect(box.y).toBeGreaterThanOrEqual(0);
    expect(box.y + box.height).toBeLessThanOrEqual(812);
  }
  await options.nth(13).click();
  await expect(value(page)).toHaveText("8");
});
