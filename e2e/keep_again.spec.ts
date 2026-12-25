import { test, expect, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";
import { LEFT, RIGHT, V3_BYTES, V3_CLASSES, V3_FILE, openWithModels, status, wav, type StoredFile } from "./fake_classifier";

/**
 * Regenerate with nothing changed gives the annotations that Keep made, one by
 * one (src/kept/, src/classifier/parts.rs), for each classifier, each step the
 * app offers, the whole recording and a part of it. A stand-in worker scores
 * the windows, so which windows a set has decides where its annotations start
 * and end.
 */

test.use({ viewport: { width: 1440, height: 900 } });

const RATE = 192_000;
const SECS = 21;
/** The tones (from, to, Hz) that the stand-in worker names: another bird for
 * each, and a third for a window with both. */
const TONES: [number, number, number][] = [
  [0.4, 1.9, LEFT.tone],
  [4.6, 5.3, RIGHT.tone],
  [7.1, 8.3, LEFT.tone],
  [9.9, 11.3, RIGHT.tone],
  [12.4, 13.1, LEFT.tone],
  [15.2, 15.7, RIGHT.tone],
  [17.8, 18.6, LEFT.tone],
];
let dir = "";
const file = () => path.join(dir, "tones.wav");

test.beforeAll(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-keep-again-"));
  const b = wav([null], 4, SECS);
  for (const [from, to, hz] of TONES) {
    for (let i = Math.round(from * RATE); i < to * RATE; i++) {
      const v = Math.round(1600 * Math.sin((2 * Math.PI * hz * i) / RATE));
      b.writeInt16LE(b.readInt16LE(68 + 2 * i) + v, 68 + 2 * i);
    }
  }
  fs.writeFileSync(file(), b);
});
test.afterAll(() => fs.rmSync(dir, { recursive: true, force: true }));

const V24_FILE: StoredFile = { name: "birdnet-v2.4-embeddings-fp32.onnx", bytes: 66_932_350 };
const lines = (n: number, name: (i: number) => string) => Array.from({ length: n }, (_, i) => name(i)).join("\n");
/** The files as the catalog has them (oversample-ipc/src/classifier/catalog.rs).
 * Only their sizes are checked when they are read. */
const FILES: StoredFile[] = [
  { name: V3_FILE, bytes: V3_BYTES },
  { name: "birdbox-just-bird-v2.1.0-demo-fp16.onnx", bytes: 21_150_203 },
  V24_FILE,
  { name: "birdnet-v2.4-labels.txt", bytes: 259_894, text: lines(6522, (i) => `Avis ${i}_Bird ${i}`) },
  { name: "BattyBirdNET-UK-256kHz_fp32.onnx", bytes: 82_625 },
  { name: "BattyBirdNET-UK-256kHz_Labels.txt", bytes: 649, text: lines(15, (i) => `Myotis ${i}_Bat ${i}`) },
  { name: "perch_v2_embed.tract.onnx", bytes: 44_718_343 },
  { name: "perch_v2_head.int8.bin", bytes: 91_433_120 },
  // One line for each class and no more: the last is filled up with spaces.
  { name: "perch-v2-labels.csv", bytes: 312_716, text: `name\n${lines(14_795, (i) => `Avis ${i}`)}`.padEnd(312_716, " ") },
];

type Runs = { run: (c: string) => boolean; analyseRange: (c: string, from: number, to: number) => boolean };

async function openTab(page: Page, name: string) {
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  if (!((await tabs.textContent()) ?? "").includes(name)) {
    await tabs.click();
    await page.locator(".sidebar-tab-option", { hasText: name }).dispatchEvent("mousedown");
  }
}

const saved = (page: Page): Promise<string> =>
  page.evaluate(async () => {
    try {
      const dir = await (await navigator.storage.getDirectory()).getDirectoryHandle("oversample-annotations");
      const entries = (dir as unknown as { entries: () => AsyncIterable<[string, FileSystemFileHandle]> }).entries();
      for await (const [, h] of entries) return await (await h.getFile()).text();
    } catch {}
    return "";
  });

/** The saved annotations of the set `id`: label, times and band of each. */
async function madeBy(page: Page, id: string): Promise<string[]> {
  return (await saved(page))
    .split("\ngenerated:")[0]
    .split(/\n- id: /)
    .slice(1)
    .filter((a) => a.includes(`auto=${id}`))
    .map((a) =>
      ["label", "time_start", "time_end", "freq_low", "freq_high"]
        .map((k) => a.match(new RegExp(`\\n {2}${k}: (.*)`))?.[1] ?? "")
        .join(" "),
    );
}

