import { test, expect, type Page } from "@playwright/test";

/**
 * The Stereo image tab of the info panel. Each test opens a 2-channel WAV with
 * a known relation between L and R, then checks where the plot is filled and
 * what the correlation reads. A plot mirrored left to right would pass a look
 * at real audio, so the direction is checked here.
 */

// "split" has a 3 kHz tone in L and a 12 kHz tone in R. The other kinds are a
// 12 kHz tone.
type Kind = "left" | "right" | "same" | "inverted" | "split";

/** Tones at 48 kHz, 16-bit, 2 channels: 2 s for each of `kinds`, in order. */
function stereoWav(...kinds: Kind[]): Buffer {
  const sr = 48_000;
  const frames = sr * 2 * kinds.length;
  const b = Buffer.alloc(44 + frames * 4);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + frames * 4, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(2, 22);
  b.writeUInt32LE(sr, 24);
  b.writeUInt32LE(sr * 4, 28);
  b.writeUInt16LE(4, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(frames * 4, 40);
  for (let i = 0; i < frames; i++) {
    const v = Math.round(0.4 * 32767 * Math.sin((2 * Math.PI * 12_000 * i) / sr));
    const low = Math.round(0.4 * 32767 * Math.sin((2 * Math.PI * 3000 * i) / sr));
    const kind = kinds[Math.floor(i / (sr * 2))];
    const [l, r] = { left: [v, 0], right: [0, v], same: [v, v], inverted: [v, -v], split: [low, v] }[kind];
    b.writeInt16LE(l, 44 + i * 4);
    b.writeInt16LE(r, 46 + i * 4);
  }
  return b;
}

async function openFile(page: Page, name: string, ...kinds: Kind[]) {
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer: stereoWav(...kinds) });
  await expect(page.locator(".file-item", { hasText: name })).toBeVisible({ timeout: 30_000 });
}

async function openStereoImage(page: Page, ...kinds: Kind[]) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await openFile(page, `stereo-${kinds.join("-")}.wav`, ...kinds);
  const showInfo = page.locator('button[title="Show info panel"]').first();
  await expect(showInfo).toBeVisible({ timeout: 30_000 });
  await showInfo.click();
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: /^Stereo image$/ }).click();
  await expect(page.locator(".part-name")).toHaveText("In view", { timeout: 30_000 });
  await expect(page.locator(".stereo-corr-value")).not.toBeEmpty();
}

/** The directions (of 45, 90 and 135 degrees) where the plot is filled. */
async function filledDirections(page: Page): Promise<number[]> {
  const out: number[] = [];
  for (const degrees of [45, 90, 135]) if (await filledAt(page, degrees)) out.push(degrees);
  return out;
}

/** True when the plot is filled 60% of the way out at `degrees` (0 = right, 90 = up, 180 = left). */
async function filledAt(page: Page, degrees: number): Promise<boolean> {
  return page.evaluate((deg) => {
    const c = document.querySelector<HTMLCanvasElement>(".stereo-image-canvas")!;
    const dpr = window.devicePixelRatio;
    const cx = c.width / 2;
    const cy = c.height - 6 * dpr;
    const radius = Math.min(c.width / 2 - 16 * dpr, cy - 16 * dpr);
    const a = (deg * Math.PI) / 180;
    const x = Math.round(cx + 0.6 * radius * Math.cos(a));
    const y = Math.round(cy - 0.6 * radius * Math.sin(a));
    const d = c.getContext("2d")!.getImageData(x, y, 1, 1).data;
    return d[2] > 200 && d[3] > 200;
  }, degrees);
}

const cases: { kind: Kind; filled: number | null; correlation: string }[] = [
  { kind: "left", filled: 135, correlation: "a channel is silent" },
  { kind: "right", filled: 45, correlation: "a channel is silent" },
  { kind: "same", filled: 90, correlation: "+1.00 (identical)" },
  // Opposite polarity draws a flat line along the baseline, so none of the
  // three directions is filled.
  { kind: "inverted", filled: null, correlation: "-1.00" },
];

for (const { kind, filled, correlation } of cases) {
  test(`stereo image: ${kind}`, async ({ page }) => {
    await openStereoImage(page, kind);
    await expect(page.locator(".stereo-corr-value")).toHaveText(correlation);
    if (kind === "same" || kind === "inverted") {
      // The marker is beside the label of its value, and not to the left or
      // the right: a scale across the panel looked like a left/right balance.
      const label = kind === "same" ? "L and R are the same" : "Opposite polarity";
      const [marker, text] = await Promise.all([
        page.locator(".stereo-corr-marker").boundingBox(),
        page.locator(".stereo-corr-labels > div", { hasText: label }).boundingBox(),
      ]);
      expect(Math.abs(marker!.y + marker!.height / 2 - (text!.y + text!.height / 2))).toBeLessThan(2);
      expect(marker!.x + marker!.width).toBeLessThan(text!.x);
    }
    for (const degrees of [45, 90, 135]) {
      await expect.poll(() => filledAt(page, degrees)).toBe(degrees === filled);
    }
  });
}

