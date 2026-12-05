import { test } from "@playwright/test";
import fs from "fs";
import { checkSavedPeakReplaced, checkStreamedFile, makeMarkedFile } from "./streamed_util";

/**
 * A streamed MP3 file (one over 512 MB once decoded; here a 200 s file with
 * the threshold lowered by a test hook) reads, draws and plays the same
 * samples as the file held in memory, everywhere in the file.
 *
 * Until 0.5.455 a streamed MP3 was decoded in windows that did not line up
 * with the chunks they were stored as: after the first 30 s, samples were
 * thousands of frames late or silent, and a read near the end of this file
 * got no samples.
 */
let dir = "";
let file = "";

test.beforeAll(() => {
  // Variable bit rate with an ID3v2 tag, stereo, 48 kHz.
  ({ dir, file } = makeMarkedFile("streamed-vbr.mp3", 200, 48_000, 2, [
    "-c:a",
    "libmp3lame",
    "-q:a",
    "4",
    "-metadata",
    "title=Streamed MP3 test",
    "-id3v2_version",
    "3",
  ]));
});

test.afterAll(() => {
  if (dir) fs.rmSync(dir, { recursive: true, force: true });
});

test("a streamed MP3 reads, draws and plays like the file in memory", async ({ browser }) => {
  test.setTimeout(400_000);
  await checkStreamedFile(browser, file, /Streaming large MP3/);
});

test("a wrong saved whole-file peak of a streamed MP3 is replaced", async ({ page }) => {
  test.setTimeout(300_000);
  await checkSavedPeakReplaced(page, file);
});
