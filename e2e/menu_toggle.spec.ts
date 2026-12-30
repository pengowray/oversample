import { test, expect, type Page } from "@playwright/test";
import { toneWav } from "./tone";

/**
 * Every button that opens a menu closes it at the next press. A press outside an open menu
 * closes it (`layer_panel::press_outside_closes`), so a button that this rule takes for
 * something else closes its menu and opens it again.
 */

const MENU = ".layer-panel:not(.play-card)";

/** Opens each menu of the page with its button and closes it again. Returns the buttons' texts. */
async function toggleAll(page: Page): Promise<string[]> {
  const found: string[] = [];
  const stuck: string[] = [];
  const buttons = page.locator(
    '.app button[aria-expanded="false"], .app button[aria-haspopup]:not([aria-expanded]), .app .layer-btn',
  );
  for (let i = 0; i < (await buttons.count()); i++) {
    const button = buttons.nth(i);
    if (!(await button.isVisible()) || (await button.getAttribute("aria-disabled")) === "true") continue;
    if (await button.isDisabled()) continue;
    // Marked, because the list changes while a menu is open.
    await button.evaluate((el) => el.setAttribute("data-under-test", ""));
    const it = page.locator("[data-under-test]");
    // Only menus: a press on a button that chooses something would change the page.
    if (await it.evaluate((el) => el.matches(".mode-radio-btn, .view-radio-btn"))) {
      await it.evaluate((el) => el.removeAttribute("data-under-test"));
      continue;
    }
    const name = await it.evaluate((el) => `${el.className}: ${(el.getAttribute("aria-label") ?? (el as HTMLElement).innerText).trim()}`);
    await it.click({ timeout: 5_000 });
    await page.waitForTimeout(150);
    if ((await page.locator(MENU).count()) > 0) {
      found.push(name);
      await it.click({ timeout: 5_000 });
      await page.waitForTimeout(150);
      if ((await page.locator(MENU).count()) > 0) stuck.push(name);
      await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
    } else {
      // Not a menu, such as the heading of a section: put it back.
      await it.click({ timeout: 5_000 }).catch(() => {});
    }
    if ((await page.locator(MENU).count()) > 0) await page.keyboard.press("Escape");
    await page.evaluate(() => document.querySelector("[data-under-test]")?.removeAttribute("data-under-test"));
  }
  expect(stuck, "menus that a second press does not close").toEqual([]);
  return found;
}

test("a second press on a menu's button closes the menu", async ({ page }) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/");
  await page.locator('input[type="file"]').first().setInputFiles({
    name: "tone.wav",
    mimeType: "audio/wav",
    buffer: toneWav(61_000),
  });
  await expect(page.locator(".band-gutter").first()).toBeVisible({ timeout: 30_000 });
  // HET, for the label of its comb.
  await page.locator(".mode-radio-btn", { hasText: "HET" }).first().click();
  await expect(page.locator(".comb-label")).toBeVisible();
  const found = await toggleAll(page);
  expect(await page.locator(".comb-label").count(), "still HET").toBe(1);
  for (const part of ["zoom-half-btn: Zoom kHz", "zoom-half-btn: Zoom time", "comb-label", "scenes-btn", "go-to-btn", "mic-options-btn"]) {
    expect(found.some((name) => name.includes(part)), part).toBe(true);
  }
});
