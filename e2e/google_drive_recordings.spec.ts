import { test, expect, type BrowserContext, type Page } from "@playwright/test";
import { resolve } from "node:path";
import { ACCOUNT_ID, MockDrive, addGoogleCommands, mockServer } from "./drive_mock";
import { canBeLeft, comesBack, heldLocks, leaves } from "./page_left";
import { annotate } from "./annotate";
import { closeAndDelete, closed, pressesUndo, undoTime } from "./close_file";
import { NativeUploads, stubApp, systemDefault } from "./native_app";
import { closeSettings, openSettings } from "./settings";

/**
 * Recordings saved to Google Drive (src/cloud/recordings.rs,
 * src/components/recording_uploads.rs), against the mock Drive.
 *
 * The browser tests record Chromium's fake mic. The app tests run with the fake
 * `__TAURI_INTERNALS__` of native_app.ts. What the mock can't show: which headers
 * the real Drive lets a page read, and how long its upload addresses last.
 */

const CHOICE = "oversample_drive_recordings";
const QUEUE = "oversample_drive_recording_queue";
const RECORDS_MS = 1200;

type Snap = { recording: boolean; currentFile: string | null };
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

const heading = (page: Page) => page.locator(".toolbar-badge-row");
const unsaved = (page: Page) => page.locator(".toolbar .badge-fact.unsaved");
const infoRow = (page: Page) => page.getByTestId("info-drive-row");
/** "Cancel" while nothing is wrong, else "Don't upload". */
const dontUpload = (page: Page) => infoRow(page).getByRole("button", { name: /Don't upload|Cancel the upload/ });
/** The Record menu's option, and what is under it. */
const toDrive = (page: Page) => page.getByTestId("rec-to-drive");
const underToDrive = (page: Page) => page.getByTestId("rec-drive");
const CHOSEN = /\bsel\b/;
/** The cloud in the file list's row of recording `name`. */
const cloud = (page: Page, name: string) =>
  page.locator(".file-item", { hasText: name }).locator(".badge-drive");
const uploads = (page: Page) => page.getByTestId("recording-uploads");
const uploadList = (page: Page) => uploads(page).locator(".recording-upload");
const recordSettings = (page: Page) => page.getByTitle(/^Record settings/).first();
const queue = (page: Page) =>
  page.evaluate((key) => JSON.parse(localStorage.getItem(key) ?? "[]") as { name: string; session?: unknown }[], QUEUE);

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

/** Recordings go to Drive: chosen on an earlier visit. */
async function chosenBefore(page: Page) {
  await page.addInitScript(
    ({ key, account }) => {
      if (!sessionStorage.getItem("test_chosen")) {
        sessionStorage.setItem("test_chosen", "1");
        localStorage.setItem(key, JSON.stringify({ account }));
      }
    },
    { key: CHOICE, account: ACCOUNT_ID },
  );
}

async function openApp(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => typeof (window as { __oversample_test?: unknown }).__oversample_test === "function");
}

async function startRecording(page: Page) {
  await page.keyboard.press("r");
  const confirm = page.locator('.modal-dialog button:text-is("Record")').first();
  const systemMic = systemDefault(page);
  await expect
    .poll(
      async () => {
        if (await systemMic.isVisible()) await systemMic.click();
        if (await confirm.isVisible()) await confirm.click();
        return (await snap(page)).recording;
      },
      { timeout: 25_000 },
    )
    .toBe(true);
}

/** Records for about a second. Gives the recording's name. */
async function records(page: Page): Promise<string> {
  await startRecording(page);
  await page.waitForTimeout(RECORDS_MS);
  return stops(page);
}

async function stops(page: Page): Promise<string> {
  await page.keyboard.press("r");
  await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(false);
  await expect.poll(async () => (await snap(page)).currentFile, { timeout: 15_000 }).toMatch(/^(batcap_|2)/);
  return (await snap(page)).currentFile!;
}

/** An option of the Record menu, also with a note about the running recording. */
const option = (page: Page, name: "To file" | "To memory" | "To Google Drive" | "Listen only") =>
  page.locator(".layer-panel-opt", { hasText: name });

/** Chooses an option of the Record menu, and closes the menu. */
async function chooses(page: Page, name: Parameters<typeof option>[1]) {
  await recordSettings(page).click();
  await option(page, name).click();
  await expect(option(page, name)).toHaveClass(CHOSEN);
  await page.keyboard.press("Escape");
  await expect(option(page, name)).toHaveCount(0);
}

/** The menu's second column, by option: where the running recording will be. */
async function notes(page: Page) {
  await recordSettings(page).click();
  await expect(option(page, "Listen only")).toBeVisible();
  await expect(page.getByText("This recording", { exact: true })).toHaveCount((await snap(page)).recording ? 1 : 0);
  const found = await page.locator(".rec-opt").evaluateAll((opts) =>
    opts.map((o) => [o.firstChild!.textContent, o.querySelector(".rec-opt-note")?.textContent ?? ""]));
  await page.keyboard.press("Escape");
  await expect(option(page, "Listen only")).toHaveCount(0);
  return Object.fromEntries(found);
}

async function openInfo(page: Page) {
  const show = page.locator('button[title="Show info panel"]').first();
  if (await show.isVisible()) await show.click();
  await page.locator(".sidebar-tab-dropdown").first().click();
  await page.locator(".sidebar-tab-option", { hasText: /^Info$/ }).first().click();
}

/** Drive has one recording, `name`, in Oversample/recordings, and all of it. */
function hasRecording(drive: MockDrive, name: string) {
  const file = onlyRecording(drive, name);
  const wav = file.data!;
  expect(file.mimeType).toBe("audio/wav");
  expect(wav.toString("latin1", 0, 4)).toBe("RIFF");
  expect(wav.readUInt32LE(4) + 8).toBe(wav.length);
  expect(wav.length).toBeGreaterThan(40_000);
  // The length and the rate, for the list of the recordings in Drive.
  const format = wav.indexOf("fmt ") + 8;
  const rate = wav.readUInt32LE(format + 4);
  const bytesPerSecond = wav.readUInt32LE(format + 8);
  const seconds = wav.readUInt32LE(wav.indexOf("data") + 4) / bytesPerSecond;
  expect(file.appProperties.osRate).toBe(String(rate));
  expect(Number(file.appProperties.osSeconds)).toBeCloseTo(seconds, 2);
}

/** Drive has one recording, `name`, in Oversample/recordings. Gives its file. */
function onlyRecording(drive: MockDrive, name: string) {
  const files = drive.recordings();
  expect(files.map((f) => f.name)).toEqual([name]);
  const folder = drive.files.get(files[0].parents[0])!;
  expect([folder.name, folder.appProperties.osFolder]).toEqual(["recordings", "recordings"]);
  expect(drive.files.get(folder.parents[0])!.name).toBe("Oversample");
  return files[0];
}

const uploaded = (drive: MockDrive) => expect.poll(() => drive.recordings().length, { timeout: 45_000 });

test.describe("Recordings to Google Drive (browser)", () => {
  test("off at the start; turned on in the Record menu, a recording goes to Drive and is saved", async ({ page }) => {
    const drive = new MockDrive();
    await mockServer(page, drive);
    await openApp(page);
    const first = await records(page);
    await expect(unsaved(page)).toBeVisible();
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Not saved");
    await page.waitForTimeout(1_000);
    expect(drive.sessions.size).toBe(0);

    await expect(cloud(page, first)).toHaveCount(0);

    // A recording made before: the button in the heading.
    const save = heading(page).getByRole("button", { name: "Save to Google Drive" });
    await save.click();
    await uploaded(drive).toBe(1);
    hasRecording(drive, first);
    await expect(unsaved(page)).toHaveCount(0);
    await expect(save).toHaveCount(0);
    await expect(cloud(page, first)).toHaveAttribute("title", "Saved to Google Drive");

    await recordSettings(page).click();
    await expect(toDrive(page)).not.toHaveClass(CHOSEN);
    await toDrive(page).click();
    await expect(toDrive(page)).toHaveClass(CHOSEN);
    await expect(page.getByRole("button", { name: "To memory", exact: true })).not.toHaveClass(CHOSEN);
    await page.keyboard.press("Escape");
    await expect(page.getByTitle("Record settings. New recordings are saved to Google Drive.")).toBeVisible();
    const second = await records(page);
    expect(second).not.toBe(first);
    await uploaded(drive).toBe(2);
    await expect(unsaved(page)).toHaveCount(0);
    await expect(heading(page)).not.toContainText("Google Drive");
    await expect(infoRow(page)).toContainText("Saved");
    await expect(infoRow(page).getByRole("link", { name: "View in Drive" })).toHaveAttribute("href", /drive\.google\.com/);
    expect(await page.evaluate((k) => localStorage.getItem(k), CHOICE)).toContain(ACCOUNT_ID);

    await expect(cloud(page, second)).toHaveAttribute("title", "Saved to Google Drive");

    // The checkbox in Settings is the same choice.
    await openSettings(page);
    const setting = page.locator(".drive-settings").getByLabel("Save new recordings");
    await expect(setting).toBeChecked();
    await setting.uncheck();
    await closeSettings(page);
    await expect(recordSettings(page)).toHaveAttribute("title", "Record settings");
    await records(page);
    await expect(unsaved(page)).toBeVisible();
    await page.waitForTimeout(1_000);
    expect(drive.recordings().length).toBe(2);
  });

  test("a recording is sent on from where Drive has it, also after a lost answer", async ({ page }) => {
    const drive = new MockDrive();
    drive.keepPerPart = 40_000;
    drive.putDelay = 500;
    drive.putFaults = [{ status: 503 }];
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    const name = await records(page);
    // The first part gets 503. The next try asks how much Drive has.
    await expect(heading(page)).toContainText(/Uploading to Google Drive \d+%/);
    await expect(unsaved(page)).toHaveCount(0);
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
    expect(drive.puts[1]).toMatch(/^bytes \*\//);
    expect(drive.puts.length).toBeGreaterThan(3);
    expect(drive.sessions.size).toBe(1);

    // The answer to the last part is lost: the file must not go up twice.
    drive.keepPerPart = Infinity;
    drive.putDelay = 0;
    drive.putFaults = ["lose answer"];
    await records(page);
    await uploaded(drive).toBe(2);
    await expect(unsaved(page)).toBeVisible();
    await expect(unsaved(page)).toHaveCount(0, { timeout: 20_000 });
    await page.waitForTimeout(500);
    expect(drive.recordings().length).toBe(2);
    expect(drive.sessions.size).toBe(2);
  });

  test("an upload that Drive has forgotten starts again", async ({ page }) => {
    const drive = new MockDrive();
    drive.keepPerPart = 40_000;
    drive.putFaults = [{ status: 308 }, { status: 404 }];
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    const name = await records(page);
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
    expect(drive.sessions.size).toBe(2);

    // The page gets no answer from a forgotten address (see `putPart`).
    drive.putFaults = ["lose request"];
    drive.keepPerPart = Infinity;
    await records(page);
    await expect.poll(() => drive.sessions.size).toBe(3);
    drive.sessions.delete("u3");
    await uploaded(drive).toBe(2);
    await expect(unsaved(page)).toHaveCount(0);
  });

  test("Drive can't be reached at the start: the recording goes up later, by itself", async ({ page }) => {
    const drive = new MockDrive();
    drive.offline = true;
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    const name = await records(page);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Can't reach Drive");
    drive.offline = false;
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
    await expect(unsaved(page)).toHaveCount(0);
  });

  test("a part that is never answered is sent again after a time limit", async ({ page }) => {
    const drive = new MockDrive();
    drive.offline = true;
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    const name = await records(page);
    await page.clock.install();
    drive.putFaults = ["silent"];
    drive.offline = false;
    await expect.poll(() => drive.puts.length, { timeout: 45_000 }).toBe(1);
    await page.clock.fastForward(590_000);
    await page.waitForTimeout(1_000);
    expect(drive.puts.length).toBe(1);
    await page.clock.fastForward(11_000);
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
    expect(drive.puts[1]).toMatch(/^bytes \*\//);
    expect(drive.sessions.size).toBe(1);
    await expect(unsaved(page)).toHaveCount(0);
  });

  test("a full Drive: the recording is unsaved, and Retry uploads it", async ({ page }) => {
    const drive = new MockDrive();
    drive.full = true;
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    const name = await records(page);
    await expect(page.getByText(`Google Drive is full. ${name} is not uploaded.`)).toBeVisible();
    await expect(unsaved(page)).toHaveText("* File unsaved");
    await expect(page.getByRole("button", { name: "Download", exact: true })).toBeVisible();
    // The Record button and its menu say that new recordings don't go up either.
    await expect(recordSettings(page)).toHaveAttribute("title", /New recordings are not saved to Google Drive now/);
    await recordSettings(page).click();
    await expect(underToDrive(page)).toContainText("Drive is full. Recordings stay in memory.");
    await page.keyboard.press("Escape");
    await openSettings(page);
    await expect(uploadList(page)).toHaveCount(1);
    await expect(uploads(page)).toContainText("1 recording to upload");
    await expect(uploads(page)).toContainText("Drive is full");
    await closeSettings(page);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Drive is full");
    drive.full = false;
    await infoRow(page).getByRole("button", { name: "Retry" }).click();
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
    await expect(unsaved(page)).toHaveCount(0);
    await expect(recordSettings(page)).toHaveAttribute("title", /New recordings are saved to Google Drive/);
  });

  test("a long recording, which is in the browser's storage, goes to Drive", async ({ page }) => {
    const drive = new MockDrive();
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    // Long from 1 s of sound in memory, in pieces of 60,000 bytes.
    await page.evaluate(() => (window as any).__oversample_set_long_recording(200_000, 60_000, 48_000));
    await startRecording(page);
    await page.waitForTimeout(4_000);
    const name = await stops(page);
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
    // All of it: more than 3 s at 4 bytes for each sample.
    expect(drive.recordings()[0].data!.length).toBeGreaterThan(3 * 44_100 * 4);
    await expect(unsaved(page)).toHaveCount(0);
    await expect(cloud(page, name)).toHaveAttribute("title", "Saved to Google Drive");

    // A recording made before: the button in the heading.
    await chooses(page, "To memory");
    await startRecording(page);
    await page.waitForTimeout(3_000);
    const second = await stops(page);
    await expect(unsaved(page)).toBeVisible();
    await heading(page).getByRole("button", { name: "Save to Google Drive" }).click();
    await uploaded(drive).toBe(2);
    expect(drive.recordings().map((f) => f.name)).toContain(second);
    await expect(unsaved(page)).toHaveCount(0);
  });

  /** A long recording with its end in the browser's storage. */
  const recordsLong = async (page: Page) => {
    await page.evaluate(() => (window as any).__oversample_set_long_recording(200_000, 60_000, 48_000));
    await startRecording(page);
    await page.waitForTimeout(3_000);
    const name = await stops(page);
    await expect.poll(async () => (await longFiles(page)).includes("end.json")).toBe(true);
    return name;
  };
  const longFiles = (page: Page) =>
    page.evaluate(async () => {
      const names: string[] = [];
      const walk = async (dir: any) => {
        for await (const handle of dir.values()) {
          // The app can be deleting the folder.
          if (handle.kind === "directory") await walk(handle).catch(() => {});
          else names.push(handle.name);
        }
      };
      await walk(await (await navigator.storage.getDirectory()).getDirectoryHandle("oversample-audio"));
      return names;
    });
  const driveNote = (page: Page) =>
    page.evaluate(async () => {
      let note = null;
      const walk = async (dir: any) => {
        for await (const handle of dir.values()) {
          // The app can be deleting the folder.
          if (handle.kind === "directory") await walk(handle).catch(() => {});
          else if (handle.name === "drive.json")
            // The app can be writing it.
            note = await handle.getFile().then((f: File) => f.text()).then(JSON.parse).catch(() => "being written");
        }
      };
      await walk(await (await navigator.storage.getDirectory()).getDirectoryHandle("oversample-audio"));
      return note as { account?: string | null; upload?: string | null } | null;
    });
  const reloads = async (page: Page) => {
    page.once("dialog", (dialog) => dialog.accept());
    await page.reload();
    await expect(page.locator(".status-toast")).toContainText("Recovered 1 unsaved recording.");
  };

  test("the upload of a long recording goes on after the page is loaded again", async ({ page }) => {
    const drive = new MockDrive();
    drive.putFaults = Array(50).fill({ status: 503 });
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    const name = await recordsLong(page);
    await expect.poll(async () => (await driveNote(page))?.account).toBeTruthy();
    await reloads(page);
    await expect(page.locator(".status-toast")).not.toContainText("Download");
    expect(drive.recordings()).toHaveLength(0);
    drive.putFaults = [];
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
    await expect(unsaved(page)).toHaveCount(0);

    // Drive has it, so it doesn't come back.
    await expect.poll(() => longFiles(page)).not.toContain("recording.json");
    await page.reload();
    await page.waitForTimeout(2_000);
    await expect(page.locator(".file-item")).toHaveCount(0);
  });

  test("a long recording whose upload was cancelled is not uploaded after a reload", async ({ page }) => {
    const drive = new MockDrive();
    drive.putFaults = Array(50).fill({ status: 503 });
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    await recordsLong(page);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Can't reach Drive", { timeout: 15_000 });
    await dontUpload(page).click();
    await expect.poll(async () => (await driveNote(page))?.account).toBeNull();
    drive.putFaults = [];
    await reloads(page);
    await expect(page.locator(".status-toast")).toContainText("Download it to keep it.");
    await page.waitForTimeout(3_000);
    expect(drive.recordings()).toHaveLength(0);
    await expect(unsaved(page)).toBeVisible();
  });

  test("Close all leaves a recovered recording that is on its way to Drive", async ({ page }) => {
    const drive = new MockDrive();
    drive.putFaults = Array(50).fill({ status: 503 });
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    const ends = async () => (await longFiles(page)).filter((name) => name === "end.json").length;
    const name = await records(page);
    await expect.poll(async () => (await driveNote(page))?.account).toBeTruthy();
    await chooses(page, "To memory");
    await records(page);
    await expect.poll(ends).toBe(2);
    await records(page);
    await expect.poll(ends).toBe(3);
    page.once("dialog", (dialog) => dialog.accept());
    await page.reload();
    await expect(page.locator(".file-item")).toHaveCount(3);

    await expect(page.locator(".recovered-bar")).toContainText("2 recovered recordings");
    await page.getByRole("button", { name: "Close all" }).click();
    const question = page.getByRole("dialog", { name: "Close 2 recovered recordings?" });
    await expect(question).not.toContainText(name);
    await question.getByRole("button", { name: "Close and delete" }).click();
    await expect(page.locator(".file-item")).toHaveCount(1);
    drive.putFaults = [];
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
    await expect(unsaved(page)).toHaveCount(0);
  });

  test("a long recording that was cut off goes to Drive, as chosen when it was made", async ({ page }) => {
    const drive = new MockDrive();
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    await page.evaluate(() => (window as any).__oversample_set_long_recording(200_000, 60_000, 48_000));
    await startRecording(page);
    await page.waitForTimeout(4_000);
    await reloads(page);
    await expect(page.locator(".status-toast")).toContainText("Its last seconds may be missing.");
    await expect(page.locator(".status-toast")).not.toContainText("Download");
    await uploaded(drive).toBe(1);
    expect(drive.recordings()[0].data!.length).toBeGreaterThan(2 * 44_100 * 4);
    await expect(unsaved(page)).toHaveCount(0);
  });

  test("the upload of a recording in memory goes on after the page is loaded again", async ({ page }) => {
    const drive = new MockDrive();
    drive.putFaults = Array(50).fill({ status: 503 });
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    const name = await records(page);
    await expect.poll(async () => (await longFiles(page)).includes("end.json")).toBe(true);
    // The account is also in the recording's end, so the page can close at any time.
    await reloads(page);
    await expect(page.locator(".status-toast")).not.toContainText("Download");
    expect(drive.recordings()).toHaveLength(0);
    drive.putFaults = [];
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
    await expect(unsaved(page)).toHaveCount(0);
    await expect.poll(() => longFiles(page)).not.toContain("recording.json");

    // One that is saved while the page is open leaves nothing.
    await records(page);
    await uploaded(drive).toBe(2);
    await expect(unsaved(page)).toHaveCount(0);
    await expect.poll(async () => (await longFiles(page)).filter((n) => n === "end.bin").length).toBeLessThan(2);
  });

  /** Files of recording `name` in Drive, also those in its trash. */
  const copies = (drive: MockDrive, name: string) => [...drive.files.values()].filter((f) => f.name === name).length;

  for (const [what, record] of [
    ["in memory", records],
    ["long", (page: Page) => recordsLong(page)],
  ] as const) {
    test(`a recording ${what} that Drive had just got when the tab was closed is not uploaded again`, async ({ page }) => {
      const drive = new MockDrive();
      // Drive has it, and the page never hears of it.
      drive.putFaults = ["lose answer", ...Array(50).fill({ status: 503 })];
      await chosenBefore(page);
      await mockServer(page, drive);
      await openApp(page);
      const name = await record(page);
      await expect.poll(() => copies(drive, name)).toBe(1);
      await expect(unsaved(page)).toBeVisible();
      await reloads(page);
      drive.putFaults = [];
      await expect(unsaved(page)).toHaveCount(0);
      await expect.poll(() => longFiles(page)).not.toContain("recording.json");
      hasRecording(drive, name);
      expect(copies(drive, name)).toBe(1);
      expect(drive.sessions.size).toBe(1);
    });
  }

  for (const what of [
    "does not replace the whole one in Drive",
    "leaves the whole one in Drive after Don't upload",
    "leaves the whole one in Drive after Don't upload while Drive is asked for it",
  ]) {
    test(`a recording that came back without some of its sound ${what}`, async ({ page }) => {
      const drive = new MockDrive();
      drive.putFaults = ["lose answer", ...Array(50).fill({ status: 503 })];
      await chosenBefore(page);
      await mockServer(page, drive);
      await openApp(page);
      const name = await recordsLong(page);
      await expect.poll(() => copies(drive, name)).toBe(1);
      const { id, data } = onlyRecording(drive, name);
      let answers = () => {};
      if (what.endsWith("asked for it")) {
        const answered = new Promise<void>((is) => (answers = is));
        await page.route(/googleapis.*osUpload/, async (route) => {
          await answered;
          await route.fallback();
        });
      } else if (what.endsWith("Don't upload")) drive.accountKnown = new Promise(() => {});
      // As if the browser could not store this piece.
      await page.evaluate(async () => {
        const walk = async (dir: any) => {
          for await (const handle of dir.values()) {
            if (handle.kind === "directory") await walk(handle);
            else if (handle.name === "recording-0.pcm") await dir.removeEntry(handle.name);
          }
        };
        await walk(await (await navigator.storage.getDirectory()).getDirectoryHandle("oversample-audio"));
      });
      await reloads(page);
      await expect(page.locator(".status-toast")).toContainText("s of sound is missing.");
      if (what.includes("Don't upload")) {
        await openInfo(page);
        if (what.endsWith("asked for it")) await expect(infoRow(page)).toContainText("Uploading");
        await dontUpload(page).click();
        answers();
        await page.waitForTimeout(6_000);
        await expect(unsaved(page)).toBeVisible();
      } else {
        drive.putFaults = [];
        await expect(unsaved(page)).toHaveCount(0);
      }
      expect(copies(drive, name)).toBe(1);
      const kept = onlyRecording(drive, name);
      expect([kept.id, kept.data!.length]).toEqual([id, data!.length]);
    });
  }

  /** Makes a recording whose upload does not end, and leaves the page as in Safari, where
   * it stands still until `returns`. */
  async function leftWithUpload(page: Page, drive: MockDrive) {
    await chosenBefore(page);
    await canBeLeft(page);
    await mockServer(page, drive);
    await openApp(page);
    const name = await records(page);
    await expect.poll(async () => (await driveNote(page))?.account).toBe(ACCOUNT_ID);
    let away = false;
    await page.route("https://www.googleapis.com/**", (route) => (away ? route.abort() : route.fallback()));
    return {
      name,
      leave: async () => {
        away = true;
        await leaves(page);
      },
      returns: async () => {
        away = false;
        await comesBack(page);
        await page.bringToFront();
      },
    };
  }
  /** Another tab, which has taken over the recording. */
  async function takesOver(context: BrowserContext, drive: MockDrive) {
    const other = await context.newPage();
    await mockServer(other, drive);
    await openApp(other);
    await expect(other.locator(".status-toast")).toContainText("Recovered 1 unsaved recording.");
    return other;
  }
  const closesTab = async (other: Page, page: Page) => {
    await other.close();
    // The browser releases its lock a little later.
    await expect.poll(() => heldLocks(page)).toEqual([]);
  };
  const failing = () => Array(100).fill({ status: 503 });

  for (const [what, started] of [
    ["had begun", true],
    ["had not begun", false],
  ] as const) {
    test(`after Back, a recording that another tab has uploaded is not uploaded again: the upload ${what}`, async ({ page, context }) => {
      test.setTimeout(150_000);
      const drive = new MockDrive();
      if (started) drive.putFaults = failing();
      else drive.failFolderSearch = true;
      const { name, leave, returns } = await leftWithUpload(page, drive);
      if (started) await expect.poll(() => drive.puts.length).toBeGreaterThan(0);
      expect(drive.sessions.size).toBe(started ? 1 : 0);
      await leave();
      drive.putFaults = [];
      drive.failFolderSearch = false;
      const other = await takesOver(context, drive);
      await uploaded(drive).toBe(1);
      await expect(unsaved(other)).toHaveCount(0);
      const { id } = onlyRecording(drive, name);
      await closesTab(other, page);
      await returns();
      await expect(unsaved(page)).toHaveCount(0, { timeout: 60_000 });
      expect(onlyRecording(drive, name).id).toBe(id);
      expect(copies(drive, name)).toBe(1);
    });
  }

  test("after Back, a page leaves the upload to the tab that has the recording, until that tab closes", async ({ page, context }) => {
    test.setTimeout(150_000);
    const drive = new MockDrive();
    drive.putFaults = failing();
    const { name, leave, returns } = await leftWithUpload(page, drive);
    await leave();
    const other = await takesOver(context, drive);
    await returns();
    await expect(page.locator(".toolbar-badge-row")).toContainText("Waiting to upload");
    await expect(heading(page).getByRole("button", { name: "Save to Google Drive" })).toHaveCount(0);
    // Only the other tab sends something now.
    await other.route("https://www.googleapis.com/**", (route) => route.abort());
    await page.waitForTimeout(3_000);
    const before = drive.puts.length;
    drive.putFaults = [];
    await page.waitForTimeout(12_000);
    expect(drive.puts.length).toBe(before);
    expect(copies(drive, name)).toBe(0);
    // It closes before its upload has ended.
    await other.close({ runBeforeUnload: false });
    await uploaded(drive).toBe(1);
    await expect(unsaved(page)).toHaveCount(0);
    hasRecording(drive, name);
    expect(copies(drive, name)).toBe(1);
  });

  test("after Back, a recording whose upload was cancelled in another tab is not uploaded", async ({ page, context }) => {
    test.setTimeout(150_000);
    const drive = new MockDrive();
    drive.putFaults = failing();
    const { leave, returns } = await leftWithUpload(page, drive);
    await leave();
    const other = await takesOver(context, drive);
    await openInfo(other);
    await dontUpload(other).click();
    await expect.poll(() => driveNote(other)).toEqual({ account: null, upload: null });
    await closesTab(other, page);
    drive.putFaults = [];
    await returns();
    await expect(heading(page).getByRole("button", { name: "Save to Google Drive" })).toBeVisible();
    await page.waitForTimeout(6_000);
    expect(drive.recordings()).toHaveLength(0);
    await expect(unsaved(page)).toBeVisible();
  });

  test("after Back, an upload that another tab cancelled and began again is not made twice", async ({ page, context }) => {
    test.setTimeout(150_000);
    const drive = new MockDrive();
    drive.putFaults = failing();
    const { name, leave, returns } = await leftWithUpload(page, drive);
    await leave();
    const other = await takesOver(context, drive);
    await openInfo(other);
    await dontUpload(other).click();
    await heading(other).getByRole("button", { name: "Save to Google Drive" }).click();
    drive.putFaults = [];
    await uploaded(drive).toBe(1);
    await expect(unsaved(other)).toHaveCount(0);
    await closesTab(other, page);
    await returns();
    await expect(unsaved(page)).toHaveCount(0, { timeout: 60_000 });
    expect(copies(drive, name)).toBe(1);
  });

  test("after Back, an upload that was cancelled in another tab after a download is not made", async ({ page, context }) => {
    test.setTimeout(150_000);
    const drive = new MockDrive();
    drive.putFaults = failing();
    const { leave, returns } = await leftWithUpload(page, drive);
    await leave();
    const other = await takesOver(context, drive);
    const download = other.waitForEvent("download");
    await heading(other).getByRole("button", { name: "Download" }).click();
    await download;
    await expect.poll(() => longFiles(other)).not.toContain("recording.json");
    await openInfo(other);
    await dontUpload(other).click();
    await expect.poll(() => driveNote(other)).toEqual({ account: null, upload: null });
    await closesTab(other, page);
    drive.putFaults = [];
    await returns();
    await expect(heading(page).getByRole("button", { name: "Save to Google Drive" })).toBeVisible();
    await page.waitForTimeout(6_000);
    expect(drive.recordings()).toHaveLength(0);
  });

  test("Don't upload is kept when another tab has the recording", async ({ page, context }) => {
    test.setTimeout(150_000);
    const drive = new MockDrive();
    drive.putFaults = failing();
    const { leave, returns } = await leftWithUpload(page, drive);
    await leave();
    const other = await takesOver(context, drive);
    await returns();
    await openInfo(page);
    await dontUpload(page).click();
    await expect.poll(async () => (await driveNote(page))?.account).toBe(ACCOUNT_ID);
    await other.close();
    await expect.poll(() => driveNote(page), { timeout: 15_000 }).toEqual({ account: null, upload: null });
    drive.putFaults = [];
    await reloads(page);
    await page.waitForTimeout(4_000);
    expect(drive.recordings()).toHaveLength(0);
    await expect(unsaved(page)).toBeVisible();
  });

  test("Save to Google Drive waits while another tab has the recording", async ({ page, context }) => {
    test.setTimeout(150_000);
    const drive = new MockDrive();
    drive.putFaults = failing();
    const { name, leave, returns } = await leftWithUpload(page, drive);
    await openInfo(page);
    await dontUpload(page).click();
    await expect.poll(() => driveNote(page)).toEqual({ account: null, upload: null });
    drive.putFaults = [];
    await leave();
    const other = await takesOver(context, drive);
    await returns();
    await heading(page).getByRole("button", { name: "Save to Google Drive" }).click();
    await expect(heading(page)).toContainText("Waiting to upload");
    await page.waitForTimeout(4_000);
    expect(drive.recordings()).toHaveLength(0);
    await other.close();
    await uploaded(drive).toBe(1);
    await expect(unsaved(page)).toHaveCount(0);
    hasRecording(drive, name);
  });

  test("after Back, an upload still waits for the account to be known", async ({ page, context }) => {
    test.setTimeout(150_000);
    const drive = new MockDrive();
    let known = () => {};
    drive.accountKnown = new Promise((r) => (known = r));
    await canBeLeft(page);
    await mockServer(page, drive);
    await openApp(page);
    const name = await records(page);
    await heading(page).getByRole("button", { name: "Save to Google Drive" }).click();
    const waits = async () => {
      const note = await driveNote(page);
      return note?.account === null && !!note.upload;
    };
    await expect.poll(waits).toBe(true);
    await leaves(page);
    const other = await takesOver(context, drive);
    await other.waitForTimeout(1_000);
    expect(await waits()).toBe(true);
    await closesTab(other, page);
    await comesBack(page);
    await page.bringToFront();
    known();
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
  });

  test("after Back, an upload goes on from where Drive has it", async ({ page }) => {
    const drive = new MockDrive();
    drive.keepPerPart = 100_000;
    drive.putFaults = [undefined as never, ...failing()];
    const { name, leave, returns } = await leftWithUpload(page, drive);
    await expect.poll(() => drive.puts.length).toBeGreaterThan(1);
    await leave();
    await page.waitForTimeout(500);
    drive.keepPerPart = Infinity;
    drive.putFaults = [];
    const before = drive.puts.length;
    await returns();
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
    expect(drive.sessions.size).toBe(1);
    expect(drive.puts.slice(before).filter((range) => range.startsWith("bytes 0-"))).toEqual([]);
  });

  test("an upload queued before the account is known goes on after a reload", async ({ page }) => {
    const drive = new MockDrive();
    let known = () => {};
    drive.accountKnown = new Promise((r) => (known = r));
    drive.putFaults = Array(50).fill({ status: 503 });
    await mockServer(page, drive);
    await openApp(page);
    await recordsLong(page);
    await heading(page).getByRole("button", { name: "Save to Google Drive" }).click();
    await expect.poll(async () => (await driveNote(page))?.account).toBeNull();
    known();
    await expect.poll(async () => (await driveNote(page))?.account).toBe(ACCOUNT_ID);
    await reloads(page);
    drive.putFaults = [];
    await uploaded(drive).toBe(1);
  });

  test("a long recording made with To memory is not uploaded when Drive is chosen later", async ({ page }) => {
    const drive = new MockDrive();
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    await chooses(page, "To memory");
    const name = await recordsLong(page);
    await chooses(page, "To Google Drive");
    await reloads(page);
    await page.waitForTimeout(3_000);
    expect(drive.recordings()).toHaveLength(0);
    // The button in the heading still can.
    await heading(page).getByRole("button", { name: "Save to Google Drive" }).click();
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
  });

  test("closing the recording, or Cancel, ends its upload", async ({ page }) => {
    const drive = new MockDrive();
    drive.putFaults = Array(50).fill({ status: 503 });
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    await records(page);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Can't reach Drive", { timeout: 15_000 });
    await expect(unsaved(page)).toBeVisible();
    await dontUpload(page).click();
    await expect(infoRow(page).getByRole("button", { name: "Save to Google Drive" })).toBeVisible();
    await records(page);
    await openSettings(page);
    await expect(uploadList(page)).toHaveCount(1);
    await closeSettings(page);
    await undoTime(page, 1_000);
    await page.locator(".file-item.active .file-item-close").first().click();
    await expect(page.getByText("It is not in Google Drive yet. Closing stops the upload and deletes it.")).toBeVisible();
    await closeAndDelete(page);
    await openSettings(page);
    await expect(uploadList(page)).toHaveCount(0);
    drive.putFaults = [];
    await page.waitForTimeout(6_000);
    expect(drive.recordings()).toEqual([]);
  });

  test("an upload waits while Undo can bring the recording back, and then goes on", async ({ page }) => {
    const drive = new MockDrive();
    drive.putFaults = Array(50).fill({ status: 503 });
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    const name = await records(page);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Can't reach Drive", { timeout: 15_000 });
    await page.locator(".file-item.active .file-item-close").first().click();
    await closeAndDelete(page);
    await expect(closed(page)).toHaveCount(1);
    drive.putFaults = [];
    await page.waitForTimeout(6_000);
    expect(drive.recordings()).toEqual([]);
    await pressesUndo(page);
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
    await expect(unsaved(page)).toHaveCount(0);
  });

  test("a running recording can't be saved to Drive", async ({ page }) => {
    const drive = new MockDrive();
    await mockServer(page, drive);
    await openApp(page);
    await records(page);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Not saved");
    await startRecording(page);
    await expect(infoRow(page)).toHaveCount(0);
    await page.waitForTimeout(RECORDS_MS);
    await expect(infoRow(page)).toHaveCount(0);
    await page.keyboard.press("r");
    await expect(infoRow(page)).toContainText("Not saved", { timeout: 15_000 });
  });

  test("the option chosen when a recording stops is used for that recording", async ({ page }) => {
    const drive = new MockDrive();
    await mockServer(page, drive);
    await openApp(page);
    expect(await notes(page)).toEqual({ "To file": "", "To memory": "", "To Google Drive": "", "Listen only": "" });

    await startRecording(page);
    expect(await notes(page)).toEqual({
      "To file": "", "To memory": "Memory only", "To Google Drive": "Drive", "Listen only": "Stops",
    });
    await chooses(page, "To Google Drive");
    await page.waitForTimeout(RECORDS_MS);
    const first = await stops(page);
    await uploaded(drive).toBe(1);
    hasRecording(drive, first);
    await expect(unsaved(page)).toHaveCount(0);

    // Drive when it starts, memory when it stops.
    await startRecording(page);
    await chooses(page, "To memory");
    await page.waitForTimeout(RECORDS_MS);
    const second = await stops(page);
    await expect(unsaved(page)).toBeVisible();
    await page.waitForTimeout(1_000);
    expect(drive.recordings().map((f) => f.name)).toEqual([first]);
    await expect(cloud(page, second)).toHaveCount(0);

    // "Listen only" stops the recording. It was for Drive until then.
    await chooses(page, "To Google Drive");
    await startRecording(page);
    await page.waitForTimeout(RECORDS_MS);
    await recordSettings(page).click();
    await option(page, "Listen only").click();
    await expect.poll(async () => (await snap(page)).recording).toBe(false);
    await uploaded(drive).toBe(2);
  });

  test("the file list shows how far each recording is: uploading, saved, not uploaded", async ({ page }) => {
    await chosenBefore(page);
    const drive = new MockDrive();
    drive.keepPerPart = 30_000;
    drive.putDelay = 400;
    await mockServer(page, drive);
    await openApp(page);
    const first = await records(page);
    await expect(cloud(page, first)).toHaveAttribute("title", /Uploading/, { timeout: 15_000 });
    drive.keepPerPart = Infinity;
    await expect(cloud(page, first)).toHaveAttribute("title", "Saved to Google Drive", { timeout: 45_000 });
    drive.full = true;
    const second = await records(page);
    await expect(cloud(page, second)).toHaveAttribute("title", /Drive is full/, { timeout: 15_000 });
    await expect(cloud(page, first)).toHaveAttribute("title", "Saved to Google Drive");
    // The heading's button tries again.
    drive.full = false;
    await heading(page).getByRole("button", { name: "Save to Google Drive" }).click();
    await expect(cloud(page, second)).toHaveAttribute("title", "Saved to Google Drive", { timeout: 45_000 });
    await expect(heading(page).getByRole("button", { name: "Save to Google Drive" })).toHaveCount(0);
    expect(drive.recordings()).toHaveLength(2);
  });

  test("the heading's Save to Google Drive is only there when it works", async ({ page }) => {
    const drive = new MockDrive();
    drive.signedIn = false;
    await mockServer(page, drive);
    await openApp(page);
    await records(page);
    const save = page.locator(".toolbar").getByRole("button", { name: "Save to Google Drive" });
    await expect(unsaved(page)).toBeVisible();
    await expect(save).toHaveCount(0);
    drive.signedIn = true;
    await openApp(page);
    await startRecording(page);
    await expect(save).toHaveCount(0);
    await page.waitForTimeout(RECORDS_MS);
    await stops(page);
    await expect(save).toBeVisible();

    // On a phone it is in the "…" menu.
    await page.setViewportSize({ width: 375, height: 812 });
    await expect(save).toBeHidden();
    await page.locator(".toolbar-overflow-btn").click();
    await page.locator(".toolbar-overflow-menu").getByRole("button", { name: "Save to Google Drive" }).click();
    await uploaded(drive).toBe(1);
  });

  test("Cancel while the last part is sent leaves no file in Drive", async ({ page }) => {
    const drive = new MockDrive();
    drive.putDelay = 2_000;
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    await records(page);
    await openInfo(page);
    await expect.poll(() => drive.puts.length).toBe(1);
    await infoRow(page).getByRole("button", { name: /Cancel/ }).click();
    await expect(infoRow(page)).toContainText("Not saved");
    // Drive has got all of it by then.
    await expect.poll(() => drive.sessions.get("u1")!.file, { timeout: 10_000 }).toBeTruthy();
    await expect.poll(() => drive.recordings().length, { timeout: 10_000 }).toBe(0);
    await expect(unsaved(page)).toBeVisible();
  });

  test("the recordings folder is in Drive's trash: the next recording gets a new one", async ({ page }) => {
    const drive = new MockDrive();
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    await records(page);
    await uploaded(drive).toBe(1);
    await expect(unsaved(page)).toHaveCount(0);
    for (const f of drive.files.values()) if (f.name === "Oversample") f.trashed = true;
    expect(drive.recordings().length).toBe(0);
    const name = await records(page);
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
    await expect(unsaved(page)).toHaveCount(0);
  });

  test("Drive hides the Oversample folder: recordings wait until it is back", async ({ page }) => {
    const drive = new MockDrive();
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    await records(page);
    await annotate(page, 0.2, 0.4);
    await expect.poll(() => drive.uploads.length, { timeout: 20_000 }).toBe(1);
    await uploaded(drive).toBe(1);
    const setTrashed = (trashed: boolean) => {
      for (const f of drive.files.values()) if (f.name === "Oversample") f.trashed = trashed;
    };
    const compare = () => page.evaluate(() => window.dispatchEvent(new Event("online")));
    setTrashed(true);
    await compare();
    await openInfo(page);
    await openSettings(page);
    await expect(page.locator(".drive-settings")).toContainText("Can't find the Oversample folder", { timeout: 15_000 });
    await closeSettings(page);
    const files = drive.files.size;
    await records(page);
    await expect(infoRow(page)).toContainText("Can't find the Oversample folder");
    await page.waitForTimeout(2_000);
    expect(drive.files.size).toBe(files);
    setTrashed(false);
    await compare();
    await uploaded(drive).toBe(2);
    await expect(unsaved(page)).toHaveCount(0);
  });

  test("the folder search fails at the start, but not the annotation check: the recording still goes up", async ({ page }) => {
    const drive = new MockDrive();
    drive.failFolderSearch = true;
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    const name = await records(page);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Can't reach Drive");
    // The annotation check of the new file ends well meanwhile.
    await page.waitForTimeout(3_000);
    drive.failFolderSearch = false;
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
  });

  test("signed in, but Drive can't be reached: Save and the switch still work", async ({ page }) => {
    const drive = new MockDrive();
    drive.offline = true;
    await mockServer(page, drive);
    await openApp(page);
    const first = await records(page);
    await openInfo(page);
    await infoRow(page).getByRole("button", { name: "Save to Google Drive" }).click();
    await expect(infoRow(page)).toContainText("Can't reach Drive");
    await recordSettings(page).click();
    await toDrive(page).click();
    await expect(toDrive(page)).toHaveClass(CHOSEN);
    await page.keyboard.press("Escape");
    const second = await records(page);
    await expect(infoRow(page)).toContainText("Can't reach Drive");
    drive.offline = false;
    await uploaded(drive).toBe(2);
    expect(drive.recordings().map((f) => f.name)).toEqual([first, second]);
    expect(await page.evaluate((k) => localStorage.getItem(k), CHOICE)).toContain(ACCOUNT_ID);
  });

  test("the server does not answer at the start: the sign-in is found later", async ({ page }) => {
    const drive = new MockDrive();
    drive.statusFaults = 1;
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    const name = await records(page);
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
    await openSettings(page);
    await expect(page.locator(".drive-settings")).toBeVisible();
  });

  test("another account signed in in another tab: nothing goes to its Drive", async ({ page }) => {
    const drive = new MockDrive();
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    await records(page);
    await uploaded(drive).toBe(1);
    await expect(unsaved(page)).toHaveCount(0);
    drive.accountId = "09876543210987654321";
    drive.token = "token-of-the-other-account";
    await records(page);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Not signed in", { timeout: 15_000 });
    await expect(unsaved(page)).toBeVisible();
    await page.waitForTimeout(2_000);
    expect(drive.recordings().length).toBe(1);
    expect(drive.sessions.size).toBe(1);
  });

  test("signing out ends the choice, and the same account brings it back", async ({ page }) => {
    const drive = new MockDrive();
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    await openSettings(page);
    const setting = page.locator(".drive-settings").getByLabel("Save new recordings");
    await expect(setting).toBeChecked();
    await page.locator(".drive-settings").getByRole("button", { name: "Sign out" }).click();
    await closeSettings(page);
    await records(page);
    await page.waitForTimeout(500);
    expect(drive.sessions.size).toBe(0);
    await recordSettings(page).click();
    await expect(toDrive(page)).not.toHaveClass(CHOSEN);
    await expect(toDrive(page)).toContainText("Sign in");
    drive.signedIn = true;
    await page.reload();
    await openSettings(page);
    await expect(setting).toBeChecked();
  });

  test("Drive was full: the heading and the Record menu follow the account and the last upload", async ({ page }) => {
    const drive = new MockDrive();
    drive.full = true;
    await chosenBefore(page);
    await mockServer(page, drive);
    await openApp(page);
    const save = heading(page).getByRole("button", { name: "Save to Google Drive" });
    const first = await records(page);
    await expect(cloud(page, first)).toHaveAttribute("title", /Drive is full/, { timeout: 15_000 });
    await expect(save).toBeVisible();

    // Space again: the next recording goes up, and the first one waits for Retry.
    drive.full = false;
    await records(page);
    await uploaded(drive).toBe(1);
    await expect(recordSettings(page)).toHaveAttribute("title", /New recordings are saved to Google Drive/);
    await expect(cloud(page, first)).toHaveAttribute("title", /Drive is full/);

    // Another account: it is not that account's recording.
    await page.locator(".file-item", { hasText: first }).click();
    await expect(save).toBeVisible();
    await openSettings(page);
    await page.locator(".drive-settings").getByRole("button", { name: "Sign out" }).click();
    await closeSettings(page);
    drive.accountId = "09876543210987654321";
    await recordSettings(page).click();
    await toDrive(page).click();
    drive.signedIn = true;
    await expect(toDrive(page)).toHaveClass(CHOSEN, { timeout: 15_000 });
    await expect(underToDrive(page)).toHaveText("");
    await page.keyboard.press("Escape");
    await expect(cloud(page, first)).toHaveAttribute("title", /For another account/);
    await expect(save).toHaveCount(0);
  });

  test("a sign-in that takes longer than 5 minutes still chooses Google Drive", async ({ page }) => {
    await page.addInitScript(() => {
      const w = window as any;
      const now = Date.now.bind(Date);
      w.__later = 0;
      Date.now = () => now() + w.__later;
    });
    const drive = new MockDrive();
    drive.signedIn = false;
    await mockServer(page, drive);
    await openApp(page);
    await recordSettings(page).click();
    await toDrive(page).click();
    await expect(toDrive(page)).toContainText("Signing in");
    await page.evaluate(() => { (window as any).__later = 6 * 60_000; });
    await expect(toDrive(page)).toContainText("Sign in");
    await page.waitForTimeout(1_500);
    drive.signedIn = true;
    await page.evaluate(() => { window.dispatchEvent(new Event("focus")); });
    await expect(toDrive(page)).toHaveClass(CHOSEN);
  });

  test("on mobile data an upload waits for Wi-Fi", async ({ page }) => {
    const drive = new MockDrive();
    await chosenBefore(page);
    await page.addInitScript(() => {
      const connection = Object.assign(new EventTarget(), { type: "cellular" });
      Object.defineProperty(navigator, "connection", { value: connection, configurable: true });
    });
    await mockServer(page, drive);
    await openApp(page);
    const name = await records(page);
    await expect(heading(page)).toContainText("Waiting for Wi-Fi to upload to Google Drive");
    await openSettings(page);
    await expect(uploads(page)).toContainText("Waiting for Wi-Fi");
    expect(drive.sessions.size).toBe(0);
    await page.evaluate(() => {
      const c = (navigator as unknown as { connection: EventTarget & { type: string } }).connection;
      c.type = "wifi";
      c.dispatchEvent(new Event("change"));
    });
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);

    await page.evaluate(() => {
      const c = (navigator as unknown as { connection: EventTarget & { type: string } }).connection;
      c.type = "cellular";
      c.dispatchEvent(new Event("change"));
    });
    await page.getByLabel("Upload recordings on mobile data").check();
    await closeSettings(page);
    await records(page);
    await uploaded(drive).toBe(2);
  });
});

test.describe("Recordings to Google Drive (desktop app)", () => {
  /** The app with mics and Google sign-in, saving "To file". */
  async function app(page: Page, drive: MockDrive, signedIn = true) {
    await page.addInitScript(() => {
      const frames = sessionStorage.getItem("test_frames");
      if (frames) (window as any).__startFrames = Number(frames);
    });
    await stubApp(page);
    await addGoogleCommands(page, signedIn);
    await page.addInitScript(() => {
      (window as any).__toFile = true;
      (window as any).__exactWav = true;
    });
    await mockServer(page, drive);
    await openApp(page);
  }

  test("signing in from the Record menu turns it on, and a saved file goes to Drive", async ({ page }) => {
    const drive = new MockDrive();
    await app(page, drive, false);
    await recordSettings(page).click();
    await toDrive(page).click();
    await expect(toDrive(page)).toHaveClass(CHOSEN);
    await page.keyboard.press("Escape");
    await records(page);
    await uploaded(drive).toBe(1);
    hasRecording(drive, "batcap_saved.wav");
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Saved");
    expect(await queue(page)).toEqual([]);
    await openSettings(page);
    await expect(page.locator(".drive-settings")).toContainText("Not available on desktop yet");
    // Only the recording and its folders were made.
    expect(drive.files.size).toBe(3);
  });

  test("a recording that is written to a file stays in it when the option changes", async ({ page }) => {
    const drive = new MockDrive();
    await app(page, drive);
    // File, then Drive: both.
    await startRecording(page);
    expect(await notes(page)).toEqual({
      "To file": "File only", "To memory": "File only", "To Google Drive": "File and Drive", "Listen only": "Stops",
    });
    await chooses(page, "To Google Drive");
    await page.waitForTimeout(RECORDS_MS);
    await stops(page);
    await uploaded(drive).toBe(1);
    await expect(unsaved(page)).toHaveCount(0);

    // Drive, then memory: the file, and no upload.
    await startRecording(page);
    await chooses(page, "To memory");
    expect(await notes(page)).toMatchObject({ "To memory": "File only" });
    await page.waitForTimeout(RECORDS_MS);
    await stops(page);
    await expect(unsaved(page)).toHaveCount(0);
    await page.waitForTimeout(1_000);
    expect(drive.recordings()).toHaveLength(1);
  });

  for (const [from, to, copies] of [["To Google Drive", "To file", 1], ["To file", "To Google Drive", 0]] as const) {
    test(`"${to}" chosen while a "${from}" recording is saved does not change that recording`, async ({ page }) => {
      const drive = new MockDrive();
      await app(page, drive);
      await chooses(page, from);
      await startRecording(page);
      await page.evaluate(() => {
        const w = window as any;
        w.__saveEnds = new Promise((r) => { w.__endSave = r; });
      });
      await page.waitForTimeout(RECORDS_MS);
      await page.keyboard.press("r");
      await expect.poll(async () => (await snap(page)).recording).toBe(false);
      await chooses(page, to);
      await page.evaluate(() => (window as any).__endSave());
      await expect.poll(async () => (await snap(page)).currentFile, { timeout: 15_000 }).toBe("batcap_saved.wav");
      if (copies) await uploaded(drive).toBe(copies);
      await page.waitForTimeout(1_500);
      expect(drive.recordings()).toHaveLength(copies);
    });
  }

  test("a recording in memory gets a file and goes to Drive when that is chosen before it stops", async ({ page }) => {
    const drive = new MockDrive();
    await app(page, drive);
    await page.evaluate(() => { (window as any).__toFile = false; });
    const saved = () => page.evaluate(() => (window as any).__saved as string[]);
    await chooses(page, "To memory");
    const first = await records(page);
    await expect(unsaved(page)).toBeVisible();
    expect(await saved()).toEqual([]);

    await startRecording(page);
    expect(await notes(page)).toEqual({
      "To file": "File only", "To memory": "Memory only", "To Google Drive": "File and Drive", "Listen only": "Stops",
    });
    await chooses(page, "To Google Drive");
    await page.waitForTimeout(RECORDS_MS);
    const second = await stops(page);
    await uploaded(drive).toBe(1);
    onlyRecording(drive, second);
    expect(second).not.toBe(first);
    expect(await saved()).toEqual([second]);
    await expect(unsaved(page)).toHaveCount(0);
    await expect(cloud(page, second)).toHaveAttribute("title", "Saved to Google Drive");

    // Not uploaded yet when the app closes: the queue has the file.
    drive.full = true;
    await chooses(page, "To memory");
    await startRecording(page);
    await chooses(page, "To Google Drive");
    await page.waitForTimeout(RECORDS_MS);
    const third = await stops(page);
    await expect.poll(() => queue(page)).toMatchObject([{ name: third, source: { path: `/rec/${third}` } }]);
  });

  test("a recording in memory gets its file when Listen only or closing it ends the recording", async ({ page }) => {
    const drive = new MockDrive();
    await app(page, drive);
    await page.evaluate(() => { (window as any).__toFile = false; });
    const saved = () => page.evaluate(() => (window as any).__saved as string[]);

    await chooses(page, "To memory");
    await startRecording(page);
    await chooses(page, "To file");
    await page.waitForTimeout(RECORDS_MS);
    await recordSettings(page).click();
    await option(page, "Listen only").click();
    await expect.poll(saved).toHaveLength(1);
    await expect(page.locator(".file-item .file-unsaved-asterisk")).toHaveCount(0);

    await option(page, "To memory").click();
    await page.keyboard.press("Escape");
    await startRecording(page);
    await chooses(page, "To Google Drive");
    await page.waitForTimeout(RECORDS_MS);
    const running = (await snap(page)).currentFile!;
    await page.locator(".file-item", { hasText: running }).locator(".file-item-close").click();
    await expect.poll(saved).toHaveLength(2);
    await uploaded(drive).toBe(1);
    onlyRecording(drive, (await saved())[1]);
    await expect(page.locator(".file-item", { hasText: running })).toHaveCount(0);
  });

  test("a recording in memory that is saved to a file later is uploaded from the file", async ({ page }) => {
    const drive = new MockDrive();
    drive.full = true;
    await app(page, drive);
    await page.evaluate(() => { (window as any).__toFile = false; });
    const save = heading(page).getByRole("button", { name: "Save to Google Drive" });
    const inFile = (name: string) => ({ name, source: { path: `/rec/${name}` } });

    // Written to a file at the stop, then "Save to Google Drive".
    await chooses(page, "To memory");
    await startRecording(page);
    await chooses(page, "To file");
    await page.waitForTimeout(RECORDS_MS);
    const first = await stops(page);
    await expect(unsaved(page)).toHaveCount(0);
    await save.click();
    await expect.poll(() => queue(page)).toMatchObject([inFile(first)]);

    // "Save to Google Drive", then Save.
    await chooses(page, "To memory");
    const second = await records(page);
    await save.click();
    await expect(cloud(page, second)).toHaveAttribute("title", /Drive is full/, { timeout: 15_000 });
    expect(await queue(page)).toHaveLength(1);
    await heading(page).getByRole("button", { name: "Save", exact: true }).click();
    await expect.poll(() => queue(page)).toMatchObject([inFile(first), inFile(second)]);
    drive.full = false;
    await save.click();
    await uploaded(drive).toBe(2);
    expect(await queue(page)).toEqual([]);
  });

  test("the recording time fits beside Drive on a phone", async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 780 });
    await page.addInitScript(() => {
      const w = window as any;
      const now = Date.now.bind(Date);
      w.__later = 0;
      Date.now = () => now() + w.__later;
    });
    await app(page, new MockDrive());
    await page.locator(".toolbar-sidebar-tab-left").click();
    await startRecording(page);
    await chooses(page, "To Google Drive");
    const time = page.locator(".combo-btn-row", { has: recordSettings(page) }).locator(".combo-btn-left .layer-btn-value");
    for (const [later, text] of [[0, /^\d\.\ds$/], [75_000, /^[78]\d\.\ds$/]] as const) {
      await page.evaluate((ms) => { (window as any).__later = ms; }, later);
      await expect(time).toHaveText(text);
      await expect.poll(() => time.evaluate((e) => e.scrollWidth <= e.clientWidth)).toBe(true);
    }
  });

  test("Listen only chosen while the sign-in is open stays chosen", async ({ page }) => {
    const drive = new MockDrive();
    await app(page, drive, false);
    await page.evaluate(() => {
      const w = window as any;
      const invoke = w.__TAURI_INTERNALS__.invoke;
      const ends = new Promise((r) => { w.__signInEnds = r; });
      w.__TAURI_INTERNALS__.invoke = (cmd: string, args: any) =>
        cmd === "google_sign_in" ? ends.then(() => invoke(cmd, args)) : invoke(cmd, args);
    });
    await recordSettings(page).click();
    await toDrive(page).click();
    await expect(toDrive(page)).toContainText("Signing in");
    await option(page, "Listen only").click();
    await page.evaluate(() => (window as any).__signInEnds());
    await expect(toDrive(page)).not.toContainText("Sign");
    await expect(option(page, "Listen only")).toHaveClass(CHOSEN);
    await expect(toDrive(page)).not.toHaveClass(CHOSEN);
  });

  test("the queue goes on after the app was closed", async ({ page }) => {
    const drive = new MockDrive();
    drive.putFaults = Array(50).fill({ status: 503 });
    await chosenBefore(page);
    await app(page, drive);
    await records(page);
    await expect.poll(async () => (await queue(page))[0]?.session, { timeout: 15_000 }).toBeTruthy();
    expect(drive.recordings()).toEqual([]);
    // The file outlives the page.
    const bytes: number = await page.evaluate(() => {
      const { length } = (window as any).__writtenWav();
      sessionStorage.setItem("test_frames", String((length - 44) / 2));
      return length;
    });
    await page.goto("about:blank");
    drive.putFaults = [];
    const before = drive.puts.length;
    await openApp(page);
    await openSettings(page);
    await uploaded(drive).toBe(1);
    // In the session from before, after asking how much Drive has.
    expect(drive.sessions.size).toBe(1);
    expect(drive.puts[before]).toBe(`bytes */${bytes}`);
    expect(drive.recordings()[0].name).toBe("batcap_saved.wav");
    expect(drive.recordings()[0].data!.length).toBe(bytes);
    expect(await queue(page)).toEqual([]);
    await expect(uploadList(page)).toHaveCount(0);
  });

  test("Settings lists 5 of the waiting recordings, and all of them with Show all", async ({ page }) => {
    const drive = new MockDrive();
    drive.offline = true;
    await chosenBefore(page);
    await page.addInitScript(
      ({ key, account }) => {
        const entries = Array.from({ length: 7 }, (_, i) => ({
          id: `id${i}`, account, name: `night-${i}.wav`, size: 96044,
          source: { kind: "path", path: `/rec/night-${i}.wav` }, queued_ms: Date.now() + i,
        }));
        localStorage.setItem(key, JSON.stringify(entries));
      },
      { key: QUEUE, account: ACCOUNT_ID },
    );
    await app(page, drive);
    await openSettings(page);
    await expect(uploads(page)).toContainText("7 recordings to upload");
    await expect(uploadList(page)).toHaveCount(5);
    // The reason and its Retry are in one place, with the recordings.
    await expect(uploads(page)).toContainText("Can't reach Drive");
    await expect(page.locator(".drive-settings").getByRole("button", { name: "Retry" })).toHaveCount(1);
    await page.getByRole("button", { name: "Show all (7)" }).click();
    await expect(uploadList(page)).toHaveCount(7);
    await uploadList(page).last().getByRole("button", { name: "Don't upload night-6.wav" }).click();
    await expect(uploads(page)).toContainText("6 recordings to upload");
  });

  test("a sign-in that fails says so in the Record menu", async ({ page }) => {
    const drive = new MockDrive();
    await app(page, drive, false);
    await page.evaluate(() => { (window as any).__signInFails = "failed"; });
    await recordSettings(page).click();
    await toDrive(page).click();
    await expect(underToDrive(page)).toContainText("Sign-in failed.");
    // Android: Google refuses an app whose signing key it does not know.
    await page.evaluate(() => { (window as any).__signInFails = "not_registered"; });
    await toDrive(page).click();
    await expect(underToDrive(page)).toContainText("This build of the app is not registered with Google.");
  });

  test("a recording whose file can't be read waits for Retry", async ({ page }) => {
    const drive = new MockDrive();
    await chosenBefore(page);
    await app(page, drive);
    await page.evaluate(() => { (window as any).__fileGone = true; });
    await records(page);
    // Three tries.
    await expect(page.getByText("Couldn't upload batcap_saved.wav: can't read the file")).toBeVisible({ timeout: 25_000 });
    expect(await queue(page)).toHaveLength(1);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Can't read the file");
    // The file is saved on the computer, so the heading says what is missing.
    await expect(heading(page)).toContainText("Not in Google Drive");
    await page.evaluate(() => { (window as any).__fileGone = false; });
    await infoRow(page).getByRole("button", { name: "Retry" }).click();
    await uploaded(drive).toBe(1);
    await expect(heading(page)).not.toContainText("Google Drive");
    expect(await queue(page)).toEqual([]);
  });
});

