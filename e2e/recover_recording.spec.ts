import { test, expect, chromium, type BrowserContext, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { closeAndDelete, undoTime } from "./close_file";
import {
  deleteMicFile,
  downloads,
  expectAllSound,
  expectWholeWav,
  floats,
  KEPT,
  MIC_ARGS,
  NEVER_LONG,
  openApp,
  parseWav,
  PIECE,
  RATE,
  runsOfSound,
  snap,
  soundInApp,
  starts,
  storedFiles,
  stops,
} from "./counting_mic";
import { kept, keptButton, keptList, opensKept } from "./kept_list";
import { annotate } from "./annotate";
import { canBeLeft, comesBack, heldLocks, leaves } from "./page_left";

/**
 * A recording that was not saved when its tab was closed, or when the browser crashed,
 * is listed by the next page (src/audio/long_recovery.rs, src/audio/unsaved_list.rs).
 */

test.afterAll(deleteMicFile);
test.use({ launchOptions: { args: MIC_ARGS } });

/** What its row says is missing. */
const CUT = "Last seconds may be missing";
const WHOLE = "";

const entries = (page: Page) => page.locator(".file-item");
const unsaved = (page: Page) => page.locator(".file-item .file-unsaved-asterisk");
const toast = (page: Page) => page.locator(".status-toast");
const nameOf = async (page: Page) =>
  (await page.locator(".file-item .file-item-name-text, .file-item .file-item-name").first().innerText())
    .replace(/[*\s]/g, "");

/** The app lists a recording, and opens it when asked. */
async function opensListed(page: Page, note: string) {
  await expect(kept(page)).toHaveCount(1, { timeout: 30_000 });
  await expect(entries(page)).toHaveCount(0);
  // After its length.
  await expect(kept(page).locator(".unsaved-row-note")).toHaveText(
    note ? new RegExp(`^[\\d.]+s · ${note}$`) : /^[\d.]+s$/,
  );
  await opensKept(page);
  await expect(kept(page)).toHaveCount(0);
  await expect(unsaved(page)).toHaveCount(1);
}

/** A new page of the app, in which a recording is brought back. */
async function nextPage(context: BrowserContext, text: string): Promise<Page> {
  const page = await context.newPage();
  await openApp(page);
  await opensListed(page, text);
  return page;
}

/** A new page of the app, in which nothing is brought back. */
async function emptyPage(context: BrowserContext): Promise<Page> {
  const page = await context.newPage();
  await openApp(page);
  // What closed tabs left is read at the start of the page.
  await page.waitForTimeout(1_500);
  await expect(entries(page)).toHaveCount(0);
  await expect(kept(page)).toHaveCount(0);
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
  await opensListed(page, CUT);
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
    // More than 2 s of sound, also on a busy computer.
    await expect.poll(async () => (await storedFiles(page)).length, { timeout: 30_000 }).toBeGreaterThan(7);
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
  await undoTime(third, 300);
  await third.locator(".file-item .file-item-close").first().click();
  await closeAndDelete(third);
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
  const count = async () => (await Promise.all(pages.map((p) => kept(p).count()))).sort();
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
  const next = await nextPage(context, "0.3 s of sound missing");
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
  const next = await nextPage(context, "End may be missing");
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
  await undoTime(next, 300);
  await next.locator(".file-item .file-item-close").first().click();
  await closeAndDelete(next);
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
  await undoTime(page, 300);
  await page.locator(".file-item .file-item-close").first().click();
  await closeAndDelete(page);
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
  await expect(kept(third)).toHaveCount(0);
  expect((await allFiles(page)).filter((name) => name === "recording.json").length).toBe(2);
});

const closesEntry = async (page: Page) => {
  await page.bringToFront();
  await entries(page).first().hover();
  await undoTime(page, 300);
  await page.locator(".file-item .file-item-close").first().click();
  await closeAndDelete(page);
  await expect(entries(page)).toHaveCount(0);
};
const TAKEN = "This tab's unsaved recordings are now in another tab. Save them there.";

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

// ── Recordings that stay in memory too ──────────────────────────────────

const opensForShort = (page: Page, piece = PIECE) => openApp(page, KEPT, NEVER_LONG, piece);
const HEADING_DOWNLOAD = ".toolbar-badge-row button[title='Download WAV']";

test("a short recording is brought back when its tab was closed while it was made", async ({ page, context }) => {
  await opensForShort(page);
  await starts(page);
  await page.waitForTimeout(4_000);
  const name = await nameOf(page);
  const stored = (await storedFiles(page)).length;
  expect(stored).toBeGreaterThan(5);
  await page.close();
  const next = await nextPage(context, CUT);
  expect(await nameOf(next)).toBe(name);
  const samples = await soundInApp(next);
  expect(samples.length).toBeGreaterThanOrEqual((stored * PIECE) / 4);
  expectAllSound(samples, 2);
});

