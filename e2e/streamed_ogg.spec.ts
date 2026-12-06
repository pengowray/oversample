import { test } from "@playwright/test";
import fs from "fs";
import { checkSavedPeakReplaced, checkStreamedFile, makeMarkedFile } from "./streamed_util";

/**
 * A streamed Ogg Vorbis file (one over 512 MB once decoded; here a 200 s
 * file with the threshold lowered by a test hook) reads, draws and plays the
 * same samples as the file held in memory, everywhere in the file.
 *
 * Until 0.5.456 a streamed Ogg file was decoded in 4 MB windows, each read
 * by a new demuxer started in the middle of the file, and its frames were
 * stored by counting from where the last window stopped: frames after the
 * first 30 s were out of place, and the whole-file levels of this file were
 * still not measured after 3 minutes.
 */
let dir = "";
let file = "";

test.beforeAll(() => {
  // Stereo, 44.1 kHz.
  ({ dir, file } = makeMarkedFile("streamed.ogg", 200, 44_100, 2, ["-c:a", "libvorbis", "-q:a", "3"]));
});

test.afterAll(() => {
  if (dir) fs.rmSync(dir, { recursive: true, force: true });
});

test("a streamed Ogg file reads, draws and plays like the file in memory", async ({ browser }) => {
  test.setTimeout(400_000);
  await checkStreamedFile(browser, file, /Streaming large OGG/);
});

test("a wrong saved whole-file peak of a streamed Ogg file is replaced", async ({ page }) => {
  test.setTimeout(300_000);
  await checkSavedPeakReplaced(page, file);
});
