import { test, expect, type Locator, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";

/**
 * Tapping a control that is off (dimmed) shows why in a small bubble beside
 * it, because a touch screen shows no tooltips (src/off.rs,
 * src/components/off_bubble.rs). The mouse has the tooltip instead
 * (off_tooltips.spec.ts).
 *
 * Off controls have aria-disabled="true", which Playwright treats as not
 * enabled, so taps on them use `force` (still a real tap at the centre).
 */
test.use({
  hasTouch: true,
  viewport: { width: 375, height: 812 },
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${resolve(process.cwd(), "e2e", "fixtures", "fake-audio.wav")}`,
    ],
  },
});

type Snap = { currentFile: string | null; isPlaying: boolean; listening: boolean; recording: boolean };
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

const bubble = (page: Page) => page.locator(".off-bubble.shown");
const play = (page: Page) => page.locator(".play-main-btn");
const record = (page: Page) => page.locator(".rec-btn").first();
const listen = (page: Page) => page.locator('button[title^="Toggle live listening"]').first();
const tap = (control: Locator) => control.tap({ force: true });

async function start(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => typeof (window as { __oversample_test?: unknown }).__oversample_test === "function");
  // A phone starts with the Files sidebar open over the controls.
  const behindSidebar = page.locator(".sidebar-backdrop.open");
  if (await behindSidebar.count()) {
    await behindSidebar.tap({ position: { x: 340, y: 400 } });
    await expect(behindSidebar).toHaveCount(0);
  }
}

async function open(page: Page) {
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "off.wav", mimeType: "audio/wav", buffer: readFileSync(join(__dirname, "fixtures", "fake-audio.wav")) });
  await expect.poll(async () => (await snap(page)).currentFile).toBe("off.wav");
}

/** A tap on `control` shows `text` in a bubble on the screen, clear of the control. */
async function saysWhy(page: Page, control: Locator, text: string) {
  await control.scrollIntoViewIfNeeded();
  await tap(control);
  await expect(bubble(page)).toBeVisible();
  await expect(bubble(page)).toHaveText(text);
  const b = (await bubble(page).boundingBox())!;
  const c = (await control.boundingBox())!;
  const view = page.viewportSize()!;
  expect(b.x).toBeGreaterThanOrEqual(0);
  expect(b.x + b.width).toBeLessThanOrEqual(view.width);
  expect(b.y).toBeGreaterThanOrEqual(0);
  expect(b.y + b.height).toBeLessThanOrEqual(view.height);
  expect(b.y >= c.y + c.height || b.y + b.height <= c.y).toBe(true);
}

const NO_RECORDING = 'No recording is open. Tap "Files", then "Open files".';

test("with nothing open, a tap on an off control says why", async ({ page }) => {
  await start(page);
  await saysWhy(page, play(page), NO_RECORDING);
  expect((await snap(page)).isPlaying).toBe(false);
  await saysWhy(page, page.locator('button[title^="Play start position"]'), NO_RECORDING);
  await saysWhy(page, page.locator(".ch-btn"), NO_RECORDING);
  await saysWhy(page, page.locator(".view-radio-group .mode-radio-btn", { hasText: "Wave" }), NO_RECORDING);
  await saysWhy(page, page.locator(".overlays-btn"), NO_RECORDING);
  await saysWhy(page, page.locator(".view-3d-switch .switch-btn-top"), NO_RECORDING);
  await expect(page.locator(".layer-panel")).toHaveCount(0);

  // It goes at the next press anywhere, and after a few seconds.
  await page.locator(".main").tap({ position: { x: 180, y: 300 } });
  await expect(bubble(page)).toBeHidden();
  await tap(play(page));
  await expect(bubble(page)).toBeVisible();
  await expect(bubble(page)).toBeHidden({ timeout: 6_000 });
});

test("a mouse click on an off control shows no bubble", async ({ page }) => {
  await start(page);
  await play(page).click({ force: true });
  await page.waitForTimeout(300);
  await expect(bubble(page)).toBeHidden();
});

test("with a recording open, Ch, 3D, XForm and the Play menu say what they need", async ({ page }) => {
  await start(page);
  await open(page);
  await saysWhy(page, page.locator(".ch-btn"), "This recording has only one channel.");

  // In a menu: the menu stays open.
  await page.locator('button[title="Play start position"]').tap();
  const selected = page.locator(".layer-panel-opt", { hasText: "Play selection" });
  await saysWhy(page, selected, "Select part of the recording or an annotation first.");
  await expect(selected).toBeVisible();
  await page.locator('button[title="Play start position"]').tap();

  await page.locator(".view-radio-group .mode-radio-btn", { hasText: "Wave" }).tap();
  await saysWhy(page, page.locator(".view-3d-switch .switch-btn-top"), "3D works only in the Spectrogram and Resonators views.");
  const xform = page.locator('.switch-btn-top[title^="XForm: show the spectrogram"]');
  await expect(xform).not.toHaveAttribute("aria-disabled", "true");
  await page.locator(".view-radio-group .mode-radio-btn", { hasText: "Dots" }).tap();
  await saysWhy(page, xform, 'XForm doesn\'t work in the Dots view. Tap "Spec".');
});

test("Record says why it is off, and Listen stops with the mic set to None", async ({ page }) => {
  test.setTimeout(90_000);
  await start(page);

  // Record menu on "Listen only".
  await page.getByTitle("Record settings").first().tap();
  await saysWhy(
    page,
    page.locator(".layer-panel-opt", { hasText: "To file" }),
    '"To file" works only in the desktop and Android apps.',
  );
  await page.locator(".layer-panel-opt", { hasText: "Listen only" }).tap();
  await page.getByTitle("Record settings").first().tap();
  await expect(page.locator(".layer-panel")).toHaveCount(0);
  await expect(record(page)).toHaveClass(/\bdisabled\b/);
  await saysWhy(page, record(page), 'The Record menu is set to "Listen only". Choose another option.');
  expect((await snap(page)).recording).toBe(false);

  // Listening: Play is off.
  await listen(page).tap();
  await expect.poll(async () => (await snap(page)).listening, { timeout: 25_000 }).toBe(true);
  await saysWhy(page, play(page), 'Can\'t play while "Listen" is on. Tap "Listen" to turn it off.');

  // Choosing None stops the listening.
  const micOptions = page.locator(".mic-options-btn");
  await micOptions.tap();
  await page.locator(".layer-panel-opt", { hasText: /^None$/ }).tap();
  await micOptions.tap();
  await expect(page.locator(".layer-panel")).toHaveCount(0);
  await expect.poll(async () => (await snap(page)).listening).toBe(false);

  // Now Listen and Record are off.
  const micOff = 'The mic is off. Tap the mic button ("Off") to choose a mic.';
  await saysWhy(page, listen(page), micOff);
  await saysWhy(page, record(page), micOff);
  expect((await snap(page)).listening).toBe(false);
});

test("choosing \"Ask\" in the mic menu while recording stops and keeps the recording", async ({ page }) => {
  test.setTimeout(60_000);
  await start(page);
  await listen(page).tap();
  await expect.poll(async () => (await snap(page)).listening, { timeout: 25_000 }).toBe(true);
  await record(page).tap();
  await expect.poll(async () => (await snap(page)).recording).toBe(true);
  await page.waitForTimeout(500);
  await page.locator(".mic-options-btn").tap();
  await page.locator(".layer-panel-opt", { hasText: /^Ask$/ }).tap();
  await expect.poll(async () => (await snap(page)).recording).toBe(false);
  expect((await snap(page)).currentFile).toMatch(/\.wav$/);
});

test("the bubble goes at a press whose handler stops the event", async ({ page }) => {
  await start(page);
  await tap(play(page));
  await expect(bubble(page)).toBeVisible();
  await page.locator(".bottom-toolbar-drag-handle").tap();
  await expect(bubble(page)).toBeHidden({ timeout: 1_000 });
});

test("while listening, the Gain switch says where the gain is set", async ({ page }) => {
  test.setTimeout(60_000);
  await start(page);
  await listen(page).tap();
  await expect.poll(async () => (await snap(page)).listening, { timeout: 25_000 }).toBe(true);
  const gain = page.locator(".switch-btn", { hasText: "Gain" });
  const top = gain.locator(".switch-btn-top");
  await expect(top).toHaveAttribute("aria-disabled", "true");
  await saysWhy(page, top, 'Gain is always on for the mic. Set it with "Live" in the Gain menu.');
  await gain.locator(".switch-btn-value").tap();
  await expect(page.locator(".layer-panel .slider-label", { hasText: "Live" })).toBeVisible();
});
