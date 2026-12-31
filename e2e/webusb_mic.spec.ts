import { test, expect, type Page } from "@playwright/test";
import * as fs from "node:fs";
import * as path from "node:path";

/**
 * The Batchi Bat Mic over WebUSB (src/audio/webusb_mic.rs, js/bat-mic-usb.js).
 *
 * The page gets a fake `navigator.usb` with a fake mic that answers as the
 * mic's firmware does (bat-mic/firmware/src/usb/usb_web.h and src/web_blocks.h
 * in the batchi-hardware repo). Its sound is made here: each frame number has
 * its own sample values, so a saved recording can be compared sample by sample
 * with what the mic sent. Nothing here checks real hardware or real WebUSB.
 *
 * Set MIC_SHOT_DIR to save screenshots of each state there, and MIC_AUDIT to
 * a ui-audit.js script to run it beside each screenshot.
 */

const SHOT_DIR = process.env.MIC_SHOT_DIR;
const AUDIT = process.env.MIC_AUDIT;

async function shot(page: Page, name: string) {
  if (!SHOT_DIR) return;
  const file = `${name}-${page.viewportSize()!.width}.png`;
  await page.screenshot({ path: path.join(SHOT_DIR, file) });
  if (AUDIT) {
    const report = await page.evaluate(fs.readFileSync(AUDIT, "utf8"));
    fs.writeFileSync(path.join(SHOT_DIR, file.replace(/\.png$/, ".audit.json")), JSON.stringify(report, null, 2));
  }
}

test.use({
  launchOptions: {
    args: [
      "--autoplay-policy=no-user-gesture-required",
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
    ],
  },
});

const RATE = 192_000;
const NAME = "Batchi Bat Mic (Chrome USB)";

// ── The mic's sound ─────────────────────────────────────────────────────

/** One 5 ms call from 80 to 40 kHz in each 100 ms. */
const CALLS = Array.from({ length: RATE / 10 }, (_, i) => {
  const t = i / RATE;
  const length = 0.005;
  if (t >= length) return 0;
  const phase = 2 * Math.PI * (80_000 * t - (40_000 / (2 * length)) * t * t);
  return Math.round(12_000 * Math.sin((Math.PI * t) / length) ** 2 * Math.sin(phase));
});

/** The sample of frame `n` on channel `c` (0 left, 1 right): the calls, and
 * noise that is different in every frame. Runs here and in the page. */
function sampleAt(calls: number[], n: number, c: number) {
  let h = Math.imul(n * 2 + c + 1, 0x9e3779b1);
  h = Math.imul(h ^ (h >>> 15), 0x85ebca6b);
  return calls[(n + c * 9_600) % calls.length] + (((h >>> 13) & 255) - 128);
}

// ── The fake mic ────────────────────────────────────────────────────────

type Setup = {
  /** The site may already use the mic, so the app finds it by itself. */
  known?: boolean;
  /** Plugged in when the page loads. Default true. */
  pluggedIn?: boolean;
  /** "closed": the user closes the browser's device list. */
  picker?: "closed";
  /** What `open` does. "denied" and "busy" throw what Chrome throws. */
  open?: "denied" | "busy" | "slow";
  /** The stream version the mic says it has. */
  version?: number;
  userAgent?: string;
};

/** Functions on `window.__mic`, for the tests. */
type Control = {
  set(setup: Setup): void;
  lose(frames: number): void;
  jump(frames: number): void;
  stall(): void;
  unplug(): void;
  plugIn(): void;
  opened(): boolean;
  stats(): { starts: number; requests: number; channels: number; wakeLocks: number };
};

