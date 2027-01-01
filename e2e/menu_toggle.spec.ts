import { test, expect, type Page } from "@playwright/test";
import { RATE, toneWav } from "./tone";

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

/** Stereo 16-bit WAV: `hz` at the left, half of it at the right. */
function stereoWav(hz: number, seconds = 2): Buffer {
  const n = RATE * seconds;
  const b = Buffer.alloc(44 + n * 4);
  toneWav(hz).copy(b, 0, 0, 44);
  b.writeUInt32LE(36 + n * 4, 4);
  b.writeUInt16LE(2, 22);
  b.writeUInt32LE(RATE * 4, 28);
  b.writeUInt16LE(4, 32);
  b.writeUInt32LE(n * 4, 40);
  for (let i = 0; i < n; i++) {
    b.writeInt16LE(Math.round(Math.sin((2 * Math.PI * hz * i) / RATE) * 8000), 44 + i * 4);
    b.writeInt16LE(Math.round(Math.sin((Math.PI * hz * i) / RATE) * 8000), 46 + i * 4);
  }
  return b;
}

test("a second press on a menu's button closes the menu", async ({ page }) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/");
  await page.locator('input[type="file"]').first().setInputFiles({
    name: "tone.wav",
    mimeType: "audio/wav",
    buffer: stereoWav(61_000),
  });
  await expect(page.locator(".band-gutter").first()).toBeVisible({ timeout: 30_000 });
  // HET, for the label of its comb.
  await page.locator(".mode-radio-btn", { hasText: "HET" }).first().click();
  await expect(page.locator(".comb-label")).toBeVisible();
  const found = await toggleAll(page);
  expect(await page.locator(".comb-label").count(), "still HET").toBe(1);
  for (const part of ["zoom-half-btn: Zoom kHz", "zoom-half-btn: Zoom time", "comb-label", "scenes-btn", "go-to-btn", "mic-options-btn", "ch-btn"]) {
    expect(found.some((name) => name.includes(part)), part).toBe(true);
  }
});

const SIZES = [
  { name: "a desktop", width: 1400, height: 850, phone: false },
  { name: "a phone", width: 375, height: 812, phone: true },
];

for (const { name, width, height, phone } of SIZES) {
  test.describe(name, () => {
    test.use({ viewport: { width, height }, hasTouch: phone, isMobile: phone });

    test("Channel and the order of the files: inside the screen, and closed by a press elsewhere", async ({ page }, info) => {
      const menu = page.locator(MENU);
      const inside = async () => {
        await expect(menu).toHaveCount(1);
        // It is off the screen until it has its place.
        await expect.poll(async () => (await menu.boundingBox())?.x ?? -1).toBeGreaterThanOrEqual(0);
        const r = (await menu.boundingBox())!;
        expect(r.x).toBeGreaterThanOrEqual(0);
        expect(r.y).toBeGreaterThanOrEqual(0);
        expect(r.x + r.width).toBeLessThanOrEqual(width);
        expect(r.y + r.height).toBeLessThanOrEqual(height);
      };
      await page.goto("/");
      await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(
        ["alpha.wav", "bravo.wav"].map((n, i) => ({ name: n, mimeType: "audio/wav", buffer: stereoWav(30_000 + 5_000 * i) })),
      );
      await expect(page.locator(".file-item:not(.loading)")).toHaveCount(2, { timeout: 60_000 });
      const sidebar = page.locator(".sidebar:not(.right-sidebar)");
      const showSidebar = async (open: boolean) => {
        if ((await sidebar.evaluate((e) => e.classList.contains("collapsed"))) === open) {
          await page.getByRole("button", { name: "Files", exact: true }).first().click();
          await page.waitForTimeout(300);
        }
      };

      await showSidebar(false);
      const channel = page.locator(".ch-btn");
      await channel.click();
      await inside();
      await page.screenshot({ path: info.outputPath("channel.png") });
      await menu.getByRole("button", { name: "Left" }).click();
      await expect(menu).toHaveCount(0);
      await expect(channel).toContainText("L");
      await channel.click();
      await expect(menu).toHaveCount(1);
      await page.locator(".play-time").first().click();
      await expect(menu).toHaveCount(0);

      await showSidebar(true);
      await page.getByRole("button", { name: /^Project/ }).first().click();
      await page.getByRole("button", { name: "Create project" }).click();
      const row = (n: string) => page.locator(".project-file-item", { hasText: n });
      await row("alpha.wav").click();
      await row("bravo.wav").click({ modifiers: ["Control"] });
      await page.getByRole("button", { name: "Create Timeline" }).click();
      const order = page.locator(".timeline-order-chip > button");
      await expect(order).toBeVisible();
      await showSidebar(false);
      await order.click();
      await inside();
      await page.screenshot({ path: info.outputPath("order.png") });
      await order.click();
      await expect(menu).toHaveCount(0);
      await order.click();
      await menu.getByRole("button", { name: "All start together" }).click();
      await expect(menu).toHaveCount(0);
      await expect(order).toContainText("All start together");
    });
  });
}
