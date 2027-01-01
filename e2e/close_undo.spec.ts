import { test, expect, type Page } from "@playwright/test";
import { annotate } from "./annotate";
import { closeAndDelete, closed, pressesUndo, undo, undoTime } from "./close_file";
import { MIC_ARGS, deleteMicFile, openApp, snap, soundInApp, starts, stops, storedFiles } from "./counting_mic";

/**
 * × in the file list closes a file, and its row says "Closed ..." with Undo for 10 s
 * (src/closing.rs, src/components/file_sidebar/closed_row.rs).
 */

test.use({ launchOptions: { args: MIC_ARGS } });
test.afterAll(deleteMicFile);

/** Mono 16-bit WAV of a quiet tone. */
function wav(rate: number, seconds: number, hz: number): Buffer {
  const n = Math.round(rate * seconds);
  const b = Buffer.alloc(44 + n * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(rate, 24);
  b.writeUInt32LE(rate * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) {
    b.writeInt16LE(Math.round(Math.sin((2 * Math.PI * hz * i) / rate) * 8000), 44 + i * 2);
  }
  return b;
}

const FILES = [
  { name: "kestrel.wav", mimeType: "audio/wav", buffer: wav(48_000, 1, 4_000) },
  { name: "moth.wav", mimeType: "audio/wav", buffer: wav(96_000, 1.5, 20_000) },
  { name: "owl.wav", mimeType: "audio/wav", buffer: wav(44_100, 2, 1_000) },
];

const rows = (page: Page) => page.locator(".file-item");
const row = (page: Page, name: string) => rows(page).filter({ hasText: name });
const names = (page: Page) => page.locator(".file-item .file-item-name").allTextContents();
const cross = (page: Page, name: string) => row(page, name).locator(".file-item-close");
/** All files that the app has, also the closed ones. */
const kept = async (page: Page) => (await snap(page)).files.map((f: { name: string }) => f.name);

async function start(page: Page, files = FILES) {
  await openApp(page);
  const tab = page.locator("button.toolbar-sidebar-tab-left");
  if (!(await tab.evaluate((e) => e.classList.contains("active")))) await tab.click();
  await opens(page, files);
}

/** Opens `files` one after another, so that the list has them in this order. */
async function opens(page: Page, files: typeof FILES) {
  for (const file of files) {
    const before = await rows(page).count();
    await page.locator('input[type="file"]').first().setInputFiles([file]);
    await expect(rows(page)).toHaveCount(before + 1, { timeout: 30_000 });
    await expect(page.locator(".file-item-loading")).toHaveCount(0, { timeout: 30_000 });
  }
}

async function shows(page: Page, name: string) {
  await row(page, name).locator(".file-item-name").click();
  await isOpen(page, name);
}

async function isOpen(page: Page, name: string) {
  await expect(row(page, name)).toHaveClass(/active/);
  await expect.poll(async () => (await snap(page)).currentFile).toBe(name);
}

/** Drags a selection over fractions of the file's length and of the picture's height. */
async function selects(page: Page, from: number, to: number) {
  const box = (await page.locator(".main-view .chart-stage > canvas").first().boundingBox())!;
  const s = await snap(page);
  const px = (at: number) => box.x + (box.width * (at * s.duration - s.scrollOffset)) / s.visibleTime;
  await page.mouse.move(px(from), box.y + box.height * 0.3);
  await page.mouse.down();
  await page.mouse.move(px(to), box.y + box.height * 0.6, { steps: 5 });
  await page.mouse.up();
  await expect.poll(async () => (await snap(page)).selection).not.toBeNull();
}

async function zoomsIn(page: Page) {
  const box = (await page.locator(".main-view .chart-stage > canvas").first().boundingBox())!;
  await page.mouse.move(box.x + box.width * 0.7, box.y + box.height / 2);
  await page.keyboard.down("Control");
  for (let i = 0; i < 12; i++) await page.mouse.wheel(0, -120);
  await page.keyboard.up("Control");
  await expect.poll(async () => (await snap(page)).scrollOffset).toBeGreaterThan(0.05);
}

test("Undo opens the closed file again, as it was", async ({ page }) => {
  await start(page);
  await shows(page, "moth.wav");
  await annotate(page, 0.2, 0.5);
  await selects(page, 0.6, 0.8);
  await zoomsIn(page);
  const before = await snap(page);

  await cross(page, "moth.wav").click();
  await expect(closed(page)).toHaveText("Closed moth.wavUndo");
  expect(await names(page)).toEqual(["kestrel.wav", "owl.wav"]);
  await isOpen(page, "kestrel.wav");
  await expect.poll(async () => (await snap(page)).regions.length).toBe(0);

  await pressesUndo(page);
  await expect(closed(page)).toHaveCount(0);
  expect(await names(page)).toEqual(["kestrel.wav", "moth.wav", "owl.wav"]);
  await isOpen(page, "moth.wav");
  await expect.poll(async () => (await snap(page)).scrollOffset).toBeCloseTo(before.scrollOffset, 6);
  const after = await snap(page);
  for (const key of ["regions", "selection", "zoom", "sampleRate"]) expect(after[key]).toEqual(before[key]);
});

test("Undo of a file that was not open leaves the open one", async ({ page }) => {
  await start(page);
  await shows(page, "owl.wav");
  await cross(page, "kestrel.wav").click();
  await isOpen(page, "owl.wav");
  await pressesUndo(page);
  expect(await names(page)).toEqual(["kestrel.wav", "moth.wav", "owl.wav"]);
  await isOpen(page, "owl.wav");
});

test("Undo does not take the user from the file that they opened since", async ({ page }) => {
  await start(page);
  await shows(page, "moth.wav");
  await cross(page, "moth.wav").click();
  await isOpen(page, "kestrel.wav");
  await shows(page, "owl.wav");
  await pressesUndo(page);
  await expect(rows(page)).toHaveCount(3);
  await isOpen(page, "owl.wav");
});

test("Undo of the only file, and of two closed one after the other", async ({ page }) => {
  await start(page, FILES.slice(0, 2));
  await shows(page, "moth.wav");
  await cross(page, "moth.wav").click();
  await isOpen(page, "kestrel.wav");
  await page.waitForTimeout(600);
  await cross(page, "kestrel.wav").click();
  await expect(rows(page)).toHaveCount(0);
  await expect(closed(page)).toHaveText(["Closed kestrel.wavUndo", "Closed moth.wavUndo"]);
  await expect(page.getByText("No recordings open")).toBeVisible();
  expect((await snap(page)).currentFile).toBeNull();

  await pressesUndo(page, "kestrel.wav");
  await isOpen(page, "kestrel.wav");
  await expect(page.getByText("No recordings open")).toHaveCount(0);
  await pressesUndo(page, "moth.wav");
  expect(await names(page)).toEqual(["kestrel.wav", "moth.wav"]);
});

test("Undo opens the file that was open first, when the one opened in its place was closed too", async ({ page }) => {
  await start(page);
  await shows(page, "owl.wav");
  for (const [name, next] of [["owl.wav", "moth.wav"], ["moth.wav", "kestrel.wav"]]) {
    await page.waitForTimeout(600);
    await cross(page, name).click();
    await isOpen(page, next);
  }
  await pressesUndo(page, "owl.wav");
  await isOpen(page, "owl.wav");
  await page.waitForTimeout(600);
  await cross(page, "owl.wav").click();
  await page.waitForTimeout(600);
  await cross(page, "kestrel.wav").click();
  await expect(rows(page)).toHaveCount(0);
  await pressesUndo(page, "owl.wav");
  await isOpen(page, "owl.wav");
});

test("Ctrl+Z after an annotation and × brings the file back with its annotation", async ({ page }) => {
  await start(page);
  await shows(page, "moth.wav");
  await annotate(page, 0.2, 0.5);
  await cross(page, "moth.wav").click();
  await isOpen(page, "kestrel.wav");
  await page.keyboard.press("Control+z");
  await isOpen(page, "moth.wav");
  await expect.poll(async () => (await snap(page)).regions.length).toBe(1);
  // Its label, then the annotation.
  await page.keyboard.press("Control+z");
  await page.keyboard.press("Control+z");
  await expect.poll(async () => (await snap(page)).regions.length).toBe(0);
});

test("the Denoised switch goes to the copy that is still open", async ({ page }) => {
  const copies = ["bat.wav", "bat (denoised).wav", "bat (denoised, heavy).wav"];
  await start(page, copies.map((name) => ({ ...FILES[1], name })));
  await shows(page, "bat.wav");
  await cross(page, "bat (denoised).wav").click();
  await page.keyboard.press("d");
  await isOpen(page, "bat (denoised, heavy).wav");
  await page.keyboard.press("d");
  await isOpen(page, "bat.wav");
});

test("closing the file that plays stops it, and Undo does not start it", async ({ page }) => {
  await start(page, [FILES[0], { ...FILES[1], buffer: wav(96_000, 30, 2_000) }]);
  await shows(page, "moth.wav");
  await page.keyboard.press("Space");
  await expect.poll(async () => (await snap(page)).isPlaying).toBe(true);
  await cross(page, "moth.wav").click();
  await expect.poll(async () => (await snap(page)).isPlaying).toBe(false);
  await pressesUndo(page);
  await isOpen(page, "moth.wav");
  expect((await snap(page)).isPlaying).toBe(false);
});

test("the other rows stay where they are, and Undo is where × was", async ({ page }) => {
  await start(page);
  const next = (await cross(page, "owl.wav").boundingBox())!;
  const x = (await cross(page, "moth.wav").boundingBox())!;
  await cross(page, "moth.wav").click();
  await expect(closed(page)).toHaveCount(1);
  expect(await cross(page, "owl.wav").boundingBox()).toEqual(next);
  const button = (await undo(page).boundingBox())!;
  const [cx, cy] = [x.x + x.width / 2, x.y + x.height / 2];
  expect(cx).toBeGreaterThan(button.x);
  expect(cx).toBeLessThan(button.x + button.width);
  expect(cy).toBeGreaterThan(button.y);
  expect(cy).toBeLessThan(button.y + button.height);
});

test("a double-click on × closes one file, and one on Undo brings it back", async ({ page }) => {
  await start(page);
  await shows(page, "owl.wav");
  await cross(page, "moth.wav").dblclick();
  await page.waitForTimeout(600);
  expect(await names(page)).toEqual(["kestrel.wav", "owl.wav"]);
  await expect(closed(page)).toHaveCount(1);
  await undo(page).dblclick();
  await page.waitForTimeout(600);
  expect(await names(page)).toEqual(["kestrel.wav", "moth.wav", "owl.wav"]);
  await isOpen(page, "owl.wav");
});

test("× and Undo with the keyboard", async ({ page }) => {
  await start(page);
  await shows(page, "owl.wav");
  await cross(page, "moth.wav").focus();
  await page.keyboard.press("Enter");
  await expect(undo(page)).toBeFocused();
  await expect(undo(page)).toHaveAccessibleName("Undo closing moth.wav");
  await page.keyboard.press("Enter");
  await expect(rows(page)).toHaveCount(3);
  await expect(cross(page, "moth.wav")).toBeFocused();
});

test("the rows stay in place while the keyboard is used in the list", async ({ page }) => {
  await start(page);
  await undoTime(page, 1_000);
  await cross(page, "kestrel.wav").focus();
  await page.keyboard.press("Enter");
  await expect(undo(page, "kestrel.wav")).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(cross(page, "moth.wav")).toBeFocused();
  await page.waitForTimeout(3_000);
  await expect(closed(page)).toHaveCount(1);
  await expect(cross(page, "moth.wav")).toBeFocused();
  await page.locator(".file-sort-select").focus();
  await expect(closed(page)).toHaveCount(0, { timeout: 5_000 });
});

test("after its time the file is gone, and the open one keeps its picture and plays on", async ({ page }) => {
  await start(page, [FILES[0], { ...FILES[1], buffer: wav(96_000, 60, 20_000) }]);
  await shows(page, "moth.wav");
  await undoTime(page, 2_000);
  await page.keyboard.press("Space");
  await expect.poll(async () => (await snap(page)).isPlaying).toBe(true);
  await page.waitForTimeout(1_500);
  // The brightest pixel of the tone's row, in each frame.
  await page.evaluate(() => {
    const canvas = document.querySelector(".main-view .chart-stage > canvas") as HTMLCanvasElement;
    const seen: number[] = [];
    (window as any).__seen = seen;
    const look = () => {
      const c = document.createElement("canvas");
      [c.width, c.height] = [40, 40];
      const g = c.getContext("2d")!;
      g.drawImage(canvas, canvas.width * 0.2, 0, canvas.width * 0.6, canvas.height, 0, 0, 40, 40);
      const d = g.getImageData(0, 0, 40, 40).data;
      let sum = 0;
      for (let i = 0; i < d.length; i += 4) sum += d[i] + d[i + 1] + d[i + 2];
      seen.push(sum / 1600);
      requestAnimationFrame(look);
    };
    look();
  });
  await cross(page, "kestrel.wav").click();
  await page.mouse.move(700, 400);
  await expect(closed(page)).toHaveCount(1);
  await expect(closed(page)).toHaveCount(0, { timeout: 6_000 });
  expect(await kept(page)).toEqual(["moth.wav"]);
  await isOpen(page, "moth.wav");
  await page.waitForTimeout(500);
  expect((await snap(page)).isPlaying).toBe(true);
  const seen: number[] = await page.evaluate(() => (window as any).__seen);
  const usual = [...seen].sort((a, b) => a - b)[seen.length >> 1];
  expect(usual).toBeGreaterThan(5);
  expect(Math.min(...seen)).toBeGreaterThan(usual * 0.7);
});

/** How many of 40 places across the view have their full tile. */
const fullTiles = (page: Page) =>
  page.evaluate(() => (window as any).__oversample_view_tiles(40) as { full: number; points: unknown[] });

test("the open file keeps its tiles when a closed one leaves the list", async ({ page }) => {
  const long = { ...FILES[1], buffer: wav(192_000, 120, 20_000) };
  await start(page, [FILES[0], long]);
  await shows(page, "moth.wav");
  await page.evaluate(() => (window as any).__oversample_preload_off());
  await undoTime(page, 1_000);
  await expect.poll(async () => (await fullTiles(page)).full).toBe(40);
  // The fewest tiles that the view had in any frame, and whether it was built again.
  await page.evaluate(() => {
    const w = window as any;
    const canvas = () => document.querySelector(".main-view .chart-stage > canvas");
    const first = canvas();
    w.__seen = { fewest: 40, same: true };
    const look = () => {
      w.__seen.fewest = Math.min(w.__seen.fewest, w.__oversample_view_tiles(40).full);
      w.__seen.same &&= canvas() === first;
      requestAnimationFrame(look);
    };
    look();
  });
  await cross(page, "kestrel.wav").click();
  await page.mouse.move(700, 400);
  await expect.poll(async () => (await kept(page)).length, { timeout: 6_000 }).toBe(1);
  await page.waitForTimeout(500);
  expect(await page.evaluate(() => (window as any).__seen)).toEqual({ fewest: 40, same: true });
});

test("tiles that are being made when a closed file leaves the list are still made", async ({ page }) => {
  await start(page, [FILES[0], { ...FILES[1], buffer: wav(192_000, 120, 20_000) }]);
  await shows(page, "moth.wav");
  await page.evaluate(() => (window as any).__oversample_preload_off());
  await undoTime(page, 1_000);
  await cross(page, "kestrel.wav").click();
  await expect(closed(page)).toHaveCount(1);
  // A slow device, and scrolling to parts without tiles until the closed file is gone.
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 12 });
  const full = await page.evaluate(async () => {
    const w = window as any;
    const canvas = document.querySelector(".main-view .chart-stage > canvas") as HTMLCanvasElement;
    const r = canvas.getBoundingClientRect();
    const at = { bubbles: true, cancelable: true, clientX: r.x + r.width / 2, clientY: r.y + r.height / 2 };
    const start = performance.now();
    while (w.__oversample_test().files.length > 1 && performance.now() - start < 8_000) {
      // About 4 s of sound at a time (0.8 s for each event, at most): soon past the tiles that
      // were made ahead before preloading was off.
      for (let i = 0; i < 5; i++) canvas.dispatchEvent(new WheelEvent("wheel", { deltaX: 480, ...at }));
      await new Promise((r) => setTimeout(r, 50));
    }
    return w.__oversample_view_tiles(40).full;
  });
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 1 });
  expect((await snap(page)).scrollOffset).toBeGreaterThan(8);
  expect(full).toBeLessThan(40);
  await expect.poll(async () => (await fullTiles(page)).full, { timeout: 7_000 }).toBe(40);
});