for (const [what, piece] of [
  ["with pieces", PIECE],
  ["with less sound than a piece", 100 * PIECE],
] as const) {
  test(`a stopped short recording ${what} is brought back whole`, async ({ page, context }) => {
    await opensForShort(page, piece);
    await starts(page);
    await page.waitForTimeout(2_500);
    await stops(page);
    const name = await nameOf(page);
    const before = await soundInApp(page);
    expectAllSound(before, 2);
    await endIsStored(page);
    expect((await storedFiles(page)).length > 0).toBe(piece === PIECE);
    await page.close();
    const next = await nextPage(context, WHOLE);
    expect(await nameOf(next)).toBe(name);
    expect(await soundInApp(next)).toEqual(before);
    const wav = expectWholeWav(await downloads(next, ".unsaved-banner"), 2);
    expect(wav.guano).not.toContain("Recovered");
    await next.close();
    await emptyPage(context);
  });
}

test("the stored copy of a short recording goes when it is downloaded, and Download stays", async ({ page, context }) => {
  await opensForShort(page);
  await starts(page);
  await page.waitForTimeout(2_500);
  await stops(page);
  await endIsStored(page);
  const first = await downloads(page, HEADING_DOWNLOAD);
  expectWholeWav(first, 2);
  await expect(unsaved(page)).toHaveCount(0);
  await expect(page.locator(".unsaved-banner")).toHaveCount(0);
  await expect(page.locator(".toolbar-badge-row .unsaved")).toHaveCount(0);
  await expect.poll(() => allFiles(page)).toEqual([]);
  // The user can have cancelled it in the browser's window.
  expect((await downloads(page, HEADING_DOWNLOAD)).equals(first)).toBe(true);
  expect((await downloads(page, ".file-item .badge-download-btn")).equals(first)).toBe(true);
  await page.close();
  await emptyPage(context);
});

test("a long recording can be downloaded again", async ({ page }) => {
  await openApp(page);
  await starts(page);
  await page.waitForTimeout(3_000);
  await stops(page);
  await endIsStored(page);
  const first = await downloads(page, HEADING_DOWNLOAD);
  expectWholeWav(first, 2);
  await expect(unsaved(page)).toHaveCount(0);
  await expect.poll(() => allFiles(page)).not.toContain("recording.json");
  expect((await downloads(page, HEADING_DOWNLOAD)).equals(first)).toBe(true);
});

test("closing a short recording deletes its stored copy", async ({ page, context }) => {
  await opensForShort(page);
  await starts(page);
  await page.waitForTimeout(2_000);
  await stops(page);
  await endIsStored(page);
  await closesEntry(page);
  await expect.poll(() => allFiles(page)).toEqual([]);
  // One that is being made.
  await starts(page);
  await page.waitForTimeout(2_000);
  expect((await storedFiles(page)).length).toBeGreaterThan(2);
  await closesEntry(page);
  await expect.poll(() => allFiles(page)).toEqual([]);
  await page.close();
  await emptyPage(context);
});

test("a short recording is whole, without a message, when nothing can be stored", async ({ page }) => {
  await page.addInitScript(() => {
    const full = () => Promise.reject(new DOMException("full", "QuotaExceededError"));
    FileSystemDirectoryHandle.prototype.getFileHandle = full;
    // The worker has functions of its own.
    const Real = window.Worker;
    window.Worker = function (url: string, options?: WorkerOptions) {
      if (!String(url).startsWith("blob:")) return new Real(url, options);
      const text = new XMLHttpRequest();
      text.open("GET", url, false);
      text.send();
      if (!text.responseText.includes("createSyncAccessHandle")) return new Real(url, options);
      const script = "throw new Error('no worker')";
      return new Real(URL.createObjectURL(new Blob([script], { type: "text/javascript" })), options);
    } as unknown as typeof Worker;
  });
  await opensForShort(page);
  await starts(page);
  await page.waitForTimeout(3_000);
  await stops(page);
  await page.waitForTimeout(500);
  await expect(toast(page)).toHaveCount(0);
  expect(await allFiles(page)).toEqual([]);
  expectAllSound(await soundInApp(page), 2);
  expectWholeWav(await downloads(page, ".unsaved-banner"), 2);
});

