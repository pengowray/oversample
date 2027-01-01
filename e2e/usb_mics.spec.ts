import { test, expect, type Page } from "@playwright/test";
import { stubApp } from "./native_app";

/**
 * Two USB mics connected to an Android phone (src/audio/mic_backend/usb.rs `open_usb`,
 * src/audio/microphone/ `query_mic_info`, `handle_usb_hotplug`,
 * `handle_usb_stream_error`): the app uses the one that was chosen, and what happens to
 * the other one does not stop it. Each is in the list twice: under "USB (Raw)", and under
 * "Android audio", where the phone's own mic is too.
 */

const FIRST = { name: "First USB mic", path: "/dev/usb/1" };
const SECOND = { name: "Second USB mic", path: "/dev/usb/2" };
type Mic = typeof FIRST;

/** The app with both mics connected. Android lists the first one first. */
async function opensApp(page: Page) {
  await stubApp(page);
  await page.addInitScript((mics: Mic[]) => {
    const w = window as any;
    w.__usb = mics;
    // Each call with its arguments.
    w.__sent = [] as { cmd: string; args: any }[];
    const native = w.__TAURI_INTERNALS__;
    const invoke = native.invoke;
    native.invoke = async (cmd: string, args: any) => {
      w.__sent.push({ cmd, args });
      const answer = await invoke(cmd, args);
      if (cmd === "plugin:usb-audio|listUsbDevices") {
        const [device] = answer.devices;
        return {
          devices: w.__usb.map((mic: Mic) => ({ ...device, deviceName: mic.path, productName: mic.name })),
        };
      }
      if (cmd === "mic_list_devices") {
        const [mic] = answer.devices;
        const usb = w.__usb.map((m: Mic) => ({ ...mic, name: `USB-Audio - ${m.name}`, is_default: false,
          sample_rate_ranges: [{ min: 384_000, max: 384_000, channels: 1, format: "I16" }] }));
        return { devices: [{ ...mic, name: "Pixel 6a" }, ...usb], host_name: "Oboe" };
      }
      if (cmd === "mic_open") return { ...answer, device_name: args.deviceName ?? "Pixel 6a", host_name: "Oboe" };
      if (cmd === "plugin:usb-audio|requestUsbPermission") return { granted: true };
      if (cmd === "plugin:usb-audio|getUsbDeviceInfo") {
        // 8 channels, as the Portacapture X8 has. The second one only.
        const channels = args.deviceName === mics[1].path ? 8 : 2;
        return {
          deviceName: args.deviceName, uacVersion: 2, channelNames: [], x8Report: null,
          endpoints: [{ address: 129, interfaceNumber: 1, alternateSetting: 1, channels, bitResolution: 16,
            subslotSize: 2, isFloat: false, sampleRate: 48_000, maxPacketSize: 1_000, interval: 1 }],
        };
      }
      if (cmd === "plugin:usb-audio|openUsbDevice") {
        const mic = w.__usb.find((m: Mic) => m.path === args.deviceName);
        if (!mic) throw `Device not found: ${args.deviceName}`;
        return { ...answer, numChannels: mic.path === mics[1].path ? 8 : 2, deviceName: mic.path, productName: mic.name };
      }
      return answer;
    };
  }, [FIRST, SECOND]);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => typeof (window as any).__oversample_test === "function");
}

const snap = (page: Page) => page.evaluate(() => (window as any).__oversample_test());
const recording = async (page: Page) => (await snap(page)).recording as boolean;
const listening = async (page: Page) => (await snap(page)).listening as boolean;
const sent = (page: Page, cmd: string): Promise<any[]> =>
  page.evaluate((c) => (window as any).__sent.filter((s: any) => s.cmd === c).map((s: any) => s.args), cmd);
const opened = async (page: Page) => (await sent(page, "plugin:usb-audio|openUsbDevice")).map((a) => a.deviceName);
const rowNamed = (page: Page, name: string) =>
  page.locator(".mic-chooser-device", { has: page.locator(".mic-chooser-device-name", { hasText: new RegExp(`^${name}`) }) });
/** Under "USB (Raw)". */
const row = (page: Page, mic: Mic) => rowNamed(page, mic.name);
const toast = (page: Page) => page.locator(".status-toast");

/** Android says that `mic` was connected ("attached") or unplugged ("detached"). */
const plugs = (page: Page, event: "attached" | "detached", mic: Mic) =>
  page.evaluate(({ event, mic }) => {
    const w = window as any;
    w.__usb = w.__usb.filter((m: any) => m.path !== mic.path);
    if (event === "attached") w.__usb.unshift(mic);
    w.__oversampleUsbHotplug({ event, product: mic.name, deviceName: mic.path });
  }, { event, mic });