function installFakeMic({ calls, setup, sampleAtText }: { calls: number[]; setup: Setup; sampleAtText: string }) {
  const sample = new Function(`return ${sampleAtText}`)() as typeof sampleAt;
  const stats = { starts: 0, requests: 0, channels: 0, wakeLocks: 0 };
  const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

  class FakeMic {
    vendorId = 0xcafe;
    productId = 0x4b42;
    productName = "Batchi Bat Mic (Chrome USB)";
    manufacturerName = "Batchi";
    configuration: object | null = null;
    opened = false;
    gone = false;
    stalled = false;
    session = 0;
    channels = 2;
    frame = 0;
    sentFrames = 0;
    startedAt = 0;
    reads: Promise<unknown> = Promise.resolve();
    closes = 0;

    check() {
      if (this.gone) throw new DOMException("The device was disconnected.", "NotFoundError");
      if (!this.opened) throw new DOMException("The device must be opened first.", "InvalidStateError");
    }
    async open() {
      if (this.gone) throw new DOMException("The device was disconnected.", "NotFoundError");
      if (setup.open === "denied") throw new DOMException("Access denied.", "SecurityError");
      if (setup.open === "slow") await sleep(1_500);
      this.opened = true;
    }
    async close() {
      await sleep(30);
      this.opened = false;
      this.closes++;
      this.session = 0;
    }
    async selectConfiguration() {
      this.configuration = {};
    }
    async claimInterface() {
      this.check();
      if (setup.open === "busy") throw new DOMException("Unable to claim interface.", "NetworkError");
    }
    async clearHalt() {}
    async controlTransferIn() {
      this.check();
      const d = new DataView(new ArrayBuffer(16));
      d.setUint8(0, setup.version ?? 1);
      d.setUint8(1, 2);
      d.setUint16(2, 1024, true);
      d.setUint32(4, 192_000, true);
      d.setUint32(8, 10_000, true);
      return { status: "ok", data: d };
    }
    async controlTransferOut({ request, value }: { request: number; value: number }) {
      this.check();
      if (request === 0x11) {
        stats.starts++;
        this.session = value >> 8;
        this.channels = stats.channels = value & 255;
        this.startedAt = performance.now();
        this.frame = this.sentFrames = 0;
        this.stalled = false;
      } else {
        this.session = 0;
      }
    }
    // Reads finish in the order they were made, as on real USB. Closing the
    // device ends the waiting ones, also when it is opened again at once.
    transferIn() {
      const closes = this.closes;
      const p = this.reads.then(() => this.read(closes));
      this.reads = p.catch(() => {});
      return p;
    }
    async read(closes: number) {
      for (;;) {
        this.check();
        if (closes !== this.closes) throw new DOMException("The transfer was cancelled.", "AbortError");
        const frames = this.channels === 1 ? 504 : 252;
        const due = ((performance.now() - this.startedAt) / 1000) * 192_000;
        if (this.session && !this.stalled && due - this.sentFrames >= 16 * frames) {
          const view = new DataView(new ArrayBuffer(16_384));
          for (let b = 0; b < 16; b++) {
            const at = b * 1024;
            view.setUint32(at, 0x31574d42, true);
            view.setUint32(at + 4, this.frame, true);
            view.setUint16(at + 8, frames, true);
            view.setUint8(at + 10, this.channels);
            view.setUint8(at + 11, this.session);
            for (let i = 0; i < frames; i++)
              for (let c = 0; c < this.channels; c++)
                view.setInt16(at + 16 + 2 * (i * this.channels + c), sample(calls, this.frame + i, c), true);
            this.frame += frames;
            this.sentFrames += frames;
          }
          return { status: "ok", data: view };
        }
        await sleep(5);
      }
    }
  }

  let mic: FakeMic | null = setup.pluggedIn === false ? null : new FakeMic();
  let allowed = setup.known ?? false;
  const usb = Object.assign(new EventTarget(), {
    getDevices: async () => (mic && allowed ? [mic] : []),
    requestDevice: async () => {
      stats.requests++;
      if (!navigator.userActivation.isActive) throw new DOMException("Must be handling a user gesture.", "SecurityError");
      if (!mic || setup.picker === "closed") throw new DOMException("No device selected.", "NotFoundError");
      allowed = true;
      return mic;
    },
  });
  Object.defineProperty(navigator, "usb", { configurable: true, value: usb });
  const tell = (type: string, device: FakeMic) => usb.dispatchEvent(Object.assign(new Event(type), { device }));

  Object.defineProperty(navigator, "wakeLock", {
    configurable: true,
    value: {
      request: async () => {
        stats.wakeLocks++;
        return {
          released: false,
          async release() {
            if (!this.released) stats.wakeLocks--;
            this.released = true;
          },
        };
      },
    },
  });
  if (setup.userAgent) Object.defineProperty(navigator, "userAgent", { value: setup.userAgent });

  const control: Control = {
    set: (s) => void Object.assign(setup, { open: undefined, picker: undefined, version: undefined }, s),
    // The mic had no room for these frames: the frame number skips them.
    lose: (frames) => void ((mic!.frame += frames), (mic!.sentFrames += frames)),
    jump: (frames) => void (mic!.frame += frames),
    stall: () => void (mic!.stalled = true),
    unplug: () => {
      const gone = mic!;
      mic = null;
      gone.gone = true;
      gone.opened = false;
      tell("disconnect", gone);
    },
    plugIn: () => {
      mic = new FakeMic();
      if (allowed) tell("connect", mic);
    },
    opened: () => mic?.opened ?? false,
    stats: () => ({ ...stats }),
  };
  (window as unknown as { __mic: Control }).__mic = control;
}

const control = {
  set: (page: Page, s: Setup) => page.evaluate((s) => (window as any).__mic.set(s), s),
  lose: (page: Page, n: number) => page.evaluate((n) => (window as any).__mic.lose(n), n),
  jump: (page: Page, n: number) => page.evaluate((n) => (window as any).__mic.jump(n), n),
  stall: (page: Page) => page.evaluate(() => (window as any).__mic.stall()),
  unplug: (page: Page) => page.evaluate(() => (window as any).__mic.unplug()),
  plugIn: (page: Page) => page.evaluate(() => (window as any).__mic.plugIn()),
  opened: (page: Page): Promise<boolean> => page.evaluate(() => (window as any).__mic.opened()),
  stats: (page: Page): Promise<ReturnType<Control["stats"]>> => page.evaluate(() => (window as any).__mic.stats()),
};

// ── The app ─────────────────────────────────────────────────────────────

async function openApp(page: Page, setup: Setup = {}) {
  await page.addInitScript(installFakeMic, { calls: CALLS, setup, sampleAtText: sampleAt.toString() });
  await load(page);
}

