import { test, expect, chromium, type BrowserContext, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import {
  deleteMicFile,
  downloads,
  expectAllSound,
  expectWholeWav,
  floats,
  MIC_ARGS,
  openApp,
  parseWav,
  PIECE,
  RATE,
  runsOfSound,
  soundInApp,
  starts,
  storedFiles,
  stops,
} from "./counting_mic";

/**
 * A long recording that was not saved when its tab was closed, or when the browser
 * crashed, is in the file list of the next page (src/audio/long_recovery.rs).
 */

test.afterAll(deleteMicFile);
test.use({ launchOptions: { args: MIC_ARGS } });

const CUT = "Recovered 1 unsaved recording. Its last seconds may be missing. Download it to keep it.";
const WHOLE = "Recovered 1 unsaved recording. Download it to keep it.";

const entries = (page: Page) => page.locator(".file-item");
const unsaved = (page: Page) => page.locator(".file-item .file-unsaved-asterisk");
const toast = (page: Page) => page.locator(".status-toast");
const nameOf = async (page: Page) =>
  (await page.locator(".file-item .file-item-name-text, .file-item .file-item-name").first().innerText())
    .replace(/[*\s]/g, "");

/** A new page of the app, in which a recording is brought back. */
async function nextPage(context: BrowserContext, text: string): Promise<Page> {
  const page = await context.newPage();
  await openApp(page);
  await expect(toast(page)).toContainText(text);
  await expect(unsaved(page)).toHaveCount(1);
  await page.waitForFunction(async () => (await (window as any).__oversample_read_samples(0, 1000))?.length === 1000);
  return page;
}

/** A new page of the app, in which nothing is brought back. */
async function emptyPage(context: BrowserContext): Promise<Page> {
  const page = await context.newPage();
  await openApp(page);
  // What closed tabs left is read at the start of the page.
  await page.waitForTimeout(1_500);
  await expect(entries(page)).toHaveCount(0);
  await expect(toast(page)).toHaveCount(0);
  return page;
}

/** All files of recordings in the browser's storage. */
const allFiles = (page: Page) =>
  page.evaluate(async () => {
    const names: string[] = [];
    const walk = async (dir: FileSystemDirectoryHandle) => {
      // @ts-expect-error: entries() is missing from the DOM types in use.
      for await (const [name, handle] of dir.entries()) {
        if (handle.kind === "directory") await walk(handle);
        else names.push(name);
      }
    };
    try {
      await walk(await (await navigator.storage.getDirectory()).getDirectoryHandle("oversample-audio"));
    } catch {
      // Nothing has been stored.
    }
    return names;
  });

const endIsStored = (page: Page) =>
  expect.poll(async () => (await allFiles(page)).includes("end.json")).toBe(true);

test("a recording is brought back when its tab was closed while it was made", async ({ page, context }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(5_000);
  const name = await nameOf(page);
  const stored = (await storedFiles(page)).length;
  expect(stored).toBeGreaterThan(5);
  await page.close();

  const next = await nextPage(context, CUT);
  expect(await nameOf(next)).toBe(name);
  const samples = await soundInApp(next);
  // No more than the sound since the last whole piece is lost.
  expect(samples.length).toBeGreaterThanOrEqual((stored * PIECE) / 4);
  expectAllSound(samples, 3);

  const wav = expectWholeWav(await downloads(next, ".unsaved-banner"), 3);
  expect(wav.data.length / 4).toBe(samples.length);
  expect(Number(/^Length: ?([\d.]+)/m.exec(wav.guano)?.[1])).toBeCloseTo(samples.length / RATE, 3);
  expect(wav.guano).toContain(`Original Filename: ${name}`);
  expect(wav.guano).toContain("Recovered");
  await expect(unsaved(next)).toHaveCount(0);
  await next.close();
  await emptyPage(context);
});

test("a stopped recording is brought back whole", async ({ page, context }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(3_500);
  await stops(page);
  const name = await nameOf(page);
  const before = await soundInApp(page);
  await endIsStored(page);
  await page.close();

  const next = await nextPage(context, WHOLE);
  expect(await nameOf(next)).toBe(name);
  expect(await soundInApp(next)).toEqual(before);
  const wav = expectWholeWav(await downloads(next, ".unsaved-banner"), 3);
  expect(wav.chunks.filter((c) => c !== "JUNK")).toEqual(["fmt ", "data", "guan"]);
  expect(wav.guano).not.toContain("Recovered");
  expect(Number(/^Length: ?([\d.]+)/m.exec(wav.guano)?.[1])).toBeCloseTo(before.length / RATE, 3);
});

test("a recording is brought back when its page was loaded again", async ({ page }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(3_500);
  page.on("dialog", (dialog) => dialog.accept());
  await page.reload();
  await expect(toast(page)).toContainText(CUT);
  await expect(unsaved(page)).toHaveCount(1);
  await page.waitForFunction(() => "__oversample_read_samples" in window);
  expectAllSound(await soundInApp(page), 2);
});

test("a recording is brought back when its tab crashed", async ({ page, context }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(3_500);
  const crashed = page.waitForEvent("crash");
  await page.goto("chrome://crash").catch(() => {});
  await crashed;
  const next = await nextPage(context, CUT);
  expectAllSound(await soundInApp(next), 2);
});

test("a recording is brought back when the browser was killed", async ({ baseURL }) => {
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), "killed-browser-"));
  const open = () => chromium.launchPersistentContext(profile, { args: MIC_ARGS, baseURL });
  try {
    let context = await open();
    const page = await context.newPage();
    await openApp(page);
    await starts(page);
    await page.waitForTimeout(4_000);
    const closed = context.waitForEvent("close");
    // All processes of this browser: they have its profile in their arguments.
    execFileSync("pkill", ["-KILL", "-f", "--", `--user-data-dir=${profile}`]);
    await closed;

    context = await open();
    const next = await nextPage(context, CUT);
    expectAllSound(await soundInApp(next), 2);
    await context.close();
  } finally {
    fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5 });
  }
});