test("several short recordings are brought back, with the app's own sizes", async ({ page, context }) => {
  test.setTimeout(90_000);
  const opens = async (p: Page) => {
    await p.goto("/");
    await p.waitForFunction(() => "__oversample_read_samples" in window);
  };
  await opens(page);
  await starts(page);
  await page.waitForTimeout(2_000);
  await stops(page);
  await endIsStored(page);
  await starts(page);
  // More than one piece of 10 s.
  await expect.poll(async () => (await storedFiles(page)).length, { timeout: 30_000 }).toBe(1);
  await page.close();
  const next = await context.newPage();
  await opens(next);
  await expect(kept(next)).toHaveCount(2, { timeout: 30_000 });
  await next.getByRole("button", { name: "Open all" }).click();
  await expect(unsaved(next)).toHaveCount(2);
  await expect(keptList(next)).toHaveCount(0);
  const secs = async () => (await soundInApp(next)).length / RATE;
  const lengths = [];
  for (const i of [0, 1]) {
    await entries(next).nth(i).click();
    await next.waitForTimeout(1_000);
    lengths.push(await secs());
  }
  lengths.sort((a, b) => a - b);
  expect(lengths[0]).toBeGreaterThan(1.5);
  expect(lengths[1]).toBeCloseTo(10, 3);
});

/** Makes `count` recordings that end with this page. */
async function leavesRecordings(page: Page, count: number) {
  await openApp(page);
  for (let made = 1; made <= count; made++) {
    await starts(page);
    await page.waitForTimeout(1_500);
    await stops(page);
    await expect.poll(async () => (await allFiles(page)).filter((name) => name === "end.json").length).toBe(made);
  }
  await page.close();
}

const deleteAll = (page: Page) => page.getByRole("button", { name: "Delete all" });
const question = (page: Page) => page.getByRole("dialog", { name: /^Delete / });
const answers = (page: Page) => question(page).getByRole("button", { name: "Delete", exact: true }).click();
const marks = async (page: Page) => (await allFiles(page)).filter((name) => name === "recording.json").length;

async function listsRecordings(context: BrowserContext, count: number): Promise<Page> {
  const page = await context.newPage();
  await openApp(page);
  await expect(keptList(page)).toContainText(
    count === 1 ? "1 recording kept in this browser" : `${count} recordings kept in this browser`,
    { timeout: 30_000 },
  );
  await expect(entries(page)).toHaveCount(0);
  await expect(toast(page)).toHaveCount(0);
  return page;
}

test("recordings are listed, the newest first, and only the one that is asked for is opened", async ({ page, context }) => {
  await leavesRecordings(page, 5);
  const next = await listsRecordings(context, 5);
  await expect(kept(next)).toHaveCount(3);
  await next.getByRole("button", { name: "Show all 5" }).click();
  await expect(kept(next)).toHaveCount(5);
  const names = await next.locator(".unsaved-row-name").allInnerTexts();
  expect(names).toEqual([...names].sort().reverse());

  await keptButton(next, "Open", 1).click();
  await expect(entries(next)).toHaveCount(1);
  await expect(kept(next)).toHaveCount(4);
  await expect.poll(async () => (await snap(next)).currentFile).toBe(names[1]);
  // Opening does not save it.
  expect(await marks(next)).toBe(5);
  await next.close();
  await listsRecordings(context, 5);
});

test("a recording is downloaded from the list, and is not listed at the next visit", async ({ page, context }) => {
  await leavesRecordings(page, 2);
  const next = await listsRecordings(context, 2);
  const first = await downloads(next, ".unsaved-row button:text-is('Download')");
  expectWholeWav(first, 1);
  await expect(kept(next).first()).toContainText("Downloaded");
  await expect.poll(() => marks(next)).toBe(1);
  // The user can have cancelled it in the browser's window.
  expect((await downloads(next, ".unsaved-row button:text-is('Download')")).equals(first)).toBe(true);
  // Opened after that, it counts as saved.
  await opensKept(next);
  await expect(unsaved(next)).toHaveCount(0);
  await next.close();
  await listsRecordings(context, 1);
});

test("Delete asks, and then deletes one recording", async ({ page, context }) => {
  await leavesRecordings(page, 2);
  const next = await listsRecordings(context, 2);
  await keptButton(next, "Delete").click();
  await expect(question(next)).toContainText("Delete this recording?");
  await question(next).getByRole("button", { name: "Cancel" }).click();
  await expect(kept(next)).toHaveCount(2);
  await keptButton(next, "Delete").click();
  await answers(next);
  await expect(kept(next)).toHaveCount(1);
  await expect.poll(() => marks(next)).toBe(1);
  await next.close();
  await listsRecordings(context, 1);
});

