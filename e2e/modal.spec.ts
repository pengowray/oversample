import { test, expect, type Page } from "@playwright/test";
import { openSettings, settingsWindow } from "./settings";

/**
 * The shared dialog window (src/components/modal.rs): how Explore Xeno-canto,
 * Choose Microphone, Privacy Settings and the Recordings library close. The same checks for Settings
 * are in ui.spec.ts.
 */

const dialog = (page: Page, title: string) => page.getByRole("dialog", { name: title, exact: true });

/** Runs the page as the Tauri app, with the commands these dialogs call at startup. */
async function fakeApp(page: Page) {
  await page.addInitScript(() => {
    (window as any).__TAURI_INTERNALS__ = {
      transformCallback: () => 0,
      metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
      invoke: (cmd: string) => {
        switch (cmd) {
          case "google_status":
            return Promise.resolve({ available: false, signedIn: false, persistent: true });
          case "mic_list_devices":
            return Promise.resolve({ devices: [], host_name: "ALSA" });
          case "mic_recover_recordings":
          case "list_central_annotations":
            return Promise.resolve([]);
          case "read_folder_settings":
            return Promise.resolve({ annotations_beside: false });
          case "recording_folder_get":
            return Promise.resolve({
              path: "/home/ann/Music/Oversample",
              short_path: "~/Music/Oversample",
              default_path: "/home/ann/Music/Oversample",
              is_custom: false,
              unusable_custom: null,
              music_missing: false,
            });
          default:
            return Promise.reject(`not faked: ${cmd}`);
        }
      },
    };
  });
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
}

test.describe("Explore Xeno-canto", () => {
  async function open(page: Page) {
    await page.locator("button.add-files-btn", { hasText: "Recordings library" }).click();
    await page.locator(".find-modal button", { hasText: "Explore Xeno-canto" }).first().click();
    const win = dialog(page, "Explore Xeno-canto");
    await expect(win).toBeVisible();
    const search = win.locator(".xc-search-input");
    const noKey = win.locator("button", { hasText: "Continue without key" });
    await expect(search.or(noKey).first()).toBeVisible();
    if (!(await search.count())) await noKey.first().click();
    await expect(search).toBeVisible();
    return win;
  }

  test("closes with its close button, Escape and a click outside", async ({ page }) => {
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });

    let win = await open(page);
    const close = win.getByRole("button", { name: "Close" });
    const box = (await close.boundingBox())!;
    expect(box.width).toBeGreaterThanOrEqual(24);
    expect(box.height).toBeGreaterThanOrEqual(24);
    await close.click();
    await expect(win).toHaveCount(0);

    // Escape with the focus in the search box: text in the box is cleared
    // first, and the next Escape closes the dialog.
    win = await open(page);
    const search = win.locator(".xc-search-input");
    await search.fill("myotis");
    await search.press("Escape");
    await expect(search).toHaveValue("");
    await expect(win).toBeVisible();
    await search.press("Escape");
    await expect(win).toHaveCount(0);

    win = await open(page);
    await page.mouse.click(5, 5);
    await expect(win).toHaveCount(0);
  });

  test("stays open when a drag that started inside it ends outside", async ({ page }) => {
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    const win = await open(page);
    const search = win.locator(".xc-search-input");
    await search.fill("some text to select");
    const box = (await search.boundingBox())!;
    await page.mouse.move(box.x + box.width - 10, box.y + box.height / 2);
    await page.mouse.down();
    await page.mouse.move(5, 5, { steps: 5 });
    await page.mouse.up();
    await expect(win).toBeVisible();
  });
});

test.describe("Choose Microphone", () => {
  test("closes with Escape and with a click outside", async ({ page }) => {
    await fakeApp(page);
    const win = dialog(page, "Choose Microphone");
    const openChooser = async () => {
      // Monitor asks for a mic when none is chosen.
      await page.keyboard.press("l");
      await expect(win).toBeVisible();
      await expect(page.getByText("Loading devices")).toHaveCount(0);
    };
    await openChooser();
    await page.keyboard.press("Escape");
    await expect(win).toHaveCount(0);

    await openChooser();
    await page.mouse.click(5, 5);
    await expect(win).toHaveCount(0);

    await openChooser();
    await win.getByRole("button", { name: "Close" }).click();
    await expect(win).toHaveCount(0);
  });
});