test.describe("Recordings to Google Drive (Android app)", () => {
  test.use({
    userAgent:
      "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36",
  });

  /** The app with its own uploader, signed in. It saves recordings to shared
   * storage, and `chosen`: new ones go to Drive. */
  async function app(page: Page, drive: MockDrive, native: NativeUploads, chosen = true) {
    if (chosen) await chosenBefore(page);
    await stubApp(page);
    await addGoogleCommands(page, true);
    await native.connect(page);
    await page.addInitScript(() => {
      (window as any).__toFile = true;
      (window as any).__exactWav = true;
      (window as any).__savedPath = "shared://recording";
    });
    await mockServer(page, drive);
    await openApp(page);
  }

  /** A stored queue, as an app from before had it. */
  async function storedBefore(page: Page, entries: object[]) {
    await page.addInitScript(
      ({ key, text }) => {
        if (sessionStorage.getItem("test_queued")) return;
        sessionStorage.setItem("test_queued", "1");
        localStorage.setItem(key, text);
      },
      { key: QUEUE, text: JSON.stringify(entries) },
    );
  }

  /** An entry of the native queue, from an earlier run of the app. */
  const earlier = (name: string, change: Partial<NativeUploads["entries"][number]> = {}) => ({
    id: `id-of-${name}`, account: ACCOUNT_ID, name, size: 96_044,
    source: { kind: "shared" as const, uri: `content://media/${name}` },
    queuedMs: 1, tried: false, seconds: null, sampleRate: null, stopped: null, news: false, ...change,
  });

  const setHidden = (page: Page, hidden: boolean) =>
    page.evaluate((hidden) => {
      Object.defineProperty(document, "hidden", { value: hidden, configurable: true });
      document.dispatchEvent(new Event("visibilitychange"));
    }, hidden);

  /** The native side has been given the Drive folder. */
  const hasFolder = (native: NativeUploads) => expect.poll(() => native.folder?.account, { timeout: 15_000 }).toBe(ACCOUNT_ID);

  test("the app itself uploads a recording in shared storage, and the page shows how far it is", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await page.setViewportSize({ width: 915, height: 412 });
    await app(page, drive, native);
    await hasFolder(native);
    const name = await records(page);
    await expect.poll(() => native.entries.length).toBe(1);
    const bytes: number = await page.evaluate(() => (window as any).__writtenWav().length);
    const [added] = native.called("add");
    expect(added).toMatchObject({
      account: ACCOUNT_ID, name, size: bytes, tried: false, sampleRate: "48000",
      source: { kind: "shared", uri: "content://media/recording/1" },
      seconds: ((bytes - 44) / 2 / 48_000).toFixed(3),
    });
    await expect.poll(() => queue(page)).toEqual([]);
    native.begin(name, 42);
    await expect(heading(page)).toContainText(/Uploading( to Google Drive)? 42%/);
    native.run();
    await expect(heading(page)).not.toContainText("Uploading");
    const file = onlyRecording(drive, name);
    expect(file.appProperties).toMatchObject({ osSeconds: added.seconds, osRate: "48000", osUpload: added.id });
    await expect.poll(() => native.done).toEqual([]);
    // The page has uploaded nothing.
    expect(drive.sessions.size).toBe(0);
  });

  test("a recording in memory that is saved to shared storage goes on in the app's own uploader", async ({ page }) => {
    const drive = new MockDrive();
    drive.full = true;
    const native = new NativeUploads(drive);
    await page.setViewportSize({ width: 412, height: 915 });
    await app(page, drive, native, false);
    await page.evaluate(() => { (window as any).__toFile = false; });
    await page.locator(".toolbar-sidebar-tab-left").click();
    await chooses(page, "To memory");
    const name = await records(page);
    await page.locator(".toolbar-overflow-btn").click();
    await page.locator(".toolbar-overflow-menu").getByRole("button", { name: "Save to Google Drive" }).click();
    await expect(page.getByText(`Google Drive is full. ${name} is not uploaded.`)).toBeVisible({ timeout: 15_000 });
    expect(native.called("add")).toEqual([]);
    await heading(page).getByRole("button", { name: "Save", exact: true }).click();
    await expect.poll(() => native.called("add")).toMatchObject([
      { name, account: ACCOUNT_ID, source: { kind: "shared", uri: `content://media/export/${name}` } },
    ]);
    await hasFolder(native);
    drive.full = false;
    native.run();
    onlyRecording(drive, name);
  });

  test("the Info panel follows the native upload and links to the file", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await app(page, drive, native);
    await hasFolder(native);
    const name = await records(page);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Waiting to upload");
    native.begin(name, 7);
    await expect(infoRow(page)).toContainText("Uploading 7%");
    native.current = null;
    native.unreachable = true;
    await expect(infoRow(page)).toContainText("Can't reach Drive");
    native.unreachable = false;
    native.run();
    await expect(infoRow(page)).toContainText("Saved");
    await expect(infoRow(page).getByRole("link", { name: "View in Drive" })).toHaveAttribute("href", /drive\.google\.com/);
  });

  test("a recording that the app uploads while the list is open is added to the list", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await app(page, drive, native);
    await hasFolder(native);
    const name = await records(page);
    // The recording closed the Files panel.
    await page.getByRole("button", { name: "Files", exact: true }).click();
    await page.getByRole("button", { name: "Recordings in Drive" }).click();
    const library = page.getByRole("dialog", { name: "Recordings in Google Drive" });
    await expect(library).toContainText("1 recording to upload");
    await expect(library).not.toContainText("Loading");
    await expect(library.getByTestId("drive-recording")).toHaveCount(0);
    native.run();
    const row = library.getByTestId("drive-recording");
    await expect(row).toHaveCount(1);
    await expect(row).toContainText(name);
    await expect(row.getByRole("button", { name: "Show" })).toBeVisible();
    await expect(library).not.toContainText("recording to upload");
  });

  test("a recording that is moved to shared storage at the start is still uploaded", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    native.entries = [earlier("batcap_left.wav", { source: { kind: "path", path: "/rec/batcap_left.wav" } })];
    await page.addInitScript(() => {
      (window as any).__recovered = ["batcap_found.wav"];
      (window as any).__appFolder = ["batcap_left.wav"];
    });
    await app(page, drive, native);
    await hasFolder(native);
    await expect.poll(() => native.entries.map((e) => [e.name, e.source.kind])).toEqual([
      ["batcap_left.wav", "shared"],
      ["batcap_found.wav", "shared"],
    ]);
    // The native side knows the new place before the old file is deleted.
    await expect.poll(() => page.evaluate(() => (window as any).__deleted)).toEqual(["batcap_found.wav", "batcap_left.wav"]);
    const calls: string[] = await page.evaluate(() =>
      (window as any).__calls.filter((c: string) => /\|moved$|^delete_app_folder/.test(c)));
    expect(calls).toEqual([
      "plugin:drive-uploads|moved", "delete_app_folder_recording",
      "plugin:drive-uploads|moved", "delete_app_folder_recording",
    ]);
    native.run();
    expect(drive.recordings().map((f) => f.name)).toEqual(["batcap_left.wav", "batcap_found.wav"]);
  });

  test("the queue of an older version goes to the native side, without a second copy", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    const address = "https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable&upload_id=secret";
    const stored = (id: string) => ({
      id, account: ACCOUNT_ID, name: `${id}.wav`, size: 96_044, source: { kind: "path", path: `/rec/${id}.wav` },
      queued_ms: 5, session: { url: address, started_ms: 5 },
    });
    await storedBefore(page, [stored("night-1"), stored("night-2")]);
    // The last answer about the first one never came.
    drive.add({
      name: "night-1.wav", mimeType: "audio/wav",
      appProperties: { osKind: "recording", osUpload: "night-1" }, data: Buffer.alloc(96_044),
    });
    await app(page, drive, native);
    await hasFolder(native);
    await expect.poll(() => native.entries.map((e) => [e.id, e.tried])).toEqual([["night-1", true], ["night-2", true]]);
    // Before anything else is asked.
    expect(native.calls.map((c) => c.command).filter((c) => c !== "setAccount").slice(0, 2)).toEqual(["add", "add"]);
    expect(await queue(page)).toEqual([]);
    expect(JSON.stringify(native.calls)).not.toContain("secret");
    native.run();
    expect(drive.recordings().map((f) => f.name)).toEqual(["night-1.wav", "night-2.wav"]);
  });

  for (const fault of ["lose request", "lose answer"] as const) {
    test(`the page is reloaded before the recording is confirmed (${fault}): one copy`, async ({ page }) => {
      const drive = new MockDrive();
      const native = new NativeUploads(drive);
      await app(page, drive, native);
      await hasFolder(native);
      native.faults.set("add", fault);
      const name = await records(page);
      await expect.poll(async () => (await queue(page)).map((e) => e.name)).toEqual([name]);
      await expect.poll(() => native.entries.length).toBe(fault === "lose answer" ? 1 : 0);
      // Uploaded meanwhile, if the native side has it.
      native.run();
      native.faults.clear();
      await page.reload();
      await expect.poll(() => queue(page), { timeout: 30_000 }).toEqual([]);
      native.run();
      onlyRecording(drive, name);
      await expect.poll(() => [native.entries, native.done], { timeout: 15_000 }).toEqual([[], []]);
    });
  }

  test("the native side does not take a recording: it waits, and is given again", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await app(page, drive, native);
    await hasFolder(native);
    native.faults.set("add", "reject");
    const name = await records(page);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Waiting to upload");
    expect((await queue(page)).map((e) => e.name)).toEqual([name]);
    expect(native.entries).toEqual([]);
    native.faults.clear();
    await setHidden(page, true);
    await setHidden(page, false);
    await expect.poll(() => native.entries.map((e) => e.name)).toEqual([name]);
    await expect.poll(() => queue(page)).toEqual([]);
    native.run();
    await expect(infoRow(page)).toContainText("Saved");
    onlyRecording(drive, name);
  });

  test("what happened while the page was closed is shown once, and stopped uploads are tried again", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    const stopped = { stopped: "full", news: true } as const;
    native.entries = [earlier("night-1.wav", stopped), earlier("night-2.wav", stopped)];
    native.done = [{ id: "id-of-night-0.wav", driveId: "f0", link: null }];
    await app(page, drive, native);
    const message = page.getByText("Google Drive is full. 2 recordings are not uploaded.");
    await expect(message).toBeVisible();
    await expect.poll(() => native.done).toEqual([]);
    expect(native.called("seen")[0].ids.sort()).toEqual(["id-of-night-0.wav", "id-of-night-1.wav", "id-of-night-2.wav"]);
    await expect.poll(() => native.called("retry").length).toBe(1);
    await openSettings(page);
    await expect(uploads(page)).toContainText("2 recordings to upload");
    // Stopped again, and seen before the next start.
    for (const e of native.entries) e.stopped = "full";
    await expect(uploads(page)).toContainText("Drive is full");
    await uploads(page).getByRole("button", { name: "Retry" }).click();
    await expect.poll(() => native.called("retry").length).toBe(2);
    await expect(uploads(page)).not.toContainText("Drive is full");
    await page.reload();
    await expect.poll(() => native.called("retry").length, { timeout: 30_000 }).toBe(3);
    await expect(message).toHaveCount(0);
  });

  test("Cancel: the native side forgets the recording, and a copy goes to Drive's trash", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await app(page, drive, native);
    await hasFolder(native);
    const name = await records(page);
    await openInfo(page);
    await expect.poll(() => native.entries.length).toBe(1);
    native.begin(name, 99);
    await expect(infoRow(page)).toContainText("Uploading 99%");
    const { id } = native.entries[0];
    await infoRow(page).getByRole("button", { name: /Cancel/ }).click();
    await expect(infoRow(page)).toContainText("Not saved");
    await expect.poll(() => native.entries).toEqual([]);
    expect(await queue(page)).toEqual([]);
    // Drive had the last part by then.
    drive.add({
      name, parents: [native.folder!.id], data: Buffer.alloc(9), appProperties: { osKind: "recording", osUpload: id },
    });
    await expect.poll(() => drive.recordings(), { timeout: 10_000 }).toEqual([]);
    await expect(infoRow(page)).toContainText("Not saved");
  });

  test("Cancel fails on the native side: the recording is listed again", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    native.entries = [earlier("night-1.wav")];
    await app(page, drive, native);
    await openSettings(page);
    await expect(uploadList(page)).toHaveCount(1);
    native.faults.set("remove", "reject");
    await uploadList(page).getByRole("button", { name: /Cancel/ }).click();
    await expect.poll(() => page.evaluate(() =>
      (window as any).__calls.includes("plugin:drive-uploads|remove"))).toBe(true);
    await expect(uploadList(page)).toHaveCount(1);
    native.faults.clear();
    await uploadList(page).getByRole("button", { name: /Cancel/ }).click();
    await expect(uploadList(page)).toHaveCount(0);
    expect(native.entries).toEqual([]);
  });

  test("Cancel fails on the native side: the Info panel shows the upload again", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await app(page, drive, native);
    await hasFolder(native);
    const name = await records(page);
    await openInfo(page);
    await expect.poll(() => native.entries.length).toBe(1);
    native.faults.set("remove", "reject");
    await infoRow(page).getByRole("button", { name: /Cancel/ }).click();
    await expect(page.getByText(`Couldn't cancel the upload of ${name}`)).toBeVisible();
    await expect(infoRow(page)).toContainText("Waiting to upload");
    native.run();
    await expect(infoRow(page)).toContainText("Saved");
    onlyRecording(drive, name);
  });

  test("Save for a file that is in the native queue already does not add it twice", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await app(page, drive, native, false);
    const name = await records(page);
    // From an earlier run of the page.
    native.entries = [earlier(name, { source: { kind: "shared", uri: "content://media/recording/1" } })];
    await openInfo(page);
    await infoRow(page).getByRole("button", { name: "Save to Google Drive" }).click();
    await expect(infoRow(page)).toContainText("Waiting to upload");
    expect(native.entries.length).toBe(1);
    // The native side has it under another id than the page gave it.
    await infoRow(page).getByRole("button", { name: /Cancel/ }).click();
    await expect.poll(() => native.entries).toEqual([]);
    await expect(infoRow(page)).toContainText("Not saved");
    await infoRow(page).getByRole("button", { name: "Save to Google Drive" }).click();
    await expect.poll(() => native.entries.length).toBe(1);
    await hasFolder(native);
    native.run();
    await expect(infoRow(page)).toContainText("Saved");
    onlyRecording(drive, name);
  });

  test("the switch for mobile data goes to the native side", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await page.addInitScript(() => {
      const connection = Object.assign(new EventTarget(), { type: "cellular" });
      Object.defineProperty(navigator, "connection", { value: connection, configurable: true });
    });
    await app(page, drive, native);
    await expect.poll(() => native.called("configure")).toContainEqual({ mobileData: false });
    await records(page);
    await openSettings(page);
    await expect(uploads(page)).toContainText("Waiting for Wi-Fi");
    await page.getByLabel("Upload recordings on mobile data").check();
    await expect.poll(() => native.mobileData).toBe(true);
    await expect(uploads(page)).not.toContainText("Waiting for Wi-Fi");
    await page.reload();
    await expect.poll(() => native.called("configure").filter((c) => c.mobileData).length, { timeout: 30_000 }).toBe(2);
  });

  test("signing out keeps the queue for the same account", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await app(page, drive, native);
    await hasFolder(native);
    const name = await records(page);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Waiting to upload");
    await openSettings(page);
    await page.locator(".drive-settings").getByRole("button", { name: "Sign out" }).click();
    await expect.poll(() => native.signedIn).toBe(false);
    await closeSettings(page);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Not signed in");
    native.run();
    expect(drive.recordings()).toEqual([]);

    // Another account signs in: the recording is not for it.
    drive.accountId = "09876543210987654321";
    await infoRow(page).getByRole("button", { name: "Sign in" }).click();
    await expect(infoRow(page)).toContainText("For another account");
    native.run();
    expect(drive.recordings()).toEqual([]);
    await openSettings(page);
    await page.locator(".drive-settings").getByRole("button", { name: "Sign out" }).click();
    await closeSettings(page);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Not signed in");

    drive.accountId = ACCOUNT_ID;
    await infoRow(page).getByRole("button", { name: "Sign in" }).click();
    await hasFolder(native);
    native.run();
    await expect(infoRow(page)).toContainText("Saved");
    onlyRecording(drive, name);
  });

  test("a sign-in right after Sign out waits until the native side has signed out", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await app(page, drive, native);
    await hasFolder(native);
    let answer!: (value?: unknown) => void;
    native.late.set("add", new Promise((r) => { answer = r; }));
    const name = await records(page);
    await expect.poll(() => native.entries.length).toBe(1);
    await openSettings(page);
    await page.locator(".drive-settings").getByRole("button", { name: "Sign out" }).click();
    await closeSettings(page);
    await openInfo(page);
    await infoRow(page).getByRole("button", { name: "Sign in" }).click();
    await page.waitForTimeout(1_000);
    answer();
    const signs = () => native.calls.map((c) => c.command).filter((c) => /^sign/.test(c));
    await expect.poll(signs).toEqual(["signOut", "signIn"]);
    await hasFolder(native);
    expect(native.signedIn).toBe(true);
    native.run();
    await expect(infoRow(page)).toContainText("Saved");
    onlyRecording(drive, name);
  });

  test("the native side needs a new folder: the page makes one, and says nothing", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await app(page, drive, native);
    await hasFolder(native);
    const first = native.folder!.id;
    for (const f of drive.files.values()) if (f.name === "Oversample") f.trashed = true;
    const name = await records(page);
    await openInfo(page);
    await expect.poll(() => native.entries.length).toBe(1);
    native.run();
    expect(native.hold).toBe("folderNeeded");
    await expect(infoRow(page)).toContainText("Waiting to upload");
    await expect(page.getByText("Can't find the Oversample folder")).toHaveCount(0);
    await expect.poll(() => native.hold).toBe("none");
    expect(native.folder!.id).not.toBe(first);
    await expect(infoRow(page)).toContainText("Waiting to upload");
    native.run();
    await expect(infoRow(page)).toContainText("Saved");
    onlyRecording(drive, name);
  });

  test("the native side asks for a folder while the page makes it: there is one", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    drive.folderSearchDelay = 1_500;
    drive.folderFoundAfter = 10_000;
    await app(page, drive, native, false);
    const name = await records(page);
    await openInfo(page);
    await infoRow(page).getByRole("button", { name: "Save to Google Drive" }).click();
    await expect.poll(() => native.called("state").length).toBeGreaterThan(1);
    const asked = native.called("state").length;
    native.run();
    expect(native.hold).toBe("folderNeeded");
    // An answer from before the page has given the folder comes after it is made.
    let answer!: (value?: unknown) => void;
    native.late.set("state", new Promise((r) => { answer = r; }));
    await expect.poll(() => native.called("state").length).toBeGreaterThan(asked);
    const folders = () => [...drive.foldersMade.keys()].map((id) => drive.files.get(id)!.name);
    await expect.poll(folders, { timeout: 15_000 }).toEqual(["Oversample", "recordings"]);
    expect(native.folder).toBeNull();
    native.late.clear();
    answer();
    await hasFolder(native);
    await expect.poll(() => native.hold).toBe("none");
    native.run();
    await expect(infoRow(page)).toContainText("Saved");
    onlyRecording(drive, name);
    await page.waitForTimeout(4_000);
    expect(folders()).toEqual(["Oversample", "recordings"]);
  });

  test("Drive hides the Oversample folder: the native side is told to wait, and later to go on", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await app(page, drive, native);
    await hasFolder(native);
    await records(page);
    await annotate(page, 0.2, 0.4);
    await expect.poll(() => drive.uploads.length, { timeout: 20_000 }).toBe(1);
    const setTrashed = (trashed: boolean) => {
      for (const f of drive.files.values()) if (f.name === "Oversample") f.trashed = trashed;
    };
    const compare = () => page.evaluate(() => window.dispatchEvent(new Event("online")));
    setTrashed(true);
    await compare();
    await expect.poll(() => native.hold, { timeout: 15_000 }).toBe("folderMissing");
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Can't find the Oversample folder");
    const files = drive.files.size;
    await page.waitForTimeout(2_000);
    expect(drive.files.size).toBe(files);
    setTrashed(false);
    await compare();
    await expect.poll(() => native.hold, { timeout: 15_000 }).toBe("none");
    native.run();
    await expect(infoRow(page)).toContainText("Saved");
  });

  test("the Oversample folder is back while no recording waits: the next one is uploaded", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await app(page, drive, native);
    await hasFolder(native);
    await records(page);
    await expect.poll(() => native.entries.length).toBe(1);
    native.run();
    await annotate(page, 0.2, 0.4);
    await expect.poll(() => drive.uploads.length, { timeout: 20_000 }).toBe(1);
    await expect.poll(() => native.done).toEqual([]);
    const folder = [...drive.files.values()].find((f) => f.name === "Oversample")!;
    const compare = () => page.evaluate(() => window.dispatchEvent(new Event("online")));
    folder.trashed = true;
    await compare();
    await expect.poll(() => native.hold, { timeout: 15_000 }).toBe("folderMissing");
    folder.trashed = false;
    await compare();
    await expect.poll(() => native.hold, { timeout: 15_000 }).toBe("none");
    drive.offline = true;
    await records(page);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Waiting to upload");
    native.run();
    expect(drive.recordings().length).toBe(2);
  });

  test("the native side gets no access: the page asks once, and the session ends without it", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await app(page, drive, native);
    await hasFolder(native);
    await records(page);
    await openInfo(page);
    const told = native.called("setAccount").length;
    // Google gives the page a token: the native side is told the account again.
    native.hold = "needsSignIn";
    await expect.poll(() => native.hold).toBe("none");
    expect(native.called("setAccount").length).toBe(told + 1);
    await expect(infoRow(page)).toContainText("Waiting to upload");
    native.hold = "needsSignIn";
    await page.waitForTimeout(2_500);
    expect(native.called("setAccount").length).toBe(told + 1);
    // The user has withdrawn the access.
    await page.evaluate(() => { (window as any).__signedIn = false; });
    await setHidden(page, true);
    await setHidden(page, false);
    await expect(infoRow(page)).toContainText("Not signed in");
  });

  test("a recording for an account that is not known waits for the sign-in", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    // Turned on without a connection. Then Google ended the sign-in.
    native.signedIn = false;
    await page.addInitScript(() => sessionStorage.setItem("test_signed_in", "false"));
    await page.addInitScript((key) => localStorage.setItem(key, JSON.stringify({ account: "" })), CHOICE);
    await app(page, drive, native, false);
    const name = await records(page);
    await expect.poll(() => native.called("add").length).toBeGreaterThan(0);
    await openInfo(page);
    await expect(infoRow(page)).toContainText("Not signed in");
    expect((await queue(page)).map((e) => e.name)).toEqual([name]);
    expect(native.entries).toEqual([]);
    await infoRow(page).getByRole("button", { name: "Sign in" }).click();
    await hasFolder(native);
    await expect.poll(() => native.entries.map((e) => [e.name, e.account])).toEqual([[name, ACCOUNT_ID]]);
    await expect.poll(() => queue(page)).toEqual([]);
    native.run();
    await expect(infoRow(page)).toContainText("Saved");
    onlyRecording(drive, name);
  });

  test("the native side gets no access while Drive can't be reached: the page asks again", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await app(page, drive, native);
    await hasFolder(native);
    await records(page);
    await expect.poll(() => native.entries.length).toBe(1);
    const told = native.called("setAccount").length;
    let asked = 0;
    page.on("request", (r) => { if (r.url().includes("/drive/v3/about")) asked += 1; });
    drive.offline = true;
    native.hold = "needsSignIn";
    await expect.poll(() => asked).toBe(1);
    // Not every second.
    await page.waitForTimeout(2_500);
    expect(asked).toBe(1);
    drive.offline = false;
    await page.evaluate(() => {
      const now = Date.now;
      Date.now = () => now() + 31_000;
    });
    await expect.poll(() => native.hold).toBe("none");
    expect(native.called("setAccount").length).toBe(told + 1);
  });

  test("Drive can't be reached at the start: the native side gets its folder later", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    drive.offline = true;
    native.entries = [earlier("night-1.wav")];
    await app(page, drive, native);
    await openSettings(page);
    await expect(page.locator(".drive-settings")).toContainText("Can't reach Google Drive");
    expect(native.folder).toBeNull();
    drive.offline = false;
    await hasFolder(native);
    native.run();
    onlyRecording(drive, "night-1.wav");
    await expect(uploads(page)).toHaveCount(0);
  });

  test("the state is asked for only while the page is visible and recordings wait", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await app(page, drive, native);
    await hasFolder(native);
    const asked = async () => {
      const before = native.called("state").length;
      await page.waitForTimeout(3_500);
      return native.called("state").length - before;
    };
    expect(await asked()).toBe(0);
    await records(page);
    expect(await asked()).toBeGreaterThanOrEqual(2);
    await setHidden(page, true);
    await page.waitForTimeout(1_500);
    expect(await asked()).toBe(0);
    native.run();
    await setHidden(page, false);
    await expect.poll(() => native.done).toEqual([]);
    await page.waitForTimeout(1_500);
    expect(await asked()).toBe(0);
  });

  test("the page uploads a recording that is only in memory", async ({ page }) => {
    const drive = new MockDrive();
    const native = new NativeUploads(drive);
    await app(page, drive, native);
    await page.evaluate(() => { (window as any).__toFile = false; });
    const name = await records(page);
    await uploaded(drive).toBe(1);
    hasRecording(drive, name);
    expect(drive.sessions.size).toBe(1);
    expect(native.called("add")).toEqual([]);
  });
});
