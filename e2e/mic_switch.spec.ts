import { test, expect, type Page } from "@playwright/test";
import { resolve } from "node:path";
import { closeAndDelete, closed, pressesUndo, undoTime } from "./close_file";
import { RATE, stubApp, systemDefault } from "./native_app";
import { starts, storeModels, V3_BYTES, V3_CLASSES, V3_FILE } from "./fake_classifier";

/**
 * Changing the mic while one is open, opening or closing (src/audio/microphone.rs
 * `stopped` and `set_strategy`, src/audio/mic_backend/turns.rs `queue_turn`).
 *
 * The app tests run with a fake `__TAURI_INTERNALS__` that keeps which mic is
 * open, as the native side does: closing takes `__closeDelay` ms and then closes
 * whatever is open, and only an open mic gives audio. The web tests record the
 * streams that the page got from `getUserMedia`.
 */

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
  await page.locator(".mic-menu .mic-chooser-device-name", { hasText: new RegExp(`^${name}`) }).first().click();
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

type Times = { timeStart: number; timeEnd: number };
type LiveSnap = Snap & {
  liveViewShown: boolean;
  liveDataCols: number;
  liveRingBase: number;
  liveRingSamples: number;
  scrollOffset: number;
  visibleTime: number;
  selection: Times | null;
  regions?: Times[];
};
const liveSnap = (page: Page) => snap(page) as Promise<LiveSnap>;
const mainCanvas = (page: Page) => page.locator(".main-view .chart-stage > canvas");

/** Drags a selection over the main view from `a` to `b` (parts of the sound
 * in view: the live sound, or the open file's) and makes it an annotation.
 * `top` and `bottom` are parts of the view's height: a drag that starts on a
 * handle of an earlier annotation resizes that one, so a second annotation at
 * about the same time needs other heights. Gives the selection's times. */
async function annotates(
  page: Page, a: number, b: number, top = 0.3, bottom = 0.6, types = async () => {},
): Promise<Times> {
  const box = (await mainCanvas(page).boundingBox())!;
  const view = await liveSnap(page);
  const length = view.liveViewShown ? view.liveTotalTime : view.duration;
  const end = Math.min(view.scrollOffset + view.visibleTime, length);
  const x = (part: number) => box.x + (box.width * part * (end - view.scrollOffset)) / view.visibleTime;
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  await page.mouse.move(x(a), box.y + box.height * top);
  await page.mouse.down();
  await page.mouse.move(x(b), box.y + box.height * bottom, { steps: 5 });
  await page.mouse.up();
  const sel = (await liveSnap(page)).selection;
  expect(sel).not.toBeNull();
  const regions = (await liveSnap(page)).regions?.length ?? 0;
  await page.locator('.canvas-overflow-btn[title="Selection options"]').click();
  await page.locator(".canvas-overflow-item", { hasText: /^Annotate (Region|Segment)$/ }).click();
  await types();
  await page.keyboard.press("Enter");
  await expect.poll(async () => (await liveSnap(page)).regions?.length ?? 0).toBe(regions + 1);
  return sel!;
}

/** The part of the main view's pixels that are not dark. */
const litPart = (page: Page) =>
  page.evaluate(() => {
    const c = document.querySelector(".main-view .chart-stage > canvas") as HTMLCanvasElement;
    const d = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
    let lit = 0;
    for (let i = 0; i < d.length; i += 4) if (d[i] + d[i + 1] + d[i + 2] > 150) lit++;
    return lit / (d.length / 4);
  });

/** `t` (live view seconds) in a file that starts at `origin` and lasts `length`. */
const inFile = (t: number, origin: number, length: number) => Math.min(Math.max(t - origin, 0), length);

/** The regions of the open file, sorted by start. */
const regionsOf = async (page: Page) =>
  ((await liveSnap(page)).regions ?? []).map((r) => [r.timeStart, r.timeEnd]).sort((x, y) => x[0] - y[0]);

/** Checks `got` against `want`, pairs of times, to a microsecond. */
function sameTimes(got: number[][], want: number[][]) {
  expect(got.length).toBe(want.length);
  got.forEach((pair, i) => {
    expect(pair[0]).toBeCloseTo(want[i][0], 6);
    expect(pair[1]).toBeCloseTo(want[i][1], 6);
  });
}

type Sample = { shown: boolean; file: string | null; playing: boolean };

/** Notes on every animation frame whether the live view is shown, the open
 * file and whether it plays, until `stopsSampling`. */