const LONG = { ...FILES[2], buffer: wav(48_000, 120, 1_000) };

/** Opens a large file and holds the reads that are made once it is in the list, until `release`.
 * The view shows more than 30 s, so that the file is not open before the first of them is done. */
async function opensLarge(page: Page) {
  // None while the main view is built again for the file that was opened last.
  const canvas = page.locator(".main-view .chart-stage > canvas").first();
  let box: Awaited<ReturnType<typeof canvas.boundingBox>> = null;
  await expect.poll(async () => (box = await canvas.boundingBox())).not.toBeNull();
  await page.mouse.move(box!.x + box!.width / 2, box!.y + box!.height / 2);
  await page.keyboard.down("Control");
  for (let i = 0; i < 30; i++) await page.mouse.wheel(0, 120);
  await page.keyboard.up("Control");
  await expect.poll(async () => (await snap(page)).visibleTime).toBeGreaterThan(60);
  await page.evaluate(() => (window as any).__oversample_set_stream_threshold(1));
  await page.evaluate(() => {
    const w = window as any;
    const count = w.__oversample_test().files.length;
    const read = FileReader.prototype.readAsArrayBuffer;
    w.__held = [];
    w.__readsGoOn = () => (FileReader.prototype.readAsArrayBuffer = read);
    FileReader.prototype.readAsArrayBuffer = function (blob: Blob) {
      if (w.__oversample_test().files.length === count) read.call(this, blob);
      else w.__held.push(() => read.call(this, blob));
    };
  });
  const large = { name: "large.wav", mimeType: "audio/wav", buffer: wav(48_000, 90, 15_000) };
  await page.locator('input[type="file"]').first().setInputFiles([large]);
  await expect(row(page, "large.wav")).toHaveCount(1, { timeout: 30_000 });
  await expect.poll(() => page.evaluate(() => (window as any).__held.length)).toBeGreaterThan(0);
  // New reads are no longer held.
  await page.evaluate(() => (window as any).__readsGoOn());
  return { release: () => page.evaluate(() => (window as any).__held.splice(0).forEach((go: () => void) => go())) };
}

