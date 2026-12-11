import { test, expect, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

/**
 * Opening an Anabat .zc file switches the main view to Dots by itself. A WAV
 * opened or selected afterwards gets the view back that was shown before,
 * unless the user picked a view while the .zc file was shown.
 */

const ZC = resolve(__dirname, "../../batchi-extras/zc-samples/zcjs-demo.zc");

/** One second of a 40 kHz tone at 192 kHz, 16-bit mono. */
function toneWav(): Buffer {
  const sr = 192_000;
  const frames = sr;
  const b = Buffer.alloc(44 + frames * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + frames * 2, 4);
  b.write("WAVE", 8);
  b.write("fmt ", 12);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(sr, 24);
  b.writeUInt32LE(sr * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(frames * 2, 40);
  for (let i = 0; i < frames; i++) {
    b.writeInt16LE(Math.round(8000 * Math.sin((2 * Math.PI * 40_000 * i) / sr)), 44 + i * 2);
  }
  return b;
}

const viewButton = (page: Page, title: string) =>
  page.locator(`.view-radio-group button[title="${title}"]`);

async function shownView(page: Page): Promise<string> {
  return (await page.locator(".view-radio-group button.selected").first().getAttribute("title")) ?? "";
}

async function open(page: Page, files: Parameters<Page["setInputFiles"]>[1]) {
  await page.locator('input[type="file"][accept*=".zc"]').first().setInputFiles(files);
}

test.skip(() => {
  try {
    readFileSync(ZC);
    return false;
  } catch {
    return true;
  }
}, "needs ../batchi-extras/zc-samples/zcjs-demo.zc");

test("a WAV opened after a .zc file gets its view back", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });

  await open(page, { name: "tone.wav", mimeType: "audio/wav", buffer: toneWav() });
  await expect(page.locator(".file-item", { hasText: "tone.wav" })).toBeVisible({ timeout: 30_000 });
  await viewButton(page, "Waveform").click();
  await expect.poll(() => shownView(page)).toBe("Waveform");

  await open(page, ZC);
  await expect(page.locator(".file-item", { hasText: "zcjs-demo.zc" })).toBeVisible({ timeout: 30_000 });
  // The view changes once the file has loaded.
  await expect.poll(() => shownView(page), { timeout: 30_000 }).toBe("Dot plot");

  // A newly opened WAV after the .zc file gets the earlier view.
  await open(page, { name: "tone2.wav", mimeType: "audio/wav", buffer: toneWav() });
  await expect(page.locator(".file-item", { hasText: "tone2.wav" })).toBeVisible({ timeout: 30_000 });
  await page.locator(".file-item", { hasText: "tone2.wav" }).click();
  await expect.poll(() => shownView(page)).toBe("Waveform");

  // Selecting the .zc file again keeps Wave, which can draw it; Dots is
  // chosen by itself only when a .zc file is first opened.
  await page.locator(".file-item", { hasText: "zcjs-demo.zc" }).click();
  await expect.poll(() => shownView(page)).toBe("Waveform");

  // A view picked while the .zc file is shown is kept for the next file.
  await viewButton(page, "Dot plot").click();
  await expect.poll(() => shownView(page)).toBe("Dot plot");
  await page.locator(".file-item", { hasText: "tone.wav" }).click();
  await expect.poll(() => shownView(page)).toBe("Dot plot");
});
