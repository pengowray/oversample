import { test, expect, type Page } from "@playwright/test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

/**
 * A recording made in the browser stays marked as unsaved until it is
 * downloaded (`FileStatus::Unsaved`). Once it has stopped, the Info and Voice
 * tabs and Source layers must measure it as they do an opened file. Chromium's fake mic
 * plays an AudioMoth chime, over and over.
 */

const RATE = 48_000;
const CARRIER_HZ = 18_000;

/** The bytes and their CRC as the chime's data symbols (chime/src/encode.rs). */
function symbols(payload: number[]): number[] {
  const codes = [0x00, 0x70, 0x4c, 0x3c, 0x2a, 0x5a, 0x66, 0x16, 0x69, 0x19, 0x25, 0x55, 0x43, 0x33, 0x0f, 0x7f];
  let crc = 0;
  const shift = (bit: number) => {
    const xor = crc & 0x8000;
    crc = ((crc << 1) & 0xffff) + bit;
    if (xor) crc ^= 0x1021;
  };
  for (const byte of payload) for (let j = 7; j >= 0; j--) shift((byte >> j) & 1);
  for (let i = 0; i < 16; i++) shift(0);
  const bits: number[] = [];
  for (const byte of [...payload, crc & 0xff, crc >> 8]) {
    for (let j = 6; j >= 0; j--) bits.push((codes[byte & 15] >> j) & 1, (codes[byte >> 4] >> j) & 1);
  }
  return bits;
}

/** 1 s of silence, the phone remote's stop chime without its tune, and 0.5 s
 * of silence: 48 kHz, 16-bit, mono. */
function chimeWav(): Buffer {
  const time = Buffer.alloc(6);
  time.writeUInt32LE(1_793_000_020, 0);
  time.writeInt16LE(600, 4);
  const stop = [0x42, 0x41, 0x54, 0x58, 0x01, 0x02, 0x00, 0x00];
  const sustains = [
    ...Array(16).fill(0.0065),
    ...symbols([...time, ...stop]).map((bit) => (bit ? 0.009 : 0.004)),
    ...Array(8).fill(0.0065),
  ];
  const samples: number[] = Array(RATE).fill(0);
  let sign = 1;
  let n = 0;
  for (const sustain of sustains) {
    const length = Math.round((sustain + 0.001) * RATE);
    for (let i = 0; i < length; i++, n++) {
      const edge = Math.min(1, i / (0.0005 * RATE), (length - i) / (0.0005 * RATE));
      const envelope = Math.sin((edge * Math.PI) / 2) ** 2;
      samples.push(0.1 * sign * envelope * Math.cos((2 * Math.PI * CARRIER_HZ * n) / RATE));
    }
    sign = -sign;
  }
  samples.push(...Array(RATE / 2).fill(0));

  const b = Buffer.alloc(44 + samples.length * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + samples.length * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(samples.length * 2, 40);
  samples.forEach((s, i) => b.writeInt16LE(Math.round(s * 32767), 44 + i * 2));
  return b;
}

// The launch arguments need the path before any test runs.
const wavPath = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "unsaved-recording-")), "chime.wav");
fs.writeFileSync(wavPath, chimeWav());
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

async function showTab(page: Page, name: string) {
  const showInfo = page.locator('button[title="Show info panel"]').first();
  if (await showInfo.count()) await showInfo.click();
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { has: page.getByText(name, { exact: true }) }).click();
}

async function startsRecording(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.keyboard.press("r");
  // The first recording asks which mic to use, or to confirm it.
  const confirm = page.locator('.modal-dialog button:text-is("Record")').first();
  await expect
    .poll(
      async () => {
        if (await confirm.isVisible()) await confirm.click();
        return page.evaluate(() => (window as any).__oversample_test().recording);
      },
      { timeout: 25_000 },
    )
    .toBe(true);
}

/** Records for `ms`, by default long enough to have a whole chime, and stops. */
async function stopsRecording(page: Page, ms = 8_000) {
  await page.waitForTimeout(ms);
  await page.keyboard.press("r");
  await page.waitForFunction(() => !(window as any).__oversample_test().recording);
  // Not downloaded, so it is still marked as unsaved.
  await expect(page.locator(".file-item .file-unsaved-asterisk")).toHaveCount(1);
}

test("the Info tab finds a chime in a recording that has just stopped", async ({ page }) => {
  await startsRecording(page);
  await showTab(page, "Info");
  await stopsRecording(page);
  const info = page.locator(".right-sidebar");
  await expect(info.getByText("AudioMoth chimes", { exact: true })).toBeVisible({ timeout: 15_000 });
  // A busy computer drops parts of the sound, and then a chime is found but its
  // code cannot be read.
  await expect(
    info.getByText(/^Phone remote: stop at 0:0\d$|chimes? .*detected but could not be read/).first(),
  ).toBeVisible();
});

test("the Voice tab measures a recording that has just stopped", async ({ page }) => {
  await startsRecording(page);
  await showTab(page, "Voice (beta)");
  const live = page.getByText("Not available while the mic is on.");
  await expect(live).toBeVisible();
  await stopsRecording(page);
  await expect(live).toHaveCount(0);
  await expect(page.locator(".voice-panel .voice-table td").first()).not.toBeEmpty({ timeout: 30_000 });
});

