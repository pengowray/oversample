import { test, expect, type Page } from "@playwright/test";

/**
 * Start-up: the page asks for few files before the app shows, and the app
 * records how long each start-up stage took.
 */

test("start-up loads no wasm-bindgen snippet files", async ({ page }) => {
  // Old builds left folders in target/wasm-bindgen/release/snippets, and
  // Trunk had the page preload every file in them (382 requests). The app's
  // JS helpers are in js/app-glue.js now, so there should be none.
  const snippets: string[] = [];
  page.on("request", (r) => {
    if (r.url().includes("/snippets/")) snippets.push(r.url());
  });
  await page.goto("/");
  await expect(page.locator("#boot-splash")).toHaveCount(0);
  expect(snippets).toEqual([]);
  expect(await page.locator('link[rel="modulepreload"]').count()).toBeLessThanOrEqual(2);
});

test("start-up stage times are recorded in order", async ({ page }) => {
  await page.goto("/");
  await page.waitForFunction(() => (window as any).__oversampleStartup);
  const [wasmReady, appBuilt, firstFrame] = await page.evaluate(
    () => (window as any).__oversampleStartup as number[],
  );
  expect(wasmReady).toBeGreaterThan(0);
  expect(appBuilt).toBeGreaterThanOrEqual(wasmReady);
  expect(firstFrame).toBeGreaterThanOrEqual(appBuilt);
});

test("the helpers in app-glue.js are there when the app starts", async ({ page }) => {
  await page.goto("/");
  await page.waitForFunction(() => (window as any).__oversampleStartup);
  const kinds = await page.evaluate(() =>
    ["language_name", "language_autonym", "opfs_audio_supported", "opfs_audio_free_bytes"].map(
      (n) => typeof (window as any)[n],
    ),
  );
  expect(kinds).toEqual(["function", "function", "function", "function"]);
});
test.describe("a start that takes long", () => {
  const APP = /\/oversample-[^/]*_bg\.wasm$/;
  const splash = (page: Page) => page.locator("#boot-splash");
  const reload = (page: Page) => splash(page).getByRole("button", { name: "Reload" });

  test("Reload appears after 20 s, and loading goes on", async ({ page }) => {
    await page.clock.install();
    let arrives = () => {};
    const held = new Promise<void>((done) => (arrives = done));
    await page.route(APP, async (route) => {
      await held;
      await route.continue();
    });
    await page.goto("/");
    await expect(splash(page).getByRole("progressbar", { name: "Loading Oversample" })).toBeVisible();
    const icon = await splash(page).locator("img").boundingBox();
    await page.clock.fastForward(10_000);
    await expect(reload(page)).toBeHidden();
    await page.clock.fastForward(10_000);
    await expect(reload(page)).toBeVisible();
    await expect(splash(page).getByRole("status")).toContainText("Still loading");
    await expect(splash(page).getByRole("progressbar")).toBeVisible();
    expect(await splash(page).locator("img").boundingBox()).toEqual(icon);
    arrives();
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    await expect(splash(page)).toHaveCount(0);
  });

  test("Reload starts the app when a download never arrives", async ({ page }) => {
    await page.clock.install();
    let asked = 0;
    await page.route(APP, async (route) => {
      asked += 1;
      if (asked > 1) await route.continue();
    });
    await page.goto("/");
    await expect.poll(() => asked).toBe(1);
    await page.clock.fastForward(20_000);
    await reload(page).click();
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  });

  test("an app that can't be loaded says so, also later", async ({ page }) => {
    await page.clock.install();
    await page.route(APP, (route) => route.abort());
    await page.goto("/");
    await expect(splash(page).getByRole("status")).toContainText("Couldn't start.");
    await expect(reload(page)).toBeVisible();
    await expect(splash(page).locator(".boot-bar")).toBeHidden();
    await page.clock.fastForward(20_000);
    await expect(splash(page).getByRole("status")).toContainText("Couldn't start.");
  });

  test("an app script that can't be loaded is an error too", async ({ page }) => {
    await page.route(/\/oversample-[^/_]*\.js$/, (route) => route.abort());
    await page.goto("/");
    await expect(splash(page).getByRole("status")).toContainText("Couldn't start.");
    await expect(reload(page)).toBeVisible();
  });

  for (const [width, height] of [
    [480, 200],
    [375, 667],
  ]) {
    test(`Reload is in a window of ${width} × ${height}`, async ({ page }) => {
      await page.setViewportSize({ width, height });
      await page.route(APP, (route) => route.abort());
      await page.goto("/");
      await expect(reload(page)).toBeInViewport({ ratio: 1 });
    });
  }
});
