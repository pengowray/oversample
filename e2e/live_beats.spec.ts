import { test, expect } from "@playwright/test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { readingOf, storeModels, V3_BYTES, V3_CLASSES, V3_FILE } from "./fake_classifier";

/**
 * The Line drawing box gets the beats of what the microphone gives, soon after them
 * (src/beats.rs, `LiveBeats`). The microphone gives two drum hits a second, and the
 * stand-in for BirdNET+ V3.0 calls everything music.
 */
const RATE = 48_000, SECS = 60, EVERY = 0.5;

function drums(): Buffer {
  const n = RATE * SECS, out = Buffer.alloc(44 + 2 * n);
  out.write("RIFF", 0); out.writeUInt32LE(36 + 2 * n, 4); out.write("WAVEfmt ", 8);
  out.writeUInt32LE(16, 16); out.writeUInt16LE(1, 20); out.writeUInt16LE(1, 22);
  out.writeUInt32LE(RATE, 24); out.writeUInt32LE(2 * RATE, 28); out.writeUInt16LE(2, 32); out.writeUInt16LE(16, 34);
  out.write("data", 36); out.writeUInt32LE(2 * n, 40);
  for (let i = 0; i < n; i++) {
    const u = (i / RATE) % EVERY, hit = Math.exp(-18 * u) * (0.5 * Math.sin(2 * Math.PI * 70 * u) + 0.3 * Math.sin(i * i));
    out.writeInt16LE(Math.round(20_000 * hit), 44 + 2 * i);
  }
  return out;
}

const wavPath = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "live-beats-")), "drums.wav");
fs.writeFileSync(wavPath, drums());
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

type Sent = { live: number; beats: number[] };

test("the line drawing has the beats of live sound, less than a second after them", async ({ page }) => {
  test.setTimeout(120_000);
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const music = readingOf(1);
  const steps = { left: music, right: music, neither: music };
  const options = { analyse: false, waitMs: 0, tones: [3000, 5000], classes: V3_CLASSES, steps };
  await storeModels(page, options, [{ name: V3_FILE, bytes: V3_BYTES }]);
  await page.addInitScript(() => localStorage.setItem("oversample_pip_drawing", "true"));
  await page.goto("/");
  await page.waitForFunction(() => typeof (window as any).__oversample_test === "function");
  await page.evaluate(() => {
    const app = (window as any).oversampleLineDrawing, music = app.music;
    app.music = (el: Element, notes: unknown, beats: Float64Array | null) => {
      const live = (window as any).__oversample_test().liveTotalTime;
      (window as any).__sent = { live, beats: beats ? [...beats].filter((_, i) => i % 2 === 0) : [] };
      return music(el, notes, beats);
    };
  });
  await page.locator('button[title="Toggle live listening (L)"]').first().click();
  const sent = () => page.evaluate(() => (window as any).__sent as Sent | undefined);
  await expect.poll(async () => (await sent())?.beats.length ?? 0, { timeout: 60_000 }).toBeGreaterThan(8);
  // From one piece of 10 s to the next too.
  const from = (await sent())!.live;
  const late: number[] = [];
  await expect.poll(async () => {
    const { live, beats } = (await sent())!;
    late.push(live - beats.at(-1)!);
    return live;
  }, { timeout: 40_000, intervals: [250] }).toBeGreaterThan(from + 11);
  // A beat every half second, the time to hear it, and how late the test looks.
  late.sort((a, b) => a - b);
  expect(late[Math.floor(late.length / 2)], late.map((l) => l.toFixed(2)).join(" ")).toBeLessThan(1);
  const { beats } = (await sent())!;
  const gaps = beats.slice(1).map((b, i) => b - beats[i]);
  expect(gaps.filter((g) => Math.abs(g - EVERY) < 0.06).length, gaps.join(" ")).toBeGreaterThan(0.8 * gaps.length);
  expect(errors).toEqual([]);
});
