import { test, expect, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

/**
 * Controls that are off (dimmed) still take the pointer, so their tooltip,
 * which says why they are off, shows on hover; pressing them does nothing.
 * (src/off.rs, style.css `.layer-btn.disabled`.) What a tap shows is in
 * off_taps.spec.ts.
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
  await expect(play).toHaveAttribute("title", `Play or pause (Space)\n${NO_RECORDING}`);
  await expect(play).toHaveAttribute("aria-disabled", "true");
  expect(await pointerEvents(page, ".play-main-btn")).not.toBe("none");
  await play.click({ force: true });
  await page.waitForTimeout(300);
  expect((await snap(page)).isPlaying).toBe(false);

  // Its start position button: says why, and a click opens no menu.
  const startPos = page.locator(".play-from-btn");
  await expect(startPos).toHaveAttribute("title", `Where Play starts\n${NO_RECORDING}`);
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

test("in the Wave and Dots views, 3D and XForm say which view they need", async ({ page }) => {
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
  await expect(xform).not.toHaveAttribute("aria-disabled", "true");
  await expect(threeD(page)).toHaveAttribute("title", /\n3D works only in the Spectrogram and Resonators views\.$/);
  await expect(page.locator(".view-3d-switch .switch-btn-value")).toHaveAttribute(
    "title",
    "3D settings\n3D works only in the Spectrogram and Resonators views.",
  );
  await page.locator(".view-radio-group .mode-radio-btn", { hasText: "Dots" }).click();
  await expect(xform).toHaveAttribute("title", /\nXForm doesn't work in the Dots view\. Click "Spec"\.$/);
  // Play is on with a recording open.
  await expect(page.locator(".play-main-btn")).not.toHaveClass(/\bdisabled\b/);
  await expect(page.locator(".play-main-btn")).toHaveAttribute("title", "Play or pause (Space)");
});

test("options that use the selection stay on when it loses the focus, and give it back", async ({ page }) => {
  await start(page);
  await page.getByRole("button", { name: "Info" }).click();
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: /^Power spectrum$/ }).first().click();
  const eq = page.locator(".psd-btn", { hasText: /^EQ$/ });
  const part = page.locator(".psd-btn", { hasText: /^Part$/ }).first();
  await expect(eq).toHaveAttribute("title", new RegExp(`${NO_RECORDING.replace(/[.]/g, "\\.")}$`));

  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "off.wav", mimeType: "audio/wav", buffer: readFileSync(join(__dirname, "fixtures", "fake-audio.wav")) });
  await expect.poll(async () => (await snap(page)).currentFile).toBe("off.wav");
  await expect(eq).toHaveAttribute("title", /(Turn on PASS first|Turn on HFR first)\.$/);

  const selected = page.locator(".layer-panel-opt", { hasText: /^Selection$/ });
  const startPos = page.locator(".play-from-btn");
  await startPos.click();
  await expect(selected).toHaveAttribute("title", "Select part of the recording or an annotation first.");
  await startPos.click();

  // Drag out a selection, then click beside it with the Hand tool.
  const box = (await page.locator(".main-view .chart-stage > canvas").boundingBox())!;
  const tool = async (name: string) => {
    await page.locator(".tool-combo-btn").click();
    await page.locator(".layer-panel button", { hasText: name }).first().click();
  };
  await tool("Selection");
  await page.mouse.move(box.x + box.width * 0.1, box.y + box.height * 0.3);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.2, box.y + box.height * 0.6, { steps: 5 });
  await page.mouse.up();
  // Auto's caption says where Play would start: "Sel" while the selection has
  // the focus.
  await expect(startPos).toContainText("Sel");
  await tool("Hand");
  await page.mouse.click(box.x + box.width * 0.35, box.y + box.height * 0.8);
  await expect(startPos).toContainText("From start");

  // Each option that uses the selection is on, and choosing it gives the
  // selection the focus.
  await startPos.click();
  await expect(selected).not.toHaveClass(/\bdisabled\b/);
  await expect(selected).toHaveAttribute("title", "");
  await selected.click();
  await startPos.click();
  await page.locator(".layer-panel-opt", { hasText: /^Auto/ }).click();
  await expect(startPos).toContainText("Sel");

  await page.mouse.click(box.x + box.width * 0.35, box.y + box.height * 0.8);
  await expect(startPos).toContainText("From start");
  // This one uses the frequencies of the part in the bar above it, and leaves
  // the focus where it is.
  await expect(part).toHaveAttribute(
    "title",
    "Look for peaks in the frequency range of the selection, annotation, pulse or call",
  );
  await part.click();
  await expect(startPos).toContainText("From start");
  await expect(part).toHaveClass(/\bpsd-btn-active\b/);
  await expect(part).not.toHaveClass(/\bpsd-btn-dimmed\b/);
});

test("the R and L keys do nothing while Record and Monitor are off, and say why", async ({ page }) => {
  await start(page);
  const bubble = page.locator(".off-bubble.shown");
  const mic = () =>
    page.evaluate(() => {
      const s = (window as unknown as { __oversample_test: () => { recording: boolean; listening: boolean } }).__oversample_test();
      return [s.recording, s.listening];
    });

  await page.locator(".record-to-btn").first().click();
  await page.locator(".layer-panel-opt", { hasText: "Monitor only" }).click();
  await page.keyboard.press("Escape");
  await page.keyboard.press("r");
  await expect(bubble).toHaveText('The Record menu is set to "Monitor only". Choose another option.');
  // The bubble is beside the Record button.
  const at = (await bubble.boundingBox())!;
  const button = (await page.locator(".rec-btn").boundingBox())!;
  expect(Math.abs(at.y + at.height - button.y)).toBeLessThan(20);
  expect(at.x).toBeLessThan(button.x + button.width);
  expect(at.x + at.width).toBeGreaterThan(button.x);

  await page.locator(".mic-options-btn").click();
  await page.locator(".mic-menu button", { hasText: /^No microphone$/ }).click();
  await page.keyboard.press("Escape");
  await page.keyboard.press("l");
  await expect(bubble).toHaveText('The mic is off. Click "Mic off" to choose a mic.');
  await page.waitForTimeout(300);
  expect(await mic()).toEqual([false, false]);
});