test("a downloaded recording is not brought back", async ({ page, context }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(2_500);
  await stops(page);
  await endIsStored(page);
  expectWholeWav(await downloads(page, ".unsaved-banner"), 2);
  await expect.poll(async () => (await allFiles(page)).includes("recording.json")).toBe(false);
  await page.close();
  await emptyPage(context);
});

test("a recording downloaded right after its stop is not brought back", async ({ page, context }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(2_500);
  await page.keyboard.press("r");
  await expect(unsaved(page).first()).toBeVisible();
  await page.waitForFunction(async () => (await (window as any).__oversample_read_samples(0, 1000))?.length === 1000);
  expectWholeWav(await downloads(page, ".unsaved-banner"), 2);
  await page.waitForTimeout(1_000);
  expect(await allFiles(page)).not.toContain("recording.json");
  await page.close();
  await emptyPage(context);
});

test("a recording comes back until it is closed", async ({ page, context }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(3_000);
  await page.close();
  const second = await nextPage(context, CUT);
  const samples = await soundInApp(second);
  await second.close();
  const third = await nextPage(context, CUT);
  expect(await soundInApp(third)).toEqual(samples);
  await entries(third).first().hover();
  await third.locator(".file-item .file-item-close").first().click();
  await expect(entries(third)).toHaveCount(0);
  await expect.poll(() => allFiles(third)).toEqual([]);
  await third.close();
  await emptyPage(context);
});

test("a recording of an open tab is left alone, and only one tab brings it back", async ({ page, context }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(2_000);
  const other = await emptyPage(context);
  await page.bringToFront();
  await page.waitForTimeout(1_500);
  await stops(page);
  const samples = await soundInApp(page);
  expectAllSound(samples, 3);
  await endIsStored(page);
  await other.close();
  await page.close();

  const pages = [await context.newPage(), await context.newPage()];
  await Promise.all(pages.map((p) => openApp(p)));
  const count = async () => (await Promise.all(pages.map((p) => entries(p).count()))).sort();
  await expect.poll(count).toEqual([0, 1]);
  // Longer than a new page waits for the locks of other tabs.
  await pages[0].waitForTimeout(11_000);
  expect(await count()).toEqual([0, 1]);
});

/** Changes the files of a closed tab, in a page of the site without the app. */
async function changeFiles(context: BrowserContext, change: (files: FileSystemFileHandle[]) => Promise<void>) {
  const page = await plainPage(context);
  await page.evaluate(`(async () => {
    const files = [];
    const walk = async (dir) => {
      for await (const handle of dir.values()) {
        if (handle.kind === "directory") await walk(handle);
        else files.push(handle);
      }
    };
    await walk(await (await navigator.storage.getDirectory()).getDirectoryHandle("oversample-audio"));
    const number = (f) => Number(/recording-(\\d+)/.exec(f.name)?.[1] ?? -1);
    files.sort((a, b) => number(a) - number(b));
    await (${change.toString()})(files);
  })()`);
  await page.close();
}