test("stereo image: a 1-channel file has no plot", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  const stereo = stereoWav("same");
  // The same audio with the header changed to 1 channel at twice the frames.
  const mono = Buffer.from(stereo);
  mono.writeUInt16LE(1, 22);
  mono.writeUInt32LE(48_000 * 2, 28);
  mono.writeUInt16LE(2, 32);
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "mono.wav", mimeType: "audio/wav", buffer: mono });
  const showInfo = page.locator('button[title="Show info panel"]').first();
  await expect(showInfo).toBeVisible({ timeout: 30_000 });
  await showInfo.click();
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: /^Stereo image$/ }).click();
  await expect(page.locator(".right-sidebar .sidebar-panel-empty")).toHaveText("This recording has one channel.");
  await expect(page.locator(".stereo-image-canvas")).toHaveCount(0);
});

test("stereo image: the plot follows the playhead", async ({ page }) => {
  await openStereoImage(page, "left", "right", "same");
  await page.locator(".main-view .chart-stage > canvas").click({ position: { x: 5, y: 5 } });
  await page.keyboard.press("Space");
  await expect(page.locator(".part-name")).toHaveText("Play position", { timeout: 10_000 });
  await expect(page.locator(".part-facts")).toContainText("50.0\u00a0ms");
  // The peak outline of the section before is a line, not a fill, so each
  // section fills one direction.
  await expect.poll(() => filledDirections(page), { timeout: 10_000 }).toEqual([135]);
  await expect.poll(() => filledDirections(page), { timeout: 10_000 }).toEqual([45]);
  await expect.poll(() => filledDirections(page), { timeout: 10_000 }).toEqual([90]);
});

/**
 * Draws a selection from `t0` to `t1` seconds and from `f0` to `f1` kHz. The
 * spectrogram of a 48 kHz file shows 0 to 24 kHz, top to bottom.
 */
async function select(page: Page, t0: number, t1: number, f0: number, f1: number) {
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  const box = (await page.locator(".main-view .chart-stage > canvas").boundingBox())!;
  const s = await page.evaluate(() => (window as any).__oversample_test());
  const pxPerSec = s.zoom / (512 / s.sampleRate);
  const x = (secs: number) => box.x + (secs - s.scrollOffset) * pxPerSec;
  const y = (khz: number) => box.y + box.height * (1 - khz / 24);
  await page.mouse.move(x(t0), y(f1));
  await page.mouse.down();
  await page.mouse.move(x(t1), y(f0), { steps: 5 });
  await page.mouse.up();
}

test("stereo image: a selection is measured while paused", async ({ page }) => {
  await openStereoImage(page, "left", "right", "same");
  // The whole 6 s file is in view, so all three directions are filled.
  await expect.poll(() => filledDirections(page)).toEqual([45, 90, 135]);
  // Inside the right-only section, 2 s to 4 s, around the 12 kHz tone.
  await select(page, 2.4, 3.6, 9, 16);
  await expect(page.locator(".part-name")).toHaveText("Selection");
  await expect(page.locator(".part-facts")).toHaveText(/1\.\d\ds\s· \d+.*kHz$/);
  await expect.poll(() => filledDirections(page)).toEqual([45]);
});

test("stereo image: a selection's frequency range limits the plot", async ({ page }) => {
  // 3 kHz in L and 12 kHz in R, both for the whole file.
  await openStereoImage(page, "split");
  await select(page, 0.4, 1.6, 9, 16);
  await expect(page.locator(".part-name")).toHaveText("Selection");
  await expect(page.locator(".part-facts")).toHaveText(/kHz$/);
  await expect.poll(() => filledDirections(page)).toEqual([45]);
  await select(page, 0.4, 1.6, 1.5, 5);
  await expect.poll(() => filledDirections(page)).toEqual([135]);
});

test("stereo image: switching files shows the file switched to", async ({ page }) => {
  await openStereoImage(page, "left");
  await openFile(page, "stereo-right.wav", "right");
  await expect.poll(() => filledDirections(page)).toEqual([45]);
  await page.locator(".file-item", { hasText: "stereo-left.wav" }).click();
  await expect.poll(() => filledDirections(page)).toEqual([135]);
  await page.locator(".file-item", { hasText: "stereo-right.wav" }).click();
  await expect.poll(() => filledDirections(page)).toEqual([45]);
});
