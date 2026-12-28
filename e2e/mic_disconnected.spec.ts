import { test, expect, type Page } from "@playwright/test";
import { stubApp, systemDefault } from "./native_app";

/**
 * The mic of the desktop app is disconnected while it is open
 * (src/audio/microphone.rs `handle_mic_disconnected`): the native side sends
 * `mic-disconnected`, and a recording is stopped and saved. The native side is a
 * fake: src-tauri/src/recording.rs has the tests of when it sends the event.
 */

type Snap = { recording: boolean; listening: boolean };
const snap = (page: Page): Promise<Snap> => page.evaluate(() => (window as any).__oversample_test());
/** The text of the message. One that says a recording stopped also has a close button. */
const toast = (page: Page) => page.locator(".status-toast-text, .status-toast:not(.status-toast-lasting)");
const stops = (page: Page): Promise<string[]> => page.evaluate(() => (window as any).__stopped);
const open = (page: Page) => page.evaluate(() => (window as any).__open);

/** Opens the page, with a mic that the native side says is a USB one or not. */
async function opensApp(page: Page, isUsb = false) {
  await stubApp(page);
  await page.addInitScript((isUsb) => {
    const native = (window as any).__TAURI_INTERNALS__;
    const invoke = native.invoke;
    native.invoke = async (cmd: string, args: any) => {
      const answer = await invoke(cmd, args);
      return cmd === "mic_open" ? { ...answer, is_usb: isUsb } : answer;
    };
  }, isUsb);
  await page.goto("/");
  await page.waitForFunction(() => typeof (window as any).__oversample_test === "function");
}

async function records(page: Page, mode: "To file" | "To memory") {
  await page.evaluate((toFile) => { (window as any).__toFile = toFile; }, mode === "To file");
  await page.locator(".record-to-btn").first().click();
  await page.getByRole("button", { name: mode, exact: true }).click();
  await page.keyboard.press("Escape");
  await page.keyboard.press("r");
  await systemDefault(page).click();
  await page.locator('button:text-is("Record")').click();
  await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
  await page.waitForTimeout(500);
}

const disconnects = (page: Page) =>
  page.evaluate(() => (window as any).__listeners["mic-disconnected"]?.({ payload: null }));

/** The next Listen asks which mic to use, and does not take another by itself. */
async function asksForAMic(page: Page) {
  await expect(page.locator(".mic-options-btn")).toHaveAttribute("title", "Microphone: none chosen yet");
  await page.keyboard.press("l");
  await expect(page.locator(".mic-chooser-device").first()).toBeVisible();
  expect((await snap(page)).listening).toBe(false);
}

for (const mode of ["To file", "To memory"] as const) {
  test(`a recording ${mode.toLowerCase()} stops and is kept when its mic is disconnected`, async ({ page }) => {
    await opensApp(page);
    await records(page, mode);
    await disconnects(page);
    await expect(toast(page)).toHaveText("Mic disconnected — recording stopped", { timeout: 2000 });
    await expect.poll(async () => (await snap(page)).recording, { timeout: 2000 }).toBe(false);
    await expect.poll(() => open(page)).toEqual({ usb: false, cpal: false });
    expect(await stops(page)).toEqual(["cpal"]);
    const files = page.locator(".file-item");
    await expect(files).toHaveCount(1, { timeout: 10_000 });
    if (mode === "To file") await expect(files).toContainText("batcap_saved.wav");
    await expect(page.locator(".file-item .file-unsaved-asterisk")).toHaveCount(mode === "To file" ? 0 : 1);
    await asksForAMic(page);
  });
}

test("listening ends when the mic is disconnected", async ({ page }) => {
  await opensApp(page);
  await page.keyboard.press("l");
  await systemDefault(page).click();
  await expect.poll(async () => (await snap(page)).listening, { timeout: 15_000 }).toBe(true);
  await page.waitForTimeout(500);
  await disconnects(page);
  await expect(toast(page)).toHaveText("Mic disconnected", { timeout: 2000 });
  await expect.poll(async () => (await snap(page)).listening, { timeout: 2000 }).toBe(false);
  await expect.poll(() => open(page)).toEqual({ usb: false, cpal: false });
  expect(await stops(page)).toEqual([]);
  await asksForAMic(page);
});

