import { test, expect, type Page } from "@playwright/test";
import { stubApp, systemDefault } from "./native_app";

/**
 * A start of Record, Monitor or "New live recording" that the user no longer wants, and
 * two starts at once, in the apps (src/audio/microphone.rs `stop_live`, and starts.rs and
 * steps.rs beside it).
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
    // The next call of each of these commands waits until `letsGo`.
    w.__held = {};
    // The sample rates of the mic, where a test needs more than one.
    w.__rates = null;
    const native = w.__TAURI_INTERNALS__;
    const invoke = native.invoke;
    native.invoke = async (cmd: string, args: unknown) => {
      const held = w.__held[cmd];
      if (held && !held.waits) {
        held.waits = true;
        await held.end;
      }
      if (w.__slow[cmd]) await new Promise((r) => setTimeout(r, w.__slow[cmd]));
      const answer = await invoke(cmd, args);
      if (w.__rates && cmd === "mic_list_devices") {
        const range = answer.devices[0].sample_rate_ranges[0];
        answer.devices[0].sample_rate_ranges = w.__rates.map((r: number) => ({ ...range, min: r, max: r }));
      }
      if (w.__rates && cmd === "mic_open") {
        const most = Number(/"maxSampleRate":(\d+)/.exec(JSON.stringify(args))?.[1] ?? Infinity);
        answer.supported_sample_rates = w.__rates;
        answer.sample_rate = Math.max(...w.__rates.filter((r: number) => r <= most));
      }
      return answer;
    };
  }, slow);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => typeof (window as any).__oversample_test === "function");
}

/** The next call of the native command `cmd` waits until `letsGo`. */
const holds = async (page: Page, cmd: string) => {
  // The list of mics that is shown reads `LISTS` too, when it opens.
  await expect(page.getByText("Loading devices\u2026")).toHaveCount(0);
  await page.evaluate((cmd) => {
    let go = () => {};
    const end = new Promise<void>((r) => { go = r; });
    (window as any).__held[cmd] = { end, go, waits: false };
  }, cmd);
};
const waits = (page: Page, cmd: string) =>
  page.waitForFunction((cmd) => (window as any).__held[cmd].waits, cmd);
const letsGo = (page: Page, cmd: string) =>
  page.evaluate((cmd) => {
    const w = window as any;
    w.__held[cmd].go();
    delete w.__held[cmd];
  }, cmd);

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

/** Opens a file of `secs` seconds. */
async function opensFile(page: Page, secs: number) {
  const rate = 48_000;
  const n = rate * secs;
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
  await page.locator('input[type="file"][accept*=".wav"]').first()
    .setInputFiles([{ name: "other.wav", mimeType: "audio/wav", buffer: wav }]);
  await entries(page).filter({ hasText: "other.wav" }).click();
  await expect(page.locator(".play-main-btn")).toBeEnabled();
}
const playing = async (page: Page) => (await snap(page)).isPlaying as boolean;

const WAYS: [string, (page: Page) => Promise<void>][] = [
  ["Escape", (page) => page.keyboard.press("Escape")],
  ["Space", (page) => page.keyboard.press("Space")],
  ["Stop", (page) => stop(page).click()],
  ["\"Monitor only\" in the Record menu", async (page) => {
    await page.locator(".record-to-btn").first().click();
    await page.getByRole("button", { name: /^Monitor only/ }).click();
  }],
];

