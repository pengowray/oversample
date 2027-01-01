import { test, expect, type Page } from "@playwright/test";
import { stubApp, systemDefault } from "./native_app";

/**
 * The mic closes by itself a few seconds after Monitor is turned off
 * (src/audio/microphone/unused.rs). Most tests make that time shorter.
 */

test.use({
  launchOptions: { args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream"] },
});

const KEEP = 1_500;

const count = (page: Page, cmd: string): Promise<number> =>
  page.evaluate((cmd) => (window as any).__calls.filter((c: string) => c === cmd).length, cmd);
const snap = (page: Page) => page.evaluate(() => (window as any).__oversample_test());
const listening = async (page: Page) => (await snap(page)).listening as boolean;
const recording = async (page: Page) => (await snap(page)).recording as boolean;
const open = (page: Page): Promise<{ usb: boolean; cpal: boolean }> =>
  page.evaluate(() => (window as any).__open);
const entries = (page: Page) => page.locator(".file-item");
const keepsOpenFor = (page: Page, ms: number) =>
  page.evaluate((ms) => (window as any).__oversample_set_keep_open_time(ms), ms);

async function opens(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => typeof (window as any).__oversample_test === "function");
}

/** Chooses a mic in the Mic menu, which starts nothing. */
async function choosesMic(page: Page, mic = systemDefault(page)) {
  await page.locator(".mic-options-btn").click();
  await mic.click();
  await page.keyboard.press("Escape");
}

async function monitorOn(page: Page) {
  await page.keyboard.press("l");
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
}
async function monitorOff(page: Page) {
  await page.keyboard.press("l");
  await expect.poll(() => listening(page)).toBe(false);
}