test("a large file that is still being read gets its own picture when another one leaves the list", async ({ page }) => {
  await start(page, [FILES[0], FILES[1], LONG]);
  await undoTime(page, 500);
  const { release } = await opensLarge(page);
  await cross(page, "kestrel.wav").click();
  await page.mouse.move(700, 400);
  await expect.poll(async () => (await kept(page)).length, { timeout: 6_000 }).toBe(3);
  await release();
  await isOpen(page, "large.wav");
  // The part of the view that the recording fills.
  const share = 90 / (await snap(page)).visibleTime;
  await expect.poll(async () => (await fullTiles(page)).full, { timeout: 15_000 }).toBeGreaterThan(40 * share - 2);
});

test("a large file that is still being read gets its own hashes when another one is opened", async ({ page }) => {
  await start(page, [LONG]);
  const { release } = await opensLarge(page);
  await page.evaluate(() => (window as any).__oversample_set_stream_threshold(null));
  await page.locator('input[type="file"]').first().setInputFiles([FILES[1]]);
  await expect(row(page, "moth.wav")).toHaveCount(1, { timeout: 30_000 });
  await release();
  await expect(page.locator(".file-item-loading")).toHaveCount(0, { timeout: 30_000 });
  await shows(page, "large.wav");
  await page.locator('button[title="Show info panel"]').click();
  const hash = page.locator('.file-identity .hash-row[data-hash="blake3"]');
  await expect(hash).toHaveAttribute("data-state", "computed", { timeout: 15_000 });
});

