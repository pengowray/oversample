import { test, expect, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";
import { LEFT, readingOf, RIGHT, storeModels, V3_BYTES, V3_CLASSES, V3_FILE, wav as toneWav } from "./fake_classifier";

/**
 * The picture-in-picture boxes over the main view (src/components/pip/):
 * their switches in the Layers menu, moving, resizing and closing them,
 * what the pulse, power spectrum and formants boxes measure, and what the
 * Line drawing box draws and says with a stand-in for its model.
 */

// Fake audio capture, for the test that listens.
test.use({
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${path.resolve(process.cwd(), "e2e", "fixtures", "fake-audio.wav")}`,
    ],
  },
});

const RATE = 192_000;

/** 16-bit mono: the samples of `at(seconds)`, -1 to 1. */
function wav(seconds: number, rate: number, at: (t: number, i: number) => number): Buffer {
  const n = Math.round(rate * seconds);
  const h = Buffer.alloc(44 + n * 2);
  h.write("RIFF", 0);
  h.writeUInt32LE(36 + n * 2, 4);
  h.write("WAVEfmt ", 8);
  h.writeUInt32LE(16, 16);
  h.writeUInt16LE(1, 20);
  h.writeUInt16LE(1, 22);
  h.writeUInt32LE(rate, 24);
  h.writeUInt32LE(rate * 2, 28);
  h.writeUInt16LE(2, 32);
  h.writeUInt16LE(16, 34);
  h.write("data", 36);
  h.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) h.writeInt16LE(Math.round(at(i / rate, i) * 32767), 44 + i * 2);
  return h;
}

/** Quiet white noise, the same on every run. */
const noise = (() => {
  let s = 1;
  return () => {
    s = (s * 1103515245 + 12345) % 2147483648;
    return 0.002 * (s / 1073741824 - 1);
  };
})();

/** A 10 ms burst at 0.25 s, 0.75 s, ...: `low` and `high` Hz in turn. */
const bursts = (seconds: number, low = 30_000, high = 50_000) =>
  wav(seconds, RATE, (t) => {
    const k = Math.floor(t / 0.5);
    const at = (t % 0.5) - 0.25;
    if (at < 0 || at >= 0.01) return noise();
    const edge = Math.min(1, at / 0.001, (0.01 - at) / 0.001);
    return noise() + 0.6 * edge * Math.sin(2 * Math.PI * (k % 2 ? high : low) * t);
  });

type Snap = { currentFile: string | null; playheadTime: number; isPlaying: boolean };
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

const spec = (page: Page) => page.locator(".main-view .chart-stage > canvas").first();
const box = (page: Page, key: string) => page.locator(`.pip-box[data-pip="${key}"]`);
const row = (page: Page, key: string) => page.locator(`[data-pip-row="${key}"] [role="switch"]`);
const facts = (page: Page, key: string) => box(page, key).locator(".pip-facts");

async function open(page: Page, name = "bursts.wav", buffer = bursts(6)): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  await load(page, name, buffer);
  return errors;
}

async function load(page: Page, name = "bursts.wav", buffer = bursts(6)) {
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer });
  await expect.poll(async () => (await snap(page)).currentFile).toBe(name);
  await expect(spec(page)).toBeVisible({ timeout: 30_000 });
}

/** Presses the boxes' switches in the Layers menu. */
async function toggle(page: Page, ...keys: string[]) {
  await page.locator(".overlays-btn").click();
  for (const key of keys) await row(page, key).click();
  await page.keyboard.press("Escape");
}

/** Puts the pointer on the spectrogram at `t` seconds of a file `seconds` long. */
async function pointAt(page: Page, t: number, seconds: number) {
  const r = (await spec(page).boundingBox())!;
  const x = await page.evaluate(
    ({ t, w }) => {
      const s = (window as any).__oversample_test();
      return ((t - s.scrollOffset) * s.zoom) / s.timeRes < w ? ((t - s.scrollOffset) * s.zoom) / s.timeRes : -1;
    },
    { t, w: r.width },
  );
  expect(x, `${t} s of ${seconds} s is in view`).toBeGreaterThanOrEqual(0);
  // Between the boxes at the top and the ones at the bottom.
  await page.mouse.move(r.x + x - 2, r.y + r.height * 0.5);
  await page.mouse.move(r.x + x, r.y + r.height * 0.5);
}

test("a box opens from the Layers menu, closes with its button and is kept", async ({ page }) => {
  const errors = await open(page);
  await expect(box(page, "pulse")).toHaveCount(0);
  await toggle(page, "pulse", "spectrum");
  await expect(box(page, "pulse")).toBeVisible();
  await expect(box(page, "spectrum")).toBeVisible();

  await box(page, "pulse").getByRole("button", { name: "Close Pulse close-up" }).click();
  await expect(box(page, "pulse")).toHaveCount(0);
  await page.locator(".overlays-btn").click();
  await expect(row(page, "pulse")).toHaveAttribute("aria-checked", "false");
  await expect(row(page, "spectrum")).toHaveAttribute("aria-checked", "true");

  await page.reload();
  // Not over the start screen.
  await expect(page.locator(".overlays-btn")).toBeVisible({ timeout: 30_000 });
  await expect(page.locator(".pip-box")).toHaveCount(0);
  await load(page);
  await expect(box(page, "spectrum")).toBeVisible();
  await expect(box(page, "pulse")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("the pulse box shows the pulse at the pointer and marks it", async ({ page }) => {
  const errors = await open(page);
  await toggle(page, "pulse");
  const title = box(page, "pulse").locator(".pip-detail");
  await pointAt(page, 1.25, 6);
  await expect(title).toHaveText("1.25s");
  await expect(page.locator(".pip-pulse-mark")).toBeVisible();
  await pointAt(page, 0.8, 6);
  await expect(title).toHaveText("0.75s");
  // Nothing is written under the picture.
  await expect(box(page, "pulse").locator(".pip-text")).toHaveCount(0);
  // The pointer on the picture: the values there, in the title bar.
  const r = (await box(page, "pulse").locator("canvas").boundingBox())!;
  await page.mouse.move(r.x + r.width / 2, r.y + r.height / 2);
  await expect(title).toHaveText(/^[\d.]+\skHz, [\d.]+\sms from start$/);
  // The pointer gone, the pulse stays.
  await page.mouse.move(2, 2);
  await page.waitForTimeout(600);
  await expect(title).toHaveText("0.75s");
  expect(errors).toEqual([]);
});

/** Sweeps of 4 to 24 ms, one every 0.4 s: [ms, from Hz, to Hz]. */
const SWEEPS = [
  [5, 70_000, 40_000],
  [4, 62_000, 45_000],
  [12, 48_000, 40_000],
  [6, 80_000, 36_000],
  [24, 41_000, 38_000],
  [5, 66_000, 42_000],
] as const;
const sweeps = (seconds: number) =>
  wav(seconds, RATE, (t) => {
    const [ms, from, to] = SWEEPS[Math.floor(t / 0.4) % SWEEPS.length];
    const [at, length] = [(t % 0.4) - 0.2, ms / 1000];
    if (at < 0 || at >= length) return noise();
    const edge = Math.min(1, at / 0.0005, (length - at) / 0.0005);
    return noise() + 0.6 * edge * Math.sin(2 * Math.PI * (from * at + ((to - from) * at * at) / (2 * length)));
  });

/** What the pulse box has shown in each frame since `watchPulse`: the
 * picture's size, the outline's size on the spectrogram, and the times. */
type PulseSeen = { picture: string[]; outline: string[]; times: string[] };
async function watchPulse(page: Page) {
  await page.evaluate(() => {
    const seen = { picture: new Set<string>(), outline: new Set<string>(), times: new Set<string>() };
    (window as any).pulseSeen = seen;
    const size = (e: Element | null) => {
      const r = e?.getBoundingClientRect();
      return r && `${Math.round(r.width)} x ${Math.round(r.height)}`;
    };
    const look = () => {
      const box = document.querySelector('.pip-box[data-pip="pulse"]');
      const picture = size(box?.querySelector("canvas") ?? null);
      const outline = document.querySelector<HTMLElement>(".pip-pulse-mark");
      const time = box?.querySelector(".pip-detail")?.textContent;
      if (picture) seen.picture.add(picture);
      if (outline) seen.outline.add(size(outline)!);
      // Not the values at the pointer, which take its place.
      if (time && /^[\d.]+s$/.test(time)) seen.times.add(time);
      requestAnimationFrame(look);
    };
    look();
  });
}
const pulseSeen = (page: Page): Promise<PulseSeen> =>
  page.evaluate(() => {
    const s = (window as any).pulseSeen;
    return { picture: [...s.picture], outline: [...s.outline], times: [...s.times] };
  });

test("the pulse box keeps its size and scale from pulse to pulse", async ({ page }) => {
  // Narrow, where a longer text about the pulse took a second line.
  await page.addInitScript(() =>
    localStorage.setItem("oversample_pip_places", JSON.stringify({ pulse: { x: 1, y: 0, size: [240, 200] } })),
  );
  const errors = await open(page, "sweeps.wav", sweeps(6));
  await toggle(page, "pulse");
  const pulse = box(page, "pulse");
  await expect(pulse.locator(".pip-detail")).not.toBeEmpty();
  await expect(page.locator(".pip-pulse-mark")).toBeVisible();
  await watchPulse(page);

  // The pointer over the spectrogram, over the picture and back.
  for (const t of [0.2, 0.6, 1.0, 1.4, 1.8]) {
    await pointAt(page, t, 6);
    await expect(pulse.locator(".pip-detail")).toHaveText(`${t.toFixed(2)}s`);
    const r = (await pulse.locator("canvas").boundingBox())!;
    await page.mouse.move(r.x + r.width / 2, r.y + r.height / 2);
    await page.waitForTimeout(150);
  }
  await page.mouse.move(2, 2);
  await page.keyboard.press("Space");
  await expect.poll(async () => (await pulseSeen(page)).times.length, { timeout: 20_000 }).toBeGreaterThanOrEqual(12);

  const seen = await pulseSeen(page);
  expect.soft(seen.picture, "sizes of the picture").toHaveLength(1);
  // The outline is round what the picture shows, so its size is the scale.
  expect(seen.outline, "sizes of the outline").toHaveLength(1);
  expect(errors).toEqual([]);
});

test("the wheel over the pulse box sets its time scale until another file is opened", async ({ page }) => {
  const errors = await open(page);
  await toggle(page, "pulse");
  const pulse = box(page, "pulse");
  const auto = pulse.getByRole("button", { name: "Auto" });
  const lock = pulse.getByRole("button", { name: "Lock" });
  const mark = page.locator(".pip-pulse-mark");
  const outline = async () => Math.round((await mark.boundingBox())?.width ?? 0);
  await pointAt(page, 1.255, 6);
  await expect(pulse.locator(".pip-detail")).toHaveText("1.25s");
  await expect(mark).toBeVisible();
  const first = await outline();
  await expect(auto).toHaveCount(0);
  const before = (await snap(page)) as any;
  const lockAt = await lock.boundingBox();

  const over = async () => {
    const r = (await pulse.locator("canvas").boundingBox())!;
    await page.mouse.move(r.x + r.width / 2, r.y + r.height / 2);
  };
  const turn = async (steps: number) => {
    await over();
    for (let i = 0; i < Math.abs(steps); i++) await page.mouse.wheel(0, Math.sign(steps) * 100);
  };
  // Down: more time in the picture, so a wider outline.
  await turn(4);
  await expect.poll(outline).toBeGreaterThan(2 * first);
  // The last steps of the wheel may still be on their way.
  await expect
    .poll(async () => {
      const width = await outline();
      await page.waitForTimeout(200);
      return (await outline()) - width;
    })
    .toBe(0);
  await expect(auto).toBeVisible();
  // The main view has not moved, and neither has Lock.
  const after = (await snap(page)) as any;
  expect([after.zoom, after.scrollOffset]).toEqual([before.zoom, before.scrollOffset]);
  expect(await lock.boundingBox()).toEqual(lockAt);

  // Every pulse has the chosen scale, also during playback and with Lock.
  const wide = await outline();
  await page.mouse.move(2, 2);
  await watchPulse(page);
  await page.keyboard.press("Space");
  await expect.poll(async () => (await pulseSeen(page)).times.length, { timeout: 20_000 }).toBeGreaterThanOrEqual(3);
  const widths = (await pulseSeen(page)).outline.map((o) => Number(o.split(" x ")[0]));
  for (const w of widths) expect(Math.abs(w - wide), `${w} px, not ${wide}`).toBeLessThanOrEqual(1);
  await page.keyboard.press("Space");
  await lock.click();
  await turn(-2);
  await expect.poll(outline).toBeLessThan(0.6 * wide);
  await auto.click();
  await expect.poll(async () => Math.abs((await outline()) - first)).toBeLessThanOrEqual(1);
  await expect(auto).toHaveCount(0);
  await lock.click();

  await turn(3);
  await expect(auto).toBeVisible();
  await load(page, "sweeps.wav", sweeps(6));
  await expect(pulse.locator(".pip-detail")).not.toBeEmpty();
  await expect(auto).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("the pulse box has the pulses' detailed pictures before it shows them", async ({ page }) => {
  const errors = await open(page, "sweeps.wav", sweeps(10));
  await toggle(page, "pulse");
  const pulse = box(page, "pulse");
  const picture = pulse.locator("canvas");
  await page.mouse.move(2, 2);
  await expect(picture).toHaveAttribute("data-detail", "full", { timeout: 20_000 });

  // For each pulse: how detailed its first picture is, and how long after the
  // pulse's start it comes.
  await page.evaluate(() => {
    const seen: { time: string; detail: string | null; late: number }[] = [];
    (window as any).firstPictures = seen;
    const box = document.querySelector('.pip-box[data-pip="pulse"]')!;
    let last = box.querySelector(".pip-detail")!.textContent;
    const look = () => {
      const time = box.querySelector(".pip-detail")!.textContent!;
      if (time !== last && /^[\d.]+s$/.test(time)) {
        const at = (window as any).__oversample_test().playheadTime;
        seen.push({ time, detail: box.querySelector("canvas")!.getAttribute("data-detail"), late: at - parseFloat(time) });
      }
      last = time;
      requestAnimationFrame(look);
    };
    look();
  });
  type First = { time: string; detail: string; late: number };
  const first = (): Promise<First[]> => page.evaluate(() => (window as any).firstPictures);

  // Paused: those of the pulses in view, made while nothing else is done.
  await page.waitForTimeout(3000);
  const now = parseFloat(await pulse.locator(".pip-detail").innerText());
  const other = now > 1.5 ? now - 0.8 : now + 0.8;
  await pointAt(page, other, 10);
  await expect.poll(async () => (await first()).length).toBe(1);
  expect((await first())[0]).toMatchObject({ time: `${other.toFixed(2)}s`, detail: "full" });
  await page.mouse.move(2, 2);

  // Playing: that of the next pulse is made while the one before is shown.
  await page.keyboard.press("Space");
  await expect.poll(async () => (await first()).length, { timeout: 20_000 }).toBeGreaterThanOrEqual(11);
  const played = (await first()).slice(1);
  const detailed = played.filter((p) => p.detail === "full");
  expect(detailed.length, JSON.stringify(played)).toBeGreaterThanOrEqual(played.length * 0.7);
  const late = played.map((p) => p.late).sort((a, b) => a - b);
  expect(late[0], "not before the pulse is played").toBeGreaterThan(-0.05);
  expect(late[late.length >> 1], "s after it is played").toBeLessThan(0.15);
  expect(errors).toEqual([]);
});

test("the pulse box follows playback, and Lock keeps one pulse", async ({ page }) => {
  await open(page);
  await toggle(page, "pulse");
  await page.mouse.move(2, 2);
  await page.keyboard.press("Space");
  const time = () => box(page, "pulse").locator(".pip-detail").innerText();
  // A pulse near the start. Before playback the box has one from the middle.
  // Each shows for 0.5 s, so on a busy computer a poll can miss one.
  await expect.poll(time, { intervals: [100] }).toMatch(/^[01]\.[27]5s$/);
  await box(page, "pulse").getByRole("button", { name: "Lock" }).click();
  const kept = await time();
  await page.waitForTimeout(1200);
  expect(await time()).toBe(kept);
  await box(page, "pulse").getByRole("button", { name: "Lock" }).click();
  await expect.poll(time).not.toBe(kept);
  // Not a pulse the play position has yet to reach.
  expect(parseFloat(await time())).toBeLessThanOrEqual((await snap(page)).playheadTime + 0.05);
});

test("in a timeline the pulse box has the timeline's times", async ({ page }) => {
  // Two recordings of 2 s that started 3 s apart: the app takes the times
  // from the files' modified times.
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-pip-"));
  const files = [bursts(2), bursts(2, 40_000, 70_000)].map((b, i) => {
    const file = path.join(dir, `26040${i + 1}_clip.wav`);
    fs.writeFileSync(file, b);
    const end = Date.UTC(2026, 3, 1, 20) / 1000 + i * 3 + 2;
    fs.utimesSync(file, end, end);
    return file;
  });
  await page.goto("/");
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(files);
  await expect(page.locator(".file-item:not(.loading)")).toHaveCount(2, { timeout: 30_000 });
  await page.getByRole("button", { name: /^Project/ }).first().click();
  await page.getByRole("button", { name: "Create project" }).click();
  const item = (name: string) => page.locator(".project-file-item", { hasText: name });
  await item("260401_clip.wav").click();
  await item("260402_clip.wav").click({ modifiers: ["Control"] });
  await page.getByRole("button", { name: "Create Timeline" }).click();
  await expect(spec(page)).toBeVisible();
  await toggle(page, "pulse");
  // The middle of the view is between the recordings.
  await expect(box(page, "pulse").locator(".pip-empty")).toHaveText("No pulse found. Point at a pulse in the spectrogram.");

  for (const t of [0.755, 3.255]) {
    // The timeline, 5 s long, fills the view.
    const canvas = (await spec(page).boundingBox())!;
    const x = canvas.x + (t / 5) * canvas.width;
    await page.mouse.move(x - 2, canvas.y + canvas.height * 0.6);
    await page.mouse.move(x, canvas.y + canvas.height * 0.6);
    await expect(box(page, "pulse").locator(".pip-detail")).toHaveText(`${(t - 0.005).toFixed(2)}s`);
    // The outline is round the pointer.
    const mark = (await page.locator(".pip-pulse-mark").boundingBox())!;
    expect(Math.abs(mark.x + mark.width / 2 - x)).toBeLessThan(8);
  }
});

/** Opens the bursts as demo XC815138, a Greater Mouse-eared Bat. */
async function openMyotis(page: Page) {
  const meta = { id: "815138", en: "Greater Mouse-eared Bat", gen: "Myotis", sp: "myotis", cnt: "Netherlands" };
  const files = { filename: "XC815138 demo.wav", metadata: "XC815138 demo.xc.json" };
  const sounds = [{ en: meta.en, ...files, source: "xeno-canto", species: "Myotis myotis", xc_id: 815138 }];
  await page.route(/archive\.oversample\.com|cdn\.jsdelivr\.net\/gh\/pengowray/, (route) => {
    const url = route.request().url();
    if (url.endsWith("/index.json")) return route.fulfill({ json: { version: 1, sounds } });
    if (url.endsWith(".xc.json")) return route.fulfill({ json: meta });
    if (url.endsWith(".wav")) return route.fulfill({ contentType: "audio/wav", body: bursts(6) });
    return route.fulfill({ status: 404, body: "" });
  });
  await page.goto("/#XC815138");
  await expect(page.locator(".toolbar-badge-row .badge-sample-rate")).toBeVisible({ timeout: 30_000 });
}

test("the typical call is drawn beside the pulse, or on top of it with Overlay", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await openMyotis(page);
  await toggle(page, "pulse");
  await pointAt(page, 0.755, 6);
  const pulse = box(page, "pulse");
  const title = pulse.locator(".pip-detail");
  await expect(title).toHaveText("0.75s");
  // Nothing to overlay without the Bat book.
  const overlay = pulse.getByRole("button", { name: "Overlay" });
  await expect(overlay).toHaveCount(0);

  await page.locator(".bat-book-switch .switch-btn-top").click();
  await pointAt(page, 0.755, 6);
  await expect(pulse.locator(".pip-typical-name")).toHaveText(/^Right: Greater .*, typical search calls$/);
  await expect(overlay).toHaveAttribute("aria-pressed", "false");
  // At the picture's right end: the typical call has no place in time there.
  const atRightEnd = async () => {
    const r = (await pulse.locator("canvas").boundingBox())!;
    await page.mouse.move(r.x + r.width - 8, r.y + 30);
    return title.innerText();
  };
  expect(await atRightEnd()).toMatch(/^[\d.]+\s*kHz$/);

  await overlay.click();
  await expect(pulse.locator(".pip-typical-name")).toHaveText(/^Line: Greater .*, typical search calls$/);
  await expect(overlay).toHaveAttribute("aria-pressed", "true");
  expect(await atRightEnd()).toMatch(/^[\d.]+\s*kHz, [\d.]+\s*ms from start$/);

  // Kept.
  await page.reload();
  await expect(page.locator(".toolbar-badge-row .badge-sample-rate")).toBeVisible({ timeout: 30_000 });
  if (!(await page.locator(".species-lane").first().isVisible())) {
    await page.locator(".bat-book-switch .switch-btn-top").click();
  }
  await pointAt(page, 0.755, 6);
  await expect(overlay).toHaveAttribute("aria-pressed", "true");
  expect(errors).toEqual([]);
});

test("the Layers button is lit while something in its menu is on", async ({ page }) => {
  await open(page);
  const button = page.locator(".overlays-btn");
  await expect(button).not.toHaveClass(/active/);
  await expect(button).toHaveAttribute("title", "Layers: overlays and boxes on the spectrogram");
  await toggle(page, "pulse", "spectrum");
  await expect(button).toHaveClass(/active/);
  await expect(button).toHaveAttribute("title", /\nOn: Bat book \(box\), Power spectrum \(box\)$/);
  for (const name of ["Pulse close-up", "Power spectrum"]) {
    await page.getByRole("button", { name: `Close ${name}` }).click();
  }
  await expect(button).not.toHaveClass(/active/);
});

test("a box moves and resizes without touching the spectrogram", async ({ page }) => {
  await open(page);
  await toggle(page, "pulse");
  const before = (await box(page, "pulse").boundingBox())!;
  await page.mouse.move(before.x + 40, before.y + 12);
  await page.mouse.down();
  await page.mouse.move(before.x - 160, before.y + 112, { steps: 5 });
  await page.mouse.up();
  const moved = (await box(page, "pulse").boundingBox())!;
  expect(moved.x).toBeCloseTo(before.x - 200, 0);
  expect(moved.y).toBeCloseTo(before.y + 100, 0);

  // The bottom left corner: the top right one stays.
  await page.mouse.move(moved.x + 2, moved.y + moved.height - 2);
  await page.mouse.down();
  await page.mouse.move(moved.x - 58, moved.y + moved.height + 38, { steps: 5 });
  await page.mouse.up();
  const sized = (await box(page, "pulse").boundingBox())!;
  expect(sized.width).toBeCloseTo(moved.width + 60, 0);
  expect(sized.height).toBeCloseTo(moved.height + 40, 0);
  expect(sized.x + sized.width).toBeCloseTo(moved.x + moved.width, 0);
  expect(sized.y).toBeCloseTo(moved.y, 0);

  const selection = await page.evaluate(() => (window as any).__oversample_test().selection ?? null);
  expect(selection).toBeNull();
  await page.reload();
  await load(page);
  const again = (await box(page, "pulse").boundingBox())!;
  expect(again.width).toBeCloseTo(sized.width, 0);
});

test("every box fills the window with a play bar, and Escape makes it small again", async ({ page }) => {
  const errors = await open(page);
  const keys = ["pulse", "spectrum", "formants", "map", "drawing", "birds"];
  const view = page.viewportSize()!;
  for (const key of keys) {
    await toggle(page, key);
    const small = (await box(page, key).boundingBox())!;
    await box(page, key).getByRole("button", { name: "Fill the window" }).click();
    await expect
      .poll(async () => await box(page, key).boundingBox())
      .toEqual({ x: 0, y: 0, width: view.width, height: view.height });
    // The play bar is under the picture, not over it.
    const bar = (await box(page, key).locator(".pip-play-bar").boundingBox())!;
    const picture = (await box(page, key).locator(".pip-body > *").first().boundingBox())!;
    expect(picture.y + picture.height, key).toBeLessThanOrEqual(bar.y);
    expect(picture.height, key).toBeGreaterThan(view.height * 0.7);
    await page.keyboard.press("Escape");
    await expect.poll(async () => await box(page, key).boundingBox()).toEqual(small);
    await toggle(page, key);
  }
  expect(errors).toEqual([]);
});

test("a large pulse box keeps its pulse until the play position moves", async ({ page }) => {
  await open(page);
  await toggle(page, "pulse");
  const at = box(page, "pulse").locator(".pip-detail");
  await expect(at).toHaveText(/s$/);
  const before = (await at.textContent())!;
  await box(page, "pulse").getByRole("button", { name: "Fill the window" }).click();
  await page.waitForTimeout(500);
  await expect(at).toHaveText(before);
  // The slider chooses the pulse then, as the pointer does on the spectrogram.
  const slider = box(page, "pulse").getByRole("slider", { name: "Play position" });
  await slider.fill("4.25");
  await expect(at).toHaveText("4.25s");
  await slider.fill("1.75");
  await expect(at).toHaveText("1.75s");
});

test("on an upright phone the boxes are in a strip under the time axis", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 });
  const errors = await open(page);
  const layer = page.locator(".pip-layer");
  const spectrogram = async () => (await spec(page).boundingBox())!;
  const before = (await spectrogram()).height;
  await toggle(page, "pulse", "spectrum");
  await expect(layer).toHaveClass(/strip/);

  // Side by side, inside the window and under the time axis.
  const [strip, axis] = [(await layer.boundingBox())!, (await page.locator(".view-bottom-row").first().boundingBox())!];
  expect(strip.x).toBe(0);
  expect(strip.width).toBe(375);
  expect(strip.y).toBeGreaterThanOrEqual(axis.y + axis.height - 1);
  const [a, b] = [(await box(page, "pulse").boundingBox())!, (await box(page, "spectrum").boundingBox())!];
  expect(a.y).toBe(b.y);
  expect(b.x).toBeGreaterThanOrEqual(a.x + a.width);
  expect(b.x + b.width).toBeLessThanOrEqual(375);
  await expect.poll(async () => before - (await spectrogram()).height).toBeCloseTo(strip.height, 0);
  await expect(box(page, "pulse").locator(".pip-corner").first()).toBeHidden();

  // Four boxes scroll sideways, to the last one's right end.
  await toggle(page, "formants", "map");
  await layer.evaluate((e) => (e.scrollLeft = e.scrollWidth));
  await expect
    .poll(async () => {
      const r = (await box(page, "map").boundingBox())!;
      return r.x + r.width;
    })
    .toBeLessThanOrEqual(375);

  // Too little height for a strip: over the spectrogram, as on a desktop.
  await page.setViewportSize({ width: 375, height: 600 });
  await expect(layer).not.toHaveClass(/strip/);
  await page.setViewportSize({ width: 375, height: 812 });
  await expect(layer).toHaveClass(/strip/);

  // With the last box closed, the spectrogram has its height back.
  await toggle(page, "pulse", "spectrum", "formants", "map");
  await expect(layer).not.toHaveClass(/strip/);
  await expect.poll(async () => (await spectrogram()).height).toBeCloseTo(before, 0);
  expect(errors).toEqual([]);
});

/** The frequency of the highest point of the power spectrum box's line, kHz. */
const loudestKhz = (page: Page) =>
  box(page, "spectrum")
    .locator(".pip-chart")
    .evaluate((el) => {
      const line = (window as any).echarts?.getInstanceByDom(el)?.getOption().series.find((s: any) => s.id === "now");
      const points: [number, number][] = line?.data ?? [];
      return points.reduce((a, b) => (b[1] > a[1] ? b : a), [0, -Infinity])[0];
    });

test("the power spectrum box shows the sound at the pointer, with values only on its chart", async ({ page }) => {
  const errors = await open(page);
  await toggle(page, "spectrum");
  const spectrum = box(page, "spectrum");
  await pointAt(page, 1.255, 6);
  await expect.poll(() => loudestKhz(page)).toBeCloseTo(30, 0);
  await pointAt(page, 0.755, 6);
  await expect.poll(() => loudestKhz(page)).toBeCloseTo(50, 0);
  await expect(spectrum.locator(".pip-detail")).toHaveText(/^0\.7\ds$/);
  // No text that changes with the sound.
  await expect(spectrum.locator(".pip-text")).toHaveCount(0);
  const chart = (await spectrum.locator(".pip-chart").boundingBox())!;
  await page.mouse.move(chart.x + chart.width / 2, chart.y + chart.height / 2);
  await expect(spectrum.locator(".pip-chart")).toContainText(/[\d.]+ kHz.*Average: \u2212?\d+ dB/s);
  expect(errors).toEqual([]);
});

test("the formants box measures a vowel, and says when there is no voice", async ({ page }) => {
  // A buzz of 120 Hz through resonances at 700, 1200 and 2600 Hz for the
  // first 1.5 s, then noise.
  const rate = 48_000;
  const y = [0, 0, 0].map(() => [0, 0]);
  const poles = [
    [700, 80],
    [1200, 90],
    [2600, 120],
  ].map(([f, b]) => {
    const r = Math.exp((-Math.PI * b) / rate);
    return [2 * r * Math.cos((2 * Math.PI * f) / rate), -r * r, 1 - r];
  });
  const vowel = wav(3, rate, (t, i) => {
    let v = t < 1.5 && i % 400 === 0 ? 1 : 0;
    poles.forEach(([a, b, g], k) => {
      v = g * v * 4 + a * y[k][0] + b * y[k][1];
      y[k] = [v, y[k][0]];
    });
    return Math.max(-0.9, Math.min(0.9, v * 0.8)) + noise();
  });
  const errors = await open(page, "vowel.wav", vowel);
  await toggle(page, "formants");
  await pointAt(page, 1, 3);
  await expect(facts(page, "formants")).toContainText(/F1 (6[5-9]\d|7[0-4]\d)/);
  await expect(facts(page, "formants")).toContainText(/F2 1[12]\d\d/);
  await pointAt(page, 2.6, 3);
  await expect(facts(page, "formants")).toHaveText("No voice detected");

  // The same while playing, where only the new sound is measured each time.
  await page.mouse.move(2, 2);
  await page.keyboard.press("Space");
  const time = async () => parseFloat(await box(page, "formants").locator(".pip-detail").innerText());
  await expect.poll(time, { intervals: [50] }).toBeGreaterThan(0.7);
  await expect(facts(page, "formants")).toContainText(/F1 (6[5-9]\d|7[0-4]\d)/);
  await expect(facts(page, "formants")).toHaveText("No voice detected");
  expect(errors).toEqual([]);
});

/** 2 s of a piano, then 2 s of speech. */
const PIANO_THEN_SPEECH = "research/small-models/app/test.wav";

test("the formants box has a path through the vowels where there is speech", async ({ page }) => {
  const errors = await open(page, "speech.wav", fs.readFileSync(PIANO_THEN_SPEECH));
  await toggle(page, "formants");
  const series = (id: string) =>
    box(page, "formants").locator(".pip-chart").evaluate((el, id) => {
      const chart = (window as any).oversampleCharts.chartFor(el);
      return (chart.getOption()?.series ?? []).find((s: any) => s.id === id)?.data?.length ?? 0;
    }, id);
  await pointAt(page, 3.2, 4);
  await expect.poll(() => series("path"), { timeout: 30_000 }).toBeGreaterThan(4);
  expect(await series("names")).toBe(5);
  // The pointer leaves: the same moment stays, also when its speech sounds are
  // looked for again. The middle of the view is 2 s.
  const when = await box(page, "formants").locator(".pip-detail").innerText();
  await page.mouse.move(5, 5);
  await page.waitForTimeout(1000);
  await expect(box(page, "formants").locator(".pip-detail")).toHaveText(when);
  expect(await series("path")).toBeGreaterThan(4);
  // The piano has formants to the measurement, but it has no vowels.
  await pointAt(page, 1.2, 4);
  await expect.poll(() => series("path")).toBe(0);
  expect(await series("names")).toBe(0);
  expect(errors).toEqual([]);
});

test("the latent space box offers the model, then shows the best match while playing", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const map = box(page, "map");
  const tones = toneWav([LEFT], 0x4);

  // Without the model: what it is and a button. Nothing is downloaded.
  const classes = 6522;
  await storeModels(page, { analyse: false, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes }, []);
  await load(page, "tones.wav", tones);
  await toggle(page, "map");
  await expect(map.getByRole("button", { name: "Download BirdNET (67 MB)" })).toBeVisible();

  // With stand-in files the size of the real ones, and a stand-in worker.
  const names = Array.from({ length: classes }, (_, i) => `Genus species${i}_Species ${i}`).join("\n");
  await storeModels(page, { analyse: false, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes, embedding: 1024 }, [
    { name: "birdnet-v2.4-embeddings-fp32.onnx", bytes: 66_932_350 },
    { name: "birdnet-v2.4-labels.txt", bytes: 259_894, text: names },
  ]);
  await page.goto("/");
  await load(page, "tones.wav", tones);
  await expect(map).toBeVisible();
  await page.keyboard.press("Space");
  await expect(facts(page, "map")).toHaveText(/^Best match: Species 0, 0\.90$/, { timeout: 20_000 });
  await expect(map.locator("canvas").first()).toBeVisible();
  await expect(map.locator(".pip-empty")).toHaveCount(0);
  await page.screenshot({ path: "test-results/pip-map.png" });

  // Closing the box stops the model's readings.
  await map.getByRole("button", { name: "Close Latent space" }).click();
  await expect(map).toHaveCount(0);
  expect(errors).toEqual([]);
});

/** How much of the Line drawing box is drawn on, 0 to 1, and a sum that
 * changes when the drawing does. */
const drawn = (page: Page) =>
  box(page, "drawing")
    .locator("canvas")
    .evaluate((c: HTMLCanvasElement) => {
      const px = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
      let [on, sum] = [0, 0];
      for (let i = 0; i < px.length; i += 4) {
        if (px[i + 3] > 40 && px[i] + px[i + 1] + px[i + 2] > 90) on++;
        sum = (sum * 31 + px[i] + px[i + 1] * 3 + px[i + 2] * 7) % 1_000_003;
      }
      return { share: on / (px.length / 4), sum };
    });

/** Picks a style of the Line drawing box, which has a list where five buttons
 * don't fit, and in a narrow box has the styles in its Show menu. */
async function pickStyle(page: Page, style: string) {
  const drawing = box(page, "drawing");
  const list = drawing.locator(".pip-style-list");
  if (await list.isVisible()) {
    await list.selectOption(style);
  } else if (!(await drawing.locator(".pip-styles").isVisible())) {
    await drawing.locator(".line-parts-button").click();
    await page.locator(".line-parts-menu").getByRole("menuitemradio", { name: style, exact: true }).click();
    await page.keyboard.press("Escape");
  } else {
    await drawing.getByRole("button", { name: style, exact: true }).click();
  }
  await expect(drawing.locator(".pip-styles .on")).toHaveText(style);
  await expect(list).toHaveValue(style.toLowerCase().replace(" + ", "-"));
}

test("every box's title bar fits its width on a phone", async ({ page }) => {
  await page.addInitScript(() => {
    for (const id of ["pulse", "spectrum", "formants", "map", "birds", "drawing", "garden"]) {
      localStorage.setItem(`oversample_pip_${id}`, "true");
    }
  });
  const errors = await open(page);
  for (const width of [360, 412]) {
    await page.setViewportSize({ width, height: 812 });
    await expect(page.locator(".pip-layer")).toHaveClass(/strip/);
    await expect(page.locator(".pip-box")).toHaveCount(7);
    await expect
      .poll(() =>
        page.evaluate(() =>
          [...document.querySelectorAll<HTMLElement>(".pip-box")]
            .filter((b) => b.querySelector(".pip-close")!.getBoundingClientRect().right > b.getBoundingClientRect().right)
            .map((b) => b.dataset.pip),
        ),
      )
      .toEqual([]);
  }
  expect(errors).toEqual([]);
});

test("the line drawing box's title bar fits its width", async ({ page }) => {
  const errors = await open(page);
  const drawing = box(page, "drawing");
  const list = drawing.getByRole("combobox", { name: "Line drawing style" });
  const inside = async () => {
    const outer = (await drawing.boundingBox())!;
    const close = (await drawing.getByRole("button", { name: "Close Line drawing" }).boundingBox())!;
    expect(close.x + close.width).toBeLessThanOrEqual(outer.x + outer.width);
    return outer;
  };
  await page.setViewportSize({ width: 1600, height: 900 });
  await toggle(page, "formants", "spectrum", "drawing");
  await expect(drawing.locator(".pip-name")).toHaveText(/^Line drawing/);
  // A list in the box's first size.
  await expect(list).toBeVisible();
  await expect(list).toHaveValue("rings-traces");
  await inside();

  // Between the two boxes beside it, also in a narrower window.
  await page.setViewportSize({ width: 1280, height: 720 });
  // The boxes move a moment after the window does.
  await expect(async () => {
    const own = await inside();
    const [left, right] = [(await box(page, "formants").boundingBox())!, (await box(page, "spectrum").boundingBox())!];
    expect(own.x).toBeGreaterThanOrEqual(left.x + left.width);
    expect(own.x + own.width).toBeLessThanOrEqual(right.x);
  }).toPass({ timeout: 10_000 });

  // Five buttons in a wider box.
  const at = await inside();
  await page.mouse.move(at.x + at.width - 3, at.y + 3);
  await page.mouse.down();
  await page.mouse.move(at.x + at.width + 310, at.y - 20, { steps: 5 });
  await page.mouse.up();
  await expect(drawing.getByRole("button", { name: "Traces", exact: true })).toBeVisible();
  await expect(list).toBeHidden();
  await pickStyle(page, "Traces");
  const wide = await inside();
  expect(wide.width).toBeGreaterThan(at.width + 100);
  await page.screenshot({ path: "test-results/pip-drawing-wide.png" });

  // In a phone's strip it is 160 px wide or so: the styles are in the Show menu.
  await page.setViewportSize({ width: 375, height: 812 });
  await expect(page.locator(".pip-layer")).toHaveClass(/strip/);
  await expect(list).toBeHidden();
  await expect(drawing.locator(".pip-name-short")).toBeVisible();
  await expect(drawing.locator(".pip-name-more")).toBeHidden();
  await expect(drawing.getByRole("button", { name: "Show" })).toBeVisible();
  await inside();
  await pickStyle(page, "Scope");
  await drawing.scrollIntoViewIfNeeded();
  await page.screenshot({ path: "test-results/pip-drawing-strip.png" });
  await drawing.getByRole("button", { name: "Close Line drawing" }).click();
  await expect(drawing).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("the Show menu has the beat model's download, and Delete", async ({ page }) => {
  const errors = await open(page, "tones.wav", toneWav([LEFT]));
  await toggle(page, "drawing");
  await box(page, "drawing").locator(".line-parts-button").click();
  const line = page.locator(".line-beat-model");
  const download = line.getByRole("menuitem", { name: "Download (5.8 MB)" });
  await page.route("**/beat-this-small-fp16.onnx", (r) => r.fulfill({ status: 404, body: "" }));
  await download.click();
  await expect(line).toContainText("Sorry, the beat model could not be downloaded: ");
  await expect(download).toBeVisible();

  // The model's file is not in the repository (research/small-models/README.md).
  const file = "dev-models/beat-this-small-fp16.onnx";
  test.skip(!fs.existsSync(file), `no ${file}`);
  await page.unroute("**/beat-this-small-fp16.onnx");
  await page.route("**/beat-this-small-fp16.onnx", (r) =>
    r.fulfill({ body: fs.readFileSync(file), headers: { "Access-Control-Allow-Origin": "*" } }));
  await download.click();
  await expect(line).toHaveText("Beat model on this device, 5.8 MB. Delete", { timeout: 20_000 });
  page.once("dialog", (d) => d.accept());
  await line.getByRole("menuitem", { name: "Delete" }).click();
  await expect(download).toBeVisible();
  expect(errors).toEqual([]);
});

test("the Show menu turns parts of the line drawing on and off", async ({ page }) => {
  const errors = await open(page);
  const drawing = box(page, "drawing");
  await page.setViewportSize({ width: 1280, height: 720 });
  await toggle(page, "drawing");
  const show = drawing.locator(".line-parts-button"), menu = page.locator(".line-parts-menu");
  const parts = () => menu.getByRole("menuitemcheckbox");
  const part = (key: string) => menu.locator(`[data-part=${key}] button`);
  await expect(show).toHaveText("Show");
  await show.click();
  await expect(parts()).toHaveCount(11);
  await expect(part("particles")).toContainText(/rising\s*falling\s*level\s*click/);
  await page.waitForTimeout(150);
  await page.screenshot({ path: "test-results/pip-drawing-parts.png" });
  // It stays open and in its place, says how many are on, and has a button for all.
  const place = await menu.boundingBox();
  await expect(menu.getByRole("menuitem", { name: "Show all" })).toBeDisabled();
  await part("particles").click();
  await part("beats").click();
  await expect(part("particles")).toHaveAttribute("aria-checked", "false");
  await expect(part("older")).toHaveAttribute("aria-checked", "true");
  await expect(show).toHaveText("Show9/11");
  expect(await menu.boundingBox()).toEqual(place);

  // Kept, for all styles. Strokes has its own parts: 7, one of them off.
  await open(page);
  await expect(show).toHaveText("Show9/11");
  await pickStyle(page, "Strokes");
  await expect(show).toHaveText("Show6/7");
  await show.click();
  await expect(parts()).toHaveCount(7);
  await page.waitForTimeout(150);
  await page.screenshot({ path: "test-results/pip-drawing-parts-strokes.png" });
  await menu.getByRole("menuitem", { name: "Show all" }).click();
  await expect(show).toHaveText("Show");
  await expect(part("particles")).toHaveAttribute("aria-checked", "true");
  // The focus is still in the menu, so Escape closes it and nothing else.
  await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);
  await expect(show).toBeFocused();
  // A press on the box's title bar closes it too.
  await show.click();
  await expect(menu).toBeVisible();
  await drawing.locator(".pip-name").click();
  await expect(menu).toHaveCount(0);

  // With no room over the box the menu is beside it, not over the drawing.
  const name = (await drawing.locator(".pip-name").boundingBox())!;
  await page.mouse.move(name.x + 5, name.y + 5);
  await page.mouse.down();
  await page.mouse.move(name.x + 5, 230, { steps: 5 });
  await page.mouse.up();
  await show.click();
  await expect(menu).toBeVisible();
  await page.waitForTimeout(150);
  await page.screenshot({ path: "test-results/pip-drawing-parts-beside.png" });
  const [m, b] = [(await menu.boundingBox())!, (await drawing.boundingBox())!];
  expect(m.x + m.width <= b.x || m.x >= b.x + b.width).toBe(true);
  expect(m.y + m.height).toBeLessThanOrEqual(720);
  await page.keyboard.press("Escape");

  // On a phone the strip has the button too, and the menu fits the screen.
  await page.setViewportSize({ width: 375, height: 812 });
  await expect(page.locator(".pip-layer")).toHaveClass(/strip/);
  await drawing.scrollIntoViewIfNeeded();
  await show.click();
  await expect(menu).toBeVisible();
  await expect(menu.getByRole("menuitemradio")).toHaveCount(0);
  await page.waitForTimeout(150);
  const at = (await menu.boundingBox())!;
  expect(at.x).toBeGreaterThanOrEqual(0);
  expect(at.x + at.width).toBeLessThanOrEqual(375);
  expect(at.y + at.height).toBeLessThanOrEqual(812);
  await page.screenshot({ path: "test-results/pip-drawing-parts-phone.png" });
  expect(errors).toEqual([]);
});

test("the line drawing box offers the model, then follows the kind of sound", async ({ page }) => {
  test.setTimeout(120_000);
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const drawing = box(page, "drawing");
  // 0 to 4 s: a 3 kHz tone. 4 to 8 s: a 5 kHz tone. Then nothing but noise.
  const secs = 12;
  const tones = wav(secs, 48_000, (t) => noise() + 0.1 * Math.sin(2 * Math.PI * (t < 4 ? LEFT.tone : RIGHT.tone) * t) * (t < 8 ? 1 : 0));
  const options = {
    analyse: false,
    waitMs: 0,
    tones: [LEFT.tone, RIGHT.tone],
    classes: V3_CLASSES,
    steps: { left: readingOf(0), right: readingOf(5), neither: readingOf(9) },
  };

  await storeModels(page, options, []);
  await load(page, "tones.wav", tones);
  await toggle(page, "drawing");
  await expect(drawing.getByRole("button", { name: "Download BirdNET+ V3.0 (72 MB)" })).toBeVisible();

  const asked = await storeModels(page, options, [{ name: V3_FILE, bytes: V3_BYTES }]);
  await page.goto("/");
  await load(page, "tones.wav", tones);
  await expect(drawing).toBeVisible();
  await expect(drawing.locator(".pip-empty")).toHaveCount(0);

  const icons = new Set<string>();
  // At the pointer, on a paused file.
  for (const [t, name] of [
    [2, "Sounds like insects"],
    // The motor region, and far enough towards machinery to be named after it.
    [6, "Sounds like machinery"],
    [10, "Sounds like faint outdoor noise"],
  ] as const) {
    await pointAt(page, t, secs);
    await expect(facts(page, "drawing")).toHaveText(name, { timeout: 15_000 });
    // With the icon of that sound.
    const icon = facts(page, "drawing").locator(".pip-sound svg");
    await expect(icon).toHaveCount(1);
    icons.add(await icon.innerHTML());
  }
  expect(icons.size).toBe(3);

  // Each style draws something else, and nothing moves while paused.
  await pointAt(page, 2, secs);
  await expect(facts(page, "drawing")).toHaveText("Sounds like insects");
  const sums: number[] = [];
  for (const style of ["Rings + Traces", "Rings", "Traces", "Strokes", "Scope"]) {
    await pickStyle(page, style);
    await pointAt(page, 2, secs);
    await expect.poll(async () => (await drawn(page)).share).toBeGreaterThan(0.01);
    // The windows around the pointer have all been read once this holds.
    await expect
      .poll(async () => {
        const a = (await drawn(page)).sum;
        await page.waitForTimeout(700);
        return (await drawn(page)).sum === a;
      })
      .toBe(true);
    sums.push((await drawn(page)).sum);
    await page.screenshot({ path: `test-results/pip-drawing-${style.toLowerCase().replace(" + ", "-")}.png` });
  }
  expect(new Set(sums).size).toBe(5);

  // The style is kept, and the drawing moves while playing.
  await page.reload();
  await load(page, "tones.wav", tones);
  await expect(drawing.locator(".pip-styles .on")).toHaveText("Scope");
  await page.keyboard.press("Space");
  await expect(facts(page, "drawing")).toHaveText("Sounds like insects", { timeout: 15_000 });
  const first = (await drawn(page)).sum;
  await expect.poll(async () => (await drawn(page)).sum).not.toBe(first);
  await expect(facts(page, "drawing")).toHaveText("Sounds like machinery", { timeout: 15_000 });

  // 15 s after the box is closed the model and its worker, which holds 400 MB,
  // stop.
  const models = () => page.workers().filter((w) => w.url().includes("birdnet-worker_loader")).length;
  expect(models()).toBe(1);
  await drawing.getByRole("button", { name: "Close Line drawing" }).click();
  await expect(drawing).toHaveCount(0);
  await expect.poll(models, { timeout: 25_000 }).toBe(0);
  await page.waitForTimeout(300);
  const n = asked.length;
  await page.waitForTimeout(1000);
  expect(asked.length).toBe(n);
  expect(errors).toEqual([]);
});

test("clean view hides the boxes, and menus open over them", async ({ page }) => {
  await open(page);
  await toggle(page, "map", "formants", "pulse");
  await page.mouse.move(2, 2);
  await page.keyboard.down("Backquote");
  await expect(box(page, "pulse")).toBeHidden();
  await page.keyboard.up("Backquote");
  await expect(box(page, "pulse")).toBeVisible();

  await page.locator(".view-radio-group button").first().click();
  const panel = page.locator(".layer-panel").first();
  await expect(panel).toBeVisible();
  const covered = await page.evaluate(() => {
    const p = document.querySelector(".layer-panel")!.getBoundingClientRect();
    const b = document.querySelector('.pip-box[data-pip="map"]')!.getBoundingClientRect();
    const x = (Math.max(p.left, b.left) + Math.min(p.right, b.right)) / 2;
    const y = (Math.max(p.top, b.top) + Math.min(p.bottom, b.bottom)) / 2;
    const meet = Math.min(p.right, b.right) > Math.max(p.left, b.left) && Math.min(p.bottom, b.bottom) > Math.max(p.top, b.top);
    return { meet, inPanel: !!document.elementFromPoint(x, y)?.closest(".layer-panel") };
  });
  expect(covered).toEqual({ meet: true, inPanel: true });
});

test("the boxes follow the microphone", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator(".listen-btn").click();
  await expect(page.locator(".overlays-btn")).not.toHaveClass(/disabled/, { timeout: 20_000 });
  await toggle(page, "spectrum", "pulse");
  await expect(box(page, "spectrum").locator(".pip-detail")).toHaveText(/\d/);
  const time = () => box(page, "spectrum").locator(".pip-detail").innerText();
  const first = await time();
  await expect.poll(time).not.toBe(first);

  // What the boxes show goes with the sound when listening stops, also a locked pulse.
  const pulse = box(page, "pulse");
  const lock = pulse.getByRole("button", { name: "Lock" });
  await expect(pulse.locator(".pip-detail")).toHaveText(/\d/, { timeout: 15_000 });
  await lock.click();
  await expect(lock).toHaveAttribute("aria-pressed", "true");
  await page.locator(".listen-btn").click();
  await expect(lock).toHaveAttribute("aria-pressed", "false");
  await expect(pulse.locator(".pip-detail")).toBeEmpty();
  await expect(box(page, "spectrum").locator(".pip-detail")).toBeEmpty();
});
