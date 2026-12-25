import { test, expect, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";
import { HEARS, V3_BYTES, V3_CLASSES, V3_CRICKET, V3_FILE, status, storeModels, type WorkerOptions } from "./fake_classifier";
import { openIn } from "./streamed_util";

/**
 * Two parts of a recording kept in different sessions, or one kept again: a set
 * leaves out only the windows and boxes that the other set really has
 * (`src/kept/beside.rs`).
 */

test.use({ viewport: { width: 1280, height: 800 } });
test.setTimeout(180_000);

const V3 = "BirdNET+ V3.0";
const BOTH = "Birds and bats";
const FILES = [
  { name: V3_FILE, bytes: V3_BYTES },
  { name: "birdbox-just-bird-v2.1.0-demo-fp16.onnx", bytes: 21_150_203 },
];
const LEFT_HZ = 3000;
const RIGHT_HZ = 5000;
const OPTIONS: WorkerOptions = {
  analyse: true,
  waitMs: 20,
  tones: [LEFT_HZ, RIGHT_HZ],
  classes: V3_CLASSES,
  boxes: true,
  passes: true,
  findBoxes: false,
};

let dir = "";
test.beforeAll(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-neighbours-"));
});
test.afterAll(() => fs.rmSync(dir, { recursive: true, force: true }));

/** `secs` seconds at 48 kHz with quiet noise and `tones` ([from, to, Hz]). */
function recording(name: string, secs: number, tones: [number, number, number][]): string {
  const rate = 48_000;
  const n = rate * secs;
  const b = Buffer.alloc(44 + 2 * n);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + 2 * n, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(rate, 24);
  b.writeUInt32LE(rate * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(2 * n, 40);
  let seed = 7;
  for (let i = 0; i < n; i++) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    let v = (seed / 0xffffffff - 0.5) * 0.002;
    for (const [from, to, hz] of tones) {
      if (i >= from * rate && i < to * rate) v += 0.05 * Math.sin((2 * Math.PI * hz * i) / rate);
    }
    b.writeInt16LE(Math.round(v * 32767), 44 + 2 * i);
  }
  const file = path.join(dir, name);
  fs.writeFileSync(file, b);
  return file;
}

async function openTab(page: Page, name: string) {
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  await tabs.click();
  await page.locator(".sidebar-tab-option", { hasText: name }).dispatchEvent("mousedown");
}
async function pickMethod(page: Page, name: string) {
  await page.locator(".cd-method-btn").click();
  await page.locator(".cd-method-opt .preset-main").getByText(name, { exact: true }).click();
  await expect(page.locator(".cd-method-name")).toHaveText(name);
}
/** Load the page again, as a new session, with `file` under Birds and bats. */
async function session(page: Page, file: string) {
  await page.goto("/");
  await openTab(page, "Call detection");
  await pickMethod(page, BOTH);
  await openIn(page, file, null);
}
const runIs = async (page: Page) => (await status(page)).run;
const ended = (page: Page) => expect.poll(() => runIs(page), { timeout: 90_000 }).toMatch(/^(Done|Idle)/);

/** The files with annotations, changed by `edit`: text to find and to put. */
const saved = (page: Page, edit?: [string, string]): Promise<string> =>
  page.evaluate(async (edit) => {
    let all = "";
    try {
      const root = await navigator.storage.getDirectory();
      const files = await root.getDirectoryHandle("oversample-annotations");
      const entries = (files as unknown as { entries(): AsyncIterable<[string, FileSystemFileHandle]> }).entries();
      for await (const [, file] of entries) {
        let text = await (await file.getFile()).text();
        if (edit) {
          text = text.replace(edit[0], edit[1]);
          const out = await file.createWritable();
          await out.write(text);
          await out.close();
        }
        all += text;
      }
    } catch {
      // No annotations yet.
    }
    return all;
  }, edit);