test("sound that was lost before the disconnect is given after the reason", async ({ page }) => {
  await opensApp(page);
  await records(page, "To file");
  await page.evaluate(() => { (window as any).__lost = { source: "cpal", secs: 2.04, mic_stopped: false }; });
  await disconnects(page);
  await expect(toast(page)).toHaveText(
    "Mic disconnected — recording stopped. About 2.0 s of sound is missing from this recording.",
  );
});

// The user is unplugging the mic, and may look at the screen much later.
test("the message that a recording stopped stays until it is closed", async ({ page }) => {
  await opensApp(page);
  await records(page, "To file");
  await disconnects(page);
  const text = "Mic disconnected — recording stopped";
  await expect(toast(page)).toHaveText(text, { timeout: 2000 });
  await page.waitForTimeout(12_000);
  await expect(toast(page)).toHaveText(text);
  await page.locator(".status-toast").getByRole("button", { name: "Close" }).click();
  await expect(page.locator(".status-toast")).toHaveCount(0);
});

test("the message goes when the next recording starts", async ({ page }) => {
  await opensApp(page);
  await records(page, "To file");
  await disconnects(page);
  await expect(toast(page)).toHaveText("Mic disconnected — recording stopped", { timeout: 2000 });
  await expect(page.locator(".file-item")).toHaveCount(1, { timeout: 10_000 });
  await page.keyboard.press("r");
  await systemDefault(page).click();
  await page.locator('button:text-is("Record")').click();
  await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
  await expect(page.locator(".status-toast")).toHaveCount(0);
});

test("System default names the mic that the sound server uses", async ({ page }) => {
  await stubApp(page);
  await page.addInitScript(() => {
    const native = (window as any).__TAURI_INTERNALS__;
    const invoke = native.invoke;
    native.invoke = async (cmd: string, args: any) => {
      const answer = await invoke(cmd, args);
      if (cmd === "mic_list_devices") answer.devices[0].source_name = "DUO-CAPTURE EX";
      return answer;
    };
  });
  await page.goto("/");
  await page.waitForFunction(() => typeof (window as any).__oversample_test === "function");
  await page.keyboard.press("l");
  const row = page.locator(".mic-chooser-device", { has: systemDefault(page) });
  await expect(row.locator(".mic-chooser-device-caps")).toHaveText("DUO-CAPTURE EX");
});

// Android also says that the USB device is gone, before or after cpal does. The app
// may not know that the open mic is that device.
for (const isUsb of [true, false]) {
  for (const [first, gap] of [["cpal", 0], ["cpal", 50], ["Android", 0], ["Android", 50]] as const) {
    const order = `${first} first, ${gap ? "then the other" : "both at once"}`;
    test(`a ${isUsb ? "USB" : "default"} mic unplugged on Android is stopped once (${order})`, async ({ page }) => {
      await opensApp(page, isUsb);
      await records(page, "To file");
      await page.evaluate(({ first, gap }) => {
        const w = window as any;
        const cpal = () => w.__listeners["mic-disconnected"]?.({ payload: null });
        const android = () =>
          w.__oversampleUsbHotplug({ event: "detached", product: "Bat USB mic", deviceName: "/dev/usb/1" });
        const both = first === "cpal" ? [cpal, android] : [android, cpal];
        both[0]();
        if (gap) setTimeout(both[1], gap);
        else both[1]();
      }, { first, gap });
      await expect(toast(page)).toHaveText(/^(USB mic|Mic) disconnected — recording stopped$/, { timeout: 2000 });
      await expect.poll(() => open(page)).toEqual({ usb: false, cpal: false });
      await expect(page.locator(".file-item")).toHaveCount(1, { timeout: 10_000 });
      await page.waitForTimeout(500);
      expect(await stops(page)).toEqual(["cpal"]);
      expect(await snap(page)).toMatchObject({ recording: false, listening: false });
    });
  }
}
