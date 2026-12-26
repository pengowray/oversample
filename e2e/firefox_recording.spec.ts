import { test, expect, firefox, type BrowserContext, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { deleteMicFile, downloads, KEPT, LONG_FROM, NEVER_LONG, parseWav, PERIOD, PIECE, floats, runsOfSound, soundInApp, starts, stops, storedFiles } from "./counting_mic";

/**
 * Recordings in the browser's storage, in the Firefox that is installed on this
 * computer (Playwright's own Firefox is not needed). Skipped where there is none.
 *
 * Firefox can't play a file as its mic, so the page makes the sound of the mic: every
 * frame says its own place (counting_mic.ts).
 */

const FIREFOX = "/usr/bin/firefox";
test.skip(!fs.existsSync(FIREFOX), "Firefox is not installed");
test.describe.configure({ timeout: 120_000 });
test.afterAll(deleteMicFile);

let profile: string;
let context: BrowserContext;
let baseURL: string | undefined;

async function opensFirefox(): Promise<BrowserContext> {
  const context = await firefox.launchPersistentContext(profile, {
    channel: "moz-firefox",
    executablePath: FIREFOX,
    headless: true,
    baseURL,
    acceptDownloads: true,
    firefoxUserPrefs: { "media.autoplay.default": 0, "media.autoplay.blocking_policy": 0 },
  });
  await context.addInitScript((period) => {
    navigator.mediaDevices.getUserMedia = async () => {
      const mic = new AudioContext();
      const frames = period * 200;
      const buffer = mic.createBuffer(1, frames, mic.sampleRate);
      const sound = buffer.getChannelData(0);
      for (let i = 0; i < frames; i++)
        sound[i] = (i % 2 ? -Math.floor(i / period) - 1 : (i % period) + 1) / 32768;
      const source = new AudioBufferSourceNode(mic, { buffer });
      const out = new MediaStreamAudioDestinationNode(mic, { channelCount: 1 });
      source.connect(out);
      source.start();
      (window as any).__mic = [mic, source];
      return out.stream;
    };
  }, PERIOD);
  return context;
}

test.beforeEach(async ({}, testInfo) => {
  baseURL = testInfo.project.use.baseURL;
  profile = fs.mkdtempSync(path.join(os.tmpdir(), "firefox-recording-"));
  context = await opensFirefox();
});
test.afterEach(async () => {
  await context.close();
  fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5 });
});

async function opens(longFrom: number): Promise<Page> {
  const page = await context.newPage();
  await page.goto("/");
  await page.waitForFunction(() => "__oversample_set_long_recording" in window);
  await page.evaluate(
    ([from, piece, kept]) => (window as any).__oversample_set_long_recording(from, piece, kept),
    [longFrom, PIECE, KEPT],
  );
  return page;
}

const unsaved = (page: Page) => page.locator(".file-item .file-unsaved-asterisk");

function expectOneRun(samples: ArrayLike<number>, atLeastSecs: number, rate = 44_100) {
  const runs = runsOfSound(samples);
  expect(runs.length, JSON.stringify(runs)).toBe(1);
  expect(runs[0].frames).toBeGreaterThan(atLeastSecs * rate);
}

/** Waits until more than 3 s of the recording are stored: a piece is a third of a second.
 * On a busy computer the sound comes later than the start. */
const isStored = (page: Page) =>
  expect.poll(async () => (await storedFiles(page)).length, { timeout: 40_000 }).toBeGreaterThan(10);

for (const [what, longFrom] of [
  ["long", LONG_FROM],
  ["short", NEVER_LONG],
] as const) {
  test(`Firefox: a ${what} recording is whole, and comes back when its tab was closed`, async () => {
    let page = await opens(longFrom);
    await starts(page);
    await isStored(page);
    await stops(page);
    const before = await soundInApp(page);
    expectOneRun(before, 3);
    await page.waitForTimeout(1_000);
    await page.close();

    page = await opens(longFrom);
    await expect(page.locator(".status-toast")).toContainText("Recovered 1 unsaved recording. Download it to keep it.");
    await expect(unsaved(page)).toHaveCount(1);
    await page.waitForFunction(async () => (await (window as any).__oversample_read_samples(0, 1000))?.length === 1000);
    expect(await soundInApp(page)).toEqual(before);
    const wav = parseWav(await downloads(page, ".unsaved-banner"));
    expectOneRun(floats(wav.data), 3);
    await expect(unsaved(page)).toHaveCount(0);
  });

  test(`Firefox: a ${what} recording comes back when Firefox was killed`, async () => {
    let page = await opens(longFrom);
    await starts(page);
    await isStored(page);
    const closed = context.waitForEvent("close");
    execFileSync("pkill", ["-KILL", "-f", "--", profile]);
    await closed;
    context = await opensFirefox();
    page = await opens(longFrom);
    await expect(page.locator(".status-toast")).toContainText("Its last seconds may be missing. Download it to keep it.");
    await page.waitForFunction(async () => (await (window as any).__oversample_read_samples(0, 1000))?.length === 1000);
    expectOneRun(await soundInApp(page), 3);
  });
}