// The app shows the mic only where it was turned on with ?batmic=on.
async function load(page: Page, address = "/?batmic=on") {
  await page.goto(address);
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => typeof (window as any).__oversample_test === "function", undefined, { timeout: 15_000 });
  // At phone width the file sidebar covers the page: close it.
  if (page.viewportSize()!.width < 768) {
    const hide = page.getByTitle("Hide sidebar").first();
    if (await hide.isVisible()) await hide.click({ timeout: 5_000 }).catch(() => {});
  }
}

const snapshot = (page: Page) =>
  page.evaluate(() => (window as any).__oversample_test()) as Promise<{
    listening: boolean;
    recording: boolean;
    liveTotalTime: number;
    liveMaxFreq: number;
  }>;

/** Opens the Mic menu. The mic in use is in its tooltip. */
const menuButton = (page: Page) => page.locator(".mic-options-btn");
const MIC_IN_USE = /^Microphone: Batchi Bat Mic/;
const listenButton = (page: Page) => page.locator(".listen-btn");
const recordButton = (page: Page) => page.locator(".rec-btn");
const chooserTitle = (page: Page) => page.locator(".modal-title", { hasText: "Choose Microphone" });
const micRow = (page: Page) => page.locator(".webusb-mic-row");
const problem = (page: Page) => page.locator(".webusb-mic-problem");
const toast = (page: Page, text: string) => page.locator(".status-toast", { hasText: text });

async function openChooser(page: Page) {
  if (!(await page.locator(".mic-menu").isVisible())) await menuButton(page).click();
  await expect(page.locator(".mic-menu")).toBeVisible();
  await expect(page.getByText("Loading devices")).toHaveCount(0);
}

async function connect(page: Page) {
  await openChooser(page);
  await micRow(page).click();
  await expect(menuButton(page)).toHaveAttribute("title", MIC_IN_USE);
  await menuButton(page).click();
  await expect(page.locator(".mic-menu")).toHaveCount(0);
}

/** Open the app with the mic connected. */
async function withMic(page: Page, setup: Setup = {}) {
  await openApp(page, setup);
  await connect(page);
}

async function setChannels(page: Page, value: "mono" | "stereo") {
  await menuButton(page).click();
  await page.locator('.layer-panel-slider-row:has(label:text-is("Channels")) select').first().selectOption(value);
  await menuButton(page).click();
}

async function listen(page: Page) {
  await listenButton(page).click();
  await expect.poll(async () => (await snapshot(page)).liveTotalTime, { timeout: 25_000 }).toBeGreaterThan(0.3);
}

async function startRecording(page: Page) {
  await recordButton(page).click();
  // The "Ready to record" dialog appears unless the mic was already open.
  const confirm = page.locator('.modal-dialog button:text-is("Record")').first();
  await expect
    .poll(async () => {
      if (await confirm.isVisible()) await confirm.click().catch(() => {});
      return (await snapshot(page)).recording;
    })
    .toBe(true);
}

// ── Saved recordings ────────────────────────────────────────────────────

type Wav = { format: number; channels: number; rate: number; bits: number; samples: Int16Array; guano: string };

function parseWav(buf: Buffer): Wav {
  expect(buf.toString("latin1", 0, 4)).toBe("RIFF");
  const wav: Wav = { format: 0, channels: 0, rate: 0, bits: 0, samples: new Int16Array(0), guano: "" };
  for (let pos = 12; pos + 8 <= buf.length; ) {
    const id = buf.toString("latin1", pos, pos + 4);
    const size = buf.readUInt32LE(pos + 4);
    const at = pos + 8;
    if (id === "fmt ") {
      wav.format = buf.readUInt16LE(at);
      wav.channels = buf.readUInt16LE(at + 2);
      wav.rate = buf.readUInt32LE(at + 4);
      wav.bits = buf.readUInt16LE(at + 14);
    } else if (id === "data") {
      wav.samples = Int16Array.from({ length: size / 2 }, (_, i) => buf.readInt16LE(at + 2 * i));
    } else if (id === "guan") {
      wav.guano = buf.toString("utf8", at, at + size);
    }
    pos = at + size + (size % 2);
  }
  return wav;
}

async function saveRecording(page: Page) {
  const banner = page.locator(".unsaved-banner").first();
  await expect(banner).toBeVisible({ timeout: 30_000 });
  const started = page.waitForEvent("download");
  await banner.click();
  const wav = parseWav(fs.readFileSync(await (await started).path()));
  expect(wav).toMatchObject({ format: 1, rate: RATE, bits: 16 });
  return wav;
}

/** The mic's frame number at the start of the recording. */
function firstFrame(wav: Wav) {
  for (let n = 0; n < 60 * RATE; n++) {
    let i = 0;
    while (i < 32 && wav.samples[i] === sampleAt(CALLS, n + Math.floor(i / wav.channels), i % wav.channels)) i++;
    if (i === 32) return n;
  }
  throw new Error("The recording does not start with sound from the mic");
}

