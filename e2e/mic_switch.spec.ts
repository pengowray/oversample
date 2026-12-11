import { test, expect, type Page } from "@playwright/test";
import { resolve } from "node:path";

/**
 * Changing the mic while one is open, opening or closing (src/audio/microphone.rs
 * `stopped` and `set_strategy`, src/audio/mic_backend.rs `queue_turn`).
 *
 * The app tests run with a fake `__TAURI_INTERNALS__` that keeps which mic is
 * open, as the native side does: closing takes `__closeDelay` ms and then closes
 * whatever is open, and only an open mic gives audio. The web tests record the
 * streams that the page got from `getUserMedia`.
 */

const RATE = 48_000;

type Snap = { recording: boolean; listening: boolean; liveTotalTime: number; currentFile: string | null };
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());
const listening = async (page: Page) => (await snap(page)).listening;
const micMenu = (page: Page) => page.locator(".mic-options-btn");

async function ready(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => typeof (window as { __oversample_test?: unknown }).__oversample_test === "function");
}

async function chooseInMenu(page: Page, name: string) {
  await micMenu(page).click();
  await page.locator(".layer-panel-opt", { hasText: new RegExp(`^${name}$`) }).click();
  await micMenu(page).click();
  await expect(page.locator(".layer-panel")).toHaveCount(0);
}

/** The live audio goes on arriving. */
async function hearsAudio(page: Page) {
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  const t = (await snap(page)).liveTotalTime;
  await expect.poll(async () => (await snap(page)).liveTotalTime, { timeout: 8_000 }).toBeGreaterThan(t + 0.5);
  expect(await listening(page)).toBe(true);
}

