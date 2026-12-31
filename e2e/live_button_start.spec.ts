import { test, expect, type Locator, type Page } from "@playwright/test";
import { stubApp, systemDefault } from "./native_app";

/**
 * "New live recording", Monitor and Record on a phone where the native side is slow
 * (src/recovered.rs `start`, src/audio/microphone.rs `arm_live_doc`, `Start`): the
 * button shows at once that it was pressed, and until the mic is on.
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

const monitor = (page: Page) => page.locator(".listen-btn");
const record = (page: Page) => page.locator(".rec-btn");

/** Presses `button`. Gives the ms until a frame in which it shows as pressed. */
const pressed = (button: Locator) =>
  button.evaluate(async (b: HTMLElement) => {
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
  expect(await pressed(button(page))).toBeLessThan(100);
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

/** Opens the page and closes the Files panel, which is over the buttons. */
async function opensBar(page: Page) {
  await page.goto("/");
  await page.locator(".toolbar-sidebar-tab-left").click();
  await expect(page.locator(".sidebar-backdrop.open")).toHaveCount(0);
}

/** Chooses the mic in the Mic menu, with nothing pressed that needs it. */
async function choosesMic(page: Page) {
  await page.locator(".mic-options-btn").click();
  await systemDefault(page).click();
  await page.keyboard.press("Escape");
  await expect(systemDefault(page)).toHaveCount(0);
}

async function showsStarting(button: Locator) {
  await expect(button).toHaveAttribute("aria-busy", "true", { timeout: 300 });
  await expect(button).toHaveText("Readying\u2026");
  await expect(button.locator(".find-spinner")).toBeVisible();
}

/** `button` does not show that it was pressed, and has the text `name`. */
async function showsNoStart(button: Locator, name: string | RegExp, timeout?: number) {
  await expect(button).not.toHaveAttribute("aria-busy", /.*/, { timeout });
  await expect(button).toHaveText(name, { timeout });
  await expect(button.locator(".find-spinner")).toHaveCount(0);
}

for (const [name, of] of [["Monitor", monitor], ["Record", record]] as const) {
  test(`${name} shows the press at once, before Android has answered about the mic`, async ({ page }) => {
    await slowPhone(page, { ui: { [ASKS]: 1_500 } });
    await opensBar(page);
    await choosesMic(page);
    expect(await pressed(of(page))).toBeLessThan(100);
    expect(await ended(page)).not.toContain(ASKS);
    await shot(page, `${name}-pressed`);
    await showsStarting(of(page));
    await showsNoStart(name === "Monitor" ? record(page) : monitor(page), name === "Monitor" ? "Record" : "Monitor");
    await expect.poll(() => ended(page)).toContain("mic_open");
    await expect(of(page)).not.toHaveAttribute("aria-busy");
  });
}

test("Monitor shows that it starts from the choice of a mic until the sound is on", async ({ page }) => {
  await slowPhone(page, { own: { mic_list_devices: 1_000, mic_open: 1_000 } });
  await opensBar(page);
  await monitor(page).click();
  await systemDefault(page).click();
  await showsStarting(monitor(page));
  expect(await ended(page)).not.toContain("mic_open");
  await expect(page.locator(".listen-action.on")).toBeVisible();
  await showsNoStart(monitor(page), "Monitor");
  expect(await ended(page)).toContain("mic_open");
  // Off again at a press, with no sign of a start.
  await monitor(page).click();
  await expect(page.locator(".listen-action.on")).toHaveCount(0);
  await showsNoStart(monitor(page), "Monitor");
});

test("Record shows that it starts from the choice of a mic until it records", async ({ page }) => {
  await slowPhone(page, { own: { mic_list_devices: 1_000, mic_open: 1_000, mic_start_recording: 1_000 } });
  await opensBar(page);
  await record(page).click();
  await systemDefault(page).click();
  await showsStarting(record(page));
  await shot(page, "record-opening");
  await showsNoStart(monitor(page), "Monitor");
  // A second press during the start starts no second recording.
  await record(page).click();
  await showsStarting(record(page));
  await expect(record(page)).toHaveText(/^Stop /);
  await showsNoStart(record(page), /^Stop /);
  await page.waitForTimeout(500);
  expect(count(await calls(page), "mic_open")).toBe(1);
  expect(count(await calls(page), "mic_start_recording")).toBe(1);
});

test("with a mic chosen, one press of Record records, also when the mic is not open yet", async ({ page }) => {
  await slowPhone(page, {});
  await opensBar(page);
  await choosesMic(page);
  for (const recordings of [1, 2]) {
    await record(page).click();
    await expect(record(page)).toHaveText(/^Stop /);
    await expect(page.locator(".modal-overlay")).toHaveCount(0);
    expect(count(await calls(page), "mic_start_recording")).toBe(recordings);
    await record(page).click();
    await expect(record(page)).toHaveText("Record");
    // Closes the mic.
    await page.keyboard.press("Escape");
  }
});

test("holding R starts one recording, and holding L turns Monitor on once", async ({ page }) => {
  await slowPhone(page, {});
  await opensBar(page);
  await choosesMic(page);
  // Playwright sends each further `down` of a key that is down as a repeat of it.
  const holds = async (key: string) => {
    for (let i = 0; i < 12; i++) {
      await page.keyboard.down(key);
      await page.waitForTimeout(i ? 60 : 500);
    }
    await page.keyboard.up(key);
  };
  await holds("r");
  await expect(record(page)).toHaveText(/^Stop /);
  expect(count(await calls(page), "mic_start_recording")).toBe(1);
  expect(count(await calls(page), "stop_recording")).toBe(0);
  await page.keyboard.press("r");
  await expect(record(page)).toHaveText("Record");
  await holds("l");
  await expect(page.locator(".listen-action.on")).toBeVisible();
  expect((await calls(page)).filter((c) => c === "mic_set_listening")).toHaveLength(1);
});

test("Record while monitoring shows that it starts, and the sound stays on", async ({ page }) => {
  await slowPhone(page, { own: { mic_start_recording: 1_000 } });
  await opensBar(page);
  await monitor(page).click();
  await systemDefault(page).click();
  await expect(page.locator(".listen-action.on")).toBeVisible();
  await record(page).click();
  await showsStarting(record(page));
  await expect(page.locator(".listen-action.on")).toBeVisible();
  await showsNoStart(monitor(page), "Monitor");
  await expect(record(page)).toHaveText(/^Stop /);
});

for (const [name, of] of [["Monitor", monitor], ["Record", record]] as const) {
  test(`${name} no longer shows a start after the mic was turned off`, async ({ page }) => {
    await slowPhone(page, { own: { mic_open: 2_000 } });
    await opensBar(page);
    await choosesMic(page);
    await of(page).click();
    await showsStarting(of(page));
    await expect.poll(() => ended(page)).toContain(ASKS);
    await page.locator(".mic-options-btn").click();
    await page.locator(".mic-menu button", { hasText: /^No microphone$/ }).click();
    for (const opened of [false, true]) {
      if (opened) {
        await expect.poll(() => ended(page)).toContain("mic_open");
        await page.waitForTimeout(300);
      }
      await showsNoStart(monitor(page), "Monitor", 300);
      await showsNoStart(record(page), "Record", 300);
      expect((await ended(page)).includes("mic_open")).toBe(opened);
    }
  });
}

test("a Monitor that Android never answers shows no start once a later one has worked", async ({ page }) => {
  await slowPhone(page, {});
  await page.addInitScript(() => {
    // The longest wait for a call that does not answer, in place of 10 s.
    const real = window.setTimeout.bind(window);
    (window as any).setTimeout = (f: any, ms?: number, ...rest: any[]) => real(f, ms === 10_000 ? 400 : ms, ...rest);
    const native = (window as any).__TAURI_INTERNALS__;
    const invoke = native.invoke;
    let opens = 0;
    native.invoke = (cmd: string, args: unknown) =>
      cmd === "mic_open" && ++opens === 1 ? new Promise(() => {}) : invoke(cmd, args);
  });
  await opensBar(page);
  await choosesMic(page);
  await monitor(page).click();
  await showsStarting(monitor(page));
  await monitor(page).click();
  await expect(page.locator(".listen-action.on")).toBeVisible();
  await monitor(page).click();
  await expect(page.locator(".listen-action.on")).toHaveCount(0);
  await showsNoStart(monitor(page), "Monitor", 300);
});

test("two presses of Monitor during Android's question about a USB mic open the mic once", async ({ page }) => {
  await page.clock.install();
  await stubApp(page);
  await page.addInitScript(() => {
    const w = window as any;
    const native = w.__TAURI_INTERNALS__;
    const invoke = native.invoke;
    let allowed = false;
    // One answer for all calls, as from `PermissionQuestions` in the Android app.
    const answer = new Promise((r) => {
      w.__allow = () => {
        allowed = true;
        r({ granted: true, deviceName: "/dev/usb/1" });
      };
    });
    native.invoke = async (cmd: string, args: unknown) => {
      const known = await invoke(cmd, args);
      if (cmd === "plugin:usb-audio|listUsbDevices") known.devices[0].hasPermission = allowed;
      return cmd === "plugin:usb-audio|requestUsbPermission" ? answer : known;
    };
  });
  await opensBar(page);
  await monitor(page).click();
  await page.locator(".mic-chooser-device-name", { hasText: "Bat USB mic" }).click();
  const asks = async () => count(await calls(page), "plugin:usb-audio|requestUsbPermission");
  await expect.poll(asks).toBe(1);
  await monitor(page).click();
  // A press waits 10 s for the one before it, but longer for the user's answer.
  await page.clock.fastForward(11_000);
  await page.waitForTimeout(500);
  expect(await asks()).toBe(1);
  await page.evaluate(() => (window as any).__allow());
  await expect(page.locator(".listen-action.on")).toBeVisible();
  await page.waitForTimeout(1_000);
  await showsNoStart(monitor(page), "Monitor");
  expect(count(await calls(page), "plugin:usb-audio|openUsbDevice")).toBe(1);
  expect(count(await calls(page), "usb_start_stream")).toBe(1);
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
