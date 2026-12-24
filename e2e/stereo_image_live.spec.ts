import { test, expect, type Page } from "@playwright/test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

/**
 * The Stereo image tab while listening. Chromium's fake mic plays a 2-channel
 * WAV with a tone in the left channel only, so the plot must fill the left-only
 * direction. The live file holds only the mono mix, so this checks that the
 * plot reads the mic's own L and R.
 */

/** 4 s at 48 kHz, 16-bit, 2 channels: a 3 kHz tone in L, silence in R. */
function leftOnlyWav(): Buffer {
  const sr = 48_000;
  const frames = sr * 4;
  const b = Buffer.alloc(44 + frames * 4);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + frames * 4, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(2, 22);
  b.writeUInt32LE(sr, 24);
  b.writeUInt32LE(sr * 4, 28);
  b.writeUInt16LE(4, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(frames * 4, 40);
  for (let i = 0; i < frames; i++) {
    b.writeInt16LE(Math.round(0.4 * 32767 * Math.sin((2 * Math.PI * 3000 * i) / sr)), 44 + i * 4);
  }
  return b;
}

// The launch arguments need the path before any test runs.
const wavPath = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "stereo-image-live-")), "left-only.wav");
fs.writeFileSync(wavPath, leftOnlyWav());
test.afterAll(() => fs.rmSync(path.dirname(wavPath), { recursive: true, force: true }));

test.use({
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${wavPath}`,
    ],
  },
});

/** The directions (of 45, 90 and 135 degrees) where the plot is filled. */
async function filledDirections(page: Page): Promise<number[]> {
  return page.evaluate(() => {
    const c = document.querySelector<HTMLCanvasElement>(".stereo-image-canvas");
    if (!c) return [];
    const dpr = window.devicePixelRatio;
    const cx = c.width / 2;
    const cy = c.height - 6 * dpr;
    const radius = Math.min(c.width / 2 - 16 * dpr, cy - 16 * dpr);
    return [45, 90, 135].filter((deg) => {
      const a = (deg * Math.PI) / 180;
      const x = Math.round(cx + 0.6 * radius * Math.cos(a));
      const y = Math.round(cy - 0.6 * radius * Math.sin(a));
      const d = c.getContext("2d")!.getImageData(x, y, 1, 1).data;
      return d[2] > 200 && d[3] > 200;
    });
  });
}

async function listenWithChannels(page: Page, channels: "mono" | "stereo") {
  await page.addInitScript((mode) => localStorage.setItem("oversample_mic_channel_mode", mode), channels);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('button[title="Toggle live listening (L)"]').first().click();
  await page.waitForFunction(
    () => {
      const s = (window as any).__oversample_test();
      return s.listening && s.liveActive && s.liveTotalTime > 0.05;
    },
    undefined,
    { timeout: 25_000 },
  );
  const showInfo = page.locator('button[title="Show info panel"]').first();
  if (await showInfo.count()) await showInfo.click();
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: /^Stereo image$/ }).click();
}

test("stereo image: listening in stereo plots the mic's left and right", async ({ page }) => {
  // Counts reads of the mic's analysers. The plot reads them 30 times a second; its
  // other source, the recording buffer, grows only every 85 ms.
  await page.addInitScript(() => {
    (window as any).__analyserReads = 0;
    const real = AnalyserNode.prototype.getFloatTimeDomainData;
    AnalyserNode.prototype.getFloatTimeDomainData = function (...args) {
      (window as any).__analyserReads += 1;
      return real.apply(this, args);
    };
  });
  await listenWithChannels(page, "stereo");
  await expect(page.locator(".part-name")).toHaveText("Microphone", { timeout: 15_000 });
  await expect(page.locator(".part-facts")).toContainText("Newest 50");
  await expect.poll(() => filledDirections(page), { timeout: 15_000 }).toEqual([135]);
  await expect(page.locator(".stereo-corr-value")).toHaveText("a channel is silent");
  const before = await page.evaluate(() => (window as any).__analyserReads as number);
  await page.waitForTimeout(1000);
  const after = await page.evaluate(() => (window as any).__analyserReads as number);
  // Two analysers, read up to 30 times each: more than the 24 reads a second
  // that one read per 85 ms block would give.
  expect(after - before).toBeGreaterThan(30);
});

test("stereo image: listening in mono says how to get a plot", async ({ page }) => {
  await listenWithChannels(page, "mono");
  await expect(page.locator(".right-sidebar .sidebar-panel-empty")).toHaveText(
    "Live input is mono. To plot it, set Channels to Stereo in Microphone options.",
    { timeout: 15_000 },
  );
  await expect(page.locator(".stereo-image-canvas")).toHaveCount(0);
});
