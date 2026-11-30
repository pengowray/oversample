import { test, expect, type Page } from "@playwright/test";

/**
 * The Stereo image tab of the info panel. Each test opens a 2-channel WAV with
 * a known relation between L and R, then checks where the plot is filled and
 * what the correlation reads. A plot mirrored left to right would pass a look
 * at real audio, so the direction is checked here.
 */

type Kind = "left" | "right" | "same" | "inverted";

/** 2 s of a 1 kHz tone at 48 kHz, 16-bit, 2 channels. */
function stereoWav(kind: Kind): Buffer {
  const sr = 48_000;
  const frames = sr * 2;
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
    const v = Math.round(0.4 * 32767 * Math.sin((2 * Math.PI * 1000 * i) / sr));
    const [l, r] = { left: [v, 0], right: [0, v], same: [v, v], inverted: [v, -v] }[kind];
    b.writeInt16LE(l, 44 + i * 4);
    b.writeInt16LE(r, 46 + i * 4);
  }
  return b;
}

async function openStereoImage(page: Page, kind: Kind) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: `stereo-${kind}.wav`, mimeType: "audio/wav", buffer: stereoWav(kind) });
  const showInfo = page.locator('button[title="Show info panel"]').first();
  await expect(showInfo).toBeVisible({ timeout: 30_000 });
  await showInfo.click();
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: /^Stereo image$/ }).click();
  await expect(page.locator(".stereo-image-caption").first()).toHaveText(/^In view: 2\.00 s/, {
    timeout: 30_000,
  });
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
  { kind: "same", filled: 90, correlation: "+1.00" },
  // Opposite polarity draws a flat line along the baseline, so none of the
  // three directions is filled.
  { kind: "inverted", filled: null, correlation: "-1.00" },
];

for (const { kind, filled, correlation } of cases) {
  test(`stereo image: ${kind}`, async ({ page }) => {
    await openStereoImage(page, kind);
    await expect(page.locator(".stereo-corr-value")).toHaveText(correlation);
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
  await expect(page.locator(".right-sidebar .sidebar-panel-empty")).toHaveText("This recording has one channel");
  await expect(page.locator(".stereo-image-canvas")).toHaveCount(0);
});
