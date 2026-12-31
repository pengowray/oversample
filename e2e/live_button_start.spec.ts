import { test, expect, type Page } from "@playwright/test";
import { stubApp, systemDefault } from "./native_app";

/**
 * "New live recording" pressed while the Android app starts (src/recovered.rs
 * `start`, src/audio/microphone.rs `arm_live_doc`): the button shows at once that
 * it was pressed, and the live file opens when the mic is free.
 *
 * `slowPhone` gives the stand-in for the native side the threads of the Android
 * app. scripts/android-start-times.mjs measures the same press on a phone.
 */

test.use({
  viewport: { width: 412, height: 915 },
  userAgent:
    "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36",
});

const CLEANS = "plugin:media-store|cleanupPendingEntries";
const CLOSES_USB = "plugin:usb-audio|closeUsbDevice";
const ASKS = "plugin:usb-audio|requestAudioPermission";

/** How long commands take, in ms, by the thread that they run on. */
type Slow = {
  /** Plain Rust commands. The page stands still until they have ended. */
  page?: Record<string, number>;
  /** Commands of the Kotlin plugins, which run one at a time. */
  ui?: Record<string, number>;
  /** Commands with a thread of their own. */
  own?: Record<string, number>;
};

/** Call it before the page is opened. */
async function slowPhone(page: Page, slow: Slow) {
  await stubApp(page);
  await page.addInitScript((slow: Slow) => {
    const w = window as any;
    const invoke = w.__TAURI_INTERNALS__.invoke;
    const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
    // The commands that have ended, in the order in which they did.
    w.__ended = [] as string[];
    let uiThread: Promise<unknown> = Promise.resolve();
    w.__TAURI_INTERNALS__.invoke = (cmd: string, args: unknown) => {
      const ends = <T>(answer: T) => {
        w.__ended.push(cmd);
        return answer;
      };
      const own = slow.own?.[cmd];
      if (own !== undefined) return wait(own).then(() => invoke(cmd, args)).then(ends);
      if (cmd.startsWith("plugin:")) {
        const answer = uiThread.then(() => wait(slow.ui?.[cmd] ?? 0)).then(() => invoke(cmd, args)).then(ends);
        uiThread = answer.catch(() => {});
        return answer;
      }
      const until = performance.now() + (slow.page?.[cmd] ?? 0);
      while (performance.now() < until);
      return invoke(cmd, args).then(ends);
    };
  }, slow);
}

const button = (page: Page) => page.getByRole("button", { name: "New live recording" });
const files = (page: Page) => page.locator(".file-item");
const calls = (page: Page) => page.evaluate(() => (window as any).__calls as string[]);
const ended = (page: Page) => page.evaluate(() => (window as any).__ended as string[]);
const count = (all: string[], cmd: string) => all.filter((c) => c === cmd).length;

/** Saves a screenshot under `OVERSAMPLE_SHOTS`, when it is set. */
async function shot(page: Page, name: string) {
  const dir = process.env.OVERSAMPLE_SHOTS;
  if (dir) await page.screenshot({ path: `${dir}/live-button-${name}.png` });
}

/** Presses the button. Gives the ms until a frame in which it shows as pressed. */
const pressed = (page: Page) =>
  button(page).evaluate(async (b: HTMLElement) => {
    const start = performance.now();
    b.click();
    while (b.getAttribute("aria-busy") !== "true" || !b.querySelector(".find-spinner")) {
      if (performance.now() - start > 5_000) return Infinity;
      await new Promise(requestAnimationFrame);
    }
    return performance.now() - start;
  });

test("the mic chooser opens while old entries in shared storage are still being deleted", async ({ page }) => {
  await slowPhone(page, { own: { [CLEANS]: 8_000 } });
  await page.goto("/");
  await button(page).click();
  await expect(systemDefault(page)).toBeVisible({ timeout: 3_000 });
  await systemDefault(page).click();
  await expect(files(page)).toHaveCount(1, { timeout: 3_000 });
  expect(await ended(page)).not.toContain(CLEANS);
  await expect(button(page)).not.toHaveAttribute("aria-busy");
});