test("the row stays while the mouse is over it or Undo has the focus", async ({ page }) => {
  await start(page);
  await undoTime(page, 500);
  await cross(page, "moth.wav").click();
  // The mouse is still there from the press on ×, which does not count.
  await expect(closed(page)).toHaveCount(0, { timeout: 4_000 });

  await cross(page, "owl.wav").click();
  const box = (await closed(page).boundingBox())!;
  await page.mouse.move(box.x + 30, box.y + box.height / 2);
  await page.mouse.move(box.x + 60, box.y + box.height / 2);
  await page.waitForTimeout(2_500);
  await expect(closed(page)).toHaveCount(1);
  await page.mouse.move(700, 400);
  await expect(closed(page)).toHaveCount(0, { timeout: 4_000 });
  expect(await kept(page)).toEqual(["kestrel.wav"]);
});

test("an unsaved recording comes back with its sound, or its files are deleted", async ({ page }) => {
  await start(page, []);
  await starts(page);
  await page.waitForTimeout(2_000);
  await stops(page);
  const sound = await soundInApp(page);
  expect((await storedFiles(page)).length).toBeGreaterThan(0);

  await rows(page).first().hover();
  await rows(page).locator(".file-item-close").click();
  await closeAndDelete(page);
  await expect(closed(page)).toHaveText(/^Closed batcap_.*Undo$/);
  await pressesUndo(page);
  await expect(rows(page).locator(".file-unsaved-asterisk")).toHaveCount(1);
  expect(await soundInApp(page)).toEqual(sound);
  expect((await storedFiles(page)).length).toBeGreaterThan(0);

  await undoTime(page, 500);
  await rows(page).locator(".file-item-close").click();
  await closeAndDelete(page);
  await expect(closed(page)).toHaveCount(0, { timeout: 5_000 });
  await expect.poll(async () => (await storedFiles(page)).length).toBe(0);
});

