import { test } from "@playwright/test";
import fs from "fs";
import { checkSavedPeakReplaced, checkStreamedFile, makeMarkedFile } from "./streamed_util";

/**
 * A streamed FLAC file (one over 512 MB once decoded; here a 200 s file
 * with the threshold lowered by a test hook) reads, draws and plays the same
 * samples as the file held in memory, everywhere in the file. The file has
 * no SEEKTABLE and 4000-sample blocks, which do not divide the 262,144-frame
 * chunks of the cache.
 *
 * Until 0.5.457 a streamed FLAC file was decoded from a byte position
 * estimated from the compression ratio, and its frames were stored by
 * counting from where the last read stopped: frames after the first 30 s
 * were out of place, and the whole-file levels of this file were still not
 * measured after 3 minutes.
 */
let dir = "";
let file = "";

test.beforeAll(() => {
  // Stereo, 96 kHz, 16-bit.
  ({ dir, file } = makeMarkedFile("streamed.flac", 200, 96_000, 2, [
    "-c:a",
    "flac",
    "-sample_fmt",
    "s16",
    "-frame_size",
    "4000",
  ]));
});

test.afterAll(() => {
  if (dir) fs.rmSync(dir, { recursive: true, force: true });
});

test("a streamed FLAC file reads, draws and plays like the file in memory", async ({ browser }) => {
  test.setTimeout(400_000);
  await checkStreamedFile(browser, file, /Streaming large FLAC/);
});

test("a wrong saved whole-file peak of a streamed FLAC file is replaced", async ({ page }) => {
  test.setTimeout(300_000);
  await checkSavedPeakReplaced(page, file);
});