/** Runs of recorded frames that differ from what the mic sent, as [start, length]. */
function differences(wav: Wav) {
  const first = firstFrame(wav);
  const runs: [number, number][] = [];
  for (let i = 0; i < wav.samples.length / wav.channels; i++) {
    let same = true;
    for (let c = 0; c < wav.channels; c++)
      if (wav.samples[i * wav.channels + c] !== sampleAt(CALLS, first + i, c)) same = false;
    if (same) continue;
    const last = runs.at(-1);
    // Silence can be equal to the mic's sample by chance.
    if (last && i - (last[0] + last[1]) < 8) last[1] = i - last[0] + 1;
    else runs.push([i, 1]);
  }
  return runs;
}

const guanoField = (wav: Wav, key: string) =>
  wav.guano
    .split("\n")
    .find((l) => l.startsWith(`${key}:`))
    ?.slice(key.length + 1)
    .trim();

// ── Connecting ──────────────────────────────────────────────────────────

for (const width of [1440, 375]) {
  test.describe(`at ${width} px`, () => {
    test.beforeEach(async ({ page }) => {
      await page.setViewportSize({ width, height: width === 375 ? 812 : 900 });
    });

    test("the mic is chosen in the browser's list and listened to at 192 kHz", async ({ page }) => {
      await openApp(page);
      await openChooser(page);
      await expect(micRow(page).locator(".mic-chooser-device-name")).toHaveText("Connect Batchi Bat Mic");
      await shot(page, "chooser-connect");
      await micRow(page).click();
      await expect(menuButton(page)).toHaveAttribute("title", MIC_IN_USE);
      // It is opened once to find any problem, and closed again.
      await expect.poll(() => control.opened(page)).toBe(false);
      await shot(page, "connected");

      const rate = page.locator('.layer-panel-slider-row:has(label:text-is("Max sample rate")) select').first();
      await expect(rate.locator("option")).toHaveText(["192k (only rate)"]);
      await expect(rate).toBeDisabled();
      await expect(page.getByText("Mic removes sound below 10 kHz")).toBeVisible();
      await page.waitForTimeout(400);
      await shot(page, "menu");
      await menuButton(page).click();

      await listen(page);
      expect((await snapshot(page)).liveMaxFreq).toBe(RATE / 2);
      expect((await control.stats(page)).channels).toBe(1);
      await page.waitForTimeout(1_500);
      await shot(page, "listening");
      await listenButton(page).click();

      // It stays chosen, and the chooser has its name.
      await openChooser(page);
      await expect(micRow(page).locator(".mic-chooser-device-name")).toHaveText(`${NAME}selected`);
      await shot(page, "chooser-known");
    });

    const problems: [string, Setup, string, string][] = [
      ["closed", { picker: "closed" }, "No mic chosen", "choose Batchi Bat Mic (Chrome USB)"],
      [
        "denied-linux",
        { open: "denied", userAgent: "Mozilla/5.0 (X11; Linux x86_64) Chrome/143.0.0.0 Safari/537.36" },
        "USB access refused by Linux",
        'ATTR{idVendor}=="cafe"',
      ],
      ["denied-other", { open: "denied" }, "USB access refused", "The browser was not allowed"],
      [
        "denied-android",
        { open: "denied", userAgent: "Mozilla/5.0 (Linux; Android 10; K) Chrome/143.0.0.0 Mobile Safari/537.36" },
        "USB access refused",
        "When Android asks",
      ],
      ["busy", { open: "busy" }, "Could not open the mic", "Unable to claim interface."],
      ["version", { version: 2 }, "Could not read the mic", "Unknown stream version 2"],
    ];
    for (const [name, setup, title, text] of problems) {
      // With a phone's user agent the app lays itself out for one.
      if (name === "denied-android" && width !== 375) continue;
      test(`the chooser says what to do: ${name}`, async ({ page }) => {
        await openApp(page, setup);
        await openChooser(page);
        await micRow(page).click();
        await expect(problem(page).locator(".webusb-mic-problem-title")).toHaveText(title);
        await expect(problem(page)).toContainText(text);
        await shot(page, `problem-${name}`);

        // Trying again after the problem is gone connects the mic.
        await control.set(page, {});
        await micRow(page).click();
        await expect(problem(page)).toHaveCount(0);
        await expect(menuButton(page)).toHaveAttribute("title", MIC_IN_USE);
      });
    }
  });
}

test("the row says that it is connecting, and can be used with the keyboard", async ({ page }) => {
  await openApp(page, { open: "slow" });
  await openChooser(page);
  await micRow(page).focus();
  await page.keyboard.press("Enter");
  await expect(micRow(page)).toContainText("Connecting");
  await shot(page, "connecting");
  await expect(menuButton(page)).toHaveAttribute("title", MIC_IN_USE);
});

test("a problem is not shown again when the chooser is opened later", async ({ page }) => {
  await openApp(page, { picker: "closed" });
  await openChooser(page);
  await micRow(page).click();
  await expect(problem(page)).toBeVisible();
  await page.keyboard.press("Escape");
  await openChooser(page);
  await expect(problem(page)).toHaveCount(0);
});

