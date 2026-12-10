import { test, expect, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

/**
 * Controls that are off (dimmed) still take the pointer, so their tooltip,
 * which says why they are off, shows on hover; pressing them does nothing.
 * (style.css `.layer-btn.disabled`, src/components/off_reason.rs,
 * ComboButton's `disabled` sides, SwitchButton's `off_reason`.)
 *
 * Off controls have aria-disabled="true", which Playwright treats as not
 * enabled, so clicks on them use `force` (still a real click at the centre).
 */

type Snap = { currentFile: string | null; isPlaying: boolean };
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

const pointerEvents = (page: Page, selector: string) =>
  page.locator(selector).first().evaluate((el) => getComputedStyle(el).pointerEvents);

const NO_RECORDING = 'No recording is open. Click "Open files".';
const threeD = (page: Page) => page.locator(".view-3d-switch .switch-btn-top");

async function start(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => typeof (window as { __oversample_test?: unknown }).__oversample_test === "function");
}

test("with nothing open, off controls say why and do nothing", async ({ page }) => {
  await start(page);
  expect((await snap(page)).currentFile).toBeNull();

  // Play: off, says why, and a click plays nothing.
  const play = page.locator(".play-main-btn");
  await expect(play).toHaveClass(/\bdisabled\b/);
  await expect(play).toHaveAttribute("title", 'Can\'t play until a recording is open. Click "Open files".');
  await expect(play).toHaveAttribute("aria-disabled", "true");
  expect(await pointerEvents(page, ".play-main-btn")).not.toBe("none");
  await play.click({ force: true });
  await page.waitForTimeout(300);
  expect((await snap(page)).isPlaying).toBe(false);

  // Its start position button: says why, and a click opens no menu.
  const startPos = page.locator('button[title^="Play start position"]');
  await expect(startPos).toHaveAttribute("title", `Play start position\n${NO_RECORDING}`);
  await startPos.click({ force: true });
  await page.waitForTimeout(300);
  await expect(page.locator(".layer-panel")).toHaveCount(0);

  // A View button keeps its own tooltip and adds the reason.
  const wave = page.locator(".view-radio-group .mode-radio-btn", { hasText: "Wave" });
  await expect(wave).toHaveClass(/\bdisabled\b/);
  await expect(wave).toHaveAttribute("title", new RegExp(`\\n${NO_RECORDING.replace(/[.]/g, "\\.")}$`));
  expect(await pointerEvents(page, ".view-radio-group .mode-radio-btn.disabled")).not.toBe("none");

  // A switch: both rows say why, and a click turns nothing on.
  await expect(threeD(page)).toHaveAttribute("title", new RegExp(`^3D spectrogram: .*\\n${NO_RECORDING.replace(/[.]/g, "\\.")}$`, "s"));
  await expect(threeD(page)).toHaveAttribute("aria-disabled", "true");
  await expect(page.locator(".view-3d-switch .switch-btn-value")).toHaveAttribute("title", `3D settings\n${NO_RECORDING}`);
  await threeD(page).click({ force: true });
  await expect(threeD(page)).toHaveAttribute("aria-checked", "false");
});

test("in the Wave view, XForm and 3D say which view they need", async ({ page }) => {
  await start(page);
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "off.wav", mimeType: "audio/wav", buffer: readFileSync(join(__dirname, "fixtures", "fake-audio.wav")) });
  await expect.poll(async () => (await snap(page)).currentFile).toBe("off.wav");
  const wave = page.locator(".view-radio-group .mode-radio-btn", { hasText: "Wave" });
  await wave.click();
  await expect(wave).toHaveClass(/\bselected\b/);

  const xform = page.locator('.switch-btn-top[title^="XForm: show the spectrogram"]');
  await expect(xform).toHaveAttribute("title", /\nXForm needs a spectrogram view\. Click Spec\.$/);
  await expect(threeD(page)).toHaveAttribute("title", /\n3D is available in the Spectrogram and Resonators views\.$/);
  await expect(page.locator(".view-3d-switch .switch-btn-value")).toHaveAttribute(
    "title",
    "3D settings\n3D is available in the Spectrogram and Resonators views.",
  );
  // Play is on with a recording open.
  await expect(page.locator(".play-main-btn")).not.toHaveClass(/\bdisabled\b/);
  await expect(page.locator(".play-main-btn")).toHaveAttribute("title", "Play / Stop");
});