// The tab analyses the first 30 s, and reads the levels of the whole file.
test("the Data analysis tab reads the levels of a whole recording that has just stopped", async ({ page }) => {
  test.setTimeout(120_000);
  await startsRecording(page);
  await stopsRecording(page, 33_000);
  await showTab(page, "Data analysis");
  const panel = page.locator(".right-sidebar");
  await expect(panel.getByText("Whole file", { exact: true })).toBeVisible({ timeout: 20_000 });
  await expect(panel.getByText(/so far/)).toHaveCount(0);
});

// The model is not in the repository, so a fake worker counts the pictures it
// is asked for.
test("Source layers read a recording that has just stopped", async ({ page }) => {
  await page.route("**/dev-models/source_layers.onnx", (route) =>
    route.fulfill({
      status: 200,
      headers: { "content-type": "application/octet-stream", "content-length": "2000000" },
    }),
  );
  await page.route("**/source-layers-worker.js", (route) =>
    route.fulfill({
      contentType: "text/javascript",
      body: `const asked = new BroadcastChannel("source-layers-asked");
        self.onmessage = (ev) => {
          if (ev.data.type === "load") return self.postMessage({ type: "loaded", ms: 1 });
          asked.postMessage(1);
          const layers = new Uint8Array(3 * 1024 * 384);
          self.postMessage({ type: "done", req: ev.data.req, ms: 1, layers }, [layers.buffer]);
        };`,
    }),
  );
  await startsRecording(page);
  await stopsRecording(page, 4_000);
  await page.evaluate(() => {
    const w = window as any;
    w.asked = 0;
    w.askedChannel = new BroadcastChannel("source-layers-asked");
    w.askedChannel.onmessage = () => w.asked++;
  });
  await page.locator(".view-radio-group button", { hasText: "Spec" }).click();
  await page.locator(".source-layers-switch [role=switch]").check();
  await expect.poll(() => page.evaluate(() => (window as any).asked), { timeout: 20_000 }).toBeGreaterThan(0);
});

/** Listens, and leaves the sound a moment to come in. */
async function startsListening(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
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
  await page.waitForTimeout(1_500);
}

/** Whether the browser would ask before the page closes. */
const asksBeforeClosing = (page: Page) =>
  page.evaluate(() => {
    const closing = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(closing);
    return closing.defaultPrevented;
  });

const unsavedMark = (page: Page) => page.locator(".file-item .file-unsaved-asterisk");

test("listening is not marked as an unsaved recording", async ({ page }) => {
  await startsListening(page);
  await expect(page.locator(".unsaved-banner")).toHaveCount(0);
  await expect(page.locator(".file-unsaved-asterisk")).toHaveCount(0);
  expect(await asksBeforeClosing(page)).toBe(false);
});

test("a recording started while listening is unsaved while it is made", async ({ page }) => {
  await startsListening(page);
  await page.keyboard.press("r");
  await expect
    .poll(() => page.evaluate(() => (window as any).__oversample_test().recording), { timeout: 15_000 })
    .toBe(true);
  await expect(unsavedMark(page)).toHaveCount(1);
  await expect(page.locator(".unsaved-banner")).toBeVisible();
  expect(await asksBeforeClosing(page)).toBe(true);
});

test("a download saves a recording that has stopped, and not one being made", async ({ page }) => {
  await startsRecording(page);
  await page.waitForTimeout(1_500);
  const downloads = async (button: string) => {
    const started = page.waitForEvent("download");
    await page.locator(button).first().click();
    await started;
  };
  await downloads(".toolbar .badge-btn.unsaved");
  await page.waitForTimeout(300);
  await expect(unsavedMark(page)).toHaveCount(1);
  expect(await asksBeforeClosing(page)).toBe(true);

  await stopsRecording(page, 1_500);
  await expect.poll(() => page.locator(".unsaved-banner").count()).toBe(1);
  await page.waitForTimeout(1_000);
  await downloads(".unsaved-banner");
  await expect(unsavedMark(page)).toHaveCount(0);
  await expect(page.locator(".unsaved-banner")).toHaveCount(0);
  await expect(page.locator(".toolbar .badge-btn.unsaved")).toHaveCount(0);
  expect(await asksBeforeClosing(page)).toBe(false);
});

test("an empty live entry has no file details, and is not unsaved", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.getByText("New live recording", { exact: true }).click();
  const entry = page.locator(".file-item", { hasText: "Live mic (" });
  const confirm = page.locator(".modal-dialog button.primary, .modal-dialog button:text-is('OK')").first();
  await expect
    .poll(
      async () => {
        if (await confirm.isVisible()) await confirm.click();
        return entry.count();
      },
      { timeout: 25_000 },
    )
    .toBe(1);
  await showTab(page, "Info");
  const info = page.locator(".right-sidebar");
  await expect(info.getByText("Sample rate", { exact: true })).toBeVisible();
  await expect(info.getByText("MIC", { exact: true })).toBeVisible();
  await expect(info.getByText("File Identity", { exact: true })).toHaveCount(0);
  await expect(info.getByText("Time expansion", { exact: true })).toHaveCount(0);
  await expect(unsavedMark(page)).toHaveCount(0);
  expect(await asksBeforeClosing(page)).toBe(false);
});