async function recordsWith(page: Page, mic: Mic) {
  await page.keyboard.press("r");
  await row(page, mic).click();
  await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
}

test("the USB mic that was chosen is the one that opens", async ({ page }) => {
  await opensApp(page);
  await page.keyboard.press("l");
  await row(page, SECOND).click();
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  expect(await opened(page)).toEqual([SECOND.path]);
  expect((await sent(page, "usb_start_stream"))[0].args.deviceName).toBe(SECOND.name);

  // The other one, chosen while the mic is on.
  await page.locator(".mic-options-btn").click();
  await row(page, FIRST).click();
  await expect.poll(() => listening(page)).toBe(false);
  await page.keyboard.press("l");
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  expect(await opened(page)).toEqual([SECOND.path, FIRST.path]);
});

test("a chosen USB mic that is no longer there is not replaced by the other one", async ({ page }) => {
  await opensApp(page);
  await page.keyboard.press("l");
  await row(page, SECOND).click();
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  await page.keyboard.press("Escape");
  await expect.poll(() => listening(page)).toBe(false);
  // Android did not say that it was unplugged.
  await page.evaluate((path) => {
    const w = window as any;
    w.__usb = w.__usb.filter((m: any) => m.path !== path);
  }, SECOND.path);
  await page.keyboard.press("l");
  await expect(toast(page)).toContainText("USB mic not found");
  expect(await listening(page)).toBe(false);
  expect(await opened(page)).toEqual([SECOND.path]);
  // The next press asks which mic to use.
  await page.keyboard.press("l");
  await expect(row(page, FIRST)).toBeVisible();
});

test("a recording goes on when another USB mic is unplugged, and stops when its own is", async ({ page }) => {
  await opensApp(page);
  await recordsWith(page, SECOND);
  await plugs(page, "detached", FIRST);
  await expect(toast(page)).toContainText("First USB mic disconnected");
  await page.waitForTimeout(1_000);
  expect(await recording(page)).toBe(true);
  expect(await sent(page, "stop_recording")).toEqual([]);
  await expect(page.locator(".file-item")).toHaveCount(1);

  await plugs(page, "detached", SECOND);
  await expect(toast(page)).toContainText("USB mic disconnected — recording stopped");
  await expect.poll(() => recording(page)).toBe(false);
  expect(await sent(page, "stop_recording")).toHaveLength(1);
});

for (const wait of [0, 1_000]) {
  const when = wait ? "a second after" : "as soon as";
  test(`a recording made ${when} another USB mic is connected has the name of its own mic`, async ({ page }) => {
    await opensApp(page);
    await plugs(page, "detached", FIRST);
    await page.keyboard.press("l");
    await row(page, SECOND).click();
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await plugs(page, "attached", FIRST);
    // The app lists the mics again half a second after one is connected.
    await page.waitForTimeout(wait);
    await page.keyboard.press("r");
    await expect.poll(() => recording(page)).toBe(true);
    const [start] = await sent(page, "usb_start_recording");
    expect((start.args ?? start).micName).toBe(SECOND.name);
  });
}

test("the message stays when the sound of a recording's USB mic ends before Android says that it is unplugged", async ({ page }) => {
  await opensApp(page);
  await recordsWith(page, SECOND);
  await page.evaluate(() =>
    (window as any).__listeners["usb-stream-error"]({ payload: "USB device disconnected" }));
  await page.waitForTimeout(100);
  await plugs(page, "detached", SECOND);
  await expect(toast(page)).toContainText("USB mic disconnected — recording stopped");
  await page.waitForTimeout(6_000);
  await expect(toast(page)).toContainText("USB mic disconnected — recording stopped");
  expect(await sent(page, "stop_recording")).toHaveLength(1);
});

test("the mic chosen during a save stays chosen when the mic of that recording is unplugged", async ({ page }) => {
  await opensApp(page);
  await recordsWith(page, SECOND);
  await page.evaluate(() => {
    const w = window as any;
    w.__saveEnds = new Promise((r) => { w.__endSave = r; });
    // The app stops listening for the errors only when it closes the mic, after the save.
    w.__soundEnds = w.__listeners["usb-stream-error"];
  });
  await page.locator(".mic-options-btn").click();
  await row(page, FIRST).click();
  await expect.poll(() => recording(page)).toBe(false);
  await page.keyboard.press("r");
  await page.evaluate(() => (window as any).__soundEnds({ payload: "USB device disconnected" }));
  await plugs(page, "detached", SECOND);
  await page.evaluate(() => { (window as any).__endSave(); });
  await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
  expect(await opened(page)).toEqual([SECOND.path, FIRST.path]);
});