test("a mic that the site may already use is chosen without the browser's list", async ({ page }) => {
  await openApp(page, { known: true });
  await expect(toast(page, `Mic detected: ${NAME}`)).toBeVisible();
  await expect(menuButton(page)).toHaveAttribute("title", MIC_IN_USE);
  await listen(page);
  expect((await snapshot(page)).liveMaxFreq).toBe(RATE / 2);
  expect((await control.stats(page)).requests).toBe(0);
});

test("Echo separation draws the calls of live sound at a high rate, at their places", async ({ page }) => {
  test.setTimeout(90_000);
  await page.addInitScript(() => localStorage.setItem("oversample_source_layers_on", "true"));
  await openApp(page, { known: true });
  await expect(menuButton(page)).toHaveAttribute("title", MIC_IN_USE);
  await listen(page);
  type Live = { liveTotalTime: number; scrollOffset: number; visibleTime: number };
  const live = async () => (await snapshot(page)) as unknown as Live;
  await expect.poll(async () => (await live()).liveTotalTime, { timeout: 30_000 }).toBeGreaterThan(5);
  /** The opaque columns, in seconds, and the time of the newest sound. */
  const look = () =>
    page.evaluate(() => {
      const s = (window as unknown as { __oversample_test: () => Live }).__oversample_test();
      const c = document.querySelector<HTMLCanvasElement>(".source-layers-canvas")!;
      const { data } = c.getContext("2d")!.getImageData(0, 0, c.width, c.height);
      const times: number[] = [];
      // The part of the picture from 45 to 75 kHz, in the middle of each call.
      const row = (khz: number) => Math.round((1 - khz / 96) * c.height);
      for (let x = 0; x < c.width; x++)
        for (let y = row(75); y < row(45); y++)
          if (data[(y * c.width + x) * 4 + 3] > 100) {
            times.push(s.scrollOffset + ((x + 0.5) / c.width) * s.visibleTime);
            break;
          }
      return { times, end: s.liveTotalTime, column: s.visibleTime / c.width };
    });
  await expect.poll(async () => { const l = await look(); return l.end - Math.max(0, ...l.times); }).toBeLessThan(1.5);
  const { times, column } = await look();
  // A call starts in each 100 ms and lasts 5 ms.
  const calls = new Set(times.map((t) => Math.round((t - 0.0025) / 0.1)));
  expect(calls.size).toBeGreaterThan(20);
  const off = times.filter((t) => Math.abs(t - 0.0025 - Math.round((t - 0.0025) / 0.1) * 0.1) > 0.012 + column);
  expect(off.length).toBeLessThan(times.length / 10);
  await shot(page, "live-echo");
});

test("the Line drawing has a live bat in real time, up to 150 kHz, with HFR on", async ({ page }) => {
  test.setTimeout(90_000);
  await page.addInitScript(() => {
    localStorage.setItem("oversample_pip_drawing", "true");
    const kept = ((window as any).__drawn = { start: [] as number[], at: 0 });
    let real: any;
    Object.defineProperty(window, "oversampleLineDrawing", {
      configurable: true,
      get: () => real,
      set(o) {
        real = {
          ...o,
          start: (el: unknown, ...a: number[]) => ((kept.start = [a[1], a[4], a[5]]), o.start(el, ...a)),
          frame: (el: unknown, t: number, ...a: unknown[]) => ((kept.at = t), o.frame(el, t, ...a)),
        };
      },
    });
  });
  await openApp(page, { known: true });
  await expect(menuButton(page)).toHaveAttribute("title", MIC_IN_USE);
  await listen(page);
  const drawn = () => page.evaluate(() => (window as any).__drawn as { start: number[]; at: number });
  const hfr = page.locator(".hearing-bar .hfr-switch .switch-btn-top");
  await expect.poll(async () => (await drawn()).at, { timeout: 30_000 }).toBeGreaterThan(1);
  if ((await drawn()).start[1] === 1) await hfr.click();
  await expect.poll(async () => (await drawn()).start, { timeout: 30_000 }).toEqual([RATE, 10, 1]);
  const late = () =>
    page.evaluate(() => (window as any).__oversample_test().liveTotalTime - (window as any).__drawn.at);
  await expect.poll(late, { timeout: 30_000 }).toBeLessThan(0.6);
  const lit = () =>
    page.locator('.pip-box[data-pip="drawing"] .pip-drawing-host canvas').evaluate((c: HTMLCanvasElement) => {
      const px = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
      let n = 0;
      for (let i = 0; i < px.length; i += 4) n += px[i + 3] > 40 && px[i] + px[i + 1] + px[i + 2] > 120 ? 1 : 0;
      return n / (px.length / 4);
    });
  await expect.poll(lit, { timeout: 30_000 }).toBeGreaterThan(0.005);
  await shot(page, "live-line-drawing");
  // Live sound is never slower, whatever is chosen for playback.
  await page.locator('button[title^="TE"]').first().click();
  await page.waitForTimeout(1500);
  expect((await drawn()).start).toEqual([RATE, 10, 1]);
});

test("after a reload, a known mic is chosen again", async ({ page }) => {
  await openApp(page, { known: true });
  await expect(menuButton(page)).toHaveAttribute("title", MIC_IN_USE);
  await setChannels(page, "stereo");
  await listen(page);
  await page.reload();
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await expect(menuButton(page)).toHaveAttribute("title", MIC_IN_USE);
  await listen(page);
  expect((await snapshot(page)).liveMaxFreq).toBe(RATE / 2);
  expect((await control.stats(page)).requests).toBe(0);
});