const startsSampling = (page: Page) =>
  page.evaluate(() => {
    const w = window as any;
    w.__samples = [] as Sample[];
    w.__sampling = true;
    const tick = () => {
      if (!w.__sampling) return;
      const s = w.__oversample_test();
      w.__samples.push({ shown: s.liveViewShown, file: s.currentFile, playing: s.isPlaying });
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
const stopsSampling = (page: Page): Promise<Sample[]> =>
  page.evaluate(() => {
    const w = window as any;
    w.__sampling = false;
    return w.__samples;
  });

/** Saves a screenshot under `OVERSAMPLE_SHOTS`, when it is set. */
async function shot(page: Page, name: string) {
  const dir = process.env.OVERSAMPLE_SHOTS;
  if (dir) await page.screenshot({ path: `${dir}/${name}.png` });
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
  await stubApp(page);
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

  test("Ask, Monitor and the same USB mic again: it listens, though the mic was still closing", async ({ page }) => {
    await appWithMics(page);
    await usedUsb(page);
    await chooseInMenu(page, "Ask each time");
    await page.keyboard.press("l");
    await usbRow(page).click();
    await hearsAudio(page);
    expect(await open(page)).toEqual({ usb: true, cpal: false });
  });

  test("choosing another mic closes the one that is open", async ({ page }) => {
    await appWithMics(page);
    await usedUsb(page);
    await chooseInMenu(page, "Ask each time");
    await page.keyboard.press("l");
    await systemDefault(page).click();
    await hearsAudio(page);
    expect(await open(page)).toEqual({ usb: false, cpal: true });
  });

  test("System default, once chosen, is in the Mic button's tooltip and marked in its menu", async ({ page }) => {
    await appWithMics(page);
    const button = micMenu(page);
    await chooseInMenu(page, "Ask each time");
    await expect(button).toHaveAttribute("title", "Microphone: none chosen yet");
    await page.keyboard.press("l");
    await systemDefault(page).click();
    await hearsAudio(page);
    await expect(button).toHaveAttribute("title", "Microphone: System default");
    await micMenu(page).click();
    await expect(page.locator(".mic-menu .selected")).toHaveCount(1);
    await expect(page.locator(".mic-menu .selected")).toContainText("System default");
    await micMenu(page).click();
    // Ask forgets the choice.
    await chooseInMenu(page, "Ask each time");
    await expect(button).toHaveAttribute("title", "Microphone: none chosen yet");
  });

  test("None, chosen while a changed Channels setting opens the mic again, closes it", async ({ page }) => {
    await appWithMics(page);
    await page.keyboard.press("l");
    await systemDefault(page).click();
    await hearsAudio(page);
    await closesSlowly(page);
    await micMenu(page).click();
    await page
      .locator(".layer-panel-slider-row", { has: page.locator("label", { hasText: /^Channels$/ }) })
      .locator("select")
      .selectOption("stereo");
    await page.waitForTimeout(200);
    await page.locator(".mic-menu button", { hasText: /^No microphone$/ }).click();
    await page.waitForTimeout(3000);
    expect(await open(page)).toEqual({ usb: false, cpal: false });
    expect(await listening(page)).toBe(false);
  });

  test("Escape and Monitor straight after: the mic opens again", async ({ page }) => {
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
    await page.locator(".record-to-btn").first().click();
    await page.getByRole("button", { name: "To memory", exact: true }).click();
    await page.keyboard.press("Escape");
    await page.keyboard.press("r");
    await systemDefault(page).click();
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

  test("Monitor waits, and the recording gets a file of its own", async ({ page }) => {
    await stopsRecording(page, false);
    await page.keyboard.press("l");
    await hearsAudio(page);
    await expect(unsaved(page)).toHaveCount(1);
    await expect(page.locator(".file-item")).toHaveCount(2);
  });

  test("Monitor turned off stays off", async ({ page }) => {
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
  /** Presses × on the recording. One that is only in memory is deleted, so × asks. */
  async function closesRecording(page: Page, to: string) {
    await files(page).filter({ hasText: "batcap_" }).locator(".file-item-close").click();
    if (to === "To memory") await closeAndDelete(page);
  }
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
      await page.locator(".record-to-btn").first().click();
      await page.getByRole("button", { name: to, exact: true }).click();
      await page.keyboard.press("Escape");
    } else {
      await page.evaluate(() => { (window as any).__toFile = true; });
    }
    await page.keyboard.press("r");
    await systemDefault(page).click();
    await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(300);
  }

  /** The next save runs until `saveEnds`. */
  const savesSlowly = (page: Page) =>
    page.evaluate(() => {
      const w = window as any;
      w.__saveEnds = new Promise<void>((r, fail) => { w.__endSave = r; w.__failSave = fail; });
    });

  /** Stops the recording. Its save runs until `saveEnds`. */
  async function stops(page: Page) {
    await savesSlowly(page);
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
    test(`Monitor, pressed twice, waits for the whole save (${to})`, async ({ page }) => {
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

    test(`a Monitor that no longer waits leaves the recording its own file (${to})`, async ({ page }) => {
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
      await expect(files(page).filter({ hasText: "Live mic" })).toHaveCount(1);
      expect(await lengthOf(page, "batcap_")).toBeCloseTo(1, 2);
    });

    test(`a recording closed while it is being saved stays closed (${to})`, async ({ page }) => {
      await opensApp(page);
      await records(page, to);
      await opensFile(page, "other.wav");
      await stops(page);
      await closesRecording(page, to);
      await expect(files(page)).toHaveCount(1);
      await saveEnds(page);
      await page.waitForTimeout(1500);
      await expect(files(page)).toHaveCount(1);
      expect(await lengthOf(page, "other.wav")).toBeCloseTo(3, 2);
    });

    test(`× pressed again while the recording is stopping does nothing (${to})`, async ({ page }) => {
      await opensApp(page);
      await undoTime(page, 60_000);
      await records(page, to);
      await savesSlowly(page);
      await closesRecording(page, to);
      await expect.poll(async () => (await snap(page)).recording).toBe(false);
      await page.waitForTimeout(700);
      await files(page).locator(".file-item-close").click();
      await page.waitForTimeout(300);
      await expect(page.locator(".modal-dialog")).toHaveCount(0);
      await expect(closed(page)).toHaveCount(0);
      await saveEnds(page);
      await expect(closed(page)).toHaveCount(1);
      await pressesUndo(page);
      await page.waitForTimeout(1500);
      await expect(closed(page)).toHaveCount(0);
      await expect(files(page)).toHaveCount(1);
      await expect(files(page)).toHaveClass(/active/);
      expect((await snap(page)).duration).toBeCloseTo(1, 2);
    });

    test(`closing a recording that is running leaves the next file as it was (${to})`, async ({ page }) => {
      await opensApp(page);
      await records(page, to);
      await opensFile(page, "other.wav");
      await closesRecording(page, to);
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
      await closesRecording(page, to);
      await expect(files(page)).toHaveCount(1, { timeout: 10_000 });
      await expect(files(page)).toContainText("second.wav");
    });
  }

  /** Records with the USB mic for a second. */
  async function recordsWithUsb(page: Page) {
    await page.keyboard.press("r");
    await page.locator(".mic-chooser-device", { hasText: "Bat USB mic" }).click();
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
    await micMenu(page).click();
    await systemDefault(page).click();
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

  for (const to of ["To memory", "To file"] as const) test(`Analyse is off while a recording runs and until it is saved (${to})`, async ({ page }) => {
    await opensApp(page);
    await page.locator(".toolbar-sidebar-tab-right").click();
    const tabs = page.locator(".sidebar-tab-dropdown").last();
    await tabs.click();
    await page.locator(".sidebar-tab-option", { hasText: "Call detection" }).dispatchEvent("mousedown");
    await records(page, to);
    await page.locator(".cd-method-btn").click();
    await page.locator(".cd-method-opt .preset-main").getByText("Birds and bats", { exact: true }).click();
    const run = page.locator(".detection-primary-btn");
    await expect(run).toHaveText(/^Download models/);
    const isOff = async (why: string) => {
      await expect(run).toHaveAttribute("aria-disabled", "true");
      await expect(run).toHaveAttribute("title", why);
    };
    await isOff("Stop recording first.");
    await stops(page);
    await isOff("This recording is still being saved.");
    await saveEnds(page);
    await expect(run).not.toHaveAttribute("aria-disabled", "true", { timeout: 10_000 });
    expect((await snap(page)).duration).toBeCloseTo(1, 2);
  });

  test("a classifier that runs by itself waits until the recording is saved", async ({ page }) => {
    const asked = await storeModels(page, { analyse: true, waitMs: 0, tones: [4000, 9000], classes: V3_CLASSES }, []);
    await page.addInitScript((models) => { (window as any).__models = models; }, { [V3_FILE]: V3_BYTES });
    await opensApp(page);
    await page.locator(".toolbar-sidebar-tab-right").click();
    await page.locator(".sidebar-tab-dropdown").last().click();
    await page.locator(".sidebar-tab-option", { hasText: "Call detection" }).dispatchEvent("mousedown");
    await records(page, "To file");
    await page.locator(".cd-method-btn").click();
    await page.locator(".cd-method-opt .preset-main").getByText(/^BirdNET\+ V3/).click();
    await page.waitForTimeout(1000);
    expect(starts(asked)).toBe(0);
    await stops(page);
    await page.waitForTimeout(1000);
    expect(starts(asked)).toBe(0);
    await saveEnds(page);
    await expect(files(page).filter({ hasText: "batcap_saved.wav" })).toHaveCount(1, { timeout: 10_000 });
    await expect.poll(() => starts(asked), { timeout: 15_000 }).toBe(1);
  });

  test("results from the live sound are not kept for the recording made from it", async ({ page }) => {
    const asked = await storeModels(page, { analyse: true, waitMs: 0, tones: [4000, 9000], classes: V3_CLASSES }, []);
    await page.addInitScript((models) => { (window as any).__models = models; }, { [V3_FILE]: V3_BYTES });
    await opensApp(page);
    await page.locator(".toolbar-sidebar-tab-right").click();
    await page.locator(".sidebar-tab-dropdown").last().click();
    await page.locator(".sidebar-tab-option", { hasText: "Call detection" }).dispatchEvent("mousedown");
    await page.keyboard.press("l");
    await systemDefault(page).click();
    await hearsAudio(page);
    await page.locator(".cd-method-btn").click();
    await page.locator(".cd-method-opt .preset-main").getByText(/^BirdNET\+ V3/).click();
    const run = page.locator(".detection-primary-btn");
    await expect(run).toHaveText(/^Analyse/);
    await expect(run).toHaveAttribute("title", "Stop monitoring first.");
    await page.waitForTimeout(1000);
    expect(starts(asked)).toBe(0);
    // Record keeps the entry, and its file id.
    await page.evaluate(() => {
      const w = window as any;
      w.__toFile = true;
      w.__saveEnds = new Promise((r) => { w.__endSave = r; });
    });
    await page.keyboard.press("r");
    await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
    await expect(run).toHaveAttribute("title", "Stop recording first.");
    // Monitor stays off after it, so the recording stays the open file.
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(true);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(false);
    await stops(page);
    await saveEnds(page);
    await expect(files(page).filter({ hasText: "batcap_saved.wav" })).toHaveCount(1, { timeout: 10_000 });
    await expect.poll(() => starts(asked), { timeout: 15_000 }).toBe(1);
    expect(asked).not.toContain("cancel");
  });

  test("the reading of the recording opened before goes when a new live recording is opened", async ({ page }) => {
    await storeModels(page, { analyse: true, waitMs: 0, tones: [4000, 9000], classes: V3_CLASSES }, []);
    await page.addInitScript((models) => {
      const w = window as any;
      w.__models = models;
      w.__recovered = ["recovered_a.wav"];
    }, { [V3_FILE]: V3_BYTES });
    await opensApp(page);
    await expect(files(page)).toContainText("recovered_a.wav");
    await page.locator(".toolbar-sidebar-tab-right").click();
    await page.locator(".sidebar-tab-dropdown").last().click();
    await page.locator(".sidebar-tab-option", { hasText: "Call detection" }).dispatchEvent("mousedown");
    await page.locator(".cd-method-btn").click();
    await page.locator(".cd-method-opt .preset-main").getByText(/^BirdNET\+ V3/).click();
    const tab = page.locator(".sidebar-panel", { hasText: "At the play position" }).last();
    await expect(tab).toContainText("Emerald-chinned");
    await page.getByRole("button", { name: "New live recording" }).click();
    await systemDefault(page).click();
    await expect(files(page)).toHaveCount(2);
    await expect(tab).not.toContainText("Emerald-chinned");
  });

  test("a \"To memory\" recording is analysed once, when the app has all of its sound", async ({ page }) => {
    const asked = await storeModels(page, { analyse: true, waitMs: 0, tones: [4000, 9000], classes: V3_CLASSES }, []);
    await page.addInitScript((models) => { (window as any).__models = models; }, { [V3_FILE]: V3_BYTES });
    await opensApp(page);
    await page.locator(".toolbar-sidebar-tab-right").click();
    await page.locator(".sidebar-tab-dropdown").last().click();
    await page.locator(".sidebar-tab-option", { hasText: "Call detection" }).dispatchEvent("mousedown");
    await records(page, "To memory");
    await page.locator(".cd-method-btn").click();
    await page.locator(".cd-method-opt .preset-main").getByText(/^BirdNET\+ V3/).click();
    // Over 3 s, so that the part would have a window with results.
    await page.waitForTimeout(6000);
    await stops(page);
    // Until the app has fetched the samples, the entry has those that reached the
    // page during the recording. The classifier does not run on them, by itself
    // or with a click.
    const run = page.locator(".detection-primary-btn");
    await expect(run).toHaveAttribute("title", "This recording is still being saved.");
    await run.click({ force: true });
    await page.waitForTimeout(1000);
    expect(starts(asked)).toBe(0);
    await saveEnds(page);
    await expect.poll(() => starts(asked), { timeout: 15_000 }).toBe(1);
    await page.waitForTimeout(1000);
    expect(starts(asked)).toBe(1);
    expect(asked).not.toContain("cancel");
  });

  for (const to of ["To memory", "To file"] as const) test(`Export is off until the recording is saved (${to})`, async ({ page }) => {
    await opensApp(page);
    await page.locator(".toolbar-sidebar-tab-right").click();
    await page.locator(".sidebar-tab-dropdown").last().click();
    await page.locator(".sidebar-tab-option", { hasText: /^Export$/ }).dispatchEvent("mousedown");
    await records(page, to);
    const run = page.locator(".export-panel button", { hasText: /^Export .*\(\./ }).first();
    await expect(run).toHaveAttribute("title", "Stop recording first.");
    await stops(page);
    await expect(run).toHaveAttribute("title", "This recording is still being saved.");
    await saveEnds(page);
    await expect(run).not.toHaveAttribute("aria-disabled", "true", { timeout: 10_000 });
    expect((await snap(page)).duration).toBeCloseTo(1, 2);
  });

  test("a new live recording says that nothing is recorded yet", async ({ page }) => {
    await opensApp(page);
    await page.locator(".toolbar-sidebar-tab-right").click();
    await page.locator(".sidebar-tab-dropdown").last().click();
    await page.locator(".sidebar-tab-option", { hasText: "Data analysis" }).dispatchEvent("mousedown");
    await page.getByRole("button", { name: "New live recording" }).click();
    await systemDefault(page).click();
    await expect(page.locator(".part-bar")).toContainText("Nothing is recorded yet.");
  });

  test("Data analysis runs its tests again when the recording is saved", async ({ page }) => {
    await opensApp(page);
    await page.locator(".toolbar-sidebar-tab-right").click();
    await page.locator(".sidebar-tab-dropdown").last().click();
    await page.locator(".sidebar-tab-option", { hasText: "Data analysis" }).dispatchEvent("mousedown");
    await records(page, "To file");
    await stops(page);
    await expect(page.locator(".part-bar")).toContainText("This recording is still being saved.");
    await expect(page.locator(".part-bar")).not.toContainText("Nothing is recorded yet.");
    const results = page.locator(".data-analysis .da-row");
    await expect(results).toHaveCount(0);
    await saveEnds(page);
    // The saved file has 1 s at 48 kHz.
    await expect(page.locator(".data-analysis .analysis-stats")).toContainText("48,000", { timeout: 10_000 });
    await expect(results.locator(".da-label", { hasText: /^Peak$/ })).toHaveCount(1, { timeout: 10_000 });
  });

  test("a \"To memory\" recording can be played before the app has fetched it", async ({ page }) => {
    await opensApp(page);
    await records(page, "To memory");
    // The live view has sound, and so has the entry.
    await expect.poll(async () => (await snap(page)).liveTotalTime).toBeGreaterThan(0);
    await stops(page);
    await expect.poll(() => calls(page, "mic_take_recorded_samples")).toBe(1);
    // The entry can have as little as 0.1 s of sound, and playing that can end
    // before the test reads `isPlaying`. So the page notes `isPlaying` on every
    // frame.
    await startsSampling(page);
    await page.keyboard.press("Space");
    await expect
      .poll(() => page.evaluate(() => (window as any).__samples.some((s: { playing: boolean }) => s.playing)))
      .toBe(true);
    await stopsSampling(page);
    await expect(page.locator(".off-bubble.shown")).toHaveCount(0);
    await saveEnds(page);
    await expect(unsaved(page)).toHaveCount(1);
  });

  type Played = { playing: boolean; buffering: boolean; head: number; file: string | null; end: number | null };

  /** Notes on every animation frame what playback does, until `playbackNoted`. */
  const notesPlayback = (page: Page) =>
    page.evaluate(() => {
      const w = window as any;
      w.__played = [] as Played[];
      w.__noting = true;
      const tick = () => {
        if (!w.__noting) return;
        const s = w.__oversample_test();
        w.__played.push({
          playing: s.isPlaying,
          buffering: s.isBuffering,
          head: s.playheadTime,
          file: s.streamFile,
          end: s.lastStream?.endSecs ?? null,
        });
        requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    });
  const playbackNoted = (page: Page): Promise<Played[]> =>
    page.evaluate(() => {
      const w = window as any;
      w.__noting = false;
      return w.__played;
    });
  const buffering = async (page: Page) => ((await snap(page)) as Snap & { isBuffering: boolean }).isBuffering;
  /** The recorded length, by the native side's count, in seconds. */
  const recordedLength = (page: Page) => page.evaluate((rate) => (window as any).__wavFrames / rate, RATE);

  /** Records `seconds` of sound "To memory", stops, and waits until the app
   * asks for the samples, which it gets when `saveEnds`. On a busy computer
   * the mock mic takes longer than `seconds` to give that much sound. */
  async function stopsUnfetched(page: Page, seconds: number) {
    await page.evaluate(() => { (window as any).__exactWav = true; });
    await records(page, "To memory");
    await expect.poll(() => page.evaluate((rate) => {
      const w = window as any;
      const source = Object.keys(w.__recording).find((s) => w.__recording[s]);
      return source ? (w.__served[source] - w.__firstFrame) / rate : 0;
    }, RATE), { timeout: 30_000 }).toBeGreaterThanOrEqual(seconds);
    await stops(page);
    await expect.poll(() => calls(page, "mic_take_recorded_samples")).toBe(1);
  }

  for (const [when, late] of [["while it plays", false], ["after it has played what the app had", true]] as const) {
    test(`a "To memory" recording plays to its end when the app fetches it ${when}`, async ({ page }) => {
      await opensApp(page);
      await stopsUnfetched(page, 5);
      const length = await recordedLength(page);
      await notesPlayback(page);
      await page.keyboard.press("Space");
      await expect.poll(async () => (await snap(page)).isPlaying).toBe(true);
      if (late) {
        // It waits at the end of the sound that the app has.
        await expect.poll(() => buffering(page), { timeout: 15_000 }).toBe(true);
        await page.waitForTimeout(1000);
        expect(await buffering(page)).toBe(true);
      } else {
        await page.waitForTimeout(1500);
      }
      expect((await snap(page)).isPlaying).toBe(true);
      await saveEnds(page);
      await expect.poll(async () => (await snap(page)).isPlaying, { timeout: 20_000 }).toBe(false);
      const played = (await playbackNoted(page)).filter((p) => p.playing);
      const heads = played.map((p) => p.head);
      expect(Math.max(...heads)).toBeGreaterThan(length - 0.3);
      expect(played.at(-1)!.end).toBeCloseTo(length, 3);
      // It played once, from the start: the position never moved back.
      expect(heads[0]).toBeLessThan(0.5);
      heads.forEach((h, i) => expect(h).toBeGreaterThanOrEqual(heads[Math.max(i - 1, 0)]));
      expect((await snap(page)).duration).toBeCloseTo(length, 3);
      expect(await buffering(page)).toBe(false);
      await expect(unsaved(page)).toHaveCount(1);
    });
  }

  test("playback that waits for the rest of a recording ends when the app can't fetch it", async ({ page }) => {
    await opensApp(page);
    await stopsUnfetched(page, 1);
    await page.keyboard.press("Space");
    await expect.poll(() => buffering(page), { timeout: 15_000 }).toBe(true);
    // HFR on or off starts the sound again, and there is none left to play.
    await page.keyboard.press("h");
    await page.waitForTimeout(500);
    expect((await snap(page)).isPlaying).toBe(true);
    await page.evaluate(() => { (window as any).__failSave("No answer"); });
    await expect.poll(async () => (await snap(page)).isPlaying).toBe(false);
    expect(await buffering(page)).toBe(false);
  });

  /** What a recording is once the app could not fetch its samples: it has the
   * sound that reached the page, which lacks the last 0.5 s. */
  async function isKept(page: Page) {
    await expect(page.locator(".status-toast")).toHaveText(/^About 0\.[56] s of sound is missing from this recording\.$/);
    await expect(files(page)).toHaveCount(1);
    await expect(unsaved(page)).toHaveCount(1);
    await expect.poll(async () => (await liveSnap(page)).liveViewShown).toBe(false);
    const length = await recordedLength(page);
    const kept = (await snap(page)).duration;
    expect(kept).toBeGreaterThan(length - 0.65);
    expect(kept).toBeLessThan(length - 0.45);
    // Play plays all of it.
    await page.locator(".play-from-btn").first().click();
    await page.locator(".layer-panel button", { hasText: /^Start of recording/ }).click();
    await notesPlayback(page);
    await page.keyboard.press("Space");
    await expect.poll(async () => (await snap(page)).isPlaying).toBe(true);
    await expect.poll(async () => (await snap(page)).isPlaying, { timeout: 20_000 }).toBe(false);
    const heads = (await playbackNoted(page)).filter((p) => p.playing).map((p) => p.head);
    expect(Math.max(...heads)).toBeGreaterThan(kept - 0.3);
    expect(Math.max(...heads)).toBeLessThan(kept + 0.1);
  }
  const lacksTheEnd = (page: Page) =>
    page.evaluate((rate) => { (window as any).__unpulled = rate / 2; }, RATE);

  test("a recording that the app can't fetch is kept with the sound that the page has", async ({ page }) => {
    await opensApp(page);
    await lacksTheEnd(page);
    await stopsUnfetched(page, 2);
    await page.evaluate(() => { (window as any).__failSave("No answer"); });
    await isKept(page);
  });

  test("a recording made while listening, and not fetched, is kept from where it began", async ({ page }) => {
    await opensApp(page);
    await lacksTheEnd(page);
    await recordsFromListening(page, 3, "To memory");
    await recordsNow(page);
    await page.waitForTimeout(3000);
    const during = await annotates(page, 0.8, 0.9);
    await stops(page);
    await expect.poll(() => calls(page, "mic_take_recorded_samples")).toBe(1);
    // The native side answers, with no sound in the answer.
    await page.evaluate(() => { (window as any).__noSamples = true; });
    await saveEnds(page);
    await isKept(page);
    const { origin, length } = await savedPlace(page);
    expect(origin).toBeGreaterThan(1);
    sameTimes(await regionsOf(page), [[inFile(during.timeStart, origin, length), inFile(during.timeEnd, origin, length)]]);
  });

  test("a recording made after long listening plays from its own start before the app has fetched it", async ({ page }) => {
    test.setTimeout(90_000);
    await opensApp(page);
    await recordsFromListening(page, 14, "To memory");
    // The live buffer has dropped its oldest sound. On a busy computer that
    // takes longer than the 14 s.
    await expect.poll(async () => (await liveSnap(page)).liveRingBase, { timeout: 30_000 }).toBeGreaterThan(0);
    await recordsNow(page);
    await page.waitForTimeout(3000);
    await stops(page);
    await expect.poll(() => calls(page, "mic_take_recorded_samples")).toBe(1);
    const { origin, length } = await savedPlace(page);
    expect(origin).toBeGreaterThan(1);
    await page.locator(".play-from-btn").first().click();
    await page.locator(".layer-panel button", { hasText: /^Start of recording/ }).click();
    await notesPlayback(page);
    await page.keyboard.press("Space");
    await expect.poll(async () => (await snap(page)).isPlaying).toBe(true);
    await page.waitForTimeout(1000);
    const before = await page.evaluate(() => (window as any).__played.filter((p: Played) => p.playing));
    await saveEnds(page);
    await expect.poll(async () => (await snap(page)).isPlaying, { timeout: 20_000 }).toBe(false);
    // Until the save ends, times are those of the live view.
    expect(before[0].head).toBeGreaterThanOrEqual(origin - 0.01);
    expect(before[0].head).toBeLessThan(origin + 0.5);
    const after = (await playbackNoted(page)).filter((p) => p.playing).slice(before.length);
    const inRecording = after.filter((p) => p.head <= length).map((p) => p.head);
    expect(Math.max(...inRecording)).toBeGreaterThan(length - 0.3);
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
    await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
    await page.keyboard.press("r");
    await expect(files(page).filter({ hasText: "batcap_saved.wav" })).toHaveCount(1, { timeout: 10_000 });
  });

  test("Stop in Android's notification during a save: \"Monitor only\" does not start listening", async ({ page }) => {
    await opensApp(page);
    await records(page, "To file");
    await page.evaluate(() => {
      const w = window as any;
      w.__saveEnds = new Promise((r) => { w.__endSave = r; });
    });
    await page.locator(".record-to-btn").first().click();
    await page.getByRole("button", { name: /^Monitor only/ }).click();
    await expect.poll(async () => (await snap(page)).recording).toBe(false);
    await page.evaluate(() => { (window as any).__oversampleStopCapture(); });
    await saveEnds(page);
    await expect(files(page).filter({ hasText: "batcap_saved.wav" })).toHaveCount(1, { timeout: 10_000 });
    await page.waitForTimeout(1500);
    expect(await listening(page)).toBe(false);
    expect(await page.evaluate(() => (window as any).__open)).toEqual({ usb: false, cpal: false });
  });

  test("a USB mic unplugged while it listens: the mic is closed, and Monitor asks for one", async ({ page }) => {
    await appWithMics(page);
    await page.keyboard.press("l");
    await page.locator(".mic-chooser-device", { hasText: "Bat USB mic" }).click();
    await hearsAudio(page);
    await page.evaluate(() => (window as any).__listeners["usb-stream-error"]({ payload: "USB device disconnected" }));
    await expect.poll(() => listening(page)).toBe(false);
    await expect.poll(() => page.evaluate(() => (window as any).__open)).toEqual({ usb: false, cpal: false });
    await page.keyboard.press("l");
    await expect(page.locator(".mic-chooser-device").first()).toBeVisible();
    await systemDefault(page).click();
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

  /** Listens for `secs` seconds on the cpal mic, then records "To file" (or
   * "To memory") from the listening. The saved recording is as long as what
   * was recorded. */
  async function recordsFromListening(page: Page, secs: number, to: "To memory" | "To file") {
    await page.evaluate(() => { (window as any).__exactWav = true; });
    if (to === "To memory") {
      await page.locator(".record-to-btn").first().click();
      await page.getByRole("button", { name: to, exact: true }).click();
      await page.keyboard.press("Escape");
    } else {
      await page.evaluate(() => { (window as any).__toFile = true; });
    }
    await page.keyboard.press("l");
    await systemDefault(page).click();
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(secs * 1000);
  }

  /** Records, with Monitor off after it: the recording stays the open file. */
  async function recordsNow(page: Page) {
    await page.keyboard.press("r");
    await expect
      .poll(async () => (await snap(page)).recording, { timeout: 15_000 })
      .toBe(true);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(true);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(false);
  }

  /** Where the saved recording starts in the live view's seconds, and its
   * length, from the native side's count of frames. The mock queues no frame
   * before Listen, so the live view's first frame is frame 0. */
  const savedPlace = (page: Page) =>
    page.evaluate((rate) => {
      const w = window as any;
      return { origin: w.__firstFrame / rate, length: w.__wavFrames / rate };
    }, RATE);

  test("a \"To file\" recording shows its live picture while it is saved, and its annotations move to the file's times", async ({ page }) => {
    await opensApp(page);
    await recordsFromListening(page, 2, "To file");
    await recordsNow(page);
    await page.waitForTimeout(2500);
    const during = await annotates(page, 0.75, 0.85);
    await stops(page);
    // The live view stays, still, until the entry has the saved sound.
    await page.waitForTimeout(300);
    const first = await liveSnap(page);
    expect(first.liveViewShown).toBe(true);
    expect(first.liveDataCols).toBeGreaterThan(0);
    const lit = await litPart(page);
    expect(lit).toBeGreaterThan(0.001);
    await shot(page, "save-1440-during");
    await page.waitForTimeout(1000);
    const later = await liveSnap(page);
    expect(later.liveViewShown).toBe(true);
    expect(later.liveDataCols).toBe(first.liveDataCols);
    expect(later.liveTotalTime).toBe(first.liveTotalTime);
    expect(later.scrollOffset).toBe(first.scrollOffset);
    expect(await litPart(page)).toBeCloseTo(lit, 3);
    const saving = await annotates(page, 0.55, 0.65, 0.7, 0.85);
    await saveEnds(page);
    await expect(files(page).filter({ hasText: "batcap_saved.wav" })).toHaveCount(1, { timeout: 10_000 });
    await expect.poll(async () => (await liveSnap(page)).liveViewShown).toBe(false);
    const { origin, length } = await savedPlace(page);
    expect(origin).toBeGreaterThan(1.5);
    const want = [during, saving]
      .map((s) => [inFile(s.timeStart, origin, length), inFile(s.timeEnd, origin, length)])
      .sort((x, y) => x[0] - y[0]);
    await expect.poll(async () => (await regionsOf(page)).length).toBe(2);
    sameTimes(await regionsOf(page), want);
    await page.waitForTimeout(300);
    await shot(page, "save-1440-after");
    // The annotations read again with the file's hash do not bring back the
    // live view's times, and the saved set has the file's times.
    await page.waitForTimeout(2000);
    sameTimes(await regionsOf(page), want);
    const yaml: string = await page.evaluate(() => {
      const writes = (window as any).__annotationWrites as { key: string; yaml: string }[];
      return writes.filter((w) => w.yaml.includes("batcap_saved.wav")).at(-1)?.yaml ?? "";
    });
    const starts = [...yaml.matchAll(/time_start:\s*([-\d.e+]+)/g)].map((m) => Number(m[1])).sort((x, y) => x - y);
    expect(starts.length).toBe(2);
    starts.forEach((t, i) => expect(t).toBeCloseTo(want[i][0], 6));
  });

  test("the picture-in-picture boxes start again when the recording is saved", async ({ page }) => {
    await opensApp(page);
    // The mic hears long low whistles, and from the recording's start on short
    // high clicks. The entry has both until the recording is saved.
    await page.evaluate(() => {
      (window as any).__sound = (t: number) => {
        const [every, length, hz] = t < 0 ? [0.5, 0.2, 3000] : [0.25, 0.008, 18_000];
        const at = (((t % every) + every) % every) - 0.05;
        const noise = 0.002 * Math.sin(t * 91_234.567) * Math.cos(t * 43_758.545);
        if (at < 0 || at >= length) return noise;
        return noise + 0.5 * Math.min(1, at / 0.001, (length - at) / 0.001) * Math.sin(2 * Math.PI * hz * t);
      };
    });
    const names = ["pulse", "spectrum", "formants"];
    const box = (name: string) => page.locator(`.pip-box[data-pip="${name}"]`);
    const switchBoxes = async () => {
      await page.locator(".overlays-btn").click();
      for (const name of names) await page.locator(`[data-pip-row="${name}"] [role="switch"]`).click();
      await page.keyboard.press("Escape");
      // Nothing is pointed at in the spectrogram.
      await page.mouse.move(700, 5);
    };
    /** The time that each box shows, and the picture of the pulse, once they
     * stay the same. */
    const shown = async () => {
      const read = async () => ({
        times: await Promise.all(names.map((name) => box(name).locator(".pip-detail").innerText())),
        pulse: await box("pulse").locator("canvas").evaluate((c) => (c as HTMLCanvasElement).toDataURL()),
      });
      let now = await read();
      await expect
        .poll(async () => {
          const before = now;
          await page.waitForTimeout(800);
          now = await read();
          return now.times.every(Boolean) && JSON.stringify(now) === JSON.stringify(before);
        })
        .toBe(true);
      return now;
    };
    await recordsFromListening(page, 4, "To file");
    await switchBoxes();
    await recordsNow(page);
    // Long enough for the moment shown during the save to be in view after it.
    await page.waitForTimeout(6000);
    await stops(page);
    const during = await shown();
    await shot(page, "boxes-during");
    await saveEnds(page);
    await expect.poll(async () => (await liveSnap(page)).liveViewShown).toBe(false);
    const after = await shown();
    await shot(page, "boxes-after");
    expect(after.pulse).not.toBe(during.pulse);
    // They show what boxes that are opened now show.
    await switchBoxes();
    await expect(page.locator(".pip-box")).toHaveCount(0);
    await switchBoxes();
    const opened = await shown();
    expect(after.times).toEqual(opened.times);
    expect(after.pulse === opened.pulse).toBe(true);
  });

  test("annotations made before the recording started are removed, and the message says how many", async ({ page }) => {
    await opensApp(page);
    await recordsFromListening(page, 4, "To memory");
    const before = [await annotates(page, 0.05, 0.1), await annotates(page, 0.15, 0.2)];
    await recordsNow(page);
    await page.waitForTimeout(2000);
    const during = await annotates(page, 0.8, 0.9);
    await page.keyboard.press("r");
    await expect.poll(async () => (await snap(page)).recording).toBe(false);
    await expect(
      page
        .locator(".app-toast-container")
        .getByText("Removed 2 annotations that were outside the saved recording.", { exact: true }),
    ).toBeVisible({ timeout: 10_000 });
    const { origin, length } = await savedPlace(page);
    for (const s of before) expect(s.timeEnd).toBeLessThanOrEqual(origin);
    sameTimes(await regionsOf(page), [[inFile(during.timeStart, origin, length), inFile(during.timeEnd, origin, length)]]);
  });

  test("another file opened during a recording is shown, and the recording shows the live view again", async ({ page }) => {
    await opensApp(page);
    // A native side that does not give the recording's first frame.
    await page.evaluate(() => { (window as any).__noFirstFrame = true; });
    await records(page, "To file");
    await page.waitForTimeout(1000);
    await opensFile(page, "other.wav");
    await files(page).filter({ hasText: "other.wav" }).click();
    await expect.poll(async () => (await snap(page)).currentFile).toBe("other.wav");
    const other = await liveSnap(page);
    expect(other.liveViewShown).toBe(false);
    expect(other.recording).toBe(true);
    expect(other.duration).toBeCloseTo(3, 2);
    await page.waitForTimeout(800);
    expect((await liveSnap(page)).scrollOffset).toBe(other.scrollOffset);
    await files(page).filter({ hasText: "batcap_" }).click();
    await expect.poll(async () => (await liveSnap(page)).liveViewShown).toBe(true);
    expect((await snap(page)).recording).toBe(true);
  });

  test("Monitor starts behind the recording while the label of an annotation is typed", async ({ page }) => {
    await opensApp(page);
    await recordsFromListening(page, 1, "To file");
    await page.keyboard.press("r");
    await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(2000);
    await stops(page);
    await annotates(page, 0.6, 0.8, 0.3, 0.6, async () => {
      await page.keyboard.type("Bat 7");
      await saveEnds(page);
      await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
      await page.waitForTimeout(500);
      expect((await snap(page)).currentFile).toContain("batcap_");
    });
    await expect(page.locator(".file-item", { hasText: "Live mic" })).toHaveCount(1);
    await expect
      .poll(() => page.evaluate(() => JSON.stringify((window as any).__annotationWrites)), { timeout: 15_000 })
      .toContain("Bat 7");
  });

  test("the live picture during a save, on a phone-sized window", async ({ page }) => {
    await page.setViewportSize({ width: 375, height: 812 });
    await opensApp(page);
    await recordsFromListening(page, 2, "To file");
    await recordsNow(page);
    await page.waitForTimeout(2000);
    await stops(page);
    await page.waitForTimeout(500);
    expect((await liveSnap(page)).liveViewShown).toBe(true);
    await shot(page, "save-375-during");
    await saveEnds(page);
    await expect.poll(async () => (await liveSnap(page)).liveViewShown, { timeout: 10_000 }).toBe(false);
    await page.waitForTimeout(500);
    await shot(page, "save-375-after");
  });

  test("Record with Monitor on, then Stop: the live view stays until listening goes on in a new entry, and the times move once", async ({ page }) => {
    await opensApp(page);
    await recordsFromListening(page, 2, "To file");
    await recordsNow(page);
    // Monitor on during the recording: listening goes on after it.
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(true);
    await page.waitForTimeout(2000);
    const during = await annotates(page, 0.75, 0.85);
    // The saved file is read only when the test says, so that the new
    // listening entry opens first. Listening goes on only after a while.
    await page.evaluate(() => {
      const w = window as any;
      w.__readEnds = new Promise((r) => { w.__endRead = r; });
      w.__listenDelay = 400;
    });
    await startsSampling(page);
    await stops(page);
    await page.waitForTimeout(500);
    await saveEnds(page);
    await expect
      .poll(async () => {
        const s = await liveSnap(page);
        return s.currentFile === "Live mic" && s.liveViewShown && s.listening;
      }, { timeout: 10_000 })
      .toBe(true);
    const samples = await stopsSampling(page);
    expect(samples.length).toBeGreaterThan(10);
    expect(samples.filter((s) => !s.shown)).toEqual([]);
    // The recording's entry shows its own sound now, in the file's seconds.
    await files(page).filter({ hasText: "batcap_" }).click();
    await expect.poll(async () => (await liveSnap(page)).liveViewShown).toBe(false);
    const after = await annotates(page, 0.1, 0.2);
    await page.evaluate(() => { (window as any).__endRead(); });
    await expect(files(page).filter({ hasText: "batcap_saved.wav" })).toHaveCount(1, { timeout: 10_000 });
    await files(page).filter({ hasText: "batcap_saved.wav" }).click();
    const { origin, length } = await savedPlace(page);
    expect(origin).toBeGreaterThan(1.5);
    const want = [
      [inFile(during.timeStart, origin, length), inFile(during.timeEnd, origin, length)],
      [inFile(after.timeStart, 0, length), inFile(after.timeEnd, 0, length)],
    ].sort((x, y) => x[0] - y[0]);
    await expect.poll(async () => (await regionsOf(page)).length).toBe(2);
    sameTimes(await regionsOf(page), want);
    await page.waitForTimeout(1000);
    sameTimes(await regionsOf(page), want);
  });

  test("\"New live recording\" during a save keeps the recording's live picture", async ({ page }) => {
    await opensApp(page);
    await recordsFromListening(page, 1, "To file");
    await recordsNow(page);
    await page.waitForTimeout(1500);
    await page.evaluate(() => {
      const w = window as any;
      w.__readEnds = new Promise((r) => { w.__endRead = r; });
    });
    await stops(page);
    await saveEnds(page);
    await page.waitForTimeout(300);
    const before = await liveSnap(page);
    expect(before.liveViewShown).toBe(true);
    expect(before.liveRingSamples).toBeGreaterThan(0);
    await page.getByRole("button", { name: "New live recording" }).click();
    const mic = systemDefault(page);
    await expect
      .poll(async () => {
        if (await mic.isVisible()) await mic.click().catch(() => {});
        return files(page).filter({ hasText: "Live mic" }).count();
      }, { timeout: 10_000 })
      .toBe(1);
    await page.waitForTimeout(300);
    expect((await liveSnap(page)).liveRingSamples).toBe(before.liveRingSamples);
    // The recording's entry still shows its live picture, waveform included.
    await files(page).filter({ hasText: "batcap_" }).click();
    await expect.poll(async () => (await liveSnap(page)).liveViewShown).toBe(true);
    expect((await liveSnap(page)).liveRingSamples).toBe(before.liveRingSamples);
    await page.evaluate(() => { (window as any).__endRead(); });
    await expect(files(page).filter({ hasText: "batcap_saved.wav" })).toHaveCount(1, { timeout: 10_000 });
    await expect.poll(async () => (await liveSnap(page)).liveViewShown).toBe(false);
  });

  test("an annotation made in an earlier session on a reused entry keeps its time", async ({ page }) => {
    await opensApp(page);
    await recordsFromListening(page, 3, "To memory");
    const earlier = await annotates(page, 0.4, 0.5);
    // Monitor off: the entry stays, and Monitor on again uses it.
    await page.keyboard.press("l");
    await expect.poll(() => listening(page)).toBe(false);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await expect(files(page)).toHaveCount(1);
    await page.waitForTimeout(3000);
    await recordsNow(page);
    await page.waitForTimeout(1500);
    await page.keyboard.press("r");
    await expect.poll(async () => (await snap(page)).recording).toBe(false);
    await expect(unsaved(page)).toHaveCount(1, { timeout: 10_000 });
    await files(page).filter({ hasText: "batcap_" }).click();
    await expect.poll(async () => (await liveSnap(page)).liveViewShown).toBe(false);
    // The recording started more than 2 s into the second session's live view,
    // so a move would show.
    sameTimes(await regionsOf(page), [[earlier.timeStart, earlier.timeEnd]]);
  });

  test("a recording played while it is saved goes on when the save ends, and the view is fitted to it", async ({ page }) => {
    await opensApp(page);
    await page.evaluate(() => { (window as any).__exactWav = true; });
    await page.locator(".record-to-btn").first().click();
    await page.getByRole("button", { name: "To memory", exact: true }).click();
    await page.keyboard.press("Escape");
    // A narrow main view shows 8 s of the live sound.
    await page.setViewportSize({ width: 375, height: 812 });
    await page.keyboard.press("l");
    await systemDefault(page).click();
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(2000);
    await recordsNow(page);
    // Longer than the main view, so that the live view has scrolled past
    // the recording's start.
    await page.waitForTimeout(10_000);
    await stops(page);
    await page.waitForTimeout(300);
    const kept = await liveSnap(page);
    expect(kept.liveViewShown).toBe(true);
    const origin = await page.evaluate((rate) => (window as any).__firstFrame / rate, RATE);
    expect(kept.scrollOffset).toBeGreaterThan(origin + 0.5);
    await notesPlayback(page);
    await page.keyboard.press("Space");
    await expect.poll(async () => (await snap(page)).isPlaying).toBe(true);
    await saveEnds(page);
    await expect(unsaved(page)).toHaveCount(1, { timeout: 10_000 });
    const { length } = await savedPlace(page);
    await expect.poll(async () => (await liveSnap(page)).visibleTime).toBeCloseTo(length, 1);
    expect((await liveSnap(page)).liveViewShown).toBe(false);
    // The same sound plays on, to the end of the recording. The view follows it,
    // and shows the whole recording again at the end.
    expect((await snap(page)).isPlaying).toBe(true);
    await expect.poll(async () => (await snap(page)).isPlaying, { timeout: 20_000 }).toBe(false);
    const heads = (await playbackNoted(page)).filter((p) => p.playing).map((p) => p.head);
    expect(heads.at(-1)!).toBeGreaterThan(length - 0.3);
    expect(heads.at(-1)!).toBeLessThanOrEqual(length);
    const moved = heads.findIndex((h, i) => i > 0 && h < heads[i - 1]);
    expect(heads[moved - 1] - heads[moved]).toBeGreaterThan(origin - 0.5);
    expect(heads[moved - 1] - heads[moved]).toBeLessThan(origin + 0.1);
    expect((await liveSnap(page)).scrollOffset).toBe(0);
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
    await systemDefault(page).click();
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

  test("a recording started while listening is a recording before Android's notification has changed", async ({ page }) => {
    await appWithMics(page);
    await page.evaluate(() => { (window as any).__toFile = true; (window as any).__savedPath = "shared://recording"; });
    await page.keyboard.press("l");
    await systemDefault(page).click();
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await page.waitForTimeout(500);
    // Android is slow to change the notification from listening to recording.
    await page.evaluate(() => {
      const w = window as any;
      const app = w.__TAURI_INTERNALS__;
      const invoke = app.invoke;
      w.__held = new Promise((r) => { w.__letGo = r; });
      app.invoke = async (cmd: string, ...rest: any[]) => {
        if (/audio-service\|(start|update)/.test(cmd)) await w.__held;
        return invoke(cmd, ...rest);
      };
    });
    await page.keyboard.press("r");
    await expect
      .poll(async () => (await snap(page)).recording, { timeout: 15_000 })
      .toBe(true);
    await expect(page.locator(".toolbar-title-filename .file-unsaved-asterisk")).toHaveCount(1);
    await page.evaluate(() => (window as any).__letGo());
    await page.keyboard.press("r");
    await expect.poll(() => calls(page)).toContain(FINISHES);
    await expect(page.locator(".file-unsaved-asterisk")).toHaveCount(0);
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
    await page.keyboard.press("r");
    await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
    await page.keyboard.press("r");
    await expect.poll(() => entries(page)).toEqual({
      made: 2, finished: ["content://media/recording/1", "content://media/recording/2"], cancelled: [],
    });
  });

  test("Android keeps the app running for a Monitor that waits for the save", async ({ page }) => {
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

  test("Android keeps the app running for a Monitor pressed after Stop in the notification", async ({ page }) => {
    await recordsToFile(page);
    await page.evaluate(() => { (window as any).__oversampleStopCapture(); });
    await expect.poll(() => calls(page)).toContain("stop_recording");
    await page.keyboard.press("l");
    await page.waitForTimeout(500);
    await saveEnds(page);
    await hearsAudio(page);
    expect(await calls(page)).not.toContain(STOPS);
  });

  test("Android keeps the app running for a Record that waits for the save, with Monitor turned off meanwhile", async ({ page }) => {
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

  test("Android keeps the app running until a recording in memory is in its file", async ({ page }) => {
    await appWithMics(page);
    await page.setViewportSize({ width: 915, height: 412 });
    // The Files panel is open at the start, over the Record menu.
    await page.locator(".toolbar-sidebar-tab-left").click();
    await expect(page.locator(".mic-detected-text")).not.toBeInViewport();
    await page.locator(".record-to-btn").first().click();
    await page.getByRole("button", { name: "To memory", exact: true }).click();
    await page.keyboard.press("Escape");
    await page.keyboard.press("r");
    await page.getByText("System default", { exact: true }).click();
    await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
    await page.locator(".record-to-btn").first().click();
    await page.getByRole("button", { name: /^To file/ }).click();
    await page.keyboard.press("Escape");
    await page.evaluate(() => {
      const w = window as any;
      w.__fileWritten = new Promise((r) => { w.__endWrite = r; });
      // The service was stopped at the start of the app too.
      w.__calls.length = 0;
      w.__justAllowed = true;
    });
    await page.waitForTimeout(500);
    await page.keyboard.press("r");
    await expect.poll(() => calls(page), { timeout: 15_000 }).toContain("save_close");
    await page.waitForTimeout(1_000);
    expect(await calls(page)).not.toContain(STOPS);
    await page.evaluate(() => (window as any).__endWrite());
    await expect.poll(() => calls(page)).toContain(STOPS);
    const after = await calls(page);
    expect(after.indexOf(STOPS)).toBeGreaterThan(after.indexOf("plugin:media-store|finishExportEntry"));
  });

  test("Android keeps the app running from a recording to \"Monitor only\"", async ({ page }) => {
    await recordsToFile(page);
    await page.locator(".record-to-btn").first().click();
    await page.getByRole("button", { name: /^Monitor only/ }).click();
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

/** What start-up finds: recordings that were not saved, files in the app's own
 * folder, and mics that a page before this one left open. */
type Left = {
  recovered?: string[];
  appFolder?: string[];
  copyFails?: string[];
  open?: { usb: boolean; cpal: boolean };
  folder?: string;
  asks?: "once" | "no";
};

async function leftBefore(page: Page, left: Left) {
  await page.addInitScript((left) => {
    const w = window as any;
    w.__recovered = left.recovered;
    w.__appFolder = left.appFolder;
    w.__copyFails = left.copyFails;
    w.__open = left.open;
    w.__folder = left.folder;
    w.__asks = left.asks;
  }, left);
}

test.describe("recordings that were not saved, at start-up", () => {
  const files = (page: Page) => page.locator(".file-item:not(.loading)");
  const toast = (page: Page) => page.locator(".status-toast");
  const at = (page: Page, key: string) => page.evaluate((key) => (window as any)[key], key);
  const CLOSES = ["mic_close", "usb_stop_stream"];

  test("on the desktop they open in the file list, and the message names the folder", async ({ page }) => {
    await leftBefore(page, { recovered: ["recovered_a.wav", "recovered_b.wav"], appFolder: ["old.wav"] });
    await appWithMics(page);
    await expect(toast(page)).toHaveText("Recovered 2 unsaved recordings and saved them in rec");
    await expect(files(page)).toHaveCount(2);
    await expect(files(page).first()).toContainText("recovered_a.wav");
    await expect(page.locator(".file-item.loading")).toHaveCount(0);
    expect((await snap(page)).currentFile).toBe("recovered_a.wav");
    expect((await snap(page)).duration).toBeCloseTo(1, 2);
    // The folder is one that the user can open.
    expect(await at(page, "__copied")).toEqual([]);
    expect(await at(page, "__calls")).not.toContain("app_folder_recordings");
    await page.keyboard.press("Space");
    await expect.poll(async () => (await snap(page)).isPlaying).toBe(true);
  });

  test("a mic that the page before left open is closed before Monitor opens one", async ({ page }) => {
    await leftBefore(page, { open: { usb: true, cpal: true } });
    await appWithMics(page);
    await page.keyboard.press("l");
    await systemDefault(page).click();
    await hearsAudio(page);
    expect(await at(page, "__open")).toEqual({ usb: false, cpal: true });
    const calls = (await at(page, "__calls")) as string[];
    for (const cmd of CLOSES) {
      expect(calls).toContain(cmd);
      expect(calls.indexOf(cmd)).toBeLessThan(calls.indexOf("mic_open"));
    }
  });

  test.describe("in the Android app", () => {
    test.use({
      userAgent:
        "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36",
      viewport: { width: 412, height: 915 },
    });
    const entries = (page: Page) => at(page, "__entries");
    const entry = (n: number) => `content://media/recording/${n}`;
    const FOLDER = "Recordings/Oversample";

    test("they are moved to shared storage and opened in the file list", async ({ page }) => {
      await leftBefore(page, { recovered: ["recovered_a.wav"] });
      await appWithMics(page);
      await expect(toast(page)).toHaveText(`Recovered 1 unsaved recording and saved it in ${FOLDER}`);
      expect(await entries(page)).toEqual({ made: 1, finished: [entry(1)], cancelled: [] });
      expect(await at(page, "__copied")).toEqual(["recovered_a.wav"]);
      expect(await at(page, "__deleted")).toEqual(["recovered_a.wav"]);
      const snapped = await snap(page);
      expect(snapped.currentFile).toBe("recovered_a.wav");
      expect(snapped.duration).toBeCloseTo(1, 2);
      await expect(files(page)).toHaveCount(1);
      // The app's own copy goes last, when the one in shared storage is visible.
      const calls = (await at(page, "__calls")) as string[];
      expect(calls.indexOf("delete_app_folder_recording"))
        .toBeGreaterThan(calls.indexOf("plugin:media-store|finalizeRecordingEntry"));
      expect(calls).toContain("read_fd_range");
      expect(calls).not.toContain("read_file_range");
    });

    test("one that can't be moved stays in the app's folder, opens, and the message says why", async ({ page }) => {
      await leftBefore(page, {
        recovered: ["recovered_a.wav", "recovered_b.wav"],
        copyFails: ["recovered_b.wav"],
      });
      await appWithMics(page);
      await expect(toast(page)).toHaveText(
        `Recovered 1 unsaved recording and saved it in ${FOLDER}. Couldn't move 1 recording out of the app's own storage: ` +
          "No space left on device. The app will keep the recording and try again next time it starts.",
      );
      expect(await entries(page)).toEqual({ made: 2, finished: [entry(1)], cancelled: [entry(2)] });
      expect(await at(page, "__deleted")).toEqual(["recovered_a.wav"]);
      await expect(files(page)).toHaveCount(2);
      await expect(files(page).nth(1)).toContainText("recovered_b.wav");
    });

    test("the message names the folder that Android 10 has for them", async ({ page }) => {
      await leftBefore(page, { recovered: ["recovered_a.wav"], folder: "Music/Oversample" });
      await appWithMics(page);
      await expect(toast(page)).toHaveText("Recovered 1 unsaved recording and saved it in Music/Oversample");
    });

    test("they are moved when the user allows storage access", async ({ page }) => {
      await leftBefore(page, { recovered: ["recovered_a.wav"], asks: "once" });
      await appWithMics(page);
      await expect(toast(page)).toHaveText(`Recovered 1 unsaved recording and saved it in ${FOLDER}`);
      expect(await at(page, "__deleted")).toEqual(["recovered_a.wav"]);
    });

    test("storage access is asked for once when the user denies it", async ({ page }) => {
      await leftBefore(page, { recovered: ["recovered_a.wav"], appFolder: ["batcap_old.wav"], asks: "no" });
      await appWithMics(page);
      await expect(toast(page)).toHaveText(
        "Couldn't move 2 recordings out of the app's own storage: Storage permission denied. " +
          "The app will keep the recordings and try again next time it starts.",
      );
      const calls = (await at(page, "__calls")) as string[];
      expect(calls.filter((c) => c === "plugin:media-store|createRecordingEntry")).toHaveLength(1);
      expect(await at(page, "__deleted")).toEqual([]);
      await expect(files(page)).toHaveCount(1);
    });

    test("recordings of earlier versions are moved to shared storage and not opened", async ({ page }) => {
      await leftBefore(page, { appFolder: ["batcap_old.wav", "recovered_old.wav"] });
      await appWithMics(page);
      await expect(toast(page)).toHaveText(`Found 2 recordings in the app's own storage and moved them to ${FOLDER}`);
      expect(await entries(page)).toEqual({ made: 2, finished: [entry(1), entry(2)], cancelled: [] });
      expect(await at(page, "__deleted")).toEqual(["batcap_old.wav", "recovered_old.wav"]);
      await expect(files(page)).toHaveCount(0);
    });

    test("with nothing to bring back there is no message", async ({ page }) => {
      await leftBefore(page, {});
      await appWithMics(page);
      await expect.poll(async () => ((await at(page, "__calls")) as string[])).toContain("mic_recover_recordings");
      await page.waitForTimeout(500);
      // Read once: a message goes after some seconds. The name of the USB mic is
      // shown at each start.
      expect((await toast(page).allTextContents()).join()).not.toMatch(/Recovered|Found|Couldn't/);
      expect(await entries(page)).toEqual({ made: 0, finished: [], cancelled: [] });
    });

    test("a recording started meanwhile stays on screen and keeps its entry", async ({ page }) => {
      await leftBefore(page, { recovered: ["recovered_a.wav"] });
      await page.addInitScript(() => {
        const w = window as any;
        // The native side waits for a recording that is still being saved.
        w.__recoverEnds = new Promise((r) => { w.__endRecover = r; });
      });
      await appWithMics(page);
      await page.keyboard.press("r");
      await systemDefault(page).click();
      await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
      const recording = (await snap(page)).currentFile;
      await page.evaluate(() => { (window as any).__endRecover(); });
      await expect(files(page)).toHaveCount(2);
      await expect(files(page).filter({ hasText: "recovered_a.wav" })).toHaveCount(1);
      await expect(toast(page)).toHaveText(`Recovered 1 unsaved recording and saved it in ${FOLDER}`);
      expect((await snap(page)).currentFile).toBe(recording);
      expect((await snap(page)).recording).toBe(true);
      // Android keeps the app running for the recording.
      const calls = (await at(page, "__calls")) as string[];
      expect(calls.lastIndexOf("plugin:audio-service|stopForegroundAudio"))
        .toBeLessThan(calls.lastIndexOf("plugin:audio-service|startForegroundAudio"));
    });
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
    await chooseInMenu(page, "Ask each time");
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
    await chooseInMenu(page, "Browser default");
    await expect.poll(() => liveStreams(page)).toEqual([]);
    await expect(micMenu(page)).toHaveAttribute("title", "Microphone: Browser default");
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    expect(await liveStreams(page)).toEqual([null]);
  });

  /** Records with the browser's default mic, with a 2 s pre-roll setting: the live
   * buffer of a mic that only listens is then 4 s long. */
  async function recordsInBrowser(page: Page) {
    await browserWithMics(page);
    await chooseInMenu(page, "Browser default");
    await micMenu(page).click();
    await page.locator("select", { has: page.locator('option[value="30"]') }).selectOption("2");
    await micMenu(page).click();
    await page.keyboard.press("r");
    await expect
      .poll(async () => (await snap(page)).recording, { timeout: 15_000 })
      .toBe(true);
  }

  test("Monitor turned on during a recording leaves the whole recording", async ({ page }) => {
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

  test("Record while listening: annotations move to the recording's times", async ({ page }) => {
    await browserWithMics(page);
    await chooseInMenu(page, "Browser default");
    await micMenu(page).click();
    await page.locator("select", { has: page.locator('option[value="30"]') }).selectOption("2");
    await micMenu(page).click();
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    // Longer than the 4 s the live buffer keeps, so that its start has moved.
    await page.waitForTimeout(6000);
    await page.keyboard.press("r");
    await expect
      .poll(async () => (await snap(page)).recording, { timeout: 15_000 })
      .toBe(true);
    await page.waitForTimeout(2000);
    const origin = (await liveSnap(page)).liveRingBase;
    expect(origin).toBeGreaterThan(1);
    const during = await annotates(page, 0.75, 0.85);
    await page.keyboard.press("r");
    await expect.poll(async () => (await snap(page)).recording).toBe(false);
    // Monitor goes on in an entry of its own.
    await expect.poll(async () => (await snap(page)).currentFile).toContain("Live mic");
    await page.locator(".file-item", { hasText: "batcap_" }).click();
    await expect.poll(async () => (await liveSnap(page)).liveViewShown, { timeout: 10_000 }).toBe(false);
    const length = (await snap(page)).duration;
    sameTimes(await regionsOf(page), [[inFile(during.timeStart, origin, length), inFile(during.timeEnd, origin, length)]]);
  });

  test("Monitor with a timeline open closes the timeline and shows the live view", async ({ page }) => {
    await browserWithMics(page);
    await chooseInMenu(page, "Browser default");
    const wav = (hz: number) => {
      const rate = 48_000;
      const n = rate * 2;
      const b = Buffer.alloc(44 + n * 2);
      b.write("RIFF", 0);
      b.writeUInt32LE(36 + n * 2, 4);
      b.write("WAVEfmt ", 8);
      b.writeUInt32LE(16, 16);
      b.writeUInt16LE(1, 20);
      b.writeUInt16LE(1, 22);
      b.writeUInt32LE(rate, 24);
      b.writeUInt32LE(rate * 2, 28);
      b.writeUInt16LE(2, 32);
      b.writeUInt16LE(16, 34);
      b.write("data", 36);
      b.writeUInt32LE(n * 2, 40);
      for (let i = 0; i < n; i++) b.writeInt16LE(Math.round(3000 * Math.sin((2 * Math.PI * hz * i) / rate)), 44 + i * 2);
      return b;
    };
    await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles([
      { name: "take_a.wav", mimeType: "audio/wav", buffer: wav(3000) },
      { name: "take_b.wav", mimeType: "audio/wav", buffer: wav(5000) },
    ]);
    await expect(page.locator(".file-item:not(.loading)")).toHaveCount(2, { timeout: 60_000 });
    await page.getByRole("button", { name: /^Project/ }).first().click();
    await page.getByRole("button", { name: "Create project" }).click();
    const row = (name: string) => page.locator(".project-file-item", { hasText: name });
    await expect(row("take_b.wav")).toBeVisible({ timeout: 30_000 });
    await row("take_a.wav").click();
    await row("take_b.wav").click({ modifiers: ["Control"] });
    await page.getByRole("button", { name: "Create Timeline" }).click();
    type TimelineSnap = LiveSnap & { timelineFiles?: string[] };
    await expect.poll(async () => ((await liveSnap(page)) as TimelineSnap).timelineFiles?.length).toBe(2);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await expect.poll(async () => (await liveSnap(page)).liveViewShown).toBe(true);
    const now = (await liveSnap(page)) as TimelineSnap;
    expect(now.timelineFiles).toBeUndefined();
    expect(now.currentFile).toBe("Live mic");
    await expect.poll(async () => (await liveSnap(page)).liveTotalTime).toBeGreaterThan(1);
  });

  test("a recording downloaded while it runs stays unsaved, also when it stops", async ({ page }) => {
    await recordsInBrowser(page);
    await page.waitForTimeout(1500);
    const save = page.locator(".toolbar .badge-btn.unsaved");
    const download = page.waitForEvent("download");
    await save.click();
    await download;
    // The download has only the sound so far.
    await page.waitForTimeout(1000);
    await expect(save).toBeEnabled();
    await page.keyboard.press("r");
    await expect.poll(async () => (await snap(page)).recording).toBe(false);
    await expect(save).toBeEnabled();
    await expect(page.locator(".file-item .file-unsaved-asterisk")).toHaveCount(1);
  });

  test("None closes the mic", async ({ page }) => {
    await browserWithMics(page);
    await usedMicTwo(page);
    await chooseInMenu(page, "No microphone");
    await expect.poll(() => liveStreams(page)).toEqual([]);
  });

  test("None while the browser asks for permission: no mic stays open", async ({ page }) => {
    await browserWithMics(page);
    await page.evaluate(() => { (window as any).__micDelay = 1500; });
    await page.keyboard.press("l");
    await page.waitForTimeout(200);
    await chooseInMenu(page, "No microphone");
    await expect.poll(async () => (await streams(page)).length, { timeout: 10_000 }).toBe(1);
    await page.waitForTimeout(1000);
    expect(await liveStreams(page)).toEqual([]);
    expect(await listening(page)).toBe(false);
  });

  test("Escape while recording and listening ends both and closes the mic", async ({ page }) => {
    await browserWithMics(page);
    await page.keyboard.press("r");
    await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
    await page.keyboard.press("l");
    await expect.poll(() => listening(page), { timeout: 15_000 }).toBe(true);
    await page.keyboard.press("Escape");
    await expect.poll(() => liveStreams(page)).toEqual([]);
    expect(await snap(page)).toMatchObject({ recording: false, listening: false });
    // Record works again.
    await page.keyboard.press("r");
    await expect.poll(async () => (await snap(page)).recording, { timeout: 15_000 }).toBe(true);
    expect(await liveStreams(page)).toHaveLength(1);
  });

  test("two presses of Monitor open one mic", async ({ page }) => {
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
