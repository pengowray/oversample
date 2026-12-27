import { expect, test, type Page } from "@playwright/test";
import { execFileSync } from "child_process";
import fs from "fs";
import os from "os";
import path from "path";
import { markerHz, openIn, snap } from "./streamed_util";

/**
 * A streamed M4B file: an audiobook of 22.05 kHz whose track description has
 * 44.1 kHz, as Audible's have, with chapters in a chapter track.
 *
 * Until 0.5.616 such a file was not streamed. The app decoded the whole book
 * into memory, which stopped at "Decoding…" or crashed the browser, and the
 * chapters were missing.
 */
const SECS = 120;
const RATE = 22_050;
let dir = "";
let book = "";
let damaged = "";

test.beforeAll(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-m4b-"));
  book = path.join(dir, "book.m4b");
  const list = path.join(dir, "chapters.txt");
  const chapter = (from: number, to: number, title: string) =>
    `[CHAPTER]\nTIMEBASE=1/1000\nSTART=${from}\nEND=${to}\ntitle=${title}\n`;
  fs.writeFileSync(
    list,
    `;FFMETADATA1\n${chapter(0, 45_000, "Opening Credits")}${chapter(45_000, SECS * 1000, "Chapter 1")}`,
  );
  // The tones of streamed_util.ts: their frequency names their second. From
  // 1 kHz up in steps of 250 Hz, so all are below 11 kHz.
  const tone = "0.3*sin(2*PI*(1000+250*mod(floor(t)\\,40))*t)";
  execFileSync("ffmpeg", [
    "-y", "-loglevel", "error",
    "-f", "lavfi", "-i", `aevalsrc=${tone}|0.5*${tone}:s=${RATE}:d=${SECS}`,
    "-i", list, "-map_metadata", "1", "-map_chapters", "1",
    "-c:a", "aac", "-b:a", "96k", "-f", "ipod", "-movflags", "+disable_chpl", book,
  ]);
  const bytes = fs.readFileSync(book);
  const rateAt = bytes.lastIndexOf("mp4a") + 28;
  expect(bytes.readUInt16BE(rateAt)).toBe(RATE);
  bytes.writeUInt16BE(44_100, rateAt);
  fs.writeFileSync(book, bytes);

  // A book of 150 MB whose index is damaged. The file has no data on disk.
  damaged = path.join(dir, "damaged.m4b");
  fs.writeFileSync(damaged, bytes.subarray(0, 4096));
  fs.truncateSync(damaged, 150_000_000);
});

test.afterAll(() => {
  if (dir) fs.rmSync(dir, { recursive: true, force: true });
});

async function openAnnotationsTab(page: Page) {
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  await tabs.click();
  await page.locator(".sidebar-tab-option", { hasText: "Annotations" }).dispatchEvent("mousedown");
}

test("a streamed M4B has its sound in place, and its chapters", async ({ page }) => {
  await page.goto("/");
  await openIn(page, book, 1);
  await expect(page.getByText(/Streaming large M4A/).first()).toBeVisible();
  const got = await snap(page);
  expect(got.sampleRate).toBe(RATE);
  expect(got.duration).toBeCloseTo(SECS, 0);

  for (const second of [100, 35, 119, 2, 70]) {
    const hz = await page.evaluate(
      async ([start, len, rate]) => {
        const read = (window as any).__oversample_read_samples;
        const s: Float32Array = await read(start, len, null);
        let crossings = 0;
        for (let i = 1; i < s.length; i++) if (s[i - 1] < 0 !== s[i] < 0) crossings++;
        return (crossings / 2) * (rate / s.length);
      },
      [Math.round((second + 0.25) * RATE), RATE / 2, RATE],
    );
    expect(Math.abs(hz - markerHz(second)), `second ${second}: ${hz} Hz`).toBeLessThan(20);
  }

  await openAnnotationsTab(page);
  const chapters = page.locator(".cue-points-group .wav-marker-item");
  await expect(chapters).toHaveCount(2);
  await expect(chapters.nth(0)).toContainText("Opening Credits");
  await expect(chapters.nth(1)).toContainText("Chapter 1");
  await expect(chapters.nth(1)).toContainText("45.000s");
});

test("a large M4B that can't be read gives an error", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(damaged);
  await expect(page.getByText(/Couldn't open damaged\.m4b/)).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText("Decoding…")).toHaveCount(0);
});