test("a recording with the phone's own mic goes on when a USB mic is unplugged", async ({ page }) => {
  await opensApp(page);
  await page.keyboard.press("r");
  await rowNamed(page, "Pixel 6a").click();
  await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
  await plugs(page, "detached", FIRST);
  await expect(toast(page)).toContainText("First USB mic disconnected");
  await page.waitForTimeout(1_000);
  expect(await recording(page)).toBe(true);
  expect(await sent(page, "stop_recording")).toEqual([]);
});

test("a USB mic of Android's own list that is unplugged while it is off is not replaced by another mic", async ({ page }) => {
  await opensApp(page);
  await page.keyboard.press("r");
  await rowNamed(page, "USB-Audio - First USB mic").click();
  await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
  expect((await sent(page, "mic_open"))[0].args?.deviceName ?? (await sent(page, "mic_open"))[0].deviceName)
    .toBe("USB-Audio - First USB mic");
  await page.waitForTimeout(500);
  await page.keyboard.press("r");
  await expect.poll(() => page.evaluate(() => (window as any).__open.cpal), { timeout: 15_000 }).toBe(false);
  await plugs(page, "detached", FIRST);
  await expect(toast(page)).toContainText("USB mic disconnected");
  await page.keyboard.press("r");
  await expect(row(page, SECOND)).toBeVisible();
  expect(await sent(page, "mic_open")).toHaveLength(1);
});

test("connecting a USB mic does not change the sample rate of the mic that is on", async ({ page }) => {
  await opensApp(page);
  await page.keyboard.press("l");
  // Lists 384 kHz, and was opened at 48 kHz.
  await rowNamed(page, "USB-Audio - First USB mic").click();
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  const rate = async () => (await snap(page)).micSampleRate;
  expect(await rate()).toBe(48_000);
  await plugs(page, "detached", SECOND);
  await plugs(page, "attached", SECOND);
  await page.waitForTimeout(1_000);
  expect(await rate()).toBe(48_000);
});

test("the channels chosen after the choice of another USB mic are that mic's", async ({ page }) => {
  await opensApp(page);
  // The mic used before is still open.
  await page.keyboard.press("l");
  await row(page, FIRST).click();
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  await page.keyboard.press("l");
  await expect.poll(() => listening(page)).toBe(false);
  await page.locator(".mic-options-btn").click();
  await row(page, SECOND).click();
  await page.locator(".channel-menu-btn").click();
  await page.locator(".channel-opt", { hasText: /3 (and|&|\+) 4/ }).first().click();
  await page.keyboard.press("Escape");
  await page.keyboard.press("l");
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  const [, start] = await sent(page, "usb_start_stream");
  expect(start.args).toMatchObject({ deviceName: SECOND.name, channels: [2, 3], stereo: true });
});

test("the message stays when a recording's USB mic stops sending sound without being unplugged", async ({ page }) => {
  await opensApp(page);
  await recordsWith(page, SECOND);
  await page.evaluate(() => {
    const w = window as any;
    w.__lost = { source: "usb", secs: 4.2, mic_stopped: true };
    w.__listeners["usb-stream-error"]({ payload: "USB stream error: USB stream poll timeout after 3 retries — device may have disconnected" });
  });
  await expect(toast(page)).toContainText("USB mic stopped sending sound — recording stopped. About 4.2 s of sound is missing from this recording.");
  // Android can say later that it was unplugged.
  await plugs(page, "detached", SECOND);
  await page.waitForTimeout(9_000);
  await expect(toast(page)).toContainText("USB mic stopped sending sound — recording stopped. About 4.2 s");
});

test("the rate of a mic chosen while the one before it is open is its own", async ({ page }) => {
  await opensApp(page);
  await page.keyboard.press("l");
  await rowNamed(page, "Pixel 6a").click();
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  await page.keyboard.press("l");
  await expect.poll(() => listening(page)).toBe(false);
  expect(await page.evaluate(() => (window as any).__open.cpal)).toBe(true);
  await page.locator(".mic-options-btn").click();
  await rowNamed(page, "USB-Audio - First USB mic").click();
  await expect.poll(async () => (await snap(page)).micSampleRate).toBe(384_000);
});

test("after the chosen USB mic is unplugged, the note about the other one has its name", async ({ page }) => {
  await opensApp(page);
  await page.keyboard.press("l");
  await row(page, FIRST).click();
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  await plugs(page, "detached", FIRST);
  await expect(page.locator(".mic-detected-chip")).toContainText(`Mic detected: ${SECOND.name}`);
});