test.describe("Privacy Settings over Settings (Android app)", () => {
  test.use({
    viewport: { width: 375, height: 812 },
    isMobile: true,
    hasTouch: true,
    userAgent:
      "Mozilla/5.0 (Linux; Android 14; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Mobile Safari/537.36",
  });

  test("Escape and a tap outside close Privacy Settings and leave Settings open", async ({ page }) => {
    await fakeApp(page);
    await openSettings(page);
    const settings = settingsWindow(page);
    const privacy = dialog(page, "Privacy Settings");
    const openPrivacy = async () => {
      await settings.getByRole("button", { name: /Privacy settings/ }).click();
      await expect(privacy).toBeVisible();
    };

    await openPrivacy();
    await page.keyboard.press("Escape");
    await expect(privacy).toHaveCount(0);
    await expect(settings).toBeVisible();

    await openPrivacy();
    await page.mouse.click(5, 5);
    await expect(privacy).toHaveCount(0);
    await expect(settings).toBeVisible();

    await openPrivacy();
    await privacy.getByRole("button", { name: "Close" }).click();
    await expect(privacy).toHaveCount(0);
    await expect(settings).toBeVisible();

    // With Privacy Settings closed, Escape closes Settings.
    await page.keyboard.press("Escape");
    await expect(settings).toHaveCount(0);
  });
});

test.describe("Back on a phone", () => {
  test.use({
    viewport: { width: 375, height: 812 },
    isMobile: true,
    hasTouch: true,
    userAgent:
      "Mozilla/5.0 (Linux; Android 14; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Mobile Safari/537.36",
  });

  const back = (page: Page) => page.evaluate(() => history.back());

  test("closes the Recordings library every time and stays in the app", async ({ page }) => {
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    const url = page.url();
    const library = dialog(page, "Recordings library");
    const openLibrary = async () => {
      await page.locator("button.add-files-btn", { hasText: "Recordings library" }).click();
      await expect(library).toBeVisible();
    };

    await openLibrary();
    // The close button is on the screen, not above it.
    const box = (await library.getByRole("button", { name: "Close" }).boundingBox())!;
    expect(box.y).toBeGreaterThanOrEqual(0);
    await back(page);
    await expect(library).toHaveCount(0);

    // A second time: Back still closes it (each close puts back the history
    // entry that Back takes away).
    await openLibrary();
    await back(page);
    await expect(library).toHaveCount(0);

    expect(page.url()).toBe(url);
  });

  test("closes Privacy Settings before the Settings window under it", async ({ page }) => {
    await fakeApp(page);
    await openSettings(page);
    const settings = settingsWindow(page);
    const privacy = dialog(page, "Privacy Settings");
    await settings.getByRole("button", { name: /Privacy settings/ }).click();
    await expect(privacy).toBeVisible();
    await back(page);
    await expect(privacy).toHaveCount(0);
    await expect(settings).toBeVisible();
    await back(page);
    await expect(settings).toHaveCount(0);
  });

  test("closes the location map before the Recordings library under it", async ({ page }) => {
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    await page.locator("button.add-files-btn", { hasText: "Recordings library" }).click();
    const library = dialog(page, "Recordings library");
    const map = dialog(page, "Choose a location");
    const where = library.locator("select.find-where-select");
    const openMap = async () => {
      await where.selectOption("choose");
      await expect(map.locator(".leaflet-container")).toBeVisible({ timeout: 15_000 });
    };

    await openMap();
    // On a phone the map dialog fills the screen.
    expect(await map.boundingBox()).toEqual({ x: 0, y: 0, width: 375, height: 812 });
    await back(page);
    await expect(map).toHaveCount(0);
    await expect(library).toBeVisible();

    // Escape and the close button also close only the map.
    await openMap();
    await page.keyboard.press("Escape");
    await expect(map).toHaveCount(0);
    await expect(library).toBeVisible();
    await openMap();
    await map.getByRole("button", { name: "Close" }).click();
    await expect(map).toHaveCount(0);
    await expect(library).toBeVisible();

    await back(page);
    await expect(library).toHaveCount(0);
  });

  test("Escape closes the Recordings library", async ({ page }) => {
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    await page.locator("button.add-files-btn", { hasText: "Recordings library" }).click();
    const library = dialog(page, "Recordings library");
    await expect(library).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(library).toHaveCount(0);
  });
});
