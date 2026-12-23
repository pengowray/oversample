import { test, expect, type Page } from "@playwright/test";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";

/**
 * A TASCAM Portacapture X8 saves a 268-byte project file (261207_0179.bin)
 * beside each take's WAV files. The Info panel shows its settings
 * (src/components/file_sidebar/open_files.rs finds the file, and
 * x8_project_section in metadata_panel/x8_project.rs shows it). The project files here
 * are real ones; the WAV files are made in the test.
 */

const FIXTURES = path.join(__dirname, "../oversample-core/tests/fixtures/x8");
const MANUAL = fs.readFileSync(path.join(FIXTURES, "x8-manual-ms-decode-solo.bin"));
const PODCAST = fs.readFileSync(path.join(FIXTURES, "x8-podcast-usb-mix-minus.bin"));
const POCKET_STUDIO = fs.readFileSync(path.join(FIXTURES, "x8-pocket-studio-punch-points.bin"));
/** 268 bytes that are not a project file. */
const JUNK = Buffer.alloc(268, 0xa5);

/** 3 s of a mono 16-bit tone at 48 kHz. */
function wav(): Buffer {
  const rate = 48_000;
  const data = Buffer.alloc(rate * 3 * 2);
  for (let i = 0; i < data.length / 2; i++) {
    data.writeInt16LE(Math.round(Math.sin((2 * Math.PI * 4000 * i) / rate) * 8000), i * 2);
  }
  const h = Buffer.alloc(44);
  h.write("RIFF", 0);
  h.writeUInt32LE(36 + data.length, 4);
  h.write("WAVEfmt ", 8);
  h.writeUInt32LE(16, 16);
  h.writeUInt16LE(1, 20);
  h.writeUInt16LE(1, 22);
  h.writeUInt32LE(rate, 24);
  h.writeUInt32LE(rate * 2, 28);
  h.writeUInt16LE(2, 32);
  h.writeUInt16LE(16, 34);
  h.write("data", 36);
  h.writeUInt32LE(data.length, 40);
  return Buffer.concat([h, data]);
}

type Files = Record<string, Buffer>;

async function pick(page: Page, files: Files) {
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles(
      Object.entries(files).map(([name, buffer]) => ({ name, mimeType: "application/octet-stream", buffer })),
    );
}

/** Drops files or folders that are on this computer's disk. */
async function dropPaths(page: Page, paths: string[]) {
  const box = (await page.locator(".drop-zone").boundingBox())!;
  const cdp = await page.context().newCDPSession(page);
  for (const type of ["dragEnter", "dragOver", "drop"] as const) {
    await cdp.send("Input.dispatchDragEvent", {
      type,
      x: box.x + box.width / 2,
      y: box.y + 40,
      data: { items: [], files: paths, dragOperationsMask: 1 },
    });
  }
}

const opened = (page: Page) => page.locator(".file-item:not(.loading)");
const section = (page: Page) => page.getByTestId("x8-project");
const toast = (page: Page, text: string | RegExp) => page.getByText(text);

async function showInfoOf(page: Page, name: string) {
  await page.locator(".file-item", { hasText: name }).click();
  const show = page.locator('button[title="Show info panel"]');
  if (await show.count()) await show.first().click();
  await expect(page.locator(".right-sidebar .metadata-value").first()).toHaveText(name);
}

/** The section's label and value rows, and its table's rows. */
async function shown(page: Page) {
  return {
    rows: await section(page)
      .locator(".metadata-row")
      .evaluateAll((rows) =>
        rows.map((r) =>
          [".setting-label", ".setting-value"].map((s) => r.querySelector(s)!.textContent).join(": "),
        ),
      ),
    tracks: await section(page)
      .locator("tbody tr")
      .evaluateAll((rows) => rows.map((r) => [...r.children].map((c) => c.textContent!.replace(/\u00a0/g, " ")).join(" | "))),
  };
}