/** The saved record of the set `id`, without when it was made. */
async function recordOf(page: Page, id: string): Promise<string> {
  const records = (await saved(page)).split("\ngenerated:")[1] ?? "";
  const mine = records.split(/\n- /).find((r) => r.includes(`id: ${id}\n`)) ?? "";
  return mine.replace(/.*(made_at|app_version):.*\n/g, "");
}

/** Analyse with `choice`, or `part` of the recording, then Keep, then
 * Regenerate, and compare. */
async function keepAndRegenerate(page: Page, choice: string, id: string, part: [number, number] | null) {
  await openTab(page, "Call detection");
  const started = await page.evaluate(
    ([c, p]) => {
      const hook = (window as unknown as { __oversample_classifier: Runs }).__oversample_classifier;
      return p ? hook.analyseRange(c as string, p[0] as number, p[1] as number) : hook.run(c as string);
    },
    [choice, part] as const,
  );
  expect(started).toBe(true);
  await expect.poll(async () => (await status(page)).run, { timeout: 60_000 }).toMatch(/^Done /);
  const add = page.locator(".cd-add-btn");
  if (!(await add.isVisible())) await page.locator('.cd-fold[data-fold="annotate"] .cd-fold-head').click();
  const before = await recordOf(page, id);
  await add.click();
  await expect.poll(() => recordOf(page, id)).not.toBe(before);
  const kept = await madeBy(page, id);
  const record = await recordOf(page, id);
  expect(kept.length, choice).toBeGreaterThan(0);
  expect(record).not.toContain("unfinished");

  await openTab(page, "Annotations");
  const set = page.locator(`.kept-set[data-kept="${id}"]`);
  await set.locator(".kept-set-regenerate").click();
  await expect(set.locator(".kept-set-progress")).toBeVisible();
  await expect(set.locator(".kept-set-progress")).toHaveCount(0, { timeout: 60_000 });
  await expect(page.getByText(/annotations? regenerated\./).first()).toBeVisible();
  await page.waitForTimeout(700);
  expect(await madeBy(page, id), `${choice} ${part ?? "whole"}`).toEqual(kept);
  expect(await recordOf(page, id)).toBe(record);
}

/** The id of the set of a part (`set_id` in src/part_of.rs). */
const partId = (id: string, [from, to]: [number, number]) =>
  `${id.replace("battybirdnet-", "battybirdnet_")}@${from * RATE}-${to * RATE}`;
const PART: [number, number] = [4, 14];

/** Its name in the menu, the test hook's name, the id of its sets, and the
 * steps that the app offers for it (0: its whole window). */
const METHODS: [string, string, string, number[]][] = [
  ["BirdNET+ V3.0", "birdnet-v3", "birdnet-v3", [0, 1, 0.5]],
  ["BirdNET V2.4", "birdnet", "birdnet", [0, 1, 0.5]],
  ["Perch 2.0", "perch", "perch2", [0, 1, 0.5]],
  ["BattyBirdNET", "bats:UK", "battybirdnet-uk", [0]],
];

for (const [name, choice, id, steps] of METHODS) {
  for (const step of steps) {
    test(`${name}${step ? ` with a step of ${step} s` : ""}: Regenerate gives the kept annotations again`, async ({ page }) => {
      test.setTimeout(180_000);
      const answers = { analyse: true, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES };
      await openWithModels(page, file(), { ...answers, boxes: true, passes: true, findBoxes: true }, FILES);
      await openTab(page, "Call detection");
      await page.locator(".cd-method-btn").click();
      await page.locator(".cd-method-opt .preset-main").getByText(name, { exact: true }).click();
      await expect(page.locator(".cd-method-name")).toHaveText(name);
      if (choice === "bats:UK") {
        const uk = await page.locator(".detection-region option", { hasText: /^UK:/ }).getAttribute("value");
        await page.locator(".detection-region select").selectOption(uk!);
      }
      const c = step ? `${choice}@${step}` : choice;
      await keepAndRegenerate(page, c, partId(id, PART), PART);
      await keepAndRegenerate(page, c, id, null);
    });
  }
}