test("a known mic is chosen when it is plugged in later", async ({ page }) => {
  await openApp(page, { known: true, pluggedIn: false });
  await expect(menuButton(page)).not.toHaveAttribute("title", MIC_IN_USE);
  await control.plugIn(page);
  await expect(menuButton(page)).toHaveAttribute("title", MIC_IN_USE);
  expect((await control.stats(page)).requests).toBe(0);
});

test("a mic that cannot be opened when Monitor is pressed opens the chooser, then Monitor starts", async ({ page }) => {
  await withMic(page);
  await control.set(page, { open: "busy" });
  await listenButton(page).click();
  await expect(chooserTitle(page)).toBeVisible();
  await expect(problem(page)).toContainText("Could not open the mic");
  await control.set(page, {});
  await micRow(page).click();
  await expect(chooserTitle(page)).toHaveCount(0);
  await expect.poll(async () => (await snapshot(page)).liveTotalTime, { timeout: 25_000 }).toBeGreaterThan(0.3);
});

test("choosing Browser default in the Mic menu closes the USB mic and listens with the browser's", async ({ page }) => {
  await withMic(page);
  await listen(page);
  await menuButton(page).click();
  await page.locator(".mic-menu .mic-chooser-device-name", { hasText: /^Browser default/ }).click();
  await expect.poll(() => control.opened(page)).toBe(false);
  await expect.poll(async () => (await snapshot(page)).listening).toBe(false);
  await expect(menuButton(page)).not.toHaveAttribute("title", MIC_IN_USE);
  if (await page.locator(".mic-menu-format").getByText("Mic removes sound below").isVisible()) throw new Error("The USB mic's note is still shown");
  await menuButton(page).click();
  const starts = (await control.stats(page)).starts;
  await listen(page);
  expect((await snapshot(page)).liveMaxFreq).toBeLessThan(RATE / 2);
  expect((await control.stats(page)).starts).toBe(starts);
});

// ── Browsers and apps without it ────────────────────────────────────────

test("the mic is hidden until ?batmic=on, which is remembered", async ({ page }) => {
  await page.addInitScript(installFakeMic, { calls: CALLS, setup: {}, sampleAtText: sampleAt.toString() });
  const open = async (address: string) => {
    await load(page, address);
    await openChooser(page);
  };
  await open("/");
  await expect(page.locator(".mic-chooser-group-title", { hasText: "Browser Audio Devices" })).toBeVisible();
  await expect(page.locator(".mic-menu")).not.toContainText("Batchi Bat Mic");
  await shot(page, "chooser-hidden");
  await open("/?batmic=on");
  await expect(micRow(page)).toBeVisible();
  await open("/");
  await expect(micRow(page)).toBeVisible();
  await open("/?batmic=off");
  await expect(micRow(page)).toHaveCount(0);
  await open("/");
  await expect(micRow(page)).toHaveCount(0);
});

test("a browser without WebUSB shows nothing of the mic", async ({ page }) => {
  await page.addInitScript(() => {
    delete (Navigator.prototype as any).usb;
  });
  await load(page);
  expect(await page.evaluate(() => "usb" in navigator)).toBe(false);
  await openChooser(page);
  await expect(page.locator(".mic-chooser-group-title", { hasText: "Browser Audio Devices" })).toBeVisible();
  await expect(page.locator(".mic-menu")).not.toContainText("Batchi Bat Mic");
  await shot(page, "chooser-no-webusb");
});

test("the Tauri apps show nothing of the mic and do not ask WebUSB", async ({ page }) => {
  await page.addInitScript(() => {
    (window as any).__TAURI_INTERNALS__ = {
      transformCallback: () => 0,
      metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
      invoke: (cmd: string) =>
        cmd === "mic_list_devices"
          ? Promise.resolve({ devices: [], host_name: "ALSA" })
          : Promise.reject(`not faked: ${cmd}`),
    };
    Object.defineProperty(navigator, "usb", {
      value: Object.assign(new EventTarget(), {
        getDevices: async () => ((window as any).__asked = true) && [],
      }),
    });
  });
  await load(page);
  await openChooser(page);
  await expect(page.locator(".mic-menu")).not.toContainText("Batchi Bat Mic");
  expect(await page.evaluate(() => (window as any).__asked)).toBeUndefined();
});

// ── Listening ───────────────────────────────────────────────────────────

for (const mode of ["1:1", "HET", "TE", "PS", "ZC"]) {
  test(`${mode} plays sound made from the mic's 192 kHz samples`, async ({ page }) => {
    await page.addInitScript(() => {
      const played = ((window as any).__played = [] as { rate: number; rms: number }[]);
      const start = AudioBufferSourceNode.prototype.start;
      AudioBufferSourceNode.prototype.start = function (...args) {
        if (this.buffer) {
          const d = this.buffer.getChannelData(0);
          played.push({ rate: this.buffer.sampleRate, rms: Math.sqrt(d.reduce((sum, v) => sum + v * v, 0) / d.length) });
        }
        return start.apply(this, args);
      };
    });
    await withMic(page);
    await listen(page);
    await page.locator(`button[title^="${mode}"]`).first().click();
    await page.evaluate(() => void ((window as any).__played.length = 0));
    await expect.poll(() => page.evaluate(() => (window as any).__played.length)).toBeGreaterThan(10);
    const played = (await page.evaluate(() => (window as any).__played)) as { rate: number; rms: number }[];
    expect(played.every((b) => b.rate === RATE)).toBe(true);
    expect(Math.max(...played.slice(-5).map((b) => b.rms))).toBeGreaterThan(1e-4);
  });
}