test("a piece that was being written gives its whole frames, and an unfinished end is left out", async ({ page, context }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(3_000);
  await stops(page);
  await endIsStored(page);
  const pieces = (await storedFiles(page)).length;
  await page.close();
  await changeFiles(context, async (files) => {
    const cut = async (file: FileSystemFileHandle, size: number) => {
      const out = await file.createWritable({ keepExistingData: true });
      await out.truncate(size);
      await out.close();
    };
    await cut(files.at(-1)!, 4 * 1000 + 3);
    await cut(files.find((f) => f.name === "end.bin")!, 10);
  });
  const next = await nextPage(context, CUT);
  const samples = await soundInApp(next);
  expect(samples.length).toBe(((pieces - 1) * PIECE) / 4 + 1000);
  expectAllSound(samples, 2);
});

test("silence is in the place of a piece that could not be written", async ({ page, context }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(4_000);
  await stops(page);
  const before = await soundInApp(page);
  await endIsStored(page);
  await page.close();
  await changeFiles(context, async (files) => {
    // @ts-expect-error: remove() is missing from the DOM types in use.
    await files.find((f) => f.name === "recording-3.pcm")!.remove();
  });
  const next = await nextPage(context, "About 0.3 s of sound is missing.");
  const after = await soundInApp(next);
  const [from, to] = [(3 * PIECE) / 4, (4 * PIECE) / 4];
  const silent = before.map((s, i) => (i >= from && i < to ? 0 : s));
  expect(after).toEqual(silent);
  const wav = parseWav(await downloads(next, ".unsaved-banner"));
  expect(runsOfSound(floats(wav.data)).length).toBeGreaterThan(1);
  expect(wav.guano).toContain("Silence for missing sound: 0.3 s");
  expect(wav.guano).not.toContain("Recovered");
});

test("the message says when sound at the end could not be stored", async ({ page, context }) => {
  // No piece after the third can be written. Small files can.
  await page.addInitScript(() => {
    const refused = (name: string) => Number(/^recording-(\d+)/.exec(name)?.[1] ?? 0) > 2;
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (this: Worker, message: any, ...rest: any[]) {
      if (!message?.path || !refused(message.path.at(-1))) return (post as any).call(this, message, ...rest);
      const data = { id: message.id, error: new DOMException("full", "QuotaExceededError") };
      setTimeout(() => this.dispatchEvent(new MessageEvent("message", { data })));
    };
    const create = FileSystemFileHandle.prototype.createWritable;
    FileSystemFileHandle.prototype.createWritable = function (...args) {
      if (refused(this.name)) return Promise.reject(new DOMException("full", "QuotaExceededError"));
      return create.apply(this, args);
    };
  });
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(4_500);
  expect(await allFiles(page)).toContain("not-stored");
  await page.close();
  const next = await nextPage(context, "Its end may be missing, because not all of it could be stored.");
  const samples = await soundInApp(next);
  expect(samples.length).toBe((3 * PIECE) / 4);
  const wav = expectWholeWav(await downloads(next, ".unsaved-banner"), 0.9);
  expect(wav.guano).toContain("Its end may be missing, because not all of it could be stored.");
});

test("a download goes on when the recording is brought back and closed", async ({ page, context }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(3_000);
  await downloads(page, ".toolbar .badge-btn.unsaved");
  await page.close();
  const next = await nextPage(context, CUT);
  const pieces = (await storedFiles(next)).length;
  expect(pieces).toBeGreaterThan(2);
  await entries(next).first().hover();
  await next.locator(".file-item .file-item-close").first().click();
  await expect.poll(() => allFiles(next)).not.toContain("recording.json");
  await next.waitForTimeout(500);
  expect((await storedFiles(next)).length).toBe(pieces);
  await next.close();
  await emptyPage(context);
});

/** `other` takes the locks of the open app away and keeps them. Safari takes them away
 * when the user leaves a page, and another tab can get them before they come back. */
async function takesLocks(other: Page) {
  await other.evaluate(async () => {
    const { held } = await navigator.locks.query();
    const names = held!.map((lock) => lock.name!).filter((name) => name.startsWith("oversample-audio-"));
    for (const name of names)
      await new Promise<void>((has) => {
        navigator.locks.request(name, { steal: true }, () => {
          has();
          return new Promise(() => {});
        });
      });
  });
}

/** A page of the site without the app. */
async function plainPage(context: BrowserContext): Promise<Page> {
  const page = await context.newPage();
  await page.route("**/no-app", (route) => route.fulfill({ contentType: "text/html", body: "" }));
  await page.goto("/no-app");
  return page;
}