test("Delete all deletes the recordings in the list, and no others", async ({ page, context }) => {
  await leavesRecordings(page, 3);
  const next = await listsRecordings(context, 3);
  // One is opened, and one is made now: both stay.
  await opensKept(next);
  await starts(next);
  await next.waitForTimeout(1_500);
  await stops(next);
  await expect(unsaved(next)).toHaveCount(2);
  await deleteAll(next).click();
  await expect(question(next)).toContainText("Delete 2 recordings?");
  await expect(question(next).locator("li")).toHaveCount(2);
  await next.keyboard.press("Escape");
  await expect(question(next)).toHaveCount(0);
  await expect(kept(next)).toHaveCount(2);
  await deleteAll(next).click();
  await answers(next);
  await expect(keptList(next)).toHaveCount(0);
  await expect(unsaved(next)).toHaveCount(2);
  await expect.poll(() => marks(next)).toBe(2);
});

test("recordings that another tab has taken over are not deleted", async ({ page, context }) => {
  await leavesRecordings(page, 2);
  const next = await listsRecordings(context, 2);
  const files = (await allFiles(next)).sort();
  const other = await plainPage(context);
  await next.bringToFront();
  await deleteAll(next).click();
  await takesLocks(other);
  await answers(next);
  await expect(next.getByText(TAKEN)).toBeVisible();
  await expect(kept(next)).toHaveCount(2);
  expect((await allFiles(next)).sort()).toEqual(files);
});

/** Presses "Keep for next visit" in the Record menu. */
async function setsKeep(page: Page, on: boolean) {
  await page.locator(".record-to-btn").first().click();
  const keep = page.getByRole("switch", { name: "Keep for next visit" });
  await keep.click();
  await expect(keep).toHaveAttribute("aria-checked", String(on));
  await expect(page.getByText("Deleted when this tab closes")).toHaveCount(on ? 0 : 1);
  await page.keyboard.press("Escape");
}

for (const long of [false, true]) {
  test(`with "Keep for next visit" off, a ${long ? "long" : "short"} recording is whole and does not come back`, async ({ page, context }) => {
    if (long) await openApp(page);
    else await opensForShort(page);
    await setsKeep(page, false);
    await starts(page);
    await page.waitForTimeout(3_500);
    // A long one does not fit in memory.
    expect((await storedFiles(page)).length > 0).toBe(long);
    expect(await allFiles(page)).not.toContain("recording.json");
    await stops(page);
    expectAllSound(await soundInApp(page), 2);
    await expect(page.locator(".unsaved-banner")).toHaveText("Unsaved recording. Click to download");
    await starts(page);
    await page.waitForTimeout(2_000);
    await page.close();
    // The choice is stored.
    const next = await emptyPage(context);
    await expect.poll(() => allFiles(next)).toEqual([]);
    await starts(next);
    await next.waitForTimeout(2_500);
    await stops(next);
    expect(await allFiles(next)).not.toContain("recording.json");
    // After a download, its files stay for some minutes: so this is last.
    expectWholeWav(await downloads(next, ".unsaved-banner"), 1);
  });
}

test("Keep for next visit applies to the recording being made, and leaves those that are kept", async ({ page, context }) => {
  await leavesRecordings(page, 1);
  const next = await listsRecordings(context, 1);
  await starts(next);
  await next.waitForTimeout(2_000);
  await setsKeep(next, false);
  await stops(next);
  await expect.poll(() => marks(next)).toBe(1);
  await starts(next);
  await next.waitForTimeout(1_500);
  await setsKeep(next, true);
  await next.waitForTimeout(1_000);
  await stops(next);
  await expect.poll(async () => (await allFiles(next)).filter((name) => name === "end.json").length).toBe(2);
  await expect.poll(() => marks(next)).toBe(2);
  await next.close();
  await listsRecordings(context, 2);
});

for (const long of [false, true]) {
  test(`annotations of a ${long ? "long" : "short"} recording are there when it is opened from the list`, async ({ page, context }) => {
    if (long) await openApp(page);
    else await opensForShort(page);
    await starts(page);
    await page.waitForTimeout(long ? 6_000 : 2_500);
    await stops(page);
    await endIsStored(page);
    await annotate(page, 0.3, 0.5);
    const regions = async (p: Page) => JSON.stringify((await snap(p)).regions);
    const made = await regions(page);
    // Saved a moment after the change.
    await page.waitForTimeout(2_000);
    await page.close();
    const next = await nextPage(context, WHOLE);
    await expect.poll(() => regions(next), { timeout: 15_000 }).toBe(made);
  });
}

test("the app says where a recording is kept", async ({ page }) => {
  await openApp(page);
  await expect(page.locator(".record-to-btn")).toContainText("To browser");
  await starts(page);
  await page.waitForTimeout(1_500);
  await stops(page);
  await expect(page.locator(".unsaved-banner")).toHaveText("Kept only in this browser. Click to download");
});