test("× on a recording that is being made stops it, and Undo has all of it", async ({ page }) => {
  await start(page, []);
  await starts(page);
  await page.waitForTimeout(1_500);
  await rows(page).first().hover();
  await rows(page).first().locator(".file-item-close").click();
  await expect(page.getByText("It is still recording. Closing stops it and deletes it.")).toBeVisible();
  await closeAndDelete(page);
  await expect.poll(async () => (await snap(page)).recording).toBe(false);
  await expect(closed(page)).toHaveCount(1);
  await pressesUndo(page);
  await expect(rows(page).locator(".file-unsaved-asterisk")).toHaveCount(1);
  await expect.poll(async () => (await snap(page)).duration).toBeGreaterThan(1.4);
});

test("a closed file is not among the files of a new project", async ({ page }) => {
  await start(page);
  await cross(page, "moth.wav").click();
  await tab(page, "Project").click();
  await page.locator("button", { hasText: "Create project" }).click();
  await expect(page.locator(".project-file-item")).toHaveCount(2);
  await expect(page.locator(".project-file-item", { hasText: "moth.wav" })).toHaveCount(0);
});

const left = (page: Page) => page.locator(".sidebar:not(.right-sidebar)");
const tab = (page: Page, name: string) => left(page).getByRole("button", { name: new RegExp(`^${name}`) }).first();