test("a page leaves files alone that another tab has taken over", async ({ page, context }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(2_500);
  await stops(page);
  await endIsStored(page);
  const files = await allFiles(page);
  const other = await plainPage(context);
  await takesLocks(other);

  await page.bringToFront();
  await page.waitForTimeout(500);
  await entries(page).first().hover();
  await page.locator(".file-item .file-item-close").first().click();
  await expect(entries(page)).toHaveCount(0);
  await page.waitForTimeout(1_000);
  expect((await allFiles(page)).sort()).toEqual(files.sort());

  // A new recording has a folder and a lock that are this page's own.
  await starts(page);
  await page.waitForTimeout(2_500);
  await stops(page);
  await expect.poll(async () => (await allFiles(page)).filter((name) => name === "end.json").length).toBe(2);
  const third = await context.newPage();
  await openApp(third);
  await third.waitForTimeout(1_500);
  await expect(entries(third)).toHaveCount(0);
  expect((await allFiles(page)).filter((name) => name === "recording.json").length).toBe(2);
});

/** The page acts as in Safari: when the user leaves it, its locks are released and
 * their promises rejected, and it goes on when they come back. */
async function canBeLeft(page: Page) {
  await page.addInitScript(() => {
    const request = LockManager.prototype.request as any;
    const w = window as any;
    let releases: (() => void)[] = [];
    let away: Promise<void> | null = null;
    let back = () => {};
    w.__leave = () => {
      away = new Promise((is) => (back = is));
      releases.splice(0).forEach((release) => release());
    };
    w.__come_back = () => {
      away = null;
      back();
    };
    LockManager.prototype.request = async function (this: LockManager, name: string, how: any, does?: any) {
      if (typeof how === "function") [how, does] = [{}, how];
      while (away) await away;
      return request.call(this, name, how, (lock: Lock | null) => {
        const released = new Promise((_, reject) =>
          releases.push(() => reject(new DOMException("page left", "AbortError"))),
        );
        released.catch(() => {});
        return Promise.race([does(lock), released]);
      });
    } as any;
  });
}
const leaves = (page: Page) => page.evaluate(() => (window as any).__leave());
const comesBack = (page: Page) => page.evaluate(() => (window as any).__come_back());
const heldLocks = (page: Page) =>
  page.evaluate(async () =>
    (await navigator.locks.query()).held!.map((lock) => lock.name!).filter((name) => name.startsWith("oversample-audio-")),
  );
const closesEntry = async (page: Page) => {
  await page.bringToFront();
  await entries(page).first().hover();
  await page.locator(".file-item .file-item-close").first().click();
  await expect(entries(page)).toHaveCount(0);
};
const TAKEN = "This tab's long recordings are now open in another tab. Save them there.";

test("a page takes its lock again when no other tab has it", async ({ page, context }) => {
  await canBeLeft(page);
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(2_500);
  await stops(page);
  await endIsStored(page);
  const held = await heldLocks(page);
  expect(held).toHaveLength(1);
  await leaves(page);
  await expect.poll(() => heldLocks(page)).toEqual([]);
  await comesBack(page);
  await expect.poll(() => heldLocks(page)).toEqual(held);
  await expect(page.getByText(TAKEN)).toHaveCount(0);
  const other = await emptyPage(context);
  await other.close();
  await closesEntry(page);
  await expect.poll(() => allFiles(page)).toEqual([]);
});

test("the page before Back can read its recording after another tab has closed it", async ({ page, context }) => {
  await canBeLeft(page);
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(3_000);
  await stops(page);
  await endIsStored(page);
  const pieces = (await storedFiles(page)).length;
  await leaves(page);
  const other = await nextPage(context, WHOLE);
  await comesBack(page);
  await expect(page.getByText(TAKEN)).toBeVisible();
  await page.waitForTimeout(300);

  await closesEntry(other);
  await expect.poll(() => allFiles(other)).not.toContain("recording.json");
  await other.waitForTimeout(700);
  expect((await storedFiles(other)).length).toBe(pieces);
  await page.bringToFront();
  expectWholeWav(await downloads(page, ".unsaved-banner"), 2.5);

  // The files go once the other tab has closed, and no tab brings the recording back.
  await other.close();
  await expect.poll(async () => (await heldLocks(page)).filter((name) => name.endsWith("-read"))).toEqual([]);
  await page.close();
  await emptyPage(context);
});

test("a recording saved after Back does not come back when the other tab has closed", async ({ page, context }) => {
  await canBeLeft(page);
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(2_500);
  await stops(page);
  await endIsStored(page);
  await leaves(page);
  const other = await nextPage(context, WHOLE);
  await comesBack(page);
  await expect(page.getByText(TAKEN)).toBeVisible();
  await page.bringToFront();
  await downloads(page, ".unsaved-banner");
  // The other tab still has it as unsaved.
  await page.waitForTimeout(700);
  expect(await allFiles(page)).toContain("recording.json");
  await other.close();
  await expect.poll(() => allFiles(page)).not.toContain("recording.json");
  const third = await emptyPage(context);
  await third.close();
  await page.close();
  await emptyPage(context);
});