test.describe("in the browser", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  });

  test("picked with its WAV files, a project file gives each one its own tracks", async ({ page }) => {
    await pick(page, {
      "261207_0179.bin": PODCAST,
      "261207_0179_1-2.wav": wav(),
      "261207_0179_3.wav": wav(),
      "261207_0179_MIX.wav": wav(),
      "261207_0176_3-4.wav": wav(),
    });
    await expect(opened(page)).toHaveCount(4, { timeout: 30_000 });

    await showInfoOf(page, "261207_0179_3.wav");
    expect(await shown(page)).toEqual({
      rows: ["Recording app: PODCAST", "MS DECODE: OFF"],
      tracks: ["3 | -14.0 dB | C"],
    });
    await showInfoOf(page, "261207_0179_1-2.wav");
    expect((await shown(page)).tracks).toEqual(["1 | -18.5 dB | L20", "2 | Not in stereo mix"]);
    await showInfoOf(page, "261207_0179_MIX.wav");
    expect((await shown(page)).tracks).toEqual([
      "1 | -18.5 dB | L20",
      "2 | Not in stereo mix",
      "3 | -14.0 dB | C",
      "4 | -14.0 dB | C",
      "5 | +1.6 dB | L20",
      "6 | +1.6 dB | R20",
    ]);
    // Another take, whose project file was not picked.
    await showInfoOf(page, "261207_0176_3-4.wav");
    await expect(section(page)).toHaveCount(0);

    // Its project file picked afterwards goes to the open file.
    await pick(page, { "261207_0176.bin": MANUAL });
    await expect(section(page)).toBeVisible();
    expect(await shown(page)).toEqual({
      rows: ["Recording app: MANUAL", "MS DECODE: TRACK 1-2"],
      tracks: ["3 | -34.0 dB | L17", "4 | -34.0 dB | R17"],
    });
    await expect(opened(page)).toHaveCount(4);
  });

  test("a project file without audio files says how to open it", async ({ page }) => {
    await pick(page, { "261207_0179.bin": PODCAST });
    await expect(
      toast(
        page,
        "Couldn't open 261207_0179.bin: X8 project files contain no audio. Open it together with the take's audio files.",
      ),
    ).toBeVisible();
  });

  test("a dropped folder opens with its project files, and other files in it are skipped", async ({ page }) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-x8-"));
    try {
      const card = path.join(dir, "SOUND");
      fs.mkdirSync(path.join(card, "FOLDER_0001"), { recursive: true });
      for (const [name, bytes] of Object.entries<Buffer | string>({
        "261207_0180.bin": POCKET_STUDIO,
        "261207_0180_1-2.wav": wav(),
        "261207_0180_MIX.wav": wav(),
        "261207_0190.bin": JUNK,
        "261207_0190_3.wav": wav(),
        "notes.txt": "pond",
        "FOLDER_0001/261207_0200_3.wav": wav(),
      })) {
        fs.writeFileSync(path.join(card, name), bytes);
      }
      await dropPaths(page, [card]);
      await expect(opened(page)).toHaveCount(3, { timeout: 30_000 });
      await showInfoOf(page, "261207_0180_1-2.wav");
      expect(await shown(page)).toEqual({
        rows: [
          "Recording app: POCKET STUDIO",
          "AUTO PUNCH IN: 1.008s",
          "AUTO PUNCH OUT: 2.016s",
          "MS DECODE: OFF",
        ],
        tracks: ["1 | -1.2 dB | L20", "2 | -1.2 dB | R20"],
      });
      await showInfoOf(page, "261207_0190_3.wav");
      await expect(section(page)).toHaveCount(0);
      await expect(toast(page, /Couldn't open/)).toHaveCount(0);

      await dropPaths(page, [dir]);
      await expect(
        toast(page, `No audio files directly in the folder "${path.basename(dir)}". Subfolders are not searched.`),
      ).toBeVisible();
    } finally {
      fs.rmSync(dir, { recursive: true });
    }
  });

  test("dropped files: a project file is matched, and another .bin file is an unknown format", async ({ page }) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-x8-"));
    try {
      const at = (name: string, bytes: Buffer) => {
        fs.writeFileSync(path.join(dir, name), bytes);
        return path.join(dir, name);
      };
      await dropPaths(page, [at("261207_0176_3-4.wav", wav()), at("261207_0176.bin", MANUAL)]);
      await expect(opened(page)).toHaveCount(1, { timeout: 30_000 });
      await showInfoOf(page, "261207_0176_3-4.wav");
      await expect(section(page)).toBeVisible();
      await expect(toast(page, /Couldn't open/)).toHaveCount(0);

      await dropPaths(page, [at("261207_0191_3.wav", wav()), at("261207_0191.bin", JUNK)]);
      await expect(toast(page, /Couldn't open 261207_0191\.bin: /)).toBeVisible();
      await expect(opened(page)).toHaveCount(2, { timeout: 30_000 });
      await showInfoOf(page, "261207_0191_3.wav");
      await expect(section(page)).toHaveCount(0);
    } finally {
      fs.rmSync(dir, { recursive: true });
    }
  });
});

/**
 * The page runs with a fake `__TAURI_INTERNALS__` that serves a fake disk, so
 * this does not check the native `read_file_range` command.
 */
test("the desktop app reads the project file beside the opened WAV file", async ({ page }) => {
  const disk: Files = {
    "/card/SOUND/261207_0180_MIX.wav": wav(),
    "/card/SOUND/261207_0180.bin": POCKET_STUDIO,
    "/card/SOUND/261207_0192_3.wav": wav(),
  };
  await page.addInitScript(
    (disk) => {
      const w = window as any;
      const reads: string[] = (w.__binReads = []);
      const bytesAt = (p: string) => {
        if (p.endsWith(".bin")) reads.push(p);
        return disk[p] && Uint8Array.from(atob(disk[p]), (c) => c.charCodeAt(0));
      };
      w.__TAURI_INTERNALS__ = {
        transformCallback: () => 0,
        metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
        invoke: (cmd: string, args: Record<string, any>) => {
          const bytes = args?.path && bytesAt(args.path);
          switch (cmd) {
            case "open_file_dialog":
              return Promise.resolve(Object.keys(disk).filter((p) => p.endsWith(".wav")));
            case "file_size":
              return bytes ? Promise.resolve(bytes.length) : Promise.reject("no such file");
            case "read_file_range":
              return bytes
                ? Promise.resolve(bytes.slice(args.offset, args.offset + args.length).buffer)
                : Promise.reject("no such file");
            case "list_central_annotations":
            case "mic_recover_recordings":
              return Promise.resolve([]);
            case "read_folder_settings":
              return Promise.resolve({ annotationsBeside: false });
            case "read_central_annotations":
            case "write_central_annotations":
            case "read_sidecar":
              return Promise.resolve(null);
            default:
              return Promise.reject(`not faked: ${cmd}`);
          }
        },
      };
    },
    Object.fromEntries(Object.entries(disk).map(([p, b]) => [p, b.toString("base64")])),
  );
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator("button.add-files-btn", { hasText: "Open files" }).click();
  await expect(opened(page)).toHaveCount(2, { timeout: 30_000 });

  await showInfoOf(page, "261207_0180_MIX.wav");
  const { rows, tracks } = await shown(page);
  expect(rows).toContain("Recording app: POCKET STUDIO");
  expect(tracks).toHaveLength(6);
  // No project file beside this one.
  await showInfoOf(page, "261207_0192_3.wav");
  await expect(section(page)).toHaveCount(0);
  await expect(toast(page, /Couldn't open/)).toHaveCount(0);
  expect([...new Set(await page.evaluate(() => (window as any).__binReads as string[]))].sort()).toEqual([
    "/card/SOUND/261207_0180.bin",
    "/card/SOUND/261207_0192.bin",
  ]);
});
