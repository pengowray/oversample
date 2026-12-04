import { expect, type Page } from "@playwright/test";

/**
 * The Settings window (src/components/settings_modal.rs), for specs that
 * change or read a setting. While it is open, a click anywhere outside it
 * only closes it, so close it before clicking anything else.
 */
export const settingsWindow = (page: Page) => page.locator(".settings-modal");

/** The gear button in the top toolbar that opens Settings. */
export const settingsGear = (page: Page) =>
  page.locator(".toolbar").getByRole("button", { name: "Settings", exact: true });

/** Open Settings with the gear button in the top toolbar. Does nothing when Settings is open. */
export async function openSettings(page: Page) {
  const win = settingsWindow(page);
  if (await win.isVisible()) return;
  await page.locator(".toolbar").waitFor({ timeout: 30_000 });
  await settingsGear(page).click();
  await expect(win.locator(".setting-group-title").first()).toBeVisible();
}

/** Close Settings with its close button. Does nothing when Settings is closed. */
export async function closeSettings(page: Page) {
  const win = settingsWindow(page);
  if (!(await win.isVisible())) return;
  await win.locator(".xc-modal-close").click();
  await expect(win).toHaveCount(0);
}