type Kept = { set: string; from: number; to: number; label: string };
/** The annotations on this device, in time order. */
async function kept(page: Page): Promise<Kept[]> {
  // The .batm file is saved a moment after the change.
  await page.waitForTimeout(2500);
  const value = (a: string, key: string) => a.match(new RegExp(`\\n {2}${key}: (.*)`))?.[1] ?? "";
  return (await saved(page))
    .split("\ngenerated:")[0]
    .split(/\n- id: /)
    .slice(1)
    .map((a) => ({
      set: a.match(/auto=([^\s'"]+)/)?.[1] ?? "",
      from: Number(value(a, "time_start")),
      to: Number(value(a, "time_end")),
      label: value(a, "label"),
    }))
    .sort((a, b) => a.from - b.from);
}
async function keep(page: Page) {
  const add = page.locator(".cd-add-btn");
  if (!(await add.isVisible())) await page.locator('.cd-fold[data-fold$="annotate"] .cd-fold-head').click();
  await add.click();
}

/** Analyse with BirdNET+ V3.0 each of `parts` ([from, to, step] in seconds). */
async function analyseV3(page: Page, ...parts: [number, number, number][]) {
  for (const part of parts) {
    await page.evaluate(([from, to, step]) => {
      type Hook = { analyseRange: (c: string, a: number, b: number) => boolean };
      const hook = (window as unknown as { __oversample_classifier: Hook }).__oversample_classifier;
      hook.analyseRange(`birdnet-v3@${step}`, from, to);
    }, part);
    await expect.poll(() => runIs(page), { timeout: 60_000 }).toMatch(/^Done /);
  }
  await pickMethod(page, V3);
  await ended(page);
}

test("BirdNET+ V3.0: a set with two steps does not hide a window that it lacks", async ({ page }) => {
  await storeModels(page, OPTIONS, FILES);
  // The window from 8 s has both tones. The first set has the one from 9 s, with
  // the other tone alone.
  const file = recording("steps.wav", 21, [[0.2, 8.9, LEFT_HZ], [8.9, 21, RIGHT_HZ]]);
  await session(page, file);
  await analyseV3(page, [0.5, 10, 3], [2.2, 4.4, 1]);
  await keep(page);
  const first = await kept(page);
  expect(first.at(-1)).toMatchObject({ from: 9, to: 12 });
  await session(page, file);
  await analyseV3(page, [10.2, 21, 1]);
  await keep(page);
  const second = (await kept(page)).filter((a) => a.set !== first[0].set);
  expect(second[0].label).toContain(HEARS.both);
  expect(second[0].from).toBe(8);
});

test.describe("BirdNET+ V3.0 with a 1 s step, parts 3.8 s apart", () => {
  const FIRST = [1, 10.4] as const;
  const SECOND = [14.2, 21] as const;
  const file = () => recording("gap.wav", 21, [[0.2, 13, LEFT_HZ], [13, 21, RIGHT_HZ]]);

  const analyse = (page: Page, ...parts: (readonly [number, number])[]) =>
    analyseV3(page, ...parts.map(([from, to]): [number, number, number] => [from, to, 1]));
  /** Of the first part. Its last window is from 10 to 13 s. */
  const ofFirst = async (page: Page) => (await kept(page)).filter((a) => a.to <= 13 && a.from < 12);

  test("the first part is kept whole after the second one", async ({ page }) => {
    await storeModels(page, OPTIONS, FILES);
    await session(page, file());
    await analyse(page, SECOND);
    await keep(page);
    expect((await kept(page))[0].from).toBe(12);
    await session(page, file());
    await analyse(page, FIRST);
    await keep(page);
    const all = await ofFirst(page);
    expect(all).toHaveLength(11);
    expect([all[10].from, all[10].to]).toEqual([11, 13]);
  });

  test("the first part is the same when it is kept or made again", async ({ page }) => {
    await storeModels(page, OPTIONS, FILES);
    await session(page, file());
    await analyse(page, FIRST, SECOND);
    await keep(page);
    const before = await kept(page);
    expect(before).toHaveLength(18);
    await session(page, file());
    await analyse(page, FIRST);
    await keep(page);
    expect(await kept(page)).toEqual(before);

    // The user makes its last annotation shorter.
    await page.goto("/");
    await saved(page, ["time_start: 11.0\n  time_end: 13.0", "time_start: 11.0\n  time_end: 11.9"]);
    await session(page, file());
    await expect.poll(async () => (await kept(page)).some((a) => a.to === 11.9)).toBe(true);
    await openTab(page, "Annotations");
    await page.locator(`.kept-set[data-kept="${before[0].set}"] .kept-set-regenerate`).click();
    await expect(page.getByText(/regenerated\./).first()).toBeVisible({ timeout: 60_000 });
    expect(await kept(page)).toEqual(before);
  });
});

test("Birds and bats: a cricket over the edge of two parts kept one after the other has no gap", async ({ page }) => {
  await storeModels(page, { ...OPTIONS, leftClass: V3_CRICKET }, FILES);
  const file = recording("cricket.wav", 40, [[8.5, 40, LEFT_HZ]]);
  for (const [from, to] of [[0.5, 10], [10.2, 39]]) {
    await session(page, file);
    await expect.poll(() => status(page).then((s) => s.boxes?.[0]?.samples ?? 0), { timeout: 60_000 }).toBeGreaterThan(0);
    await expect.poll(() => runIs(page)).toBe("Idle");
    await analysePart(page, from, to);
    await keep(page);
    // Saved, before the page is loaded again.
    await kept(page);
  }
  const all = await kept(page);
  expect(new Set(all.map((a) => a.set)).size).toBe(2);
  const crickets = all.filter((a) => a.label.startsWith("House Cricket"));
  let end = 9;
  for (const a of crickets) {
    expect(a.from).toBeLessThanOrEqual(end + 0.01);
    end = Math.max(end, a.to);
  }
  expect(end).toBeGreaterThan(38);
});

/** Select these seconds and analyse them. */
async function analysePart(page: Page, from: number, to: number) {
  const canvas = page.locator(".main-view .chart-stage > canvas").first();
  for (let i = 0; i < 14; i++) {
    await canvas.hover();
    await page.keyboard.down("Control");
    await page.mouse.wheel(0, 200);
    await page.keyboard.up("Control");
    await page.waitForTimeout(40);
  }
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  const box = (await canvas.boundingBox())!;
  const view = await page.evaluate(() =>
    (window as unknown as { __oversample_test: () => { scrollOffset: number; visibleTime: number } }).__oversample_test(),
  );
  const x = (t: number) => box.x + (t - view.scrollOffset) * (box.width / view.visibleTime);
  await page.mouse.move(x(from), box.y + box.height * 0.3);
  await page.mouse.down();
  await page.mouse.move(x(to), box.y + box.height * 0.7, { steps: 5 });
  await page.mouse.up();
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: /^\s*Selection/ }).first().click();
  await page.getByRole("button", { name: "Analyse this part", exact: true }).click();
  await expect(page.getByRole("button", { name: "Stop", exact: true })).toBeVisible();
  await ended(page);
  await expect(page.getByRole("button", { name: "Stop", exact: true })).toHaveCount(0);
}