test.use({
  viewport: { width: 1440, height: 900 },
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${resolve(process.cwd(), "e2e", "fixtures", "fake-audio.wav")}`,
    ],
  },
});

async function appWithMics(page: Page) {
  await page.addInitScript((rate) => {
    const w = window as any;
    w.__calls = [] as string[];
    w.__closeDelay = 0;
    w.__saveDelay = 0;
    // What is open on the native side.
    w.__open = { usb: false, cpal: false };
    let phase = 0;
    const tone = (frames: number) => {
      const out = new Float32Array(frames);
      for (let i = 0; i < frames; i++) {
        out[i] = Math.sin(phase) * 0.25;
        phase += (2 * Math.PI * 4000) / rate;
      }
      return out.buffer;
    };
    const later = (f: () => void) => new Promise((r) => setTimeout(() => { f(); r(null); }, w.__closeDelay));
    const answers: Record<string, (args: any) => any> = {
      google_status: () => ({ available: false, signedIn: false, persistent: true }),
      mic_recover_recordings: () => [],
      list_central_annotations: () => [],
      read_folder_settings: () => ({ annotations_beside: false }),
      mic_list_devices: () => ({
        devices: [{
          name: "Built-in mic", is_default: true, is_usb: false, manufacturer: null, source_name: null,
          sample_rate_ranges: [{ min: rate, max: rate, channels: 1, format: "I16" }],
        }],
        host_name: "ALSA",
      }),
      mic_open: () => {
        w.__open.cpal = true;
        return {
          device_name: "Built-in mic", sample_rate: rate, bits_per_sample: 16, is_float: false, format: "I16",
          supported_sample_rates: [rate], host_name: "ALSA", channels: 1, device_channels: 1, is_usb: false,
          manufacturer: null,
        };
      },
      mic_close: () => later(() => { w.__open.cpal = false; }),
      "plugin:usb-audio|listUsbDevices": () => ({
        devices: [{
          deviceName: "/dev/usb/1", vendorId: 1, productId: 2, productName: "Bat USB mic", manufacturerName: "Test",
          deviceClass: 0, hasPermission: true, isAudioDevice: true,
        }],
      }),
      "plugin:usb-audio|openUsbDevice": () => ({
        fd: 3, endpointAddress: 129, maxPacketSize: 1000, sampleRate: rate, numChannels: 1, bitResolution: 16,
        subslotSize: 2, isFloat: false, interfaceNumber: 1, alternateSetting: 1, deviceName: "/dev/usb/1",
        productName: "Bat USB mic", uacVersion: 1, isEmt2: false,
      }),
      usb_start_stream: () => { w.__open.usb = true; return null; },
      usb_stop_stream: () => later(() => { w.__open.usb = false; }),
      "plugin:usb-audio|closeUsbDevice": () => { w.__open.usb = false; return null; },
      mic_pull_audio: (args) => (w.__open[args.source] ? tone(rate / 10) : new ArrayBuffer(0)),
      // "To memory": the recording is 1 s long, and saving it takes `__saveDelay` ms.
      mic_start_recording: () => null,
      mic_stop_recording: () => ({
        filename: "", saved_path: "", sample_rate: rate, bits_per_sample: 16, is_float: false, duration_secs: 1,
        num_samples: rate, channels: 1, has_memory_samples: true, file_size_bytes: 0, mic: null, preroll_frames: 0,
      }),
      mic_take_recorded_samples: () => new Promise((r) => setTimeout(() => r(tone(rate)), w.__saveDelay)),
    };
    w.__TAURI_INTERNALS__ = {
      transformCallback: () => 0,
      metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
      invoke: (cmd: string, args: any) => {
        w.__calls.push(cmd);
        return Promise.resolve(answers[cmd]?.(args) ?? null);
      },
    };
  }, RATE);
  await ready(page);
}

test.describe("in the apps", () => {
  const usbRow = (page: Page) => page.locator(".mic-chooser-device", { hasText: "Bat USB mic" });
  const open = (page: Page) => page.evaluate(() => (window as any).__open as { usb: boolean; cpal: boolean });
  const closesSlowly = (page: Page) => page.evaluate(() => { (window as any).__closeDelay = 1000; });

  /** Listens on the USB mic, then stops. The mic stays open. */
  async function usedUsb(page: Page) {
    await page.keyboard.press("l");
    await usbRow(page).click();
    await hearsAudio(page);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(false);
    expect(await open(page)).toEqual({ usb: true, cpal: false });
    await closesSlowly(page);
  }

  test("Ask, Listen and the same USB mic again: it listens, though the mic was still closing", async ({ page }) => {
    await appWithMics(page);
    await usedUsb(page);
    await chooseInMenu(page, "Ask");
    await page.keyboard.press("l");
    await usbRow(page).click();
    await hearsAudio(page);
    expect(await open(page)).toEqual({ usb: true, cpal: false });
  });

  test("choosing another mic closes the one that is open", async ({ page }) => {
    await appWithMics(page);
    await usedUsb(page);
    await chooseInMenu(page, "Ask");
    await page.keyboard.press("l");
    await page.getByText("System default", { exact: true }).click();
    await hearsAudio(page);
    expect(await open(page)).toEqual({ usb: false, cpal: true });
  });

  test("None, chosen while a changed Channels setting opens the mic again, closes it", async ({ page }) => {
    await appWithMics(page);
    await page.keyboard.press("l");
    await page.getByText("System default", { exact: true }).click();
    await hearsAudio(page);
    await closesSlowly(page);
    await micMenu(page).click();
    await page
      .locator(".layer-panel-slider-row", { has: page.locator("label", { hasText: /^Channels$/ }) })
      .locator("select")
      .selectOption("stereo");
    await page.waitForTimeout(200);
    await page.locator(".layer-panel-opt", { hasText: /^None$/ }).click();
    await page.waitForTimeout(3000);
    expect(await open(page)).toEqual({ usb: false, cpal: false });
    expect(await listening(page)).toBe(false);
  });

  test("Escape and Listen straight after: the mic opens again", async ({ page }) => {
    await appWithMics(page);
    await page.keyboard.press("l");
    await usbRow(page).click();
    await hearsAudio(page);
    await closesSlowly(page);
    await page.keyboard.press("Escape");
    await page.keyboard.press("l");
    await hearsAudio(page);
    expect(await open(page)).toEqual({ usb: true, cpal: false });
  });
});

test.describe("while a recording is being saved, in the apps", () => {
  const unsaved = (page: Page) => page.locator(".file-item .file-unsaved-asterisk");
  const open = (page: Page) => page.evaluate(() => (window as any).__open as { usb: boolean; cpal: boolean });

  /** Records "To memory", with Listen on too when `withListen`, and presses R to
   * stop. The recording then takes 1.5 s to be saved. */
  async function stopsRecording(page: Page, withListen: boolean) {
    await appWithMics(page);
    await page.getByTitle("Record settings").first().click();
    await page.getByRole("button", { name: "To memory", exact: true }).click();
    await page.keyboard.press("Escape");
    await page.keyboard.press("r");
    await page.getByText("System default", { exact: true }).click();
    await page.locator('button:text-is("Record")').click();
    await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
    if (withListen) {
      await page.keyboard.press("l");
      await expect.poll(() => listening(page)).toBe(true);
    }
    await page.waitForTimeout(500);
    await page.evaluate(() => { (window as any).__saveDelay = 1500; });
    await page.keyboard.press("r");
    await expect.poll(async () => (await snap(page)).recording).toBe(false);
  }

  test("Listen waits, and the recording gets a file of its own", async ({ page }) => {
    await stopsRecording(page, false);
    await page.keyboard.press("l");
    await hearsAudio(page);
    await expect(unsaved(page)).toHaveCount(1);
    await expect(page.locator(".file-item")).toHaveCount(2);
  });

  test("Listen turned off stays off", async ({ page }) => {
    await stopsRecording(page, true);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(false);
    await expect(unsaved(page)).toHaveCount(1, { timeout: 15_000 });
    await page.waitForTimeout(1000);
    expect(await listening(page)).toBe(false);
    await expect(page.locator(".file-item")).toHaveCount(1);
  });

  test("Listening goes on after the recording when nothing is pressed", async ({ page }) => {
    await stopsRecording(page, true);
    await expect(unsaved(page)).toHaveCount(1, { timeout: 15_000 });
    await hearsAudio(page);
  });

  test("Escape ends the listening and closes the mic", async ({ page }) => {
    await stopsRecording(page, true);
    await page.keyboard.press("Escape");
    await expect(unsaved(page)).toHaveCount(1, { timeout: 15_000 });
    await expect.poll(() => open(page)).toEqual({ usb: false, cpal: false });
    await page.waitForTimeout(500);
    expect(await listening(page)).toBe(false);
    await expect(page.locator(".file-item")).toHaveCount(1);
  });

  test("Record after Escape opens the mic again and records", async ({ page }) => {
    await stopsRecording(page, true);
    await page.keyboard.press("Escape");
    await page.keyboard.press("r");
    await page.locator('button:text-is("Record")').click({ timeout: 15_000 });
    await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
    expect(await open(page)).toEqual({ usb: false, cpal: true });
    await expect(page.getByText("Failed to start recording")).toHaveCount(0);
    await expect(unsaved(page)).toHaveCount(1);
    await expect(page.locator(".file-item")).toHaveCount(2);
  });
});

test.describe("in the browser", () => {
  type Stream = { deviceId: string | null; live: boolean };

  async function browserWithMics(page: Page) {
    await page.addInitScript(() => {
      const w = window as any;
      w.__streams = [] as { deviceId: string | null; stream: MediaStream }[];
      w.__micDelay = 0;
      const media = navigator.mediaDevices;
      const real = media.getUserMedia.bind(media);
      media.getUserMedia = async (c: any) => {
        const deviceId = c?.audio?.deviceId?.exact ?? null;
        if (w.__micDelay) await new Promise((r) => setTimeout(r, w.__micDelay));
        const stream = await real({ audio: true });
        w.__streams.push({ deviceId, stream });
        return stream;
      };
      media.enumerateDevices = async () =>
        ["Mic one", "Mic two"].map((label, i) => ({
          kind: "audioinput", label, deviceId: `mic-${i + 1}`, groupId: "g", toJSON: () => ({}),
        })) as unknown as MediaDeviceInfo[];
    });
    await ready(page);
  }

  const streams = (page: Page): Promise<Stream[]> =>
    page.evaluate(() =>
      (window as any).__streams.map((s: any) => ({
        deviceId: s.deviceId,
        live: s.stream.getTracks().some((t: MediaStreamTrack) => t.readyState === "live"),
      })),
    );
  const liveStreams = async (page: Page) => (await streams(page)).filter((s) => s.live).map((s) => s.deviceId);

  /** Listens on the mic called "Mic two", then stops. The mic stays open. */
  async function usedMicTwo(page: Page) {
    await chooseInMenu(page, "Ask");
    await page.keyboard.press("l");
    await page.locator(".mic-chooser-device", { hasText: "Mic two" }).click();
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await expect.poll(() => liveStreams(page)).toEqual(["mic-2"]);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(false);
  }

  test("Browser after a chosen mic closes it and uses the browser's default", async ({ page }) => {
    await browserWithMics(page);
    await usedMicTwo(page);
    await chooseInMenu(page, "Browser");
    await expect.poll(() => liveStreams(page)).toEqual([]);
    await expect(page.locator(".mic-combo-row")).toContainText("Browser default");
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    expect(await liveStreams(page)).toEqual([null]);
  });

  test("None closes the mic", async ({ page }) => {
    await browserWithMics(page);
    await usedMicTwo(page);
    await chooseInMenu(page, "None");
    await expect.poll(() => liveStreams(page)).toEqual([]);
  });

  test("None while the browser asks for permission: no mic stays open", async ({ page }) => {
    await browserWithMics(page);
    await page.evaluate(() => { (window as any).__micDelay = 1500; });
    await page.keyboard.press("l");
    await page.waitForTimeout(200);
    await chooseInMenu(page, "None");
    await expect.poll(async () => (await streams(page)).length, { timeout: 10_000 }).toBe(1);
    await page.waitForTimeout(1000);
    expect(await liveStreams(page)).toEqual([]);
    expect(await listening(page)).toBe(false);
  });

  test("Escape closes \"Ready to record\" with the mic it would record from", async ({ page }) => {
    await browserWithMics(page);
    await page.keyboard.press("r");
    const dialog = page.getByText("Ready to record");
    await expect(dialog).toBeVisible({ timeout: 15_000 });
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    await expect.poll(() => liveStreams(page)).toEqual([]);
    // Record works again.
    await page.keyboard.press("r");
    await page.locator('button:text-is("Record")').click();
    await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
    expect(await liveStreams(page)).toHaveLength(1);
  });

  test("two presses of Listen open one mic", async ({ page }) => {
    await browserWithMics(page);
    await page.evaluate(() => { (window as any).__micDelay = 500; });
    await page.keyboard.press("l");
    await page.waitForTimeout(100);
    await page.keyboard.press("l");
    await expect.poll(async () => (await streams(page)).length, { timeout: 10_000 }).toBe(2);
    await page.waitForTimeout(1500);
    expect(await liveStreams(page)).toHaveLength(1);
    expect(await listening(page)).toBe(true);
  });
});