// ── Recording ───────────────────────────────────────────────────────────

test("a mono recording has the mic's samples, names the mic and its filter", async ({ page }) => {
  await withMic(page);
  await startRecording(page);
  await expect.poll(async () => (await control.stats(page)).wakeLocks).toBe(1);
  await page.waitForTimeout(2_000);
  await shot(page, "recording");
  await recordButton(page).click();
  await expect.poll(async () => (await control.stats(page)).wakeLocks).toBe(0);
  const wav = await saveRecording(page);
  expect(wav.channels).toBe(1);
  expect(wav.samples.length).toBeGreaterThan(1.5 * RATE);
  expect(differences(wav)).toEqual([]);
  expect(guanoField(wav, "Make")).toBe("Batchi");
  expect(guanoField(wav, "Model")).toBe(NAME);
  expect(guanoField(wav, "Samplerate")).toBe(String(RATE));
  expect(guanoField(wav, "Filter HP")).toBe("10.0");
  expect(guanoField(wav, "Oversample|Mic|Filter")).toBe("Removed sound below 10 kHz");
  expect(wav.guano).not.toContain("Lost over USB");

  // The Info panel shows both facts.
  await page.locator(".toolbar button", { hasText: "Info" }).first().click();
  const filter = page.locator(".right-sidebar").getByText("Removed sound below 10 kHz");
  await filter.scrollIntoViewIfNeeded();
  await expect(page.locator(".right-sidebar").getByText("Mic filter", { exact: true })).toBeVisible();
  await expect(page.locator(".right-sidebar")).toContainText(NAME);
  await shot(page, "info");
});

test("a stereo recording that starts while listening has both microphones", async ({ page }) => {
  await withMic(page);
  await setChannels(page, "stereo");
  await listen(page);
  expect((await control.stats(page)).channels).toBe(2);
  await startRecording(page);
  await page.waitForTimeout(1_500);
  await recordButton(page).click();
  const wav = await saveRecording(page);
  expect(wav.channels).toBe(2);
  expect(wav.samples.length / 2).toBeGreaterThan(RATE);
  expect(differences(wav)).toEqual([]);
});

for (const channels of ["mono", "stereo"] as const) {
  test(`lost sound is silent in a ${channels} recording and the times after it are right`, async ({ page }) => {
    await withMic(page);
    await setChannels(page, channels);
    await startRecording(page);
    await page.waitForTimeout(700);
    const lost = 30_000;
    await control.lose(page, lost);
    await expect(toast(page, "Some sound was lost")).toBeVisible();
    await shot(page, `lost-${channels}`);
    await page.waitForTimeout(700);
    await recordButton(page).click();
    const wav = await saveRecording(page);
    const runs = differences(wav);
    expect(runs).toHaveLength(1);
    const [start, length] = runs[0];
    // A lost sample that was 0 by chance is no difference.
    expect(length).toBeGreaterThan(lost - 10);
    expect(length).toBeLessThanOrEqual(lost);
    const silent = wav.samples.subarray(start * wav.channels, (start + length) * wav.channels);
    expect(silent.every((s) => s === 0)).toBe(true);
    expect(guanoField(wav, "Oversample|Audio|Lost over USB")).toBe((lost / RATE).toFixed(3));
  });
}

// A long recording is written to the browser's storage in pieces while it is made
// (src/audio/long_recording.rs, and e2e/long_recording.spec.ts for its other cases).
for (const [channels, end] of [
  ["mono", "stop"],
  ["stereo", "stop"],
  ["stereo", "unplug"],
] as const) {
  test(`a long ${channels} recording has all of the mic's samples and its lost part (${end})`, async ({ page }) => {
    await withMic(page);
    await setChannels(page, channels);
    // Long from 1 s of sound in memory, in pieces of 100,000 bytes.
    await page.evaluate(
      ([from, frames]) => (window as any).__oversample_set_long_recording(from, 100_000, frames),
      [RATE * 4, 256 * 500],
    );
    await startRecording(page);
    await page.waitForTimeout(700);
    const lost = 30_000;
    await control.lose(page, lost);
    await expect(toast(page, "Some sound was lost")).toBeVisible();
    await page.waitForTimeout(3_000);
    if (end === "stop") await recordButton(page).click();
    else await control.unplug(page);
    const wav = await saveRecording(page);
    expect(wav.channels).toBe(channels === "stereo" ? 2 : 1);
    expect(wav.samples.length / wav.channels).toBeGreaterThan(3 * RATE);
    const runs = differences(wav);
    expect(runs).toHaveLength(1);
    expect(runs[0][1]).toBeGreaterThan(lost - 10);
    expect(runs[0][1]).toBeLessThanOrEqual(lost);
    // The lost sound was in a piece by the time of the stop.
    expect(guanoField(wav, "Oversample|Audio|Lost over USB")).toBe((lost / RATE).toFixed(3));
    expect(guanoField(wav, "Filter HP")).toBe("10.0");
  });
}

