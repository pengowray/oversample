import { test as base, expect, type Page } from "@playwright/test";
import { undoTime } from "./close_file";
import { createHash } from "node:crypto";
import { resolve } from "node:path";
import { ACCOUNT_ID, EMAIL, MockDrive, addGoogleCommands, mockServer } from "./drive_mock";
import { annotate, startAnnotation } from "./annotate";
import { stubApp } from "./native_app";
import { closeSettings, openSettings } from "./settings";

/**
 * The dialog "Recordings in Google Drive" (src/components/drive_recordings.rs,
 * src/cloud/drive_library.rs), against the mock Drive: the list, and opening a
 * recording from it. What the mock can't show: that the real Drive answers
 * `Range` requests of a web page.
 */

const PART = 8 * 1024 * 1024;

type Snap = {
  currentFile: string | null;
  currentFileId: number | null;
  sampleRate: number;
  duration: number;
  regions: unknown[];
  recording: boolean;
  isPlaying: boolean;
  gainMode: string;
  gainDb: number;
  timelineFiles?: string[];
};
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

/** What the app must not write to the console: tokens, ids, addresses and the account. */
const SECRET = /test-token|second-token|other-token|drive-id-|upload_id|drive\.google\.com|googleapis\.com/;

const test = base.extend<{ quietConsole: void }>({
  quietConsole: [
    async ({ page }, use) => {
      const lines: string[] = [];
      page.on("console", (m) => lines.push(m.text()));
      await use();
      const leaks = lines.filter((l) => SECRET.test(l) || l.includes(EMAIL) || l.includes(ACCOUNT_ID));
      expect(leaks).toEqual([]);
    },
    { auto: true },
  ],
});

