import { test, expect, type Page } from "@playwright/test";
import path from "path";

/**
 * Undo after closing a file with the × in its file list row
 * (src/close_undo.rs). The toast at the top of the main area says which file
 * closed and has an Undo button.
 *
 * The fake microphone (a chirp made in global-setup) is for the unsaved
 * recording test; the other tests load WAV files and do not use it.
 */
const fakeAudio = path.resolve(process.cwd(), "e2e", "fixtures", "fake-audio.wav");

test.use({
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${fakeAudio}`,
    ],
  },
});

type Region = { timeStart: number; timeEnd: number; freqLow: number | null; freqHigh: number | null };
type Snap = {
  zoom: number;
  scrollOffset: number;
  sampleRate: number;
  duration: number;
  regions: Region[];
  selection: Region | null;
  minFreq: number | null;
  maxFreq: number | null;
  listening: boolean;
  recording: boolean;
  liveActive: boolean;
  liveTotalTime: number;
  isPlaying: boolean;
  noiseReduceOn: boolean;
  heldClosedFile: string | null;
};

function snap(page: Page): Promise<Snap> {
  return page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());
}

/** Mono 16-bit WAV of a quiet tone. */
function wav(rate: number, seconds: number, hz: number): Buffer {
  const n = Math.round(rate * seconds);
  const data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) {
    data.writeInt16LE(Math.round(Math.sin((2 * Math.PI * hz * i) / rate) * 0.25 * 32767), i * 2);
  }
  const h = Buffer.alloc(44);
  h.write("RIFF", 0);
  h.writeUInt32LE(36 + data.length, 4);
  h.write("WAVE", 8);
  h.write("fmt ", 12);
  h.writeUInt32LE(16, 16);
  h.writeUInt16LE(1, 20);
  h.writeUInt16LE(1, 22);
  h.writeUInt32LE(rate, 24);
  h.writeUInt32LE(rate * 2, 28);
  h.writeUInt16LE(2, 32);
  h.writeUInt16LE(16, 34);
  h.write("data", 36);
  h.writeUInt32LE(data.length, 40);
  return Buffer.concat([h, data]);
}

const FILES = [
  { name: "kestrel.wav", buffer: wav(48_000, 1.0, 4000) },
  { name: "moth.wav", buffer: wav(96_000, 1.5, 20_000) },
  { name: "owl.wav", buffer: wav(44_100, 2.0, 1000) },
];

const rows = (page: Page) => page.locator(".file-item");
const names = (page: Page) => page.locator(".file-item .file-item-name").allTextContents();
const row = (page: Page, name: string) => rows(page).filter({ hasText: name });
const toast = (page: Page) => page.locator(".action-toast");
const undo = (page: Page) => page.locator(".action-toast .action-toast-btn");

async function start(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(
    () => typeof (window as { __oversample_test?: unknown }).__oversample_test === "function",
    undefined,
    { timeout: 15_000 },
  );
  const tab = page.locator("button.toolbar-sidebar-tab-left");
  if (!(await tab.evaluate((e) => e.classList.contains("active")))) await tab.click();
  await expect(page.locator(".sidebar:not(.right-sidebar)")).not.toHaveClass(/collapsed/);
}

/** Opens `files` one at a time, so the list order is the order given, and
 * waits until all have loaded (a file still loading has no Undo). */
async function openFiles(page: Page, files: typeof FILES) {
  const input = page.locator('input[type="file"]').first();
  for (const [i, f] of files.entries()) {
    await input.setInputFiles([{ ...f, mimeType: "audio/wav" }]);
    await expect(rows(page)).toHaveCount(i + 1, { timeout: 30_000 });
  }
  await expect(page.locator(".file-item-loading")).toHaveCount(0, { timeout: 30_000 });
}

/** Drags a selection over fractions of the visible spectrogram. */
async function select(page: Page, t0: number, t1: number, y0: number, y1: number) {
  const canvas = page.locator(".main-view .chart-stage > canvas");
  const box = (await canvas.boundingBox())!;
  const s = await snap(page);
  const visible = (box.width / s.zoom) * (512 / s.sampleRate);
  const shown = Math.min(visible, s.duration - s.scrollOffset);
  const x = (f: number) => box.x + (box.width * f * shown) / visible;
  await page.mouse.move(x(t0), box.y + box.height * y0);
  await page.mouse.down();
  await page.mouse.move(x(t1), box.y + box.height * y1, { steps: 5 });
  await page.mouse.up();
}

/** Draws a region annotation and waits for it. */
async function annotate(page: Page, t0: number, t1: number, y0: number, y1: number) {
  const n = (await snap(page)).regions.length;
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  await select(page, t0, t1, y0, y1);
  await page.locator(".canvas-overflow-btn").click();
  await page.locator(".canvas-overflow-menu button", { hasText: "Annotate" }).click();
  await expect.poll(async () => (await snap(page)).regions.length).toBe(n + 1);
}

/** One wheel step over the middle of the spectrogram: plain scrolls in time,
 * ctrl zooms in time, shift zooms in frequency. */
async function wheel(page: Page, deltaY: number, mods: { ctrl?: boolean; shift?: boolean } = {}) {
  await page.evaluate(
    ([deltaY, ctrl, shift]) => {
      const c = document.querySelector(".main-view .chart-stage > canvas") as HTMLElement;
      const r = c.getBoundingClientRect();
      c.dispatchEvent(
        new WheelEvent("wheel", {
          deltaY: deltaY as number,
          ctrlKey: ctrl as boolean,
          shiftKey: shift as boolean,
          clientX: r.left + r.width / 2,
          clientY: r.top + r.height / 2,
          bubbles: true,
          cancelable: true,
        }),
      );
    },
    [deltaY, !!mods.ctrl, !!mods.shift],
  );
}

async function startListening(page: Page) {
  await page.locator('button[title="Toggle live listening (L)"]').first().click();
  await page.waitForFunction(
    () => {
      const s = (window as unknown as { __oversample_test: () => { liveActive: boolean; liveTotalTime: number } }).__oversample_test();
      return s.liveActive && s.liveTotalTime > 0.05;
    },
    undefined,
    { timeout: 25_000 },
  );
}

const unsavedRows = (page: Page) => rows(page).filter({ has: page.locator(".file-unsaved-asterisk") });

async function makeCurrent(page: Page, name: string) {
  await row(page, name).locator(".file-item-name").click();
  await expect(row(page, name)).toHaveClass(/active/);
  await expect.poll(async () => (await snap(page)).duration).toBeGreaterThan(0);
}

test.describe("Undo after closing a file", () => {
  test("puts the current file back in its place with its annotations", async ({ page }) => {
    await start(page);
    await openFiles(page, FILES);
    await makeCurrent(page, "moth.wav");
    await annotate(page, 0.2, 0.5, 0.3, 0.6);
    const before = await snap(page);
    expect(before.sampleRate).toBe(96_000);

    await row(page, "moth.wav").locator(".file-item-close").click();
    await expect(rows(page)).toHaveCount(2);
    await expect(toast(page)).toContainText("Closed moth.wav");
    await expect(toast(page).locator(".badge-warn")).toHaveCount(0);
    expect((await snap(page)).heldClosedFile).toBe("moth.wav");

    await undo(page).click();
    await expect(toast(page)).toHaveCount(0);
    expect(await names(page)).toEqual(["kestrel.wav", "moth.wav", "owl.wav"]);
    await expect(row(page, "moth.wav")).toHaveClass(/active/);
    const after = await snap(page);
    expect(after.sampleRate).toBe(96_000);
    expect(after.regions).toEqual(before.regions);
    expect(after.heldClosedFile).toBeNull();
  });

  test("puts back the first file when it was current, with its selection and noise setting", async ({
    page,
  }) => {
    // Closing the first file moves the second into index 0, so the current
    // index is 0 before the close, after it and after Undo.
    await start(page);
    await openFiles(page, FILES);
    await makeCurrent(page, "kestrel.wav");
    await annotate(page, 0.1, 0.3, 0.2, 0.5);
    await page.locator('[title="Turn noise filtering on or off"]').first().click();
    await expect.poll(async () => (await snap(page)).noiseReduceOn).toBe(true);
    await select(page, 0.5, 0.8, 0.4, 0.7);
    await expect.poll(async () => (await snap(page)).selection).not.toBeNull();
    const before = await snap(page);

    await row(page, "kestrel.wav").locator(".file-item-close").click();
    await expect(rows(page)).toHaveCount(2);
    await expect(row(page, "moth.wav")).toHaveClass(/active/);
    await expect.poll(async () => (await snap(page)).sampleRate).toBe(96_000);
    expect((await snap(page)).noiseReduceOn).toBe(false);

    await undo(page).click();
    expect(await names(page)).toEqual(["kestrel.wav", "moth.wav", "owl.wav"]);
    await expect(row(page, "kestrel.wav")).toHaveClass(/active/);
    await expect.poll(async () => (await snap(page)).sampleRate).toBe(48_000);
    await expect.poll(async () => (await snap(page)).selection).toEqual(before.selection);
    const after = await snap(page);
    expect(after.regions).toEqual(before.regions);
    expect(after.noiseReduceOn).toBe(true);
  });

  test("Undo of a file that was not current leaves the current file as it was", async ({ page }) => {
    await start(page);
    await openFiles(page, FILES);
    await makeCurrent(page, "owl.wav");

    await row(page, "kestrel.wav").locator(".file-item-close").click();
    await expect(rows(page)).toHaveCount(2);
    await expect(row(page, "owl.wav")).toHaveClass(/active/);
    await undo(page).click();
    expect(await names(page)).toEqual(["kestrel.wav", "moth.wav", "owl.wav"]);
    await expect(row(page, "owl.wav")).toHaveClass(/active/);
    expect((await snap(page)).sampleRate).toBe(44_100);
  });

  test("Undo after closing the only file opens it again", async ({ page }) => {
    await start(page);
    await openFiles(page, FILES.slice(0, 1));

    await row(page, "kestrel.wav").locator(".file-item-close").click();
    await expect(rows(page)).toHaveCount(0);
    await undo(page).click();
    await expect(rows(page)).toHaveCount(1);
    await expect(row(page, "kestrel.wav")).toHaveClass(/active/);
    await expect.poll(async () => (await snap(page)).sampleRate).toBe(48_000);
  });

  test("puts back the current file's scroll position and frequency zoom", async ({ page }) => {
    await start(page);
    await openFiles(page, FILES);
    await makeCurrent(page, "owl.wav");
    for (let i = 0; i < 15; i++) await wheel(page, -120, { ctrl: true });
    for (let i = 0; i < 3; i++) await wheel(page, 300);
    await wheel(page, -120, { shift: true });
    await expect.poll(async () => (await snap(page)).scrollOffset).toBeGreaterThan(0.05);
    await expect.poll(async () => (await snap(page)).maxFreq).not.toBeNull();
    const before = await snap(page);

    await row(page, "owl.wav").locator(".file-item-close").click();
    await expect(row(page, "moth.wav")).toHaveClass(/active/);
    await expect.poll(async () => (await snap(page)).scrollOffset).toBeLessThan(before.scrollOffset);

    await undo(page).click();
    await expect(row(page, "owl.wav")).toHaveClass(/active/);
    await expect.poll(async () => (await snap(page)).scrollOffset).toBeCloseTo(before.scrollOffset, 6);
    const after = await snap(page);
    expect([after.minFreq, after.maxFreq]).toEqual([before.minFreq, before.maxFreq]);
  });

  test("closing the file that is playing stops it, and Undo does not start it again", async ({ page }) => {
    await start(page);
    await openFiles(page, FILES.slice(0, 2));
    await makeCurrent(page, "moth.wav");
    await page.keyboard.press("Space");
    await expect.poll(async () => (await snap(page)).isPlaying).toBe(true);

    await row(page, "moth.wav").locator(".file-item-close").click();
    expect((await snap(page)).isPlaying).toBe(false);
    await undo(page).click();
    await expect(row(page, "moth.wav")).toHaveClass(/active/);
    expect((await snap(page)).isPlaying).toBe(false);
  });

  test("a second close replaces the file held for Undo", async ({ page }) => {
    await start(page);
    await openFiles(page, FILES);

    await row(page, "kestrel.wav").locator(".file-item-close").click();
    await expect(toast(page)).toContainText("Closed kestrel.wav");
    await row(page, "owl.wav").locator(".file-item-close").click();
    await expect(toast(page)).toHaveCount(1);
    await expect(toast(page)).toContainText("Closed owl.wav");
    expect((await snap(page)).heldClosedFile).toBe("owl.wav");

    await undo(page).click();
    expect(await names(page)).toEqual(["moth.wav", "owl.wav"]);
    expect((await snap(page)).heldClosedFile).toBeNull();
  });

  test("the toast works from the keyboard", async ({ page }) => {
    await start(page);
    await openFiles(page, FILES.slice(0, 2));

    // Enter on the × moves focus to Undo, and Enter on Undo gives it back.
    await row(page, "moth.wav").locator(".file-item-close").focus();
    await page.keyboard.press("Enter");
    await expect(rows(page)).toHaveCount(1);
    await expect(undo(page)).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(rows(page)).toHaveCount(2);
    expect(await names(page)).toEqual(["kestrel.wav", "moth.wav"]);
    await expect(row(page, "moth.wav").locator(".file-item-close")).toBeFocused();

    // Escape closes the toast and forgets the file.
    await page.keyboard.press("Enter");
    await expect(undo(page)).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(toast(page)).toHaveCount(0);
    expect((await snap(page)).heldClosedFile).toBeNull();
    expect(await names(page)).toEqual(["kestrel.wav"]);
  });

  test("Escape on the toast does not stop live listening", async ({ page }) => {
    await start(page);
    await openFiles(page, FILES.slice(0, 1));
    await startListening(page);

    await row(page, "kestrel.wav").locator(".file-item-close").focus();
    await page.keyboard.press("Enter");
    await expect(undo(page)).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(toast(page)).toHaveCount(0);
    // Stopping the microphone takes a moment, so give it time to show.
    await page.waitForTimeout(1500);
    expect((await snap(page)).listening).toBe(true);
  });

  test("the toast for a saved file closes by itself; the dismiss button closes it too", async ({ page }) => {
    await start(page);
    await openFiles(page, FILES.slice(0, 2));

    await row(page, "kestrel.wav").locator(".file-item-close").click();
    await expect(toast(page)).toBeVisible();
    await toast(page).locator(".action-toast-dismiss").click();
    await expect(toast(page)).toHaveCount(0);
    expect((await snap(page)).heldClosedFile).toBeNull();

    await row(page, "moth.wav").locator(".file-item-close").click();
    await expect(toast(page)).toBeVisible();
    // 10 s, plus time for the timer's 250 ms steps.
    await expect(toast(page)).toHaveCount(0, { timeout: 12_000 });
    expect((await snap(page)).heldClosedFile).toBeNull();
  });

  test("closing an unsaved recording says it was not saved, and Undo brings it back", async ({ page }) => {
    test.setTimeout(90_000);
    await start(page);
    await startListening(page);
    const record = page.locator('button[title="Record"]').first();
    await record.click();
    await expect.poll(async () => (await snap(page)).recording, { timeout: 10_000 }).toBe(true);
    await page.waitForTimeout(1000);
    await record.click();
    await expect.poll(async () => (await snap(page)).recording, { timeout: 10_000 }).toBe(false);
    // Stop listening too, so only the recording is left in the list.
    if ((await snap(page)).listening) {
      await page.locator('button[title="Toggle live listening (L)"]').first().click();
      await expect.poll(async () => (await snap(page)).listening, { timeout: 10_000 }).toBe(false);
    }
    const rec = unsavedRows(page);
    await expect(rec).toHaveCount(1, { timeout: 10_000 });
    const name = ((await rec.locator(".file-item-name").textContent()) ?? "").replace(/^\*/, "");

    await rec.locator(".file-item-close").click();
    await expect(rows(page).filter({ has: page.locator(".file-unsaved-asterisk") })).toHaveCount(0);
    await expect(toast(page)).toContainText(`Closed ${name}`);
    await expect(toast(page).locator(".badge-warn")).toHaveText("Not saved");
    // The toast for an unsaved recording stays until Undo or dismiss.
    await page.waitForTimeout(11_000);
    await expect(toast(page)).toBeVisible();

    await undo(page).click();
    await expect(rows(page).filter({ has: page.locator(".file-unsaved-asterisk") })).toHaveCount(1);
    await expect(row(page, name).locator(".badge-download-btn")).toBeVisible();
  });

  test("closing a recording while it records keeps the finished recording for Undo", async ({ page }) => {
    test.setTimeout(90_000);
    await start(page);
    await startListening(page);
    await page.locator('button[title="Record"]').first().click();
    await expect.poll(async () => (await snap(page)).recording, { timeout: 10_000 }).toBe(true);
    await page.waitForTimeout(1000);

    // The × of the row being recorded: the recording stops, then the file closes.
    await unsavedRows(page).first().locator(".file-item-close").click();
    await expect.poll(async () => (await snap(page)).recording, { timeout: 10_000 }).toBe(false);
    await expect(toast(page)).toContainText("Closed batcap_", { timeout: 10_000 });
    await expect(toast(page).locator(".badge-warn")).toHaveText("Not saved");
    await expect(unsavedRows(page)).toHaveCount(0);

    await undo(page).click();
    await expect(unsavedRows(page)).toHaveCount(1);
    // The row's duration shows the recording came back with its audio.
    await expect(unsavedRows(page).locator(".file-item-info")).toContainText(/\d(\.\d+)?s/);
  });
});

test.describe("Undo after closing a file, on a phone", () => {
  test.use({
    viewport: { width: 375, height: 812 },
    isMobile: true,
    hasTouch: true,
    userAgent:
      "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Mobile Safari/537.36",
  });

  test("tapping Undo or Dismiss leaves the file list open", async ({ page }) => {
    await start(page);
    await openFiles(page, FILES.slice(0, 2));
    const sidebar = page.locator(".sidebar:not(.right-sidebar)");

    await row(page, "kestrel.wav").locator(".file-item-close").tap();
    await expect(toast(page)).toBeVisible();
    await undo(page).tap();
    await expect(rows(page)).toHaveCount(2);
    await expect(sidebar).not.toHaveClass(/collapsed/);

    await row(page, "kestrel.wav").locator(".file-item-close").tap();
    await toast(page).locator(".action-toast-dismiss").tap();
    await expect(toast(page)).toHaveCount(0);
    await expect(sidebar).not.toHaveClass(/collapsed/);
  });
});
