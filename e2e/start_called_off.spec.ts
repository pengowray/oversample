import { test, expect, type Page } from "@playwright/test";
import { stubApp, systemDefault } from "./native_app";

/**
 * A start of Record, Monitor or "New live recording" that the user no longer wants, and
 * two starts at once, in the apps (src/audio/microphone.rs `stop_live`,
 * `call_off_recording`, `after_choice`, `listen`).
 */

const calls = (page: Page): Promise<string[]> => page.evaluate(() => (window as any).__calls);
const count = async (page: Page, cmd: string) => (await calls(page)).filter((c) => c === cmd).length;
const snap = (page: Page) => page.evaluate(() => (window as any).__oversample_test());
const recording = async (page: Page) => (await snap(page)).recording as boolean;
const listening = async (page: Page) => (await snap(page)).listening as boolean;
const record = (page: Page) => page.locator(".rec-btn");
const monitor = (page: Page) => page.locator(".listen-btn");
const stop = (page: Page) => page.locator(".stop-btn");
const entries = (page: Page) => page.locator(".file-item");
const busy = /.*/;

/** `slow`: how long native commands take, in ms. */
async function opensApp(page: Page, slow: Record<string, number> = {}) {
  await stubApp(page);
  await page.addInitScript((slow) => {
    const w = window as any;
    w.__slow = slow;
    const native = w.__TAURI_INTERNALS__;
    const invoke = native.invoke;
    native.invoke = async (cmd: string, args: unknown) => {
      if (w.__slow[cmd]) await new Promise((r) => setTimeout(r, w.__slow[cmd]));
      return invoke(cmd, args);
    };
  }, slow);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => typeof (window as any).__oversample_test === "function");
}

/** Chooses "System default" in the Mic menu, which starts nothing. */
async function choosesMic(page: Page) {
  await page.locator(".mic-options-btn").click();
  await systemDefault(page).click();
  await page.keyboard.press("Escape");
}

/** A recording has been stopped, and its save goes on until `saveEnds`. */
async function savesSlowly(page: Page) {
  await page.keyboard.press("r");
  await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
  await page.waitForTimeout(500);
  await page.evaluate(() => {
    const w = window as any;
    w.__saveEnds = new Promise<void>((r) => { w.__endSave = r; });
  });
  await page.keyboard.press("r");
  await expect.poll(() => recording(page)).toBe(false);
}
const saveEnds = (page: Page) => page.evaluate(() => { (window as any).__endSave(); });

const WAYS: [string, (page: Page) => Promise<void>][] = [
  ["Escape", (page) => page.keyboard.press("Escape")],
  ["Space", (page) => page.keyboard.press("Space")],
  ["Stop", (page) => stop(page).click()],
  ["\"Monitor only\" in the Record menu", async (page) => {
    await page.locator(".record-to-btn").first().click();
    await page.getByRole("button", { name: /^Monitor only/ }).click();
  }],
];

for (const [name, callsOff] of WAYS) {
  test(`${name} calls off a recording that waits for the save of the one before it`, async ({ page }) => {
    await opensApp(page);
    await choosesMic(page);
    await savesSlowly(page);
    await page.keyboard.press("r");
    await expect(record(page)).toHaveAttribute("aria-busy", busy);
    await expect(stop(page)).toBeEnabled();
    await callsOff(page);
    await expect(record(page)).not.toHaveAttribute("aria-busy", busy);
    await saveEnds(page);
    await page.waitForTimeout(1_500);
    expect(await recording(page)).toBe(false);
    expect(await count(page, "mic_start_recording")).toBe(1);
    await expect(entries(page)).toHaveCount(1);
    expect(await page.evaluate(() => (window as any).__open.cpal)).toBe(false);
  });
}

test.describe("on a phone", () => {
  test.use({
    userAgent:
      "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36",
  });

  // The phone's name is asked for before the mic is told to record.
  for (const [slow, records] of [["plugin:geolocation|getDeviceModel", 0], ["mic_start_recording", 1]] as const) {
    test(`Stop calls off a recording that starts while monitoring (${slow}), and Monitor stays on`, async ({ page }) => {
      await opensApp(page);
      // The Files panel covers the page at first.
      await page.locator(".toolbar-sidebar-tab-left").click();
      await expect(page.locator(".sidebar-backdrop.open")).toHaveCount(0);
      await choosesMic(page);
      await page.keyboard.press("l");
      await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
      await page.evaluate((slow) => { (window as any).__slow[slow] = 1_000; }, slow);
      await page.keyboard.press("r");
      await expect(record(page)).toHaveAttribute("aria-busy", busy);
      await stop(page).click();
      await expect(record(page)).not.toHaveAttribute("aria-busy", busy);
      expect(await listening(page)).toBe(true);
      await page.waitForTimeout(2_500);
      expect(await recording(page)).toBe(false);
      expect(await listening(page)).toBe(true);
      expect(await count(page, "mic_start_recording")).toBe(records);
      expect(await count(page, "stop_recording")).toBe(records);
      // The next press works.
      await page.evaluate(() => { (window as any).__slow = {}; });
      await page.keyboard.press("r");
      await expect.poll(() => recording(page)).toBe(true);
    });
  }
});

for (const [key, button] of [["r", record], ["l", monitor]] as const) {
  test(`Escape during the choice of a mic calls off what ${key.toUpperCase()} started`, async ({ page }) => {
    await opensApp(page, { mic_list_devices: 1_000 });
    await page.keyboard.press(key);
    await systemDefault(page).click();
    await expect(button(page)).toHaveAttribute("aria-busy", busy);
    await page.keyboard.press("Escape");
    await expect(button(page)).not.toHaveAttribute("aria-busy", busy);
    await page.waitForTimeout(2_500);
    expect(await count(page, "mic_open")).toBe(0);
    expect(await recording(page)).toBe(false);
    expect(await listening(page)).toBe(false);
    // The next press works.
    await page.keyboard.press(key);
    await expect.poll(() => (key === "r" ? recording(page) : listening(page)), { timeout: 15_000 }).toBe(true);
  });
}

for (const keys of ["lr", "rl"]) {
  test(`${keys.toUpperCase().split("").join(" and ")} pressed while the mic opens make one recording`, async ({ page }) => {
    await opensApp(page, { mic_open: 800, mic_set_listening: 200 });
    await choosesMic(page);
    await page.keyboard.press(keys[0]);
    await page.waitForTimeout(100);
    await page.keyboard.press(keys[1]);
    await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(1_500);
    expect(await recording(page)).toBe(true);
    await expect(entries(page)).toHaveCount(1);
    await expect(entries(page)).toContainText("batcap_");
    // Record takes the sound over from Monitor. Monitor pressed after it stays on.
    expect(await listening(page)).toBe(keys === "rl");
    await expect(record(page)).not.toHaveAttribute("aria-busy", busy);
    await expect(monitor(page)).not.toHaveAttribute("aria-busy", busy);
  });
}

test("Enter held on the Record button makes one recording", async ({ page }) => {
  await opensApp(page);
  await choosesMic(page);
  await record(page).focus();
  for (let i = 0; i < 12; i++) {
    await page.keyboard.down("Enter");
    await page.waitForTimeout(i ? 60 : 500);
  }
  await page.keyboard.up("Enter");
  expect(await recording(page)).toBe(true);
  expect(await count(page, "mic_start_recording")).toBe(1);
  expect(await count(page, "stop_recording")).toBe(0);
});