test.use({
  viewport: { width: 1440, height: 900 },
  launchOptions: {
    args: [
      "--autoplay-policy=no-user-gesture-required",
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${resolve(process.cwd(), "e2e", "fixtures", "fake-audio.wav")}`,
    ],
  },
});

function noiseWav(sampleRate: number, seconds: number, seed = 4321): Buffer {
  const n = Math.floor(sampleRate * seconds);
  const wav = Buffer.alloc(44 + n * 2);
  wav.write("RIFF", 0);
  wav.writeUInt32LE(36 + n * 2, 4);
  wav.write("WAVEfmt ", 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(1, 20);
  wav.writeUInt16LE(1, 22);
  wav.writeUInt32LE(sampleRate, 24);
  wav.writeUInt32LE(sampleRate * 2, 28);
  wav.writeUInt16LE(2, 32);
  wav.writeUInt16LE(16, 34);
  wav.write("data", 36);
  wav.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    wav.writeInt16LE((seed >>> 20) - 2048, 44 + i * 2);
  }
  return wav;
}

const SHORT = noiseWav(96_000, 2);
/** Three parts. */
const LONG = noiseWav(384_000, 24);

let ids = 0;

/** A recording that the app uploaded earlier. An `old` one has no length and rate. */
function addRecording(drive: MockDrive, name: string, data = SHORT, options: { old?: boolean; createdTime?: string } = {}) {
  const rate = data.readUInt32LE(24);
  const sound = { osSeconds: ((data.length - 44) / 2 / rate).toFixed(3), osRate: String(rate) };
  return drive.add({
    id: `drive-id-${++ids}`,
    name,
    mimeType: "audio/wav",
    data,
    appProperties: { osKind: "recording", osUpload: `q${ids}`, ...(options.old ? {} : sound) },
    ...(options.createdTime && { createdTime: options.createdTime }),
  });
}

async function openApp(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => typeof (window as { __oversample_test?: unknown }).__oversample_test === "function");
}

const entryButton = (page: Page) => page.getByRole("button", { name: "Recordings in Drive" });
const dialog = (page: Page) => page.getByRole("dialog", { name: "Recordings in Google Drive" });
const rows = (page: Page) => dialog(page).getByTestId("drive-recording");
const row = (page: Page, name: string) => rows(page).filter({ hasText: name });
const button = (page: Page, name: string, text: string | RegExp) =>
  row(page, name).getByRole("button", { name: text });
const files = (page: Page) => page.locator(".file-item:not(.loading)");
const loading = (page: Page) => page.locator(".file-item.loading");
const names = (page: Page) => rows(page).locator(".drive-recording-name").allTextContents();
const facts = async (page: Page, name: string) =>
  (await row(page, name).locator(".drive-recording-facts").innerText()).replaceAll("\u00a0", " ");

/** The app with `drive`, signed in, and the dialog open. */
async function openLibrary(page: Page, drive: MockDrive) {
  await mockServer(page, drive);
  await openApp(page);
  await entryButton(page).click();
  await expect(dialog(page)).toBeVisible();
}

/** Reads of the recording `id`, by their first byte. */
const readsOf = (drive: MockDrive, id: string) =>
  drive.reads.filter((r) => r.id === id).map((r) => Number(/^bytes=(\d+)-/.exec(r.range)![1]));

const isOpen = (page: Page, name: string) =>
  expect.poll(async () => (await snap(page)).currentFile, { timeout: 30_000 }).toBe(name);

/** Opens WAV files from this device. */
async function openHere(page: Page, wavs: Record<string, Buffer>) {
  const picked = Object.entries(wavs).map(([name, buffer]) => ({ name, mimeType: "audio/wav", buffer }));
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(picked);
  await expect(files(page)).toHaveCount(picked.length, { timeout: 30_000 });
  await expect(page.locator(".main-view .chart-stage > canvas").first()).toBeVisible();
}

/** Holds the parts of recordings back until the result is called. */
function holdReads(drive: MockDrive): () => void {
  let release = () => {};
  drive.readsHeld = new Promise((r) => (release = r));
  return release;
}

/** Records for about a second. Gives the recording's name. */
async function record(page: Page): Promise<string> {
  await page.keyboard.press("r");
  const confirm = page.locator('.modal-dialog button:text-is("Record")').first();
  const recording = async () => {
    if (await confirm.isVisible()) await confirm.click();
    return (await snap(page)).recording;
  };
  await expect.poll(recording, { timeout: 25_000 }).toBe(true);
  await page.waitForTimeout(1_200);
  await page.keyboard.press("r");
  await expect.poll(recording, { timeout: 15_000 }).toBe(false);
  return (await snap(page)).currentFile!;
}

/** New recordings are saved to Drive. */
const saveRecordings = (page: Page) =>
  page.addInitScript(
    (account) => localStorage.setItem("oversample_drive_recordings", JSON.stringify({ account })),
    ACCOUNT_ID,
  );

/** The app has compared the annotations with Drive, so that the next list is the dialog's. */
async function compared(page: Page, drive: MockDrive) {
  await expect(entryButton(page)).toBeVisible();
  await expect.poll(() => drive.lists.length).toBeGreaterThan(1);
  await page.waitForTimeout(500);
}

const closeDialog = async (page: Page) => {
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toHaveCount(0);
};
const focused = (page: Page) => page.evaluate(() => document.activeElement?.getAttribute("aria-label"));

const NAME = "batcap_20261209_143205.wav";
const OTHER = "batcap_20261208_220000.wav";

test.describe("Recordings in Google Drive: the list", () => {
  test("all pages, newest first, with what is known of each recording", async ({ page }) => {
    const drive = new MockDrive();
    drive.pageSize = 2;
    addRecording(drive, OTHER);
    addRecording(drive, "Garden.wav", SHORT, { old: true, createdTime: "2026-12-10T03:00:00.000Z" });
    addRecording(drive, "batcap_20251231_235959.wav", noiseWav(44_100, 3));
    addRecording(drive, "cut_20261102.wav");
    addRecording(drive, NAME, LONG);
    drive.add({ name: "deleted.wav", trashed: true, data: SHORT, appProperties: { osKind: "recording" } });
    drive.add({ name: "a.wav.batm", appProperties: { osKind: "batm", osKey: "k" } });
    await openLibrary(page, drive);
    await expect(rows(page)).toHaveCount(5);
    expect(await names(page)).toEqual(["Garden.wav", NAME, OTHER, "cut_20261102.wav", "batcap_20251231_235959.wav"]);
    // The time in the name is shown as it is, whatever the browser's zone.
    expect(await facts(page, NAME)).toContain("9 Dec 2026, 14:32 · 24.0s · 384 kHz · 18 MB");
    expect(await facts(page, "batcap_2025")).toContain("31 Dec 2025, 23:59 · 3.0s · 44.1 kHz · 0.3 MB");
    expect(await facts(page, "Garden.wav")).toMatch(/^Uploaded \d+ Dec 2026, \d\d:\d\d · 0\.4 MB/);
    expect(await facts(page, "cut_20261102.wav")).toBe("2 Nov 2026 · 2.0s · 96 kHz · 0.4 MB");
    await expect(row(page, NAME).getByRole("link")).toHaveAttribute("href", /drive\.google\.com/);
    expect(drive.lists.filter((q) => q.includes("'recording'"))).toHaveLength(3);
    // Nothing is made in Drive for it.
    expect([...drive.files.values()].filter((f) => f.appProperties.osFolder === "recordings")).toEqual([]);
  });

  test("100 rows, and more on request", async ({ page }) => {
    const drive = new MockDrive();
    for (let i = 0; i < 150; i++) addRecording(drive, `batcap_20261101_${1000 + Math.floor(i / 60)}${String(i % 60).padStart(2, "0")}.wav`);
    await openLibrary(page, drive);
    await expect(rows(page)).toHaveCount(100);
    await expect(dialog(page)).toContainText(`${EMAIL} · 150 recordings`);
    await dialog(page).getByRole("button", { name: "Show 50 more" }).click();
    await expect(rows(page)).toHaveCount(150);
    await expect(dialog(page).getByRole("button", { name: /Show \d+ more/ })).toHaveCount(0);
    expect((await names(page)).slice(0, 2)).toEqual(["batcap_20261101_100229.wav", "batcap_20261101_100228.wav"]);
  });

  test("no recordings", async ({ page }) => {
    await openLibrary(page, new MockDrive());
    await expect(dialog(page)).toContainText(EMAIL);
    await expect(dialog(page)).toContainText("No recordings saved by Oversample in this Google account.");
    await expect(dialog(page)).toContainText("Oversample can't see other files in your Drive.");
    await page.keyboard.press("Escape");
    await expect(dialog(page)).toHaveCount(0);
  });

  test("signed out: no button, unless recordings are to go to Drive; then the dialog has the sign-in", async ({ page }) => {
    const drive = new MockDrive();
    drive.signedIn = false;
    addRecording(drive, NAME);
    await mockServer(page, drive);
    await openApp(page);
    await expect(page.getByRole("button", { name: "Recordings library" })).toBeVisible();
    await expect(entryButton(page)).toHaveCount(0);
    await page.evaluate(
      (account) => localStorage.setItem("oversample_drive_recordings", JSON.stringify({ account })),
      ACCOUNT_ID,
    );
    await page.reload();
    await entryButton(page).click();
    await expect(dialog(page)).toContainText(
      "Sign in to see the recordings that Oversample saved to your Google Drive.",
    );
    const popup = page.waitForEvent("popup");
    await dialog(page).getByRole("button", { name: "Sign in with Google" }).click();
    await popup;
    drive.signedIn = true;
    await expect(rows(page)).toHaveCount(1, { timeout: 15_000 });
  });

  test("no connection, then Retry", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, NAME);
    await mockServer(page, drive);
    await openApp(page);
    await compared(page, drive);
    drive.offline = true;
    await entryButton(page).click();
    await expect(dialog(page)).toContainText("Can't reach Google Drive.");
    drive.offline = false;
    await dialog(page).getByRole("button", { name: "Retry" }).click();
    await expect(rows(page)).toHaveCount(1);
    await expect(dialog(page)).not.toContainText("Can't reach Google Drive.");
    // The list from before stays when the next one does not come.
    await page.keyboard.press("Escape");
    drive.offline = true;
    await entryButton(page).click();
    await expect(dialog(page)).toContainText("Can't reach Google Drive.");
    await expect(rows(page)).toHaveCount(1);
    // It was renamed in Drive.
    await page.keyboard.press("Escape");
    drive.offline = false;
    drive.recordings()[0].name = "Pipistrelle.wav";
    await entryButton(page).click();
    await expect(rows(page)).toContainText("Pipistrelle.wav");
  });

  test("a list without an answer: Can't reach Google Drive, then Retry", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, NAME);
    await mockServer(page, drive);
    await openApp(page);
    await compared(page, drive);
    await page.clock.install();
    const asked = drive.lists.length;
    drive.silentLists = 1;
    await entryButton(page).click();
    await expect.poll(() => drive.lists.length).toBe(asked + 1);
    await page.clock.fastForward(25_000);
    await expect(dialog(page)).toContainText("Loading recordings…");
    await page.clock.fastForward(6_000);
    await expect(dialog(page)).toContainText("Can't reach Google Drive.");
    await dialog(page).getByRole("button", { name: "Retry" }).click();
    await expect(rows(page)).toHaveCount(1);
  });

  test("Google sign-in is not offered: no button, also when recordings are to go to Drive", async ({ page }) => {
    const drive = new MockDrive();
    drive.configured = false;
    drive.statusFaults = 1;
    await saveRecordings(page);
    await mockServer(page, drive);
    await openApp(page);
    // The server has not answered yet. It is asked again after some seconds.
    await entryButton(page).click();
    await expect(dialog(page)).toContainText("Google sign-in is not available.", { timeout: 20_000 });
    await expect(dialog(page).getByRole("button", { name: "Sign in with Google" })).toHaveCount(0);
    await closeDialog(page);
    await expect(page.getByRole("button", { name: "Recordings library" })).toBeVisible();
    await expect(entryButton(page)).toHaveCount(0);
  });

  test("the account is not known yet: the list comes when it is", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, NAME);
    let known = () => {};
    drive.accountKnown = new Promise((r) => (known = r));
    await openLibrary(page, drive);
    await expect(dialog(page)).toContainText("Loading recordings…");
    known();
    await expect(rows(page)).toHaveCount(1);
  });

  test("the server and Drive do not answer at the start: Retry asks both", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, NAME);
    drive.statusFaults = 1;
    drive.offline = true;
    // With recordings to upload the app asks again by itself.
    await saveRecordings(page);
    await openLibrary(page, drive);
    await expect(dialog(page)).toContainText("Can't reach Google Drive.");
    await dialog(page).getByRole("button", { name: "Retry" }).click();
    // Signed in, and now Drive does not say which account it is.
    await expect.poll(() => drive.tokensAsked).toBeGreaterThan(0);
    await expect(dialog(page)).toContainText("Can't reach Google Drive.");
    drive.offline = false;
    await dialog(page).getByRole("button", { name: "Retry" }).click();
    await expect(rows(page)).toHaveCount(1);
  });

  test("a recording made here appears when its upload ends, and Show selects it", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, OTHER);
    await saveRecordings(page);
    drive.putDelay = 3_000;
    await mockServer(page, drive);
    await openApp(page);
    await record(page);
    await expect.poll(() => drive.puts.length, { timeout: 15_000 }).toBe(1);
    await entryButton(page).click();
    await expect(dialog(page).getByTestId("recording-uploads")).toContainText("1 recording to upload");
    await expect(rows(page)).toHaveCount(1);
    await expect(rows(page)).toHaveCount(2, { timeout: 15_000 });
    await expect(dialog(page).getByTestId("recording-uploads")).toHaveCount(0);
    const made = (await snap(page)).currentFile!;
    expect(await names(page)).toEqual([made, OTHER]);
    expect(await facts(page, made)).toMatch(/ · \d+\.\ds · [\d.]+ kHz · /);

    // Another file is the current one when Show is pressed.
    await button(page, OTHER, "Open").click();
    await isOpen(page, OTHER);
    await expect(dialog(page)).toHaveCount(0);
    await entryButton(page).click();
    await button(page, made, "Show").click();
    await expect(dialog(page)).toHaveCount(0);
    await isOpen(page, made);
    expect(drive.reads).toHaveLength(1);
    await expect(files(page)).toHaveCount(2);
  });

  test("an upload that the version before started: its row has the name and the length", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, OTHER);
    drive.oldUploadAnswers = true;
    drive.putDelay = 2_000;
    await saveRecordings(page);
    await mockServer(page, drive);
    await openApp(page);
    const made = await record(page);
    await entryButton(page).click();
    await expect(rows(page)).toHaveCount(2, { timeout: 15_000 });
    expect(await names(page)).toEqual([made, OTHER]);
    expect(await facts(page, made)).toMatch(/ · \d+\.\ds · [\d.]+ kHz · /);
  });
});

test.describe("Recordings in Google Drive: opening", () => {
  test("a recording in three parts: each is asked for once, and the file is the same", async ({ page }) => {
    const drive = new MockDrive();
    const { id } = addRecording(drive, NAME, LONG);
    drive.readDelay = 2_000;
    // Keeps the files that the app makes.
    await page.addInitScript(() => {
      const made: File[] = [];
      (window as unknown as { __made: File[] }).__made = made;
      window.File = class extends File {
        constructor(...args: ConstructorParameters<typeof File>) {
          super(...args);
          made.push(this);
        }
      };
    });
    await openLibrary(page, drive);
    await button(page, NAME, "Open").click();
    await expect(row(page, NAME).getByRole("button", { name: "45%" })).toBeVisible();
    await isOpen(page, NAME);
    await expect(dialog(page)).toHaveCount(0);
    expect(drive.reads.map((r) => r.range)).toEqual([
      `bytes=0-${PART - 1}`,
      `bytes=${PART}-${2 * PART - 1}`,
      `bytes=${2 * PART}-${LONG.length - 1}`,
    ]);
    expect(readsOf(drive, id)).toHaveLength(3);
    const made = await page.evaluate(async () => {
      const [file] = (window as unknown as { __made: File[] }).__made;
      const hash = await crypto.subtle.digest("SHA-256", await file.arrayBuffer());
      const hex = [...new Uint8Array(hash)].map((b) => b.toString(16).padStart(2, "0")).join("");
      return { hex, name: file.name, time: file.lastModified, expected: new Date(2026, 11, 9, 14, 32, 5).getTime() };
    });
    expect(made.hex).toBe(createHash("sha256").update(LONG).digest("hex"));
    expect(made.name).toBe(NAME);
    // The end of the recording.
    expect(made.time).toBe(made.expected + 24_000);
    const s = await snap(page);
    expect([s.sampleRate, s.duration]).toEqual([384_000, 24]);
    await expect(files(page)).toHaveCount(1);
    await expect(loading(page)).toHaveCount(0);

    // The Info panel says where it is.
    const show = page.locator('button[title="Show info panel"]').first();
    if (await show.isVisible()) await show.click();
    await page.locator(".sidebar-tab-dropdown").first().click();
    await page.locator(".sidebar-tab-option", { hasText: /^Info$/ }).first().click();
    await expect(page.getByTestId("info-drive-row")).toContainText("Saved");
    await expect(page.getByTestId("info-drive-row").getByRole("link")).toHaveAttribute("href", /drive\.google\.com/);

    // Open already: it is selected, and nothing is downloaded.
    await entryButton(page).click();
    await button(page, NAME, "Show").click();
    await expect(dialog(page)).toHaveCount(0);
    expect(drive.reads).toHaveLength(3);

    // After it is closed it can be opened again.
    await undoTime(page, 300);
    await page.locator(".file-item-close").first().click();
    await expect(files(page)).toHaveCount(0);
    await entryButton(page).click();
    await expect(button(page, NAME, "Open")).toBeVisible();
  });

  test("the annotations that Drive has for the recording appear", async ({ page, browser }) => {
    const drive = new MockDrive();
    const wav = noiseWav(96_000, 8, 99);
    addRecording(drive, NAME, wav);
    // On another device: annotated, and copied to Drive.
    const other = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const there = await other.newPage();
    await mockServer(there, drive);
    await openApp(there);
    await there
      .locator('input[type="file"][accept*=".wav"]')
      .first()
      .setInputFiles({ name: NAME, mimeType: "audio/wav", buffer: wav });
    await isOpen(there, NAME);
    await expect(there.locator(".chart-stage canvas").first()).toBeVisible({ timeout: 30_000 });
    await annotate(there, 0.2, 0.4);
    await expect.poll(() => drive.uploads.length, { timeout: 30_000 }).toBeGreaterThan(0);
    await other.close();

    await openLibrary(page, drive);
    await button(page, NAME, "Open").click();
    await isOpen(page, NAME);
    await expect.poll(async () => (await snap(page)).regions.length, { timeout: 20_000 }).toBe(1);
  });

  test("two quick presses open one file", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, NAME);
    drive.readDelay = 500;
    await openLibrary(page, drive);
    await button(page, NAME, "Open").dblclick();
    await isOpen(page, NAME);
    await expect(dialog(page)).toHaveCount(0);
    await expect(files(page)).toHaveCount(1);
    expect(drive.reads).toHaveLength(1);
  });

  test("two recordings at the same time: both open, each with its own Drive file", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, NAME);
    addRecording(drive, OTHER, noiseWav(48_000, 3));
    drive.readDelay = 500;
    await openLibrary(page, drive);
    await button(page, NAME, "Open").click();
    await button(page, OTHER, "Open").click();
    await expect(files(page)).toHaveCount(2, { timeout: 30_000 });
    // It closes after the last one.
    await expect(dialog(page)).toHaveCount(0);
    await entryButton(page).click();
    await button(page, NAME, "Show").click();
    await isOpen(page, NAME);
    expect((await snap(page)).sampleRate).toBe(96_000);
    await entryButton(page).click();
    await button(page, OTHER, "Show").click();
    await isOpen(page, OTHER);
    expect((await snap(page)).sampleRate).toBe(48_000);
  });

  test("a part that fails twice is asked for again: no answer, then half of it", async ({ page }) => {
    const drive = new MockDrive();
    const { id } = addRecording(drive, NAME, LONG);
    drive.readFaults = ["lose", "half"];
    await openLibrary(page, drive);
    await button(page, NAME, "Open").click();
    await isOpen(page, NAME);
    expect(readsOf(drive, id)).toEqual([0, 0, 0, PART, 2 * PART]);
    expect((await snap(page)).duration).toBe(24);
  });

  test("a part that never comes: an error, and Open works after that", async ({ page }) => {
    test.setTimeout(90_000);
    const drive = new MockDrive();
    addRecording(drive, NAME);
    drive.readFaults = Array(5).fill({ status: 503 });
    await openLibrary(page, drive);
    await button(page, NAME, "Open").click();
    await expect(row(page, NAME)).toContainText("Couldn't open it: can't reach Google Drive", { timeout: 45_000 });
    // The row says it, so there is no message behind the dialog.
    await expect(page.getByText(`Couldn't open ${NAME}`)).toHaveCount(0);
    expect(drive.reads).toHaveLength(5);
    await expect(loading(page)).toHaveCount(0);
    await expect(files(page)).toHaveCount(0);
    await button(page, NAME, "Open").click();
    await isOpen(page, NAME);
  });

  test("a download that fails while the dialog is closed: the row says why", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, NAME);
    drive.readFaults = [{ status: 403, body: "{}" }];
    const release = holdReads(drive);
    await openLibrary(page, drive);
    await button(page, NAME, "Open").click();
    await closeDialog(page);
    release();
    await expect(page.getByText(`Couldn't open ${NAME}: Google Drive refused the request`)).toBeVisible();
    await entryButton(page).click();
    await expect(row(page, NAME)).toContainText("Couldn't open it: Google Drive refused the request");
    // It has been shown now.
    await closeDialog(page);
    await entryButton(page).click();
    await expect(button(page, NAME, "Open")).toBeVisible();
    await expect(row(page, NAME)).not.toContainText("Couldn't");
  });

  test("a part that gets no answer is asked for again", async ({ page }) => {
    const drive = new MockDrive();
    const { id } = addRecording(drive, NAME, LONG);
    await openLibrary(page, drive);
    await expect(rows(page)).toHaveCount(1);
    await page.clock.install();
    drive.readFaults = ["silent"];
    await button(page, NAME, "Open").click();
    await expect.poll(() => drive.reads.length).toBe(1);
    await page.clock.fastForward(31_000);
    await isOpen(page, NAME);
    expect(readsOf(drive, id)).toEqual([0, 0, PART, 2 * PART]);
  });

  test("a part that stops in the middle is asked for again", async ({ page }) => {
    const drive = new MockDrive();
    const { id } = addRecording(drive, NAME, LONG);
    // The first half of the first part arrives, and then nothing more.
    await page.addInitScript(() => {
      const w = window as unknown as { __stopped: AbortSignal[] };
      w.__stopped = [];
      const real = window.fetch;
      window.fetch = async (...args) => {
        const answer = await real(...args);
        if (!String(args[0]).includes("alt=media") || w.__stopped.length) return answer;
        w.__stopped.push(args[1]!.signal!);
        const all = new Uint8Array(await answer.arrayBuffer());
        const body = new ReadableStream({ start: (c) => c.enqueue(all.slice(0, all.length / 2)) });
        return new Response(body, { status: answer.status });
      };
    });
    await openLibrary(page, drive);
    await expect(rows(page)).toHaveCount(1);
    await page.clock.install();
    await button(page, NAME, "Open").click();
    const requests = () => page.evaluate(() => (window as unknown as { __stopped: AbortSignal[] }).__stopped.map((s) => s.aborted));
    await expect.poll(requests).toEqual([false]);
    await page.waitForTimeout(500);
    await page.clock.fastForward(31_000);
    await isOpen(page, NAME);
    expect(await requests()).toEqual([true]);
    expect(readsOf(drive, id)).toEqual([0, 0, PART, 2 * PART]);
    expect((await snap(page)).duration).toBe(24);
  });

  test("a token request without an answer does not hold up the next one", async ({ page }) => {
    const drive = new MockDrive();
    for (const name of [NAME, OTHER]) addRecording(drive, name);
    await openLibrary(page, drive);
    await expect(rows(page)).toHaveCount(2);
    await page.waitForTimeout(500);
    await page.clock.install();
    const asked = drive.tokensAsked;
    drive.token = "second-token";
    drive.silentTokens = 1;
    await button(page, NAME, "Open").click();
    await button(page, OTHER, "Open").click();
    await expect.poll(() => drive.tokensAsked).toBe(asked + 1);
    await page.waitForTimeout(500);
    expect(drive.tokensAsked).toBe(asked + 1);
    await page.clock.fastForward(31_000);
    await expect(files(page)).toHaveCount(2, { timeout: 30_000 });
    expect(drive.tokensAsked).toBe(asked + 2);
    expect(drive.reads.map((r) => r.token)).toEqual(["second-token", "second-token"]);
  });

  test("the keyboard focus stays in the row", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, NAME, LONG);
    addRecording(drive, OTHER);
    const release = holdReads(drive);
    // The first is for the download that is cancelled.
    drive.readFaults = Array(2).fill({ status: 403, body: "{}" });
    await openLibrary(page, drive);
    await button(page, NAME, "Open").focus();
    await page.keyboard.press("Enter");
    await expect.poll(() => focused(page)).toBe(`Downloading ${NAME}`);
    // A second press does nothing.
    await page.keyboard.press("Enter");
    await page.keyboard.press("Shift+Tab");
    expect(await focused(page)).toBe(`Cancel the download of ${NAME}`);
    await page.keyboard.press("Enter");
    await expect.poll(() => focused(page)).toBe(`Open ${NAME}`);
    // Cancel goes when the download ends.
    await page.keyboard.press("Enter");
    await expect.poll(() => focused(page)).toBe(`Downloading ${NAME}`);
    await page.keyboard.press("Shift+Tab");
    await expect.poll(() => drive.reads.length).toBe(2);
    release();
    await expect(row(page, NAME)).toContainText("Couldn't open it: Google Drive refused the request");
    expect(await focused(page)).toBe(`Open ${NAME}`);
  });

  test("Cancel ends the download, and Open works after that", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, NAME, LONG);
    drive.readDelay = 2_000;
    await openLibrary(page, drive);
    await button(page, NAME, "Open").click();
    await expect(loading(page)).toContainText("Downloading");
    await expect(row(page, NAME).getByRole("button", { name: "45%" })).toBeVisible();
    await expect(loading(page)).toContainText("Downloading 45%");
    await button(page, NAME, /Cancel/).click();
    await expect(button(page, NAME, "Open")).toBeEnabled();
    await expect(loading(page)).toHaveCount(0);
    const asked = drive.reads.length;
    await page.waitForTimeout(3_000);
    expect(drive.reads).toHaveLength(asked);
    await expect(files(page)).toHaveCount(0);
    drive.readDelay = 0;
    await button(page, NAME, "Open").click();
    await isOpen(page, NAME);
  });

  test("Cancel between two tries", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, NAME);
    drive.readFaults = ["lose", "lose"];
    await openLibrary(page, drive);
    await button(page, NAME, "Open").click();
    await expect.poll(() => drive.reads.length).toBe(1);
    await page.waitForTimeout(500);
    await button(page, NAME, /Cancel/).click();
    await page.waitForTimeout(3_000);
    expect(drive.reads).toHaveLength(1);
    await expect(row(page, NAME)).not.toContainText("Couldn't");
  });

  test("the download goes on when the dialog is closed", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, NAME, LONG);
    // Long enough to see each part's percentage on a busy computer.
    drive.readDelay = 2_000;
    await openLibrary(page, drive);
    await button(page, NAME, "Open").click();
    await page.keyboard.press("Escape");
    await expect(dialog(page)).toHaveCount(0);
    await expect(loading(page)).toContainText(NAME);
    await expect(loading(page)).toContainText("Downloading 45%");
    await entryButton(page).click();
    await expect(button(page, NAME, /Cancel/)).toBeVisible();
    await page.keyboard.press("Escape");
    await isOpen(page, NAME);
    await expect(loading(page)).toHaveCount(0);
  });

  test("signing out ends the download", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, NAME, LONG);
    drive.readDelay = 2_000;
    await openLibrary(page, drive);
    await button(page, NAME, "Open").click();
    await expect.poll(() => drive.reads.length).toBe(1);
    await page.keyboard.press("Escape");
    await openSettings(page);
    await page.getByRole("button", { name: "Sign out" }).click();
    await closeSettings(page);
    await expect(loading(page)).toHaveCount(0);
    const asked = drive.reads.length;
    await page.waitForTimeout(4_000);
    expect(drive.reads).toHaveLength(asked);
    await expect(files(page)).toHaveCount(0);
    await expect(entryButton(page)).toHaveCount(0);
  });

  test("another account signs in during the download: nothing is read with its token", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, NAME, LONG);
    drive.readDelay = 1_000;
    await openLibrary(page, drive);
    await button(page, NAME, "Open").click();
    await expect.poll(() => drive.reads.length).toBe(1);
    // In another tab.
    drive.accountId = "99999999999999999999";
    drive.token = "other-token";
    await expect(dialog(page)).toContainText("Sign in to see the recordings", { timeout: 15_000 });
    await expect(page.getByText(`Couldn't open ${NAME}: signed out of Google Drive`)).toBeVisible();
    await expect(rows(page)).toHaveCount(0);
    await expect(loading(page)).toHaveCount(0);
    await page.waitForTimeout(3_000);
    expect(drive.reads.map((r) => r.token)).toEqual(["test-token"]);
    await expect(files(page)).toHaveCount(0);
  });

  test("a recording that is not in Drive any more: a message, and its row goes", async ({ page }) => {
    const drive = new MockDrive();
    const { id } = addRecording(drive, NAME);
    addRecording(drive, OTHER);
    await openLibrary(page, drive);
    await expect(rows(page)).toHaveCount(2);
    drive.files.delete(id);
    await button(page, NAME, "Open").click();
    await expect(page.getByText(`Couldn't open ${NAME}: it is not in Google Drive any more`)).toBeVisible();
    await expect(rows(page)).toHaveCount(1);
    expect(await names(page)).toEqual([OTHER]);
    await expect(loading(page)).toHaveCount(0);
  });

  test("Drive refuses the recording: the row stays", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, NAME);
    drive.readFaults = [{ status: 403, body: "{}" }];
    await openLibrary(page, drive);
    await button(page, NAME, "Open").click();
    await expect(row(page, NAME)).toContainText("Couldn't open it: Google Drive refused the request");
    expect(drive.reads).toHaveLength(1);
    await expect(button(page, NAME, "Open")).toBeEnabled();
  });

  test("a token that has ended: one renewal for all requests, and nobody is signed out", async ({ page }) => {
    const drive = new MockDrive();
    const all = [NAME, OTHER, "batcap_20261207_010203.wav"];
    for (const name of all) addRecording(drive, name);
    await openLibrary(page, drive);
    await expect(rows(page)).toHaveCount(3);
    await page.waitForTimeout(500);
    const asked = drive.tokensAsked;
    drive.token = "second-token";
    drive.tokenDelay = 500;
    await page.evaluate(() => {
      const open = document.querySelectorAll<HTMLButtonElement>('[data-testid="drive-recording"] .find-rec-load');
      open.forEach((b) => b.click());
    });
    await expect(files(page)).toHaveCount(3, { timeout: 30_000 });
    expect(drive.tokensAsked).toBe(asked + 1);
    expect(drive.reads.map((r) => r.token)).toEqual(Array(3).fill("second-token"));
    await entryButton(page).click();
    await expect(rows(page)).toHaveCount(3);
  });
});