/** Opens a timeline of the files `members`. */
async function opensTimeline(page: Page, members: string[]) {
  await tab(page, "Project").click();
  await page.locator("button", { hasText: "Create project" }).click();
  const items = page.locator(".project-file-item");
  await items.filter({ hasText: members[0] }).click();
  for (const m of members.slice(1)) {
    await items.filter({ hasText: m }).click({ modifiers: ["Control"] });
  }
  await page.locator("button", { hasText: "Create Timeline" }).click();
  await inTimeline(page, members);
  await tab(page, "Files").click();
  await expect(rows(page).first()).toBeVisible();
}

const inTimeline = (page: Page, members: string[] | null) =>
  expect.poll(async () => (await snap(page)).timelineFiles?.sort() ?? null).toEqual(members);

test("a file of the open timeline leaves it and comes back", async ({ page }) => {
  await start(page);
  await opensTimeline(page, ["kestrel.wav", "moth.wav", "owl.wav"]);
  await cross(page, "moth.wav").click();
  await inTimeline(page, ["kestrel.wav", "owl.wav"]);
  await pressesUndo(page);
  await inTimeline(page, ["kestrel.wav", "moth.wav", "owl.wav"]);
  expect((await snap(page)).currentFile).toBeNull();

  await undoTime(page, 500);
  await cross(page, "kestrel.wav").click();
  await expect(closed(page)).toHaveCount(0, { timeout: 5_000 });
  await inTimeline(page, ["moth.wav", "owl.wav"]);
});

