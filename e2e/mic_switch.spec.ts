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

type Snap = {
  recording: boolean;
  listening: boolean;
  liveTotalTime: number;
  isPlaying: boolean;
  currentFile: string | null;
  duration: number;
};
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
    // The app's handlers of native events, by event name.
    w.__callbacks = [] as any[];
    w.__listeners = {} as Record<string, (event: any) => void>;
    w.__closeDelay = 0;
    w.__saveDelay = 0;
    // A promise that a save waits for, in place of `__saveDelay`.
    w.__saveEnds = null;
    const saved = () => w.__saveEnds ?? new Promise((r) => setTimeout(r, w.__saveDelay));
    // "To file": the WAV that the native side has written, 1 s at `rate`.
    w.__toFile = false;
    w.__savedPath = "/rec/batcap_saved.wav";
    // Whether Android makes a saved recording visible in shared storage.
    w.__entryFinished = true;
    // The native side's own copies that the app has said it no longer needs.
    w.__copiesDeleted = [] as string[];
    // Shared storage: the entries made, those made visible and those deleted.
    w.__entries = { made: 0, finished: [] as string[], cancelled: [] as string[] };
    // A promise that reading a saved file waits for.
    w.__readEnds = null;
    // Whether Android shows the app's notifications.
    w.__notifications = true;
    // The mics ("cpal", "usb") whose recording was stopped.
    w.__stopped = [] as string[];
    const written = new Uint8Array(44 + rate * 2);
    {
      const v = new DataView(written.buffer);
      const text = (at: number, s: string) => [...s].forEach((c, i) => v.setUint8(at + i, c.charCodeAt(0)));
      text(0, "RIFF"); v.setUint32(4, 36 + rate * 2, true); text(8, "WAVEfmt ");
      v.setUint32(16, 16, true); v.setUint16(20, 1, true); v.setUint16(22, 1, true);
      v.setUint32(24, rate, true); v.setUint32(28, rate * 2, true); v.setUint16(32, 2, true); v.setUint16(34, 16, true);
      text(36, "data"); v.setUint32(40, rate * 2, true);
      for (let i = 0; i < rate; i++) v.setInt16(44 + i * 2, 8000 * Math.sin((2 * Math.PI * 4000 * i) / rate), true);
    }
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
      "plugin:usb-audio|requestAudioPermission": () => ({ granted: true }),
      "plugin:audio-service|isNotificationPermissionGranted": () => ({ granted: true, runtimeRequired: true }),
      "plugin:audio-service|areCaptureNotificationsShown": () => ({ shown: w.__notifications }),
      "plugin:media-store|createRecordingEntry": () =>
        ({ fd: 7, uri: `content://media/recording/${++w.__entries.made}` }),
      "plugin:media-store|finalizeRecordingEntry": ({ uri }) => {
        w.__entries.finished.push(uri);
        return { ok: w.__entryFinished };
      },
      "plugin:media-store|cancelRecordingEntry": ({ uri }) => { w.__entries.cancelled.push(uri); return null; },
      "plugin:media-store|openRecordingForRead": () => ({ fd: 9 }),
      shared_copy_is_visible: ({ part }) => { w.__copiesDeleted.push(part); return null; },
      read_fd_range: ({ offset, length }) => written.slice(offset, offset + length).buffer,
      mic_pull_audio: (args) => (w.__open[args.source] ? tone(rate / 10) : new ArrayBuffer(0)),
      // The recording is 1 s long, and saving it takes `__saveDelay` ms.
      mic_start_recording: () => null,
      usb_start_recording: () => null,
      stop_recording: ({ args }) => {
        w.__stopped.push(args.source);
        if (!w.__open[args.source]) {
          return Promise.reject(args.source === "usb" ? "USB stream not open" : "Microphone not open");
        }
        const result = {
          filename: "", saved_path: "", sample_rate: rate, bits_per_sample: 16, is_float: false, duration_secs: 1,
          num_samples: rate, channels: 1, has_memory_samples: true, file_size_bytes: 0, mic: null, preroll_frames: 0,
        };
        if (!w.__toFile) return result;
        Object.assign(result, {
          filename: "batcap_saved.wav", saved_path: w.__savedPath, has_memory_samples: false,
          file_size_bytes: written.length,
          kept_part: w.__savedPath.startsWith("shared:") ? "batcap_saved.wav.part" : null,
        });
        return saved().then(() => result);
      },
      read_file_range: async ({ offset, length }) => {
        await w.__readEnds;
        return written.slice(offset, offset + length).buffer;
      },
      mic_take_recorded_samples: () => saved().then(() => tone(rate)),
    };
    w.__TAURI_INTERNALS__ = {
      transformCallback: (f: any) => w.__callbacks.push(f) - 1,
      metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
      invoke: (cmd: string, args: any) => {
        w.__calls.push(cmd);
        if (cmd === "plugin:event|listen") w.__listeners[args.event] = w.__callbacks[args.handler];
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

test.describe("a save that takes minutes, in the apps", () => {
  const files = (page: Page) => page.locator(".file-item");
  const unsaved = (page: Page) => page.locator(".file-item .file-unsaved-asterisk");
  const notice = (page: Page, text: string) => page.locator(".app-toast-container").getByText(text, { exact: true });
  const SAVING = "Saving recording\u2026";
  const FIRST = "Saving previous recording first\u2026";

  /** Opens the app, with its 10 s wait shortened to 0.4 s. */
  async function opensApp(page: Page) {
    await page.addInitScript(() => {
      const real = window.setTimeout.bind(window);
      (window as any).setTimeout = (f: any, ms?: number, ...rest: any[]) => real(f, ms === 10_000 ? 400 : ms, ...rest);
    });
    await appWithMics(page);
  }

  async function records(page: Page, to: "To memory" | "To file") {
    if (to === "To memory") {
      await page.getByTitle("Record settings").first().click();
      await page.getByRole("button", { name: to, exact: true }).click();
      await page.keyboard.press("Escape");
    } else {
      await page.evaluate(() => { (window as any).__toFile = true; });
    }
    await page.keyboard.press("r");
    await page.getByText("System default", { exact: true }).click();
    await page.locator('button:text-is("Record")').click();
    await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(300);
  }

  /** Stops the recording. Its save runs until `saveEnds`. */
  async function stops(page: Page) {
    await page.evaluate(() => {
      const w = window as any;
      w.__saveEnds = new Promise((r) => { w.__endSave = r; });
    });
    await page.keyboard.press("r");
    await expect.poll(async () => (await snap(page)).recording).toBe(false);
  }
  const saveEnds = (page: Page) => page.evaluate(() => { (window as any).__endSave(); });

  /** 30 minutes later by the clock. */
  const clockGoesOn = (page: Page) =>
    page.evaluate(() => {
      const now = Date.now.bind(Date);
      Date.now = () => now() + 30 * 60_000;
    });

  /** Opens a 3 s file, which goes to the end of the list. */
  async function opensFile(page: Page, name: string) {
    const rate = 48_000;
    const n = rate * 3;
    const wav = Buffer.alloc(44 + n * 2);
    wav.write("RIFF", 0);
    wav.writeUInt32LE(36 + n * 2, 4);
    wav.write("WAVEfmt ", 8);
    wav.writeUInt32LE(16, 16);
    wav.writeUInt16LE(1, 20);
    wav.writeUInt16LE(1, 22);
    wav.writeUInt32LE(rate, 24);
    wav.writeUInt32LE(rate * 2, 28);
    wav.writeUInt16LE(2, 32);
    wav.writeUInt16LE(16, 34);
    wav.write("data", 36);
    wav.writeUInt32LE(n * 2, 40);
    for (let i = 0; i < n; i++) wav.writeInt16LE(Math.round(3000 * Math.sin(i / 3)), 44 + i * 2);
    await page
      .locator('input[type="file"][accept*=".wav"]')
      .first()
      .setInputFiles([{ name, mimeType: "audio/wav", buffer: wav }]);
    await expect(files(page).filter({ hasText: name })).toHaveCount(1, { timeout: 15_000 });
  }

  /** The length of the file called `name`, in seconds. */
  async function lengthOf(page: Page, name: string | RegExp) {
    await files(page).filter({ hasText: name }).click();
    await page.waitForTimeout(300);
    return (await snap(page)).duration;
  }

  for (const to of ["To memory", "To file"] as const) {
    test(`Listen, pressed twice, waits for the whole save (${to})`, async ({ page }) => {
      await opensApp(page);
      await records(page, to);
      await stops(page);
      await expect(notice(page, SAVING)).toBeVisible();
      await page.keyboard.press("l");
      await expect(notice(page, FIRST)).toBeVisible();
      await expect(notice(page, SAVING)).toHaveCount(0);
      await page.keyboard.press("l");
      // Longer than the wait for a mic that is closing.
      await page.waitForTimeout(1500);
      expect(await listening(page)).toBe(false);
      await saveEnds(page);
      await hearsAudio(page);
      await expect(notice(page, FIRST)).toHaveCount(0);
      await expect(files(page)).toHaveCount(2);
      await expect(unsaved(page)).toHaveCount(to === "To memory" ? 1 : 0);
      await page.keyboard.press("l");
      await expect.poll(() => listening(page)).toBe(false);
      expect(await lengthOf(page, "batcap_")).toBeCloseTo(1, 2);
    });

    test(`a Listen that no longer waits leaves the recording its own file (${to})`, async ({ page }) => {
      await opensApp(page);
      await records(page, to);
      await stops(page);
      // The longest wait for a save is 15 minutes.
      await clockGoesOn(page);
      await page.keyboard.press("l");
      await hearsAudio(page);
      await expect(files(page)).toHaveCount(2);
      // The recording is still being saved: its Save button is busy.
      const recording = files(page).filter({ hasText: "batcap_" });
      await recording.click();
      const save = page.locator(".badge-btn.unsaved");
      await expect(save).toBeDisabled();
      await saveEnds(page);
      await expect(unsaved(page)).toHaveCount(to === "To memory" ? 1 : 0, { timeout: 10_000 });
      if (to === "To memory") await expect(save).toBeEnabled();
      // The sound that began during the save goes on, in a file of its own.
      await hearsAudio(page);
      await expect(files(page)).toHaveCount(2);
      await expect(files(page).filter({ hasText: "Listening" })).toHaveCount(1);
      expect(await lengthOf(page, "batcap_")).toBeCloseTo(1, 2);
    });

    test(`a recording closed while it is being saved stays closed (${to})`, async ({ page }) => {
      await opensApp(page);
      await records(page, to);
      await opensFile(page, "other.wav");
      await stops(page);
      await files(page).filter({ hasText: "batcap_" }).locator(".file-item-close").click();
      await expect(files(page)).toHaveCount(1);
      await saveEnds(page);
      await page.waitForTimeout(1500);
      await expect(files(page)).toHaveCount(1);
      expect(await lengthOf(page, "other.wav")).toBeCloseTo(3, 2);
    });

    test(`closing a recording that is running leaves the next file as it was (${to})`, async ({ page }) => {
      await opensApp(page);
      await records(page, to);
      await opensFile(page, "other.wav");
      await files(page).filter({ hasText: "batcap_" }).locator(".file-item-close").click();
      await expect(files(page)).toHaveCount(1, { timeout: 10_000 });
      await page.waitForTimeout(1500);
      await expect(files(page)).toHaveCount(1);
      await expect(files(page)).toContainText("other.wav");
      expect(await lengthOf(page, "other.wav")).toBeCloseTo(3, 2);
    });

    test(`closing a recording that is running closes no other file (${to})`, async ({ page }) => {
      await opensApp(page);
      await opensFile(page, "first.wav");
      await opensFile(page, "second.wav");
      // The next file opened or recorded then has the same `add_order` as the second.
      await files(page).filter({ hasText: "first.wav" }).locator(".file-item-close").click();
      await expect(files(page)).toHaveCount(1);
      await records(page, to);
      await expect(files(page)).toHaveCount(2);
      await files(page).filter({ hasText: "batcap_" }).locator(".file-item-close").click();
      await expect(files(page)).toHaveCount(1, { timeout: 10_000 });
      await expect(files(page)).toContainText("second.wav");
    });
  }

  /** Records with the USB mic for a second. */
  async function recordsWithUsb(page: Page) {
    await page.keyboard.press("r");
    await page.locator(".mic-chooser-device", { hasText: "Bat USB mic" }).click();
    await page.locator('button:text-is("Record")').click();
    await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(1000);
  }
  const calls = (page: Page, cmd: string) =>
    page.evaluate((c) => (window as any).__calls.filter((x: string) => x === c).length, cmd);

  // Android tells the app twice that a USB mic is gone: the stream ends with an
  // error, and the device is "detached". Either can come first.
  for (const [first, gap] of [["error", 50], ["detached", 50], ["error", 0], ["detached", 0]] as const) {
    const order = `${first} first, ${gap ? "then the other" : "both at once"}`;
    test(`a USB mic unplugged while it records: the whole recording is saved (${order})`, async ({ page }) => {
      await opensApp(page);
      await page.evaluate(() => { (window as any).__toFile = true; });
      await recordsWithUsb(page);
      await page.evaluate(({ first, gap }) => {
        const w = window as any;
        const error = () => w.__listeners["usb-stream-error"]({ payload: "USB device disconnected" });
        const detached = () =>
          w.__oversampleUsbHotplug({ event: "detached", product: "Bat USB mic", deviceName: "/dev/usb/1" });
        const both = first === "error" ? [error, detached] : [detached, error];
        both[0]();
        if (gap) setTimeout(both[1], gap);
        else both[1]();
      }, { first, gap });
      // The file that the native side wrote, not a second one from the page.
      await expect(files(page).filter({ hasText: "batcap_saved.wav" })).toHaveCount(1, { timeout: 10_000 });
      await expect(files(page)).toHaveCount(1);
      await expect(unsaved(page)).toHaveCount(0);
      expect(await page.evaluate(() => (window as any).__stopped)).toEqual(["usb"]);
      expect(await calls(page, "save_open_recording")).toBe(0);
      expect((await snap(page)).recording).toBe(false);
      await expect.poll(() => page.evaluate(() => (window as any).__open)).toEqual({ usb: false, cpal: false });
      expect(await calls(page, "plugin:usb-audio|closeUsbDevice")).toBe(1);
    });
  }

  test("a mic picked while the unplugged one's recording is saved stays picked", async ({ page }) => {
    await opensApp(page);
    await page.evaluate(() => {
      const w = window as any;
      w.__toFile = true;
      w.__saveEnds = new Promise((r) => { w.__endSave = r; });
    });
    await recordsWithUsb(page);
    await page.evaluate(() =>
      (window as any).__oversampleUsbHotplug({ event: "detached", product: "Bat USB mic", deviceName: "/dev/usb/1" }));
    await expect.poll(() => page.evaluate(() => (window as any).__stopped)).toEqual(["usb"]);
    await micMenu(page).locator("xpath=preceding-sibling::button[1]").click();
    await page.getByText("System default", { exact: true }).click();
    await saveEnds(page);
    await expect(files(page).filter({ hasText: "batcap_saved.wav" })).toHaveCount(1, { timeout: 10_000 });
    await page.waitForTimeout(500);
    // It listens at once, with no question about the mic.
    await page.keyboard.press("l");
    await hearsAudio(page);
    expect(await page.evaluate(() => (window as any).__open)).toEqual({ usb: false, cpal: true });
  });

  test("a recording that is being saved shows its length, and Play is off until it is saved", async ({ page }) => {
    await opensApp(page);
    await records(page, "To file");
    await clockGoesOn(page);
    await stops(page);
    const recording = files(page).filter({ hasText: "batcap_" });
    await expect(recording).toContainText(/30m|1800/);
    await page.keyboard.press("Space");
    await expect(page.locator(".off-bubble.shown")).toHaveText("This recording is still being saved.");
    expect((await snap(page)).isPlaying).toBe(false);
    // The file is written, and the app reads the start of it.
    await page.evaluate(() => {
      const w = window as any;
      w.__readEnds = new Promise((r) => { w.__endRead = r; });
    });
    await saveEnds(page);
    await page.waitForTimeout(500);
    await expect(recording).toContainText(/30m|1800/);
    await page.keyboard.press("Space");
    expect((await snap(page)).isPlaying).toBe(false);
    await page.evaluate(() => { (window as any).__endRead(); });
    await expect(files(page).filter({ hasText: "batcap_saved.wav" })).toHaveCount(1, { timeout: 10_000 });
    await expect(files(page).first()).not.toContainText(/30m|1800/);
    await page.keyboard.press("Space");
    await expect.poll(async () => (await snap(page)).isPlaying).toBe(true);
  });

  test("a \"To memory\" recording can be played before the app has fetched it", async ({ page }) => {
    await opensApp(page);
    await records(page, "To memory");
    await stops(page);
    await expect.poll(() => calls(page, "mic_take_recorded_samples")).toBe(1);
    await page.keyboard.press("Space");
    await expect.poll(async () => (await snap(page)).isPlaying).toBe(true);
    await expect(page.locator(".off-bubble.shown")).toHaveCount(0);
    await saveEnds(page);
    await expect(unsaved(page)).toHaveCount(1);
  });

  test("a recording that can't be saved says why, and the next one records", async ({ page }) => {
    await opensApp(page);
    await records(page, "To file");
    await page.evaluate(() => {
      const w = window as any;
      w.__saveEnds = new Promise((_, no) => { w.__saveFails = () => no("No space left on device"); });
    });
    await page.keyboard.press("r");
    await expect(notice(page, SAVING)).toBeVisible();
    await page.evaluate(() => { (window as any).__saveFails(); });
    await expect(page.getByText("Recording failed: No space left on device").first()).toBeVisible();
    await expect(notice(page, SAVING)).toHaveCount(0);
    await page.evaluate(() => { (window as any).__saveEnds = null; });
    await page.keyboard.press("r");
    const record = page.locator('button:text-is("Record")');
    if (await record.isVisible().catch(() => false)) await record.click();
    await expect.poll(async () => {
      if (await record.isVisible()) await record.click();
      return (await snap(page)).recording;
    }, { timeout: 15_000 }).toBe(true);
    await page.keyboard.press("r");
    await expect(files(page).filter({ hasText: "batcap_saved.wav" })).toHaveCount(1, { timeout: 10_000 });
  });

  test("Stop in Android's notification during a save: \"Listen only\" does not start listening", async ({ page }) => {
    await opensApp(page);
    await records(page, "To file");
    await page.evaluate(() => {
      const w = window as any;
      w.__saveEnds = new Promise((r) => { w.__endSave = r; });
    });
    await page.getByTitle("Record settings").first().click();
    await page.getByRole("button", { name: "Listen only", exact: true }).click();
    await expect.poll(async () => (await snap(page)).recording).toBe(false);
    await page.evaluate(() => { (window as any).__oversampleStopCapture(); });
    await saveEnds(page);
    await expect(files(page).filter({ hasText: "batcap_saved.wav" })).toHaveCount(1, { timeout: 10_000 });
    await page.waitForTimeout(1500);
    expect(await listening(page)).toBe(false);
    expect(await page.evaluate(() => (window as any).__open)).toEqual({ usb: false, cpal: false });
  });

  test("a USB mic unplugged while it listens: the mic is closed, and Listen asks for one", async ({ page }) => {
    await appWithMics(page);
    await page.keyboard.press("l");
    await page.locator(".mic-chooser-device", { hasText: "Bat USB mic" }).click();
    await hearsAudio(page);
    await page.evaluate(() => (window as any).__listeners["usb-stream-error"]({ payload: "USB device disconnected" }));
    await expect.poll(() => listening(page)).toBe(false);
    await expect.poll(() => page.evaluate(() => (window as any).__open)).toEqual({ usb: false, cpal: false });
    await page.keyboard.press("l");
    await expect(page.locator(".mic-chooser-device").first()).toBeVisible();
    await page.getByText("System default", { exact: true }).click();
    await hearsAudio(page);
  });

  test("Stop in Android's notification stops a recording with the app in the background", async ({ page }) => {
    await opensApp(page);
    await records(page, "To file");
    await page.evaluate(() => {
      const w = window as any;
      // As for a page in the background: hidden, and its timers stand still.
      Object.defineProperty(document, "hidden", { get: () => true });
      w.setTimeout = () => 0;
      w.__oversampleStopCapture();
    });
    await expect.poll(() => page.evaluate(() => (window as any).__stopped), { timeout: 3000 }).toEqual(["cpal"]);
  });

  test("a short save shows no notice", async ({ page }) => {
    await opensApp(page);
    await records(page, "To file");
    await stops(page);
    await page.waitForTimeout(400);
    expect(await notice(page, SAVING).count()).toBe(0);
    await saveEnds(page);
    await expect(files(page).filter({ hasText: "batcap_saved.wav" })).toHaveCount(1, { timeout: 10_000 });
    expect(await notice(page, SAVING).count()).toBe(0);
  });
});

test.describe("in the Android app", () => {
  test.use({
    userAgent:
      "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36",
    viewport: { width: 412, height: 915 },
  });

  const STOPS = "plugin:audio-service|stopForegroundAudio";
  const FINISHES = "plugin:media-store|finalizeRecordingEntry";
  const calls = (page: Page) => page.evaluate(() => (window as any).__calls as string[]);
  const saveEnds = (page: Page) => page.evaluate(() => { (window as any).__endSave(); });

  const entries = (page: Page) => page.evaluate(() => (window as any).__entries);

  /** Records to a file in shared storage, with the phone turned sideways. */
  async function recordsToFile(page: Page) {
    await appWithMics(page);
    await page.setViewportSize({ width: 915, height: 412 });
    await page.evaluate(() => {
      const w = window as any;
      w.__toFile = true;
      w.__savedPath = "shared://recording";
      w.__saveEnds = new Promise((r) => { w.__endSave = r; });
    });
    await page.keyboard.press("r");
    await page.getByText("System default", { exact: true }).click();
    await page.locator('button:text-is("Record")').click();
    await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
    await expect.poll(() => calls(page)).toContain("plugin:audio-service|startForegroundAudio");
    expect(await calls(page)).toContain("plugin:media-store|createRecordingEntry");
    // Opening the mic calls STOPS too, before the recording starts.
    await page.evaluate(() => { (window as any).__calls.length = 0; });
  }

  test("a recording made with the phone turned sideways goes to shared storage, and Android keeps the app running until it is saved", async ({ page }) => {
    await recordsToFile(page);
    await page.keyboard.press("r");
    await expect.poll(() => calls(page)).toContain("stop_recording");
    await page.waitForTimeout(1500);
    await expect(page.getByText("Saving recording\u2026", { exact: true })).toBeVisible();
    expect(await calls(page)).not.toContain(STOPS);
    await saveEnds(page);
    await expect.poll(() => calls(page)).toContain(STOPS);
    const after = await calls(page);
    expect(after).toContain(FINISHES);
    expect(after.indexOf(STOPS)).toBeGreaterThan(after.indexOf(FINISHES));
    expect(await page.evaluate(() => (window as any).__copiesDeleted)).toEqual(["batcap_saved.wav.part"]);
    // The native side's own copy goes when the recording is visible.
    expect(after.indexOf("shared_copy_is_visible")).toBeGreaterThan(after.indexOf(FINISHES));
    expect(after).not.toContain("plugin:media-store|cancelRecordingEntry");
  });

  test("a recording that Android does not make visible keeps its own copy", async ({ page }) => {
    await recordsToFile(page);
    await page.evaluate(() => { (window as any).__entryFinished = false; });
    await page.keyboard.press("r");
    await expect.poll(() => calls(page)).toContain("stop_recording");
    await saveEnds(page);
    await expect.poll(() => calls(page)).toContain(STOPS);
    expect(await calls(page)).toContain(FINISHES);
    expect(await calls(page)).not.toContain("shared_copy_is_visible");
  });

  test("each recording's own entry in shared storage is made visible", async ({ page }) => {
    await recordsToFile(page);
    await page.keyboard.press("r");
    await expect.poll(() => calls(page)).toContain("stop_recording");
    await saveEnds(page);
    await expect(page.locator(".file-item").filter({ hasText: "batcap_" })).toHaveCount(1);
    await page.evaluate(() => { (window as any).__saveEnds = null; });
    const record = page.locator('button:text-is("Record")');
    await page.keyboard.press("r");
    await expect.poll(async () => {
      if (await record.isVisible()) await record.click();
      return (await snap(page)).recording;
    }, { timeout: 15_000 }).toBe(true);
    await page.keyboard.press("r");
    await expect.poll(() => entries(page)).toEqual({
      made: 2, finished: ["content://media/recording/1", "content://media/recording/2"], cancelled: [],
    });
  });

  test("Android keeps the app running for a Listen that waits for the save", async ({ page }) => {
    await recordsToFile(page);
    await page.keyboard.press("r");
    await expect.poll(() => calls(page)).toContain("stop_recording");
    await page.waitForTimeout(200);
    await page.keyboard.press("l");
    await page.waitForTimeout(500);
    await saveEnds(page);
    await hearsAudio(page);
    expect(await calls(page)).not.toContain(STOPS);
    await page.keyboard.press("l");
    await expect.poll(() => calls(page)).toContain(STOPS);
  });

  test("Android keeps the app running for a Listen pressed after Stop in the notification", async ({ page }) => {
    await recordsToFile(page);
    await page.evaluate(() => { (window as any).__oversampleStopCapture(); });
    await expect.poll(() => calls(page)).toContain("stop_recording");
    await page.keyboard.press("l");
    await page.waitForTimeout(500);
    await saveEnds(page);
    await hearsAudio(page);
    expect(await calls(page)).not.toContain(STOPS);
  });

  test("Android keeps the app running for a Record that waits for the save, with Listen turned off meanwhile", async ({ page }) => {
    await recordsToFile(page);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(true);
    await page.keyboard.press("r");
    await expect.poll(() => calls(page)).toContain("stop_recording");
    await page.waitForTimeout(200);
    await page.keyboard.press("r");
    await page.waitForTimeout(200);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(false);
    await saveEnds(page);
    await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(300);
    expect(await calls(page)).not.toContain(STOPS);
  });

  test("Android keeps the app running from a recording to \"Listen only\"", async ({ page }) => {
    await recordsToFile(page);
    await page.getByTitle("Record settings").first().click();
    await page.getByRole("button", { name: "Listen only", exact: true }).click();
    await expect.poll(() => calls(page)).toContain("stop_recording");
    await page.waitForTimeout(300);
    await saveEnds(page);
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(300);
    expect(await calls(page)).not.toContain(STOPS);
  });

  test("a failed save deletes the entry in shared storage, and Android may stop the app", async ({ page }) => {
    await recordsToFile(page);
    await page.evaluate(() => {
      const w = window as any;
      w.__saveEnds = new Promise((_, no) => setTimeout(() => no("No space left on device"), 500));
    });
    await page.keyboard.press("r");
    await expect.poll(() => calls(page)).toContain(STOPS);
    const after = await calls(page);
    expect(after).toContain("plugin:media-store|cancelRecordingEntry");
    expect(await entries(page)).toEqual({ made: 1, finished: [], cancelled: ["content://media/recording/1"] });
    expect(after).not.toContain(FINISHES);
    expect(after).not.toContain("shared_copy_is_visible");
  });

  test("the notice about a hidden notification names the same one until the recording is saved", async ({ page }) => {
    await page.addInitScript(() => { setTimeout(() => { (window as any).__notifications = false; }, 0); });
    await recordsToFile(page);
    const hidden = page.locator(".capture-notice-text");
    await expect(hidden).toContainText("Recording audio");
    await page.keyboard.press("r");
    await expect.poll(() => calls(page)).toContain("stop_recording");
    await page.waitForTimeout(300);
    await expect(hidden).toContainText("Recording audio");
    await saveEnds(page);
    await expect(hidden).toHaveCount(0);
  });

  test("start-up deletes unfinished entries in shared storage before it waits for a save", async ({ page }) => {
    await appWithMics(page);
    const CLEANS = "plugin:media-store|cleanupPendingEntries";
    await expect.poll(() => calls(page)).toContain("mic_recover_recordings");
    const all = await calls(page);
    expect(all.indexOf(CLEANS)).toBeGreaterThanOrEqual(0);
    expect(all.indexOf(CLEANS)).toBeLessThan(all.indexOf("mic_recover_recordings"));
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

  /** Records with the browser's default mic, with a 2 s pre-roll setting: the live
   * buffer of a mic that only listens is then 4 s long. */
  async function recordsInBrowser(page: Page) {
    await browserWithMics(page);
    await chooseInMenu(page, "Browser");
    await micMenu(page).click();
    await page.locator("select", { has: page.locator('option[value="30"]') }).selectOption("2");
    await micMenu(page).click();
    await page.keyboard.press("r");
    const confirm = page.locator('.modal-dialog button:text-is("Record")').first();
    await expect
      .poll(async () => {
        if (await confirm.isVisible()) await confirm.click().catch(() => {});
        return (await snap(page)).recording;
      }, { timeout: 15_000 })
      .toBe(true);
  }

  test("Listen turned on during a recording leaves the whole recording", async ({ page }) => {
    await recordsInBrowser(page);
    const began = Date.now();
    await page.waitForTimeout(3000);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(true);
    await page.waitForTimeout(5000);
    const secs = (Date.now() - began) / 1000;
    await page.keyboard.press("r");
    await expect.poll(async () => (await snap(page)).recording).toBe(false);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(false);
    await page.locator(".file-item", { hasText: "batcap_" }).click();
    await expect.poll(async () => (await snap(page)).duration).toBeGreaterThan(secs - 1.5);
  });

  test("a recording downloaded while it runs is unsaved when it stops", async ({ page }) => {
    await recordsInBrowser(page);
    await page.waitForTimeout(1500);
    const save = page.locator(".toolbar .badge-btn.unsaved");
    const download = page.waitForEvent("download");
    await save.click();
    await download;
    await expect(save).toHaveCount(0);
    await page.waitForTimeout(1000);
    await page.keyboard.press("r");
    await expect.poll(async () => (await snap(page)).recording).toBe(false);
    await expect(save).toBeEnabled();
    await expect(page.locator(".file-item .file-unsaved-asterisk")).toHaveCount(1);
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