test.describe("Recordings in Google Drive: a download that ends while the user does something else", () => {
  /** The app with `here` open, and the dialog closed while `NAME` is downloaded. */
  async function downloading(page: Page, drive: MockDrive, here: Record<string, Buffer>, data = SHORT) {
    addRecording(drive, NAME, data);
    const release = holdReads(drive);
    await mockServer(page, drive);
    await openApp(page);
    await openHere(page, here);
    await entryButton(page).click();
    await button(page, NAME, "Open").click();
    await expect.poll(() => drive.reads.length).toBe(1);
    await closeDialog(page);
    return release;
  }
  const isInList = async (page: Page, count: number) => {
    await expect(files(page)).toHaveCount(count, { timeout: 30_000 });
    await expect(loading(page)).toHaveCount(0);
    await expect(page.getByText(`${NAME} is in the file list`)).toBeVisible();
  };

  test("a label that is being typed stays", async ({ page }) => {
    const drive = new MockDrive();
    const release = await downloading(page, drive, { "a.wav": noiseWav(96_000, 8, 7) });
    await startAnnotation(page, 0.2, 0.4);
    await page.keyboard.type("Rustling ");
    release();
    await isInList(page, 2);
    await page.keyboard.type("near the roost");
    await page.keyboard.press("Enter");
    expect((await snap(page)).currentFile).toBe("a.wav");
    expect((await snap(page)).regions).toHaveLength(1);
    // Its annotations are copied to Drive.
    await expect
      .poll(() => drive.uploads.some((u) => u.content.includes("Rustling near the roost")), { timeout: 30_000 })
      .toBe(true);

    // The file opens with a click, and its row in the dialog says Show.
    await files(page).filter({ hasText: NAME }).click();
    await isOpen(page, NAME);
    await entryButton(page).click();
    await expect(button(page, NAME, "Show")).toBeVisible();
  });

  test("a timeline stays open", async ({ page }) => {
    const drive = new MockDrive();
    const here = { "a.wav": noiseWav(96_000, 2, 7), "b.wav": noiseWav(96_000, 2, 8) };
    const release = await downloading(page, drive, here);
    await page.getByRole("button", { name: "Select", exact: true }).click();
    for (const name of Object.keys(here)) await files(page).filter({ hasText: name }).click();
    await page.getByRole("button", { name: "Create Timeline" }).click();
    const timeline = async () => (await snap(page)).timelineFiles;
    await expect.poll(timeline).toEqual(["a.wav", "b.wav"]);
    release();
    await isInList(page, 3);
    expect(await timeline()).toEqual(["a.wav", "b.wav"]);
    expect((await snap(page)).currentFile).toBeNull();
  });

  test("playback goes on, and a silent recording leaves the gain as it is", async ({ page }) => {
    const drive = new MockDrive();
    const silent = Buffer.concat([SHORT.subarray(0, 44), Buffer.alloc(SHORT.length - 44)]);
    const release = await downloading(page, drive, { "a.wav": noiseWav(96_000, 60, 7) }, silent);
    const gain = async () => {
      const { gainMode, gainDb } = await snap(page);
      return { gainMode, gainDb };
    };
    const before = await gain();
    await page.keyboard.press("Space");
    await expect.poll(async () => (await snap(page)).isPlaying).toBe(true);
    release();
    await isInList(page, 2);
    await page.waitForTimeout(500);
    expect((await snap(page)).isPlaying).toBe(true);
    expect((await snap(page)).currentFile).toBe("a.wav");
    expect(await gain()).toEqual(before);
  });

  test("the dialog that is open again stays open", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, OTHER, noiseWav(48_000, 3));
    const release = await downloading(page, drive, { "a.wav": SHORT });
    await entryButton(page).click();
    await expect(button(page, NAME, /Cancel/)).toBeVisible();
    release();
    await expect(button(page, NAME, "Show")).toBeVisible();
    await page.waitForTimeout(1_000);
    await expect(rows(page)).toHaveCount(2);
    expect((await snap(page)).currentFile).toBe("a.wav");
    // What is opened from it now closes it.
    await button(page, OTHER, "Open").click();
    await isOpen(page, OTHER);
    await expect(dialog(page)).toHaveCount(0);
  });
});