test("a timeline that needs the closed file comes back with it", async ({ page }) => {
  await start(page);
  await opensTimeline(page, ["kestrel.wav", "moth.wav"]);
  await cross(page, "kestrel.wav").click();
  await inTimeline(page, null);
  await pressesUndo(page);
  await inTimeline(page, ["kestrel.wav", "moth.wav"]);

  // Not when the user has opened a file since.
  await page.waitForTimeout(600);
  await cross(page, "kestrel.wav").click();
  await inTimeline(page, null);
  await shows(page, "owl.wav");
  await pressesUndo(page);
  await expect(rows(page)).toHaveCount(3);
  await inTimeline(page, null);
  await isOpen(page, "owl.wav");
});

test("the closed file keeps its place in the sorted list", async ({ page }) => {
  await start(page, [FILES[2], FILES[0], FILES[1]]);
  await page.locator(".file-sort-select").selectOption("Name");
  expect(await names(page)).toEqual(["kestrel.wav", "moth.wav", "owl.wav"]);
  await cross(page, "moth.wav").click();
  const texts = await page.locator(".file-item .file-item-name, .file-closed-name").allTextContents();
  expect(texts).toEqual(["kestrel.wav", "Closed moth.wav", "owl.wav"]);
  await pressesUndo(page);
  expect(await names(page)).toEqual(["kestrel.wav", "moth.wav", "owl.wav"]);
});

test.describe("on a phone", () => {
  test.use({
    viewport: { width: 375, height: 812 },
    isMobile: true,
    hasTouch: true,
    userAgent:
      "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Mobile Safari/537.36",
  });

  test("a tap on Undo brings the file back and leaves the list open", async ({ page }) => {
    await start(page, FILES.slice(0, 2));
    // Opening a file closed the list.
    await page.locator("button.toolbar-sidebar-tab-left").tap();
    await expect(left(page)).not.toHaveClass(/collapsed/);
    await cross(page, "moth.wav").tap();
    await expect(closed(page)).toHaveCount(1);
    expect((await undo(page).boundingBox())!.height).toBeGreaterThanOrEqual(36);
    await page.waitForTimeout(600);
    await undo(page).tap();
    await expect(rows(page)).toHaveCount(2);
    await expect(left(page)).not.toHaveClass(/collapsed/);
  });
});