test("a recording that starts while listening has the sound from before, with its lost part", async ({ page }) => {
  await withMic(page);
  await listen(page);
  const lost = 30_000;
  await control.lose(page, lost);
  await expect(toast(page, "Some sound was lost")).toBeVisible();
  await startRecording(page);
  await page.waitForTimeout(1_000);
  await recordButton(page).click();
  const wav = await saveRecording(page);
  expect(differences(wav)).toHaveLength(1);
  expect(guanoField(wav, "Oversample|Audio|Lost over USB")).toBe((lost / RATE).toFixed(3));
});

test("Channels changed after listening is used by the next recording", async ({ page }) => {
  await withMic(page);
  await listen(page);
  await listenButton(page).click();
  // The app keeps a mic open after listening.
  expect(await control.opened(page)).toBe(true);
  await setChannels(page, "stereo");
  await startRecording(page);
  expect((await control.stats(page)).channels).toBe(2);
  await page.waitForTimeout(1_000);
  await recordButton(page).click();
  const wav = await saveRecording(page);
  expect(wav.channels).toBe(2);
  expect(differences(wav)).toEqual([]);
});

// ── Faults ──────────────────────────────────────────────────────────────

test("the stream is started again when no data arrives while listening", async ({ page }) => {
  await withMic(page);
  await listen(page);
  expect((await control.stats(page)).starts).toBe(1);
  await control.stall(page);
  await expect.poll(async () => (await control.stats(page)).starts, { timeout: 10_000 }).toBe(2);
  const before = (await snapshot(page)).liveTotalTime;
  await expect.poll(async () => (await snapshot(page)).liveTotalTime).toBeGreaterThan(before);
  expect((await snapshot(page)).listening).toBe(true);
});

for (const listening of [false, true]) {
  test(`a recording is kept when no data arrives, ${listening ? "and listening goes on" : "and the mic is closed"}`, async ({
    page,
  }) => {
    await withMic(page);
    await startRecording(page);
    // Listening can be switched on during a recording.
    if (listening) await listenButton(page).click();
    await expect.poll(async () => (await snapshot(page)).listening).toBe(listening);
    await page.waitForTimeout(1_000);
    await control.stall(page);
    await expect(toast(page, "Recording stopped: no data from the USB mic")).toBeVisible({ timeout: 10_000 });
    if (listening) {
      await expect.poll(async () => (await control.stats(page)).starts).toBe(2);
      expect((await snapshot(page)).listening).toBe(true);
      // Listening has a new file, which is selected.
      await page.locator(".file-item", { hasText: "batcap_" }).first().click();
    } else {
      await expect.poll(() => control.opened(page)).toBe(false);
    }
    const wav = await saveRecording(page);
    expect(wav.samples.length).toBeGreaterThan(0.5 * RATE);
    expect(differences(wav)).toEqual([]);
  });
}

test("an impossible frame number stops listening with a message", async ({ page }) => {
  await withMic(page);
  await listen(page);
  await control.jump(page, 6 * RATE);
  await expect(toast(page, "Monitoring stopped: invalid data from the USB mic")).toBeVisible();
  await expect.poll(async () => (await snapshot(page)).listening).toBe(false);
  await expect.poll(() => control.opened(page)).toBe(false);
  // The mic is still chosen.
  await listen(page);
});

test("unplugging while listening stops it, and plugging in again chooses the mic again", async ({ page }) => {
  await withMic(page);
  await listen(page);
  await control.unplug(page);
  await expect(toast(page, "USB mic disconnected")).toBeVisible();
  await expect.poll(async () => (await snapshot(page)).listening).toBe(false);
  await expect(menuButton(page)).not.toHaveAttribute("title", MIC_IN_USE);
  // Monitor does not start with another microphone.
  await listenButton(page).click();
  await expect(chooserTitle(page)).toBeVisible();
  await page.keyboard.press("Escape");
  await control.plugIn(page);
  await expect(menuButton(page)).toHaveAttribute("title", MIC_IN_USE);
  await listen(page);
  expect((await control.stats(page)).requests).toBe(1);
});

test("unplugging while recording keeps the recording", async ({ page }) => {
  await withMic(page);
  await startRecording(page);
  await page.waitForTimeout(1_000);
  await control.unplug(page);
  await expect(toast(page, "Recording stopped: USB mic disconnected")).toBeVisible();
  await shot(page, "unplugged-recording");
  const wav = await saveRecording(page);
  expect(wav.samples.length).toBeGreaterThan(0.5 * RATE);
  expect(differences(wav)).toEqual([]);
  expect(guanoField(wav, "Model")).toBe(NAME);
  expect(guanoField(wav, "Filter HP")).toBe("10.0");
  expect((await control.stats(page)).wakeLocks).toBe(0);
});
