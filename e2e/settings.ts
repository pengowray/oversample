import { expect, type Page } from "@playwright/test";

/**
 * The Settings window (src/components/settings_modal.rs), for specs that
 * change or read a setting. While it is open, a click anywhere outside it
 * only closes it, so close it before clicking anything else.
 */
export const settingsWindow = (page: Page) => page.locator(".settings-modal");

/** The gear button in the top toolbar that opens Settings. Hidden at phone width. */
export const settingsGear = (page: Page) => page.locator(".toolbar button.toolbar-settings-btn");

/** The toolbar's "…" (More actions) button. Its menu has "Settings" at phone width. */
export const moreActions = (page: Page) => page.locator(".toolbar button.toolbar-overflow-btn");

/**
 * Open Settings: with the gear button in the top toolbar, or at phone width
 * with "Settings" in the "…" menu. Does nothing when Settings is open.
 */
export async function openSettings(page: Page) {
  const win = settingsWindow(page);
  if (await win.isVisible()) return;
  await page.locator(".toolbar").waitFor({ timeout: 30_000 });
  if (await settingsGear(page).isVisible()) {
    await settingsGear(page).click();
  } else {
    await moreActions(page).click();
    await page.locator(".toolbar-overflow-menu").getByRole("button", { name: "Settings", exact: true }).click();
  }
  await expect(win.locator(".setting-group-title").first()).toBeVisible();
}

/** Close Settings with its close button. Does nothing when Settings is closed. */
export async function closeSettings(page: Page) {
  const win = settingsWindow(page);
  if (!(await win.isVisible())) return;
  await win.locator(".modal-close").click();
  await expect(win).toHaveCount(0);
}
