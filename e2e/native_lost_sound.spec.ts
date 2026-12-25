import { test, expect, type Page } from "@playwright/test";
import { stubApp } from "./native_app";

/**
 * The desktop and Android apps say when sound is missing from a recording
 * (src/audio/mic_backend.rs `lost_sound_text`), and a recording kept in memory
 * gets it in its metadata. The native side is a fake that gives the amount:
 * src-tauri/src/lost_sound.rs has the tests of how it is measured.
 */

type Lost = { source: "cpal" | "usb"; secs: number; mic_stopped: boolean };

const isRecording = (page: Page) =>
  page.evaluate(() => (window as any).__oversample_test().recording as boolean);

/** Records with the system's mic and stops, and the native side answers `lost`. */
async function records(page: Page, lost: Lost | null, toFile = false) {
  await stubApp(page);
  await page.goto("/");
  await page.waitForFunction(() => typeof (window as any).__oversample_test === "function");
  await page.evaluate(
    ([lost, toFile]) => {
      const w = window as any;
      w.__lost = lost;
      w.__toFile = toFile;
      w.__mic = { interface: "ALSA", name: "Internal", make: null };
    },
    [lost, toFile] as const,
  );
  if (!toFile) {
    await page.getByTitle("Record settings").first().click();
    await page.getByRole("button", { name: "To memory", exact: true }).click();
    await page.keyboard.press("Escape");
  }
  await page.keyboard.press("r");
  await page.getByText("System default", { exact: true }).click();
  await page.locator('button:text-is("Record")').click();
  await expect.poll(() => isRecording(page), { timeout: 15_000 }).toBe(true);
  await page.waitForTimeout(500);
  await page.keyboard.press("r");
  await expect.poll(() => isRecording(page)).toBe(false);
}

const toast = (page: Page) => page.locator(".status-toast");

async function openInfo(page: Page) {
  const show = page.locator('button[title="Show info panel"]').first();
  if (await show.count()) await show.click();
  await page.locator(".sidebar-tab-dropdown").first().click();
  await page.locator(".sidebar-tab-option", { hasText: /^Info$/ }).first().click();
}

test("a recording says how much sound the audio system lost", async ({ page }) => {
  await records(page, { source: "cpal", secs: 1.52, mic_stopped: false });
  await expect(toast(page)).toHaveText(
    "About 1.5 s of sound is missing from this recording. This can happen when the computer is busy or asleep.",
  );
  await openInfo(page);
  const label = page.getByText("Sound lost in audio system (s)", { exact: true });
  await expect(label.locator("xpath=..")).toHaveText(/\(s\)\s*1\.5(?!\d)/);
});

test("a recording that the mic left early says so", async ({ page }) => {
  await records(page, { source: "usb", secs: 12.04, mic_stopped: true }, true);
  await expect(toast(page)).toHaveText(
    "About 12.0 s of sound is missing from this recording. The mic may have been disconnected.",
  );
});

test("a whole recording says nothing of missing sound", async ({ page }) => {
  await records(page, null);
  await openInfo(page);
  await expect(page.getByText("Audio API", { exact: true })).toBeVisible();
  await expect(page.getByText(/missing from this recording|Sound lost/)).toHaveCount(0);
});