test("the button shows the press at once, and until the mic chooser opens", async ({ page }) => {
  await slowPhone(page, { ui: { [ASKS]: 1_500 } });
  await page.goto("/");
  expect(await pressed(page)).toBeLessThan(100);
  await shot(page, "pressed");
  await expect(page.locator(".modal-narrow")).toHaveCount(0);
  await expect(systemDefault(page)).toBeVisible();
  await expect(button(page)).not.toHaveAttribute("aria-busy");
});

test("the live file opens when the mics of the page before are closed", async ({ page }) => {
  await slowPhone(page, { own: { [CLOSES_USB]: 3_000 } });
  await page.addInitScript(() => { (window as any).__open = { usb: true, cpal: false }; });
  await page.goto("/");
  await expect.poll(() => calls(page)).toContain("usb_stop_stream");
  await button(page).click();
  await systemDefault(page).click();
  expect(await ended(page)).not.toContain(CLOSES_USB);
  await expect(files(page)).toHaveCount(1);
  await page.waitForTimeout(500);
  await expect(files(page)).toHaveCount(1);
  const all = await ended(page);
  expect(count(all, "mic_open")).toBe(1);
  expect(all.indexOf("mic_open")).toBeGreaterThan(all.indexOf(CLOSES_USB));
});

test("a chosen mic that is not open yet shows as \"Readying\", and a second press does nothing", async ({ page }) => {
  await slowPhone(page, { own: { mic_list_devices: 500, mic_open: 1_000 } });
  await page.goto("/");
  await button(page).click();
  await systemDefault(page).click();
  // The Files panel closes when a mic is chosen, so the button is out of view.
  const readying = page.locator(".listen-btn", { hasText: "Readying\u2026" });
  await expect(readying).toBeVisible({ timeout: 300 });
  await shot(page, "opening");
  await button(page).evaluate((b: HTMLElement) => b.click());
  await expect(files(page)).toHaveCount(1);
  await expect(readying).toHaveCount(0);
  await expect(button(page)).not.toHaveAttribute("aria-busy");
  await page.waitForTimeout(500);
  await expect(files(page)).toHaveCount(1);
  expect(count(await calls(page), "mic_open")).toBe(1);
});

test("the mic chooser stays closed when \"No microphone\" is chosen during the permission question", async ({ page }) => {
  await slowPhone(page, { ui: { [ASKS]: 2_500 } });
  await page.goto("/");
  await button(page).click();
  await page.locator(".toolbar-sidebar-tab-left").click();
  await page.locator(".mic-options-btn").click();
  await page.locator(".mic-menu button", { hasText: /^No microphone$/ }).click();
  expect(await ended(page)).not.toContain(ASKS);
  await page.keyboard.press("Escape");
  await expect.poll(() => ended(page), { timeout: 5_000 }).toContain(ASKS);
  await page.waitForTimeout(300);
  await expect(page.locator(".modal-narrow")).toHaveCount(0);
  await expect(page.getByText("Readying\u2026")).toHaveCount(0);
});

test("the button stays where it is when a USB mic is found", async ({ page }) => {
  await slowPhone(page, { ui: { "plugin:usb-audio|listUsbDevices": 700 } });
  await page.goto("/");
  await expect(button(page)).toBeVisible();
  const notice = page.locator(".mic-detected-chip");
  await expect(notice).toHaveCount(0);
  const before = await button(page).boundingBox();
  await expect(notice).toBeInViewport();
  await shot(page, "mic-detected");
  expect(await button(page).boundingBox()).toEqual(before);
});

test("on the website, a mic question without an answer keeps the button busy for 30 s at most", async ({ page }) => {
  await page.clock.install();
  await page.addInitScript(() => {
    navigator.mediaDevices.getUserMedia = () => new Promise(() => {});
  });
  await page.goto("/");
  await button(page).click();
  await expect(button(page)).toHaveAttribute("aria-busy", "true");
  await page.clock.fastForward(30_000);
  await expect(button(page)).not.toHaveAttribute("aria-busy");
});
