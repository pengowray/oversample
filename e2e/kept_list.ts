import { expect, type Page } from "@playwright/test";

// "N recordings kept in this browser" in the Files panel (src/audio/unsaved_list.rs).

export const keptList = (page: Page) => page.locator(".unsaved-list");
export const kept = (page: Page) => page.locator(".unsaved-row");
export const keptButton = (page: Page, name: string, row = 0) =>
  kept(page).nth(row).getByRole("button", { name, exact: true });

/** Opens the newest recording of the list, and waits until it can be read. */
export async function opensKept(page: Page) {
  // On a busy computer the browser's storage can take seconds to answer.
  await expect(kept(page).first()).toBeVisible({ timeout: 30_000 });
  await keptButton(page, "Open").click();
  await expect(page.locator(".file-item.active")).toHaveCount(1);
  await page.waitForFunction(async () => (await (window as any).__oversample_read_samples(0, 1000))?.length === 1000);
}