test.describe("Recordings in Google Drive: the desktop app", () => {
  /** The app with a folder for new recordings, where `file` is. */
  async function desktop(page: Page, drive: MockDrive, file: string) {
    await stubApp(page);
    await addGoogleCommands(page, true);
    await page.addInitScript((file) => {
      const w = window as any;
      const other = w.__TAURI_INTERNALS__.invoke;
      w.__TAURI_INTERNALS__.invoke = (cmd: string, args: any) => {
        if (cmd === "recording_folder_get") {
          return Promise.resolve({
            path: "/rec", short_path: "/rec", default_path: "/rec", is_custom: false, unusable_custom: null, music_missing: false,
          });
        }
        if (cmd === "file_size" && args.path !== file) return Promise.reject("No such file");
        return other(cmd, args);
      };
    }, file);
    await openLibrary(page, drive);
  }

  /** The WAV that the fake native side has at every path. */
  async function writtenWav(page: Page) {
    const bytes = await page.evaluate(() => [...(window as any).__writtenWav()]);
    return Buffer.from(bytes);
  }

  test("the copy in the folder for new recordings is opened, not downloaded", async ({ page }) => {
    const drive = new MockDrive();
    const wav = addRecording(drive, NAME);
    const shorter = addRecording(drive, OTHER);
    await desktop(page, drive, `/rec/${NAME}`);
    wav.data = await writtenWav(page);
    shorter.data = noiseWav(96_000, 1);
    await page.keyboard.press("Escape");
    await entryButton(page).click();
    await expect.poll(() => facts(page, NAME)).toContain("0.1 MB");
    await button(page, NAME, "Open").click();
    await isOpen(page, NAME);
    expect(drive.reads).toEqual([]);
    expect((await snap(page)).sampleRate).toBe(48_000);
    // One that is not there is downloaded.
    await entryButton(page).click();
    await expect(button(page, NAME, "Show")).toBeVisible();
    await button(page, OTHER, "Open").click();
    await isOpen(page, OTHER);
    expect(drive.reads).toHaveLength(1);
  });

  test("a file of another size is not the recording", async ({ page }) => {
    const drive = new MockDrive();
    addRecording(drive, NAME);
    await desktop(page, drive, `/rec/${NAME}`);
    await button(page, NAME, "Open").click();
    await isOpen(page, NAME);
    expect(drive.reads).toHaveLength(1);
    expect((await snap(page)).sampleRate).toBe(96_000);
  });
});