test.describe("in the apps", () => {
  /** `keep`: how long the mic stays open. `null`: as the app has it. */
  async function opensApp(page: Page, keep: number | null = KEEP) {
    await stubApp(page);
    await page.addInitScript(() => {
      const w = window as any;
      w.__slow = {};
      w.__fails = {};
      const native = w.__TAURI_INTERNALS__;
      const invoke = native.invoke;
      native.invoke = async (cmd: string, args: unknown) => {
        if (w.__slow[cmd]) await new Promise((r) => setTimeout(r, w.__slow[cmd]));
        if (w.__fails[cmd]) throw w.__fails[cmd];
        return invoke(cmd, args);
      };
    });
    await opens(page);
    if (keep !== null) await keepsOpenFor(page, keep);
  }
  /** The native command `cmd` takes `ms` longer. */
  const slow = (page: Page, cmd: string, ms: number) =>
    page.evaluate(([cmd, ms]) => { (window as any).__slow[cmd] = ms; }, [cmd, ms] as const);

  test("the mic stays open for about 10 s after Monitor, then closes", async ({ page }) => {
    await opensApp(page, null);
    await choosesMic(page);
    await monitorOn(page);
    await monitorOff(page);
    await page.waitForTimeout(7_000);
    expect((await open(page)).cpal).toBe(true);
    await expect.poll(async () => (await open(page)).cpal, { timeout: 6_000 }).toBe(false);
  });

  test("the live entry stays, and Monitor opens the mic again", async ({ page }) => {
    await opensApp(page);
    await choosesMic(page);
    await monitorOn(page);
    await monitorOff(page);
    expect((await open(page)).cpal).toBe(true);
    await expect.poll(async () => (await open(page)).cpal).toBe(false);
    await expect(entries(page)).toHaveCount(1);
    await monitorOn(page);
    expect(await count(page, "mic_open")).toBe(2);
    expect(await open(page)).toEqual({ usb: false, cpal: true });
    await expect(entries(page)).toHaveCount(1);
  });

  test("a USB mic closes too", async ({ page }) => {
    await opensApp(page);
    await choosesMic(page, page.locator(".mic-chooser-device", { hasText: "Bat USB mic" }));
    await monitorOn(page);
    await monitorOff(page);
    expect((await open(page)).usb).toBe(true);
    await expect.poll(async () => (await open(page)).usb).toBe(false);
    await monitorOn(page);
    expect((await open(page)).usb).toBe(true);
  });

  test("Monitor within that time uses the same mic, and the time begins again", async ({ page }) => {
    await opensApp(page);
    await choosesMic(page);
    await monitorOn(page);
    await monitorOff(page);
    await page.waitForTimeout(KEEP / 2);
    await monitorOn(page);
    await page.waitForTimeout(KEEP * 2);
    expect(await listening(page)).toBe(true);
    expect((await open(page)).cpal).toBe(true);
    expect(await count(page, "mic_open")).toBe(1);
    await monitorOff(page);
    await page.waitForTimeout(KEEP / 3);
    expect((await open(page)).cpal).toBe(true);
    await expect.poll(async () => (await open(page)).cpal).toBe(false);
  });

  test("a recording that starts within that time keeps the mic", async ({ page }) => {
    await opensApp(page);
    await choosesMic(page);
    await monitorOn(page);
    await monitorOff(page);
    // It is still starting when the time is over.
    await slow(page, "mic_start_recording", KEEP * 2);
    await page.keyboard.press("r");
    await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(KEEP * 1.5);
    expect(await recording(page)).toBe(true);
    expect((await open(page)).cpal).toBe(true);
    expect(await count(page, "mic_open")).toBe(1);
    await page.keyboard.press("r");
    await expect(entries(page).filter({ hasText: "batcap_" })).toContainText("1.0s");
    await expect.poll(async () => (await open(page)).cpal).toBe(false);
  });

  for (const [key, on] of [["l", listening], ["r", recording]] as const) {
    test(`${key.toUpperCase()} pressed while the mic closes opens it again`, async ({ page }) => {
      await opensApp(page);
      await choosesMic(page);
      await monitorOn(page);
      await monitorOff(page);
      await slow(page, "mic_close", 1_500);
      await page.waitForTimeout(KEEP + 500);
      // Still closing.
      expect((await open(page)).cpal).toBe(true);
      await page.keyboard.press(key);
      await expect.poll(() => on(page), { timeout: 15_000 }).toBe(true);
      expect(await count(page, "mic_open")).toBe(2);
      await page.waitForTimeout(KEEP * 1.5);
      expect(await on(page)).toBe(true);
      expect((await open(page)).cpal).toBe(true);
    });
  }

  test("the mic closes after a recording that failed to start", async ({ page }) => {
    await opensApp(page);
    await choosesMic(page);
    await page.evaluate(() => { (window as any).__fails.mic_start_recording = "Disk full"; });
    await page.keyboard.press("r");
    await expect(page.getByText("Failed to start recording: Disk full")).toBeVisible({ timeout: 15_000 });
    expect((await open(page)).cpal).toBe(true);
    await expect.poll(async () => (await open(page)).cpal).toBe(false);
  });

  test("\"New live recording\" keeps the mic open until Monitor has used it", async ({ page }) => {
    await opensApp(page);
    await choosesMic(page);
    await page.getByRole("button", { name: "New live recording" }).click();
    await expect.poll(async () => (await open(page)).cpal, { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(KEEP * 2);
    expect((await open(page)).cpal).toBe(true);
    await monitorOn(page);
    await monitorOff(page);
    await expect.poll(async () => (await open(page)).cpal).toBe(false);
    expect(await count(page, "mic_open")).toBe(1);
  });

  test("\"New live recording\" pressed just after Monitor only opens the entry, and the mic closes", async ({ page }) => {
    await opensApp(page);
    await choosesMic(page);
    await monitorOn(page);
    await monitorOff(page);
    await page.getByRole("button", { name: "New live recording" }).click();
    expect((await open(page)).cpal).toBe(true);
    await expect.poll(async () => (await open(page)).cpal).toBe(false);
    await expect(entries(page)).toHaveCount(1);
  });

  test("the time begins when Monitor is turned off, also when the native side is slow", async ({ page }) => {
    await opensApp(page, 3_000);
    await choosesMic(page);
    await monitorOn(page);
    // The time that began with the start of Monitor is over while it is turned off.
    await page.waitForTimeout(2_000);
    await slow(page, "mic_set_listening", 2_000);
    await monitorOff(page);
    await page.waitForTimeout(2_000);
    expect((await open(page)).cpal).toBe(true);
    await expect.poll(async () => (await open(page)).cpal).toBe(false);
  });

  test.describe("on a phone", () => {
    test.use({
      userAgent:
        "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36",
    });

    async function opensOnPhone(page: Page) {
      await opensApp(page);
      // The Files panel covers the page at first.
      await page.locator(".toolbar-sidebar-tab-left").click();
      await expect(page.locator(".sidebar-backdrop.open")).toHaveCount(0);
      await choosesMic(page);
    }

    test("a cancelled recording that ends late leaves the mic of \"New live recording\" open", async ({ page }) => {
      const MODEL = "plugin:geolocation|getDeviceModel";
      await opensOnPhone(page);
      await slow(page, MODEL, 3_000);
      await page.keyboard.press("r");
      await expect.poll(() => count(page, "mic_open"), { timeout: 15_000 }).toBe(1);
      await page.keyboard.press("Escape");
      await expect.poll(async () => (await open(page)).cpal).toBe(false);
      await page.locator(".toolbar-sidebar-tab-left").click();
      await page.getByRole("button", { name: "New live recording" }).click();
      await expect.poll(async () => (await open(page)).cpal, { timeout: 15_000 }).toBe(true);
      expect(await count(page, MODEL)).toBe(0);
      await expect.poll(() => count(page, MODEL), { timeout: 5_000 }).toBe(1);
      await page.waitForTimeout(KEEP * 2);
      expect((await open(page)).cpal).toBe(true);
      expect(await recording(page)).toBe(false);
    });

    test("the mic closes though Android never answered an earlier press of Monitor", async ({ page }) => {
      const ASKS = "plugin:usb-audio|requestAudioPermission";
      await opensOnPhone(page);
      await slow(page, ASKS, 1_000_000);
      await page.keyboard.press("l");
      await page.waitForTimeout(500);
      // The app asks Android again after a minute.
      await page.evaluate(() => {
        const now = Date.now.bind(Date);
        Date.now = () => now() + 61_000;
      });
      await slow(page, ASKS, 0);
      await page.keyboard.press("l");
      // It waits 10 s for the turn of the first press.
      await expect.poll(() => listening(page), { timeout: 20_000 }).toBe(true);
      await monitorOff(page);
      await expect.poll(async () => (await open(page)).cpal).toBe(false);
    });
  });
});

test.describe("in the browser", () => {
  test("the mic closes, and Monitor opens it again", async ({ page }) => {
    await page.addInitScript(() => {
      const w = window as any;
      w.__streams = [];
      const media = navigator.mediaDevices;
      const real = media.getUserMedia.bind(media);
      media.getUserMedia = async (c) => {
        const stream = await real(c);
        w.__streams.push(stream);
        return stream;
      };
    });
    const live = (): Promise<boolean[]> => page.evaluate(() =>
      (window as any).__streams.map((s: MediaStream) => s.getTracks().some((t) => t.readyState === "live")));
    await opens(page);
    await keepsOpenFor(page, KEEP);
    await monitorOn(page);
    await monitorOff(page);
    expect(await live()).toEqual([true]);
    await expect.poll(live).toEqual([false]);
    await monitorOn(page);
    await page.waitForTimeout(KEEP * 2);
    expect(await live()).toEqual([false, true]);
    expect(await listening(page)).toBe(true);
  });
});