for (const [name, cancels] of WAYS) {
  test(`${name} cancels a recording that waits for the save of the one before it`, async ({ page }) => {
    await opensApp(page);
    await choosesMic(page);
    await savesSlowly(page);
    await page.keyboard.press("r");
    await expect(record(page)).toHaveAttribute("aria-busy", busy);
    await expect(stop(page)).toBeEnabled();
    await cancels(page);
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
    test(`Stop cancels a recording that starts while monitoring (${slow}), and Monitor stays on`, async ({ page }) => {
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

  /** Android's notification changes when a recording begins. */
  const NOTIFIES = "plugin:audio-service|startForegroundAudio";

  /** Monitor is on, and Record was pressed: Android has been told to record. */
  async function recordsWhileMonitoring(page: Page) {
    await opensApp(page);
    await page.locator(".toolbar-sidebar-tab-left").click();
    await expect(page.locator(".sidebar-backdrop.open")).toHaveCount(0);
    await choosesMic(page);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await expect.poll(() => count(page, NOTIFIES)).toBe(1);
    await holds(page, "mic_start_recording");
    await holds(page, NOTIFIES);
    await page.keyboard.press("r");
    await waits(page, "mic_start_recording");
  }

  test("a cancelled recording ends as soon as it has begun, and a second Stop turns Monitor off", async ({ page }) => {
    await recordsWhileMonitoring(page);
    await stop(page).click();
    await page.evaluate(() => {
      const w = window as any;
      w.__saveEnds = new Promise<void>((r) => { w.__endSave = r; });
    });
    await letsGo(page, "mic_start_recording");
    await expect.poll(() => count(page, "stop_recording"), { timeout: 5_000 }).toBe(1);
    expect(await recording(page)).toBe(false);
    expect(await listening(page)).toBe(true);
    await expect(stop(page)).toHaveAttribute("title", /^Stop monitoring/);
    await stop(page).click();
    await expect.poll(() => listening(page)).toBe(false);
    await saveEnds(page);
    await page.waitForTimeout(1_000);
    expect(await recording(page)).toBe(false);
    expect(await listening(page)).toBe(false);
    expect(await page.evaluate(() => (window as any).__open.cpal)).toBe(false);
    // Android was not told about this recording.
    expect(await page.evaluate((cmd) => (window as any).__held[cmd].waits, NOTIFIES)).toBe(false);
  });

  test("a recording cancelled before the mic gave any sound leaves no entry and no message", async ({ page }) => {
    await recordsWhileMonitoring(page);
    // Monitor's sound is in the entry by then.
    await expect.poll(async () => (await snap(page)).liveDataCols, { timeout: 15_000 }).toBeGreaterThan(0);
    await page.evaluate(() => { (window as any).__noSound = true; });
    await stop(page).click();
    await letsGo(page, "mic_start_recording");
    await expect.poll(() => count(page, "stop_recording"), { timeout: 5_000 }).toBe(1);
    await page.waitForTimeout(1_000);
    await expect(page.locator(".status-toast", { hasText: /failed/i })).toHaveCount(0);
    expect(await listening(page)).toBe(true);
    await expect(entries(page)).toHaveCount(1);
    await expect(entries(page)).toContainText("Live mic");
  });

  test("a recording for which the mic gave no sound says so", async ({ page }) => {
    await opensApp(page);
    await page.locator(".toolbar-sidebar-tab-left").click();
    await expect(page.locator(".sidebar-backdrop.open")).toHaveCount(0);
    await choosesMic(page);
    await page.evaluate(() => { (window as any).__noSound = true; });
    await page.keyboard.press("r");
    await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(1_000);
    await page.keyboard.press("r");
    await expect(page.locator(".status-toast", { hasText: "Recording failed: No samples recorded" })).toBeVisible();
    await expect(entries(page)).toHaveCount(0);
  });

  test("a recording has its live picture when Monitor was turned off while it started", async ({ page }) => {
    await recordsWhileMonitoring(page);
    await page.waitForTimeout(500);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(false);
    await page.waitForTimeout(500);
    await letsGo(page, "mic_start_recording");
    await letsGo(page, NOTIFIES);
    await expect.poll(() => recording(page)).toBe(true);
    await expect.poll(async () => (await snap(page)).liveDataCols, { timeout: 15_000 }).toBeGreaterThan(0);
    await expect(entries(page)).toHaveCount(1);
    await expect(entries(page)).toContainText("batcap_");
  });

  for (const [name, stops] of [
    ["Stop", (page: Page) => stop(page).click()],
    ["\"Monitor only\"", WAYS[3][1]],
  ] as const) {
    test(`${name} ends the recording, and the Record pressed before it began does not start another`, async ({ page }) => {
      const MODEL = "plugin:geolocation|getDeviceModel";
      await recordsWhileMonitoring(page);
      await page.keyboard.press("Space");
      await holds(page, MODEL);
      await page.keyboard.press("r");
      await waits(page, MODEL);
      await letsGo(page, "mic_start_recording");
      await expect.poll(() => recording(page)).toBe(true);
      await stops(page);
      await expect.poll(() => recording(page)).toBe(false);
      await letsGo(page, MODEL);
      await letsGo(page, NOTIFIES);
      await page.waitForTimeout(1_500);
      expect(await recording(page)).toBe(false);
      expect(await count(page, "mic_start_recording")).toBe(1);
    });
  }

  test("Escape, then Stop, saves a recording while Android has not answered about its notification", async ({ page }) => {
    await opensApp(page);
    await page.locator(".toolbar-sidebar-tab-left").click();
    await expect(page.locator(".sidebar-backdrop.open")).toHaveCount(0);
    await choosesMic(page);
    await holds(page, NOTIFIES);
    await page.keyboard.press("r");
    await waits(page, NOTIFIES);
    await expect.poll(() => recording(page)).toBe(true);
    await page.waitForTimeout(500);
    await page.keyboard.press("Escape");
    await page.keyboard.press("Space");
    await expect.poll(() => count(page, "stop_recording"), { timeout: 5_000 }).toBe(1);
    await letsGo(page, NOTIFIES);
    await expect(entries(page).filter({ hasText: "batcap_" })).toContainText("1.0s");
    await expect(page.locator(".status-toast", { hasText: /failed/i })).toHaveCount(0);
  });

  test("Record works again after Android did not answer about the notification of the recording before", async ({ page }) => {
    await opensApp(page);
    await page.locator(".toolbar-sidebar-tab-left").click();
    await expect(page.locator(".sidebar-backdrop.open")).toHaveCount(0);
    await choosesMic(page);
    await holds(page, NOTIFIES);
    await page.keyboard.press("r");
    await waits(page, NOTIFIES);
    await expect.poll(() => recording(page)).toBe(true);
    await page.keyboard.press("r");
    await expect.poll(() => recording(page)).toBe(false);
    await page.keyboard.press("r");
    await expect.poll(() => recording(page), { timeout: 5_000 }).toBe(true);
    expect(await count(page, "mic_start_recording")).toBe(2);
  });
});

for (const [key, button] of [["r", record], ["l", monitor]] as const) {
  test(`Escape during the choice of a mic cancels what ${key.toUpperCase()} started`, async ({ page }) => {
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

const newLive = (page: Page) => page.getByRole("button", { name: "New live recording" });
const LISTS = "mic_list_devices";

for (const [name, presses, button] of [
  ["Record", (page: Page) => page.keyboard.press("r"), record],
  ["Monitor", (page: Page) => page.keyboard.press("l"), monitor],
  ["\"New live recording\"", (page: Page) => newLive(page).click(), newLive],
] as const) {
  test(`${name} opens the mic that was chosen last, also while the app reads what the first one can do`, async ({ page }) => {
    await opensApp(page);
    await presses(page);
    await expect(systemDefault(page)).toBeVisible();
    await holds(page, LISTS);
    await systemDefault(page).click();
    await waits(page, LISTS);
    await expect(button(page)).toHaveAttribute("aria-busy", busy);
    await page.locator(".mic-options-btn").click();
    await page.locator(".mic-menu .mic-chooser-device-name", { hasText: /^Bat USB mic$/ }).click();
    await letsGo(page, LISTS);
    if (name === "Record") await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
    else if (name === "Monitor") await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    else await expect(entries(page)).toHaveCount(1);
    await page.waitForTimeout(500);
    expect(await count(page, "mic_open")).toBe(0);
    expect(await count(page, "plugin:usb-audio|openUsbDevice")).toBe(1);
    await expect(entries(page)).toHaveCount(1);
    await expect(button(page)).not.toHaveAttribute("aria-busy", busy);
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

for (const [name, pauses] of [
  ["Space", (page: Page) => page.keyboard.press("Space")],
  ["Stop", (page: Page) => stop(page).click()],
] as const) {
  test(`${name} ends the playback of a file, not the recording that waits to start`, async ({ page }) => {
    await opensApp(page);
    await choosesMic(page);
    await savesSlowly(page);
    await page.keyboard.press("r");
    await expect(record(page)).toHaveAttribute("aria-busy", busy);
    await opensFile(page, 20);
    // Space plays it too.
    await page.keyboard.press("Space");
    await expect.poll(() => playing(page)).toBe(true);
    await expect(stop(page)).toHaveAttribute("title", "Stop, and go back to where playback started");
    await pauses(page);
    await expect.poll(() => playing(page)).toBe(false);
    await expect(record(page)).toHaveAttribute("aria-busy", busy);
    await saveEnds(page);
    await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
  });
}

test("the Stop button says what it cancels", async ({ page }) => {
  await opensApp(page, { mic_open: 2_000 });
  await choosesMic(page);
  await page.keyboard.press("l");
  await expect(stop(page)).toHaveAttribute("title", "Cancel monitoring (Space)");
  await page.keyboard.press("r");
  await expect(stop(page)).toHaveAttribute("title", "Cancel recording (Space)");
  await page.keyboard.press("Space");
  await expect(stop(page)).toHaveAttribute("title", "Cancel monitoring (Space)");
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  await expect(stop(page)).toHaveAttribute("title", "Stop monitoring (Space)");
  expect(await recording(page)).toBe(false);
});

for (const second of ["Space", "l", "Escape"]) {
  test(`Space, then ${second}, while a recording starts turns Monitor off too`, async ({ page }) => {
    await opensApp(page);
    await choosesMic(page);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await page.evaluate(() => { (window as any).__slow.mic_start_recording = 1_000; });
    await page.keyboard.press("r");
    await expect(record(page)).toHaveAttribute("aria-busy", busy);
    await page.waitForTimeout(200);
    await page.keyboard.press("Space");
    await page.keyboard.press(second);
    await expect.poll(() => count(page, "stop_recording"), { timeout: 5_000 }).toBe(1);
    await page.waitForTimeout(1_500);
    expect(await recording(page)).toBe(false);
    expect(await listening(page)).toBe(false);
    expect(await page.evaluate(() => (window as any).__open.cpal)).toBe(false);
    await expect(entries(page)).toHaveCount(1);
    await expect(page.locator(".status-toast", { hasText: /failed|not open/i })).toHaveCount(0);
  });
}

test("Record pressed again after it was cancelled makes a recording", async ({ page }) => {
  await opensApp(page);
  await choosesMic(page);
  await page.keyboard.press("l");
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  await page.evaluate(() => { (window as any).__slow.mic_start_recording = 1_000; });
  await page.keyboard.press("r");
  await page.waitForTimeout(200);
  await page.keyboard.press("Space");
  await page.keyboard.press("r");
  await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
  await page.waitForTimeout(1_500);
  expect(await recording(page)).toBe(true);
  expect(await count(page, "stop_recording")).toBe(0);
});

test("Monitor still starts after the choice of a mic when only the recording is cancelled", async ({ page }) => {
  await opensApp(page, { mic_list_devices: 1_000, mic_open: 1_500 });
  await page.keyboard.press("l");
  await systemDefault(page).click();
  await expect(monitor(page)).toHaveAttribute("aria-busy", busy);
  await page.keyboard.press("r");
  await expect(record(page)).toHaveAttribute("aria-busy", busy);
  await page.keyboard.press("Space");
  await expect(record(page)).not.toHaveAttribute("aria-busy", busy);
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  await page.waitForTimeout(500);
  expect(await recording(page)).toBe(false);
  expect(await count(page, "mic_start_recording")).toBe(0);
});

test("Escape cancels a start for which a second mic was chosen", async ({ page }) => {
  await opensApp(page);
  await page.keyboard.press("r");
  await expect(systemDefault(page)).toBeVisible();
  await holds(page, LISTS);
  await systemDefault(page).click();
  await waits(page, LISTS);
  await page.locator(".mic-options-btn").click();
  await page.locator(".mic-menu .mic-chooser-device-name", { hasText: /^Bat USB mic$/ }).click();
  await page.keyboard.press("Escape");
  await expect(page.locator(".mic-menu")).toHaveCount(0);
  await expect(record(page)).toHaveAttribute("aria-busy", busy);
  await page.keyboard.press("Escape");
  await expect(record(page)).not.toHaveAttribute("aria-busy", busy);
  await letsGo(page, LISTS);
  await page.waitForTimeout(1_500);
  expect(await recording(page)).toBe(false);
  expect(await count(page, "plugin:usb-audio|openUsbDevice")).toBe(0);
});

test("Monitor turned off stays off when the app has read what its first mic can do", async ({ page }) => {
  await opensApp(page);
  await page.keyboard.press("l");
  await expect(systemDefault(page)).toBeVisible();
  await holds(page, LISTS);
  await systemDefault(page).click();
  await waits(page, LISTS);
  await page.keyboard.press("l");
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  await page.keyboard.press("l");
  await expect.poll(() => listening(page)).toBe(false);
  await letsGo(page, LISTS);
  await page.waitForTimeout(1_500);
  expect(await listening(page)).toBe(false);
  await expect(monitor(page)).not.toHaveAttribute("aria-busy", busy);
});

/** Chooses "Max bit depth" in the Mic menu. */
async function choosesDepth(page: Page, bits: string) {
  await page.locator(".mic-options-btn").click();
  await page.locator("select", { has: page.locator('option[value="24"]') }).selectOption(bits);
  await page.keyboard.press("Escape");
}

test.describe("the mic's format changed while Monitor is on", () => {
  test("the live view has the mic's new sample rate", async ({ page }) => {
    await opensApp(page);
    await page.evaluate(() => { (window as any).__rates = [44_100, 48_000]; });
    await choosesMic(page);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await expect.poll(async () => (await snap(page)).sampleRate).toBe(48_000);
    await page.locator(".mic-options-btn").click();
    await page.locator("select", { has: page.locator('option[value="44100"]') }).selectOption("44100");
    await page.keyboard.press("Escape");
    await expect.poll(() => count(page, "mic_open"), { timeout: 15_000 }).toBe(2);
    await expect.poll(() => listening(page)).toBe(true);
    await expect.poll(async () => (await snap(page)).sampleRate).toBe(44_100);
    await expect.poll(async () => (await snap(page)).displayFreqHi).toBe(22_050);
    await expect(entries(page)).toHaveCount(1);
  });

  test("another file that is open stays open", async ({ page }) => {
    await opensApp(page);
    await choosesMic(page);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await opensFile(page, 20).catch(() => {});
    await expect.poll(async () => (await snap(page)).currentFile).toBe("other.wav");
    const before = await snap(page);
    await choosesDepth(page, "16");
    await expect.poll(() => count(page, "mic_open"), { timeout: 15_000 }).toBe(2);
    await expect.poll(() => listening(page)).toBe(true);
    await page.waitForTimeout(500);
    const after = await snap(page);
    for (const key of ["currentFile", "zoom", "scrollOffset"]) expect(after[key]).toEqual(before[key]);
  });

  test("a second change while the mic opens again is used too", async ({ page }) => {
    await opensApp(page);
    await choosesMic(page);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await holds(page, "mic_open");
    await choosesDepth(page, "16");
    await waits(page, "mic_open");
    await choosesDepth(page, "24");
    await letsGo(page, "mic_open");
    await expect.poll(() => count(page, "mic_open"), { timeout: 15_000 }).toBe(3);
    await expect.poll(() => listening(page)).toBe(true);
  });
});

test.describe("Monitor was on before a recording", () => {
  const open = async (page: Page) => (await snap(page)).currentFile as string;

  /** Monitor is on, then Record is pressed and a recording is made. */
  async function recordsFromMonitor(page: Page) {
    await opensApp(page);
    await choosesMic(page);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(500);
    await page.keyboard.press("r");
    await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
    // The speakers are silent, so that the mic does not record them.
    expect(await listening(page)).toBe(false);
    await page.waitForTimeout(500);
  }

  /** PASS becomes a fixed band, in kHz. */
  async function choosesPass(page: Page, low: number, high: number) {
    await page.locator(".pass-switch .switch-btn-value").click();
    await page.getByRole("radio", { name: /^Fixed band/ }).click();
    for (const [edge, khz] of [["low", low], ["high", high]]) {
      await page.locator(`#pass-${edge}`).fill(String(khz));
      await page.keyboard.press("Enter");
    }
    await page.keyboard.press("Escape");
  }

  /** PASS and HFR, with HFR off and then on. */
  async function soundSettings(page: Page) {
    const all = [];
    for (const on of [false, true]) {
      await page.locator(".hfr-switch .switch-btn-top").click();
      await expect.poll(async () => (await snap(page)).hfrOn).toBe(on);
      const s = await snap(page);
      all.push([s.passBandLo, s.passBandHi, s.hfrOn, Math.round(s.hfrBandLo), Math.round(s.hfrBandHi)]);
    }
    return all;
  }

  for (const [name, stops] of [["R", (page: Page) => page.keyboard.press("r")], ...WAYS.slice(1)] as const) {
    test(`it goes on after ${name} ends the recording, and the mic stays open`, async ({ page }) => {
      await recordsFromMonitor(page);
      const opened = await count(page, "mic_open");
      await stops(page);
      await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
      await page.waitForTimeout(1_000);
      expect(await listening(page)).toBe(true);
      expect(await recording(page)).toBe(false);
      await expect(monitor(page)).not.toHaveAttribute("aria-busy", busy);
      await expect(entries(page)).toHaveCount(2);
      await expect(entries(page).filter({ hasText: "batcap_" })).toHaveCount(1);
      expect(await open(page)).toContain("Live mic");
      expect(await count(page, "mic_open")).toBe(opened);
      expect(await page.evaluate(() => (window as any).__open.cpal)).toBe(true);
      // Another Stop turns Monitor off.
      await stop(page).click();
      await expect.poll(() => listening(page)).toBe(false);
    });
  }

  test("it stays off when Escape ends the recording", async ({ page }) => {
    await recordsFromMonitor(page);
    await page.keyboard.press("Escape");
    await expect.poll(() => count(page, "stop_recording")).toBe(1);
    await page.waitForTimeout(1_000);
    expect(await listening(page)).toBe(false);
    expect(await page.evaluate(() => (window as any).__open.cpal)).toBe(false);
  });

  test("it stays off when Monitor was turned on and off during the recording", async ({ page }) => {
    await recordsFromMonitor(page);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(true);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(false);
    await page.keyboard.press("r");
    await expect.poll(() => count(page, "stop_recording")).toBe(1);
    await page.waitForTimeout(1_000);
    expect(await listening(page)).toBe(false);
  });

  for (const [name, cancels] of [WAYS[0], WAYS[2]]) {
    test(`${name} during the save keeps it off`, async ({ page }) => {
      await recordsFromMonitor(page);
      await page.evaluate(() => {
        const w = window as any;
        w.__saveEnds = new Promise<void>((r) => { w.__endSave = r; });
      });
      await page.keyboard.press("r");
      await expect.poll(() => recording(page)).toBe(false);
      await expect(monitor(page)).toHaveAttribute("aria-busy", busy);
      await cancels(page);
      await expect(monitor(page)).not.toHaveAttribute("aria-busy", busy);
      await saveEnds(page);
      await page.waitForTimeout(1_500);
      expect(await listening(page)).toBe(false);
      expect(await page.evaluate(() => (window as any).__open.cpal)).toBe(false);
      await expect(entries(page).filter({ hasText: "batcap_" })).toHaveCount(1);
    });
  }

  test("it goes on behind another file that is open at the stop", async ({ page }) => {
    await recordsFromMonitor(page);
    await opensFile(page, 20).catch(() => {});
    await entries(page).filter({ hasText: "other.wav" }).click();
    await expect.poll(() => open(page)).toBe("other.wav");
    const zoom = (await snap(page)).zoom;
    await page.keyboard.press("r");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(1_000);
    expect(await open(page)).toBe("other.wav");
    expect((await snap(page)).zoom).toBe(zoom);
    // Its live view is there when it is opened.
    await entries(page).filter({ hasText: "Live mic" }).click();
    await expect.poll(() => open(page)).toContain("Live mic");
    await expect.poll(async () => (await snap(page)).liveViewShown).toBe(true);
    await expect.poll(async () => (await snap(page)).liveDataCols, { timeout: 15_000 }).toBeGreaterThan(0);
    expect((await snap(page)).following).toBe(true);
  });

  test("closing the recording while it is made turns Monitor off", async ({ page }) => {
    await recordsFromMonitor(page);
    await entries(page).filter({ hasText: "batcap_" }).locator(".file-item-close").click();
    const deletes = page.getByRole("button", { name: "Close and delete" });
    await deletes.or(page.locator(".file-closed")).first().waitFor();
    if (await deletes.isVisible()) await deletes.click();
    await expect.poll(() => recording(page)).toBe(false);
    await page.waitForTimeout(1_500);
    expect(await listening(page)).toBe(false);
    expect(await page.evaluate(() => (window as any).__open.cpal)).toBe(false);
  });

  test("a file played during the save goes on, and Monitor stays off", async ({ page }) => {
    await recordsFromMonitor(page);
    await opensFile(page, 20).catch(() => {});
    await page.evaluate(() => {
      const w = window as any;
      w.__saveEnds = new Promise<void>((r) => { w.__endSave = r; });
    });
    await page.keyboard.press("r");
    await expect.poll(() => recording(page)).toBe(false);
    await entries(page).filter({ hasText: "other.wav" }).click();
    await page.locator(".play-main-btn").click();
    await expect.poll(() => playing(page)).toBe(true);
    await expect(monitor(page)).not.toHaveAttribute("aria-busy", busy);
    await saveEnds(page);
    await page.waitForTimeout(1_500);
    expect(await playing(page)).toBe(true);
    expect(await listening(page)).toBe(false);
    await expect.poll(() => page.evaluate(() => (window as any).__open.cpal)).toBe(false);
  });

  test("the filters and the HFR band stay as they were", async ({ page }) => {
    await opensApp(page);
    await choosesMic(page);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    // A fixed band for PASS, and then HFR on with a band of its own, which PASS follows.
    await choosesPass(page, 4, 15);
    const gutter = (await page.locator(".band-gutter").first().boundingBox())!;
    const x = gutter.x + gutter.width / 2;
    await page.mouse.move(x, gutter.y + gutter.height * 0.7);
    await page.mouse.down();
    await page.mouse.move(x, gutter.y + gutter.height * 0.3, { steps: 5 });
    await page.mouse.up();
    const set = await soundSettings(page);
    expect(set[1].slice(2)).toEqual([true, expect.any(Number), expect.any(Number)]);
    expect(await listening(page)).toBe(true);
    await page.keyboard.press("r");
    await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(500);
    await page.keyboard.press("r");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await expect.poll(() => open(page)).toContain("Live mic");
    await page.waitForTimeout(500);
    expect(await soundSettings(page)).toEqual(set);
  });

  test("the HFR band of a species chosen in the Bat book stays", async ({ page }) => {
    await opensApp(page);
    await choosesMic(page);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await page.locator(".bat-book-switch .switch-btn-value").click();
    await page.locator(".bb-search").fill("tadarida teniotis");
    await page.locator(".bb-row", { hasText: "Free-tailed" }).first().click();
    await expect.poll(async () => (await snap(page)).hfrOn).toBe(true);
    const band = async () => {
      const s = await snap(page);
      return [s.hfrBandLo, s.hfrBandHi];
    };
    const chosen = await band();
    expect(chosen[0]).toBeGreaterThan(5_000);
    expect(chosen[1]).toBeLessThan(23_000);
    for (const _ of [1, 2]) {
      await page.keyboard.press("r");
      await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
      await page.waitForTimeout(500);
      await page.keyboard.press("r");
      await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
      await expect.poll(() => open(page)).toContain("Live mic");
      await page.waitForTimeout(500);
      expect(await band()).toEqual(chosen);
    }
  });

  test("a PASS band chosen during the save stays when Monitor starts", async ({ page }) => {
    await recordsFromMonitor(page);
    await page.evaluate(() => {
      const w = window as any;
      w.__saveEnds = new Promise<void>((r) => { w.__endSave = r; });
    });
    await page.keyboard.press("r");
    await expect.poll(() => recording(page)).toBe(false);
    await choosesPass(page, 5, 11);
    await saveEnds(page);
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await expect.poll(() => open(page)).toContain("Live mic");
    await page.waitForTimeout(500);
    const s = await snap(page);
    expect([s.passBandLo, s.passBandHi]).toEqual([5_000, 11_000]);
  });

  test("the recording keeps the frequency range that it was shown with", async ({ page }) => {
    await recordsFromMonitor(page);
    await page.locator(".view-radio-group .mode-radio-btn").first().click();
    await page.locator("select", { has: page.locator('option[value="8k"]') }).selectOption("8k");
    await page.keyboard.press("Escape");
    await expect.poll(async () => (await snap(page)).displayFreqHi).toBe(8_000);
    expect(await recording(page)).toBe(true);
    await page.keyboard.press("r");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await expect.poll(() => open(page)).toContain("Live mic");
    expect((await snap(page)).displayFreqHi).toBeGreaterThan(20_000);
    await entries(page).filter({ hasText: "batcap_" }).click();
    await expect.poll(async () => (await snap(page)).displayFreqHi).toBe(8_000);
  });

  test("a \"To memory\" recording is offered for saving while Monitor goes on", async ({ page }, info) => {
    await opensApp(page);
    await choosesMic(page);
    await page.locator(".record-to-btn").first().click();
    await page.getByRole("button", { name: "To memory", exact: true }).click();
    await page.keyboard.press("Escape");
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await page.keyboard.press("r");
    await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(700);
    const banner = page.locator(".unsaved-banner");
    await expect(banner).toHaveCount(0);
    await page.keyboard.press("r");
    await expect.poll(() => open(page)).toContain("Live mic");
    await expect(banner).toHaveText("Unsaved recording. Click to save");
    await page.screenshot({ path: info.outputPath("offered.png") });
    await banner.click();
    await expect.poll(() => page.evaluate(() => (window as any).__saved.length)).toBe(1);
    await expect(banner).toHaveCount(0);
    expect(await listening(page)).toBe(true);
  });

  test("a changed \"Max bit depth\" is used when Monitor starts again after the recording", async ({ page }) => {
    await recordsFromMonitor(page);
    const opened = await count(page, "mic_open");
    await choosesDepth(page, "16");
    expect(await count(page, "mic_open")).toBe(opened);
    // Escape closed the menu only.
    expect(await recording(page)).toBe(true);
    await page.keyboard.press("r");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await expect.poll(() => count(page, "mic_open")).toBe(opened + 1);
  });

  test("so is one that was changed while Monitor was on during the recording", async ({ page }) => {
    await recordsFromMonitor(page);
    const opened = await count(page, "mic_open");
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(true);
    await choosesDepth(page, "16");
    await page.keyboard.press("r");
    await expect.poll(() => count(page, "mic_open"), { timeout: 15_000 }).toBe(opened + 1);
    await expect.poll(() => listening(page)).toBe(true);
    await expect.poll(async () => (await snap(page)).liveDataCols, { timeout: 15_000 }).toBeGreaterThan(0);
  });

  test("a recording that was made without Monitor leaves it off", async ({ page }) => {
    await opensApp(page);
    await choosesMic(page);
    await page.keyboard.press("r");
    await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(500);
    await page.keyboard.press("r");
    await expect.poll(() => count(page, "stop_recording")).toBe(1);
    await page.waitForTimeout(1_000);
    expect(await listening(page)).toBe(false);
    expect(await page.evaluate(() => (window as any).__open.cpal)).toBe(false);
  });
});

test("Monitor turned off before the mic has answered leaves no entry", async ({ page }) => {
  await opensApp(page);
  await choosesMic(page);
  await holds(page, "mic_set_listening");
  await page.keyboard.press("l");
  await waits(page, "mic_set_listening");
  await page.keyboard.press("l");
  await expect.poll(() => listening(page)).toBe(false);
  await letsGo(page, "mic_set_listening");
  await page.waitForTimeout(1_000);
  await expect(entries(page)).toHaveCount(0);
  // The next press works.
  await page.keyboard.press("l");
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  await expect(entries(page)).toHaveCount(1);
});

test("the note about the save no longer says that a recording waits, after it was cancelled", async ({ page }) => {
  await opensApp(page);
  await choosesMic(page);
  await page.keyboard.press("r");
  await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
  // Monitor stays on during the save.
  await page.keyboard.press("l");
  await expect.poll(() => listening(page)).toBe(true);
  await page.waitForTimeout(300);
  await page.evaluate(() => {
    const w = window as any;
    w.__saveEnds = new Promise<void>((r) => { w.__endSave = r; });
  });
  await page.keyboard.press("r");
  await expect.poll(() => recording(page)).toBe(false);
  await page.keyboard.press("r");
  const waits = page.getByText("Saving previous recording first");
  await expect(waits).toBeVisible({ timeout: 5_000 });
  await page.keyboard.press("Space");
  await expect(waits).toHaveCount(0);
  expect(await listening(page)).toBe(true);
  await saveEnds(page);
  await page.waitForTimeout(1_000);
  expect(await recording(page)).toBe(false);
  expect(await listening(page)).toBe(true);
});

test("Monitor turned off during the save after \"Monitor only\" stays off", async ({ page }) => {
  await opensApp(page);
  await choosesMic(page);
  await page.keyboard.press("r");
  await expect.poll(() => recording(page), { timeout: 15_000 }).toBe(true);
  await page.keyboard.press("l");
  await expect.poll(() => listening(page)).toBe(true);
  await page.waitForTimeout(300);
  await page.evaluate(() => {
    const w = window as any;
    w.__saveEnds = new Promise<void>((r) => { w.__endSave = r; });
  });
  await page.locator(".record-to-btn").first().click();
  await page.getByRole("button", { name: /^Monitor only/ }).click();
  await expect.poll(() => recording(page)).toBe(false);
  expect(await listening(page)).toBe(true);
  // Not with Escape, which stops everything.
  await page.keyboard.press("l");
  await expect.poll(() => listening(page)).toBe(false);
  await expect(monitor(page)).not.toHaveAttribute("aria-busy", busy);
  await saveEnds(page);
  await page.waitForTimeout(1_500);
  expect(await listening(page)).toBe(false);
  expect(await page.evaluate(() => (window as any).__open.cpal)).toBe(false);
});

test("a cancelled recording keeps its own entry when Monitor was pressed after it", async ({ page }) => {
  await opensApp(page);
  await choosesMic(page);
  // The mic stays open after Monitor.
  await page.keyboard.press("l");
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  await page.keyboard.press("l");
  await expect.poll(() => listening(page)).toBe(false);
  await page.evaluate(() => { (window as any).__slow.mic_start_recording = 1_000; });
  await page.keyboard.press("r");
  await page.waitForTimeout(200);
  await page.keyboard.press("l");
  await page.waitForTimeout(100);
  await page.keyboard.press("Space");
  await expect.poll(() => count(page, "stop_recording"), { timeout: 5_000 }).toBe(1);
  await page.waitForTimeout(1_500);
  expect(await recording(page)).toBe(false);
  // Monitor is on, in a row of its own.
  expect(await listening(page)).toBe(true);
  expect((await snap(page)).liveViewShown).toBe(true);
  await expect(entries(page)).toHaveCount(2);
  await expect(entries(page).filter({ hasText: "Live mic" })).toHaveCount(1);
  // The sound of the stand-in's recordings is 1 s long.
  await expect(entries(page).filter({ hasText: "batcap_" })).toContainText("1.0s");
});

test("Stop cancels a recording that starts after Rewind was pressed", async ({ page }) => {
  await opensApp(page);
  await choosesMic(page);
  await opensFile(page, 20);
  await page.locator(".rewind-btn").click();
  await page.evaluate(() => { (window as any).__slow.mic_open = 1_500; });
  await page.keyboard.press("r");
  await expect(stop(page)).toHaveAttribute("title", "Cancel recording");
  await stop(page).click();
  await expect(record(page)).not.toHaveAttribute("aria-busy", busy);
  await page.waitForTimeout(2_500);
  expect(await recording(page)).toBe(false);
  expect(await count(page, "mic_start_recording")).toBe(0);
});

test("Monitor turned off during the save of a cancelled recording stays off", async ({ page }) => {
  await opensApp(page);
  await choosesMic(page);
  await page.keyboard.press("l");
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  await page.keyboard.press("l");
  await expect.poll(() => listening(page)).toBe(false);
  await page.evaluate(() => {
    const w = window as any;
    w.__slow.mic_start_recording = 1_000;
    w.__saveEnds = new Promise<void>((r) => { w.__endSave = r; });
  });
  await page.keyboard.press("r");
  await page.waitForTimeout(200);
  await page.keyboard.press("l");
  await page.waitForTimeout(100);
  await page.keyboard.press("Space");
  await expect.poll(() => count(page, "stop_recording"), { timeout: 5_000 }).toBe(1);
  await expect.poll(() => listening(page)).toBe(true);
  await page.keyboard.press("l");
  await expect.poll(() => listening(page)).toBe(false);
  await saveEnds(page);
  await page.waitForTimeout(1_500);
  expect(await listening(page)).toBe(false);
  expect(await page.evaluate(() => (window as any).__open.cpal)).toBe(false);
  // The next press works.
  await page.keyboard.press("l");
  await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
  expect(await page.evaluate(() => (window as any).__open.cpal)).toBe(true);
});
