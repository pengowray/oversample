import { expect, type Page } from "@playwright/test";

/**
 * The Settings window (src/components/settings_modal.rs), for specs that
 * change or read a setting. The window covers the page, so close it before
 * clicking anything outside it.
 */
export const settingsWindow = (page: Page) => page.locator(".settings-modal");

/** Open Settings with the gear button in the file sidebar. Does nothing when Settings is open. */
export async function openSettings(page: Page) {
  const win = settingsWindow(page);
  if (await win.isVisible()) return;
  await page.locator(".toolbar").waitFor({ timeout: 30_000 });
  const show = page.locator('button[title="Show sidebar"]');
  if (await show.isVisible()) await show.click();
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(win.locator(".setting-group-title").first()).toBeVisible();
}

/** Close Settings with its close button. Does nothing when Settings is closed. */
export async function closeSettings(page: Page) {
  const win = settingsWindow(page);
  if (!(await win.isVisible())) return;
  await win.locator(".xc-modal-close").click();
  await expect(win).toHaveCount(0);
}
