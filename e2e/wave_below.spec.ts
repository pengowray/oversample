import { test, expect, type Page } from "@playwright/test";
import path from "path";

/**
 * "Waveform below" (src/components/wave_below.rs): the waveform in a pane
 * between the spectrogram and its time axis, on the spectrogram's time scale.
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

const RATE = 96_000;

type Snap = { zoom: number; scrollOffset: number; currentFile: string | null; liveTotalTime: number };
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

/** 16-bit: quiet noise with a 20 ms burst at 30 kHz every half second. */
function burstWav(seconds: number, rate = RATE): Buffer {
  const n = rate * seconds;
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
  for (let i = 0; i < n; i++) {
    const t = i / rate;
    const burst = t % 0.5 >= 0.24 && t % 0.5 < 0.26 ? 0.7 * Math.sin(2 * Math.PI * 30_000 * t) : 0;
    h.writeInt16LE(Math.round((burst + 0.001 * Math.sin(i * i * 0.37)) * 32767), 44 + i * 2);
  }
  return h;
}

const spec = (page: Page) => page.locator(".main-view .chart-stage > canvas").first();
const wave = (page: Page) => page.locator(".main-view .wave-below-stage > canvas");
const divider = (page: Page) => page.locator(".wave-below-divider");
const specButton = (page: Page) => page.locator(".view-radio-group button").first();
const toggle = (page: Page) => page.getByRole("switch", { name: "Waveform below" });

async function open(page: Page, seconds = 10): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await load(page, seconds);
  return errors;
}

async function load(page: Page, seconds = 10) {
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "bursts.wav", mimeType: "audio/wav", buffer: burstWav(seconds) });
  await expect.poll(async () => (await snap(page)).currentFile).toBe("bursts.wav");
  await expect(spec(page)).toBeVisible({ timeout: 30_000 });
}

async function turnOn(page: Page) {
  await specButton(page).click();
  await toggle(page).click();
  await expect(toggle(page)).toHaveAttribute("aria-checked", "true");
  await page.keyboard.press("Escape");
  await expect(wave(page)).toBeVisible();
}

async function sameTimeScale(page: Page) {
  await expect
    .poll(async () => {
      const [s, w] = [(await spec(page).boundingBox())!, (await wave(page).boundingBox())!];
      const px = (c: ReturnType<typeof spec>) => c.evaluate((e) => (e as HTMLCanvasElement).width);
      return [Math.abs(s.x - w.x) < 0.6, Math.abs(s.width - w.width) < 0.6, (await px(spec(page))) === (await px(wave(page)))];
    })
    .toEqual([true, true, true]);
}

/** Middle columns of the bursts drawn on a canvas: runs of columns brighter
 * than halfway between the quietest and the loudest column. `rows` is the
 * part of the height that is looked at. */
function bursts(page: Page, which: "spec" | "wave"): Promise<number[]> {
  return (which === "spec" ? spec(page) : wave(page)).evaluate((el, which) => {
    const c = el as HTMLCanvasElement;
    const [y0, y1] = which === "spec" ? [0.34, 0.41] : [0.3, 0.45];
    const top = Math.round(c.height * y0);
    const h = Math.max(1, Math.round(c.height * (y1 - y0)));
    const d = c.getContext("2d")!.getImageData(0, top, c.width, h).data;
    const sum = Array.from({ length: c.width }, (_, x) => {
      let s = 0;
      for (let y = 0; y < h; y++) s += d[(y * c.width + x) * 4 + 1];
      return s / h;
    });
    const mid = (Math.min(...sum) + Math.max(...sum)) / 2;
    const out: number[] = [];
    let from = -1;
    for (let x = 0; x <= sum.length; x++) {
      const on = x < sum.length && sum[x] > mid;
      if (on && from < 0) from = x;
      // A gap of a few columns is inside a burst (the wave's own cycles).
      if (!on && from >= 0 && !sum.slice(x, x + 6).some((v) => v > mid)) {
        if (from > 0 && x < sum.length) out.push((from + x - 1) / 2);
        from = -1;
      }
    }
    return out;
  }, which);
}

async function sameBursts(page: Page) {
  await expect
    .poll(
      async () => {
        const [s, w] = [await bursts(page, "spec"), await bursts(page, "wave")];
        if (!s.length || s.length !== w.length) return `spectrogram ${s}, waveform ${w}`;
        return s.every((x, i) => Math.abs(x - w[i]) <= 4) ? "same" : `spectrogram ${s}, waveform ${w}`;
      },
      { timeout: 20_000 },
    )
    .toBe("same");
}

test("the waveform is under the same times of the spectrogram, at any zoom", async ({ page }) => {
  const errors = await open(page);
  await expect(wave(page)).toHaveCount(0);
  const axis = async () => (await page.locator(".time-gutter").boundingBox())!.y;
  const axisY = await axis();
  await turnOn(page);
  await expect(page.locator(".main-view .time-gutter")).toHaveCount(1);
  expect(await axis()).toBeCloseTo(axisY, 0);
  await sameTimeScale(page);
  await sameBursts(page);

  // Zoom from the pane, then drag it: both pictures move together.
  const box = (await wave(page).boundingBox())!;
  const z0 = (await snap(page)).zoom;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.keyboard.down("Control");
  for (let i = 0; i < 5; i++) await page.mouse.wheel(0, -100);
  await page.keyboard.up("Control");
  await expect.poll(async () => (await snap(page)).zoom).toBeGreaterThan(z0);
  await sameBursts(page);
  const s0 = (await snap(page)).scrollOffset;
  await page.mouse.down();
  await page.mouse.move(box.x + box.width / 2 - 150, box.y + box.height / 2, { steps: 4 });
  await page.mouse.up();
  await expect.poll(async () => (await snap(page)).scrollOffset).toBeGreaterThan(s0);
  await sameBursts(page);
  expect(errors).toEqual([]);
});

test("the pane stays lined up beside the Bat book lane and after the window changes size", async ({ page }) => {
  const errors = await open(page);
  await turnOn(page);
  const x0 = (await spec(page).boundingBox())!.x;
  await page.locator(".bat-book-switch .switch-btn-value").click();
  await page.locator(".bb-search").fill("hoary");
  await page.locator(".bb-menu .bb-row", { hasText: "Hoary Bat" }).first().click();
  await expect(page.locator(".species-lane")).toBeVisible();
  await expect.poll(async () => (await spec(page).boundingBox())!.x).toBeGreaterThan(x0 + 10);
  await sameTimeScale(page);
  await sameBursts(page);
  await page.setViewportSize({ width: 1000, height: 640 });
  await sameTimeScale(page);
  await sameBursts(page);
  await page.setViewportSize({ width: 375, height: 812 });
  await sameTimeScale(page);
  expect((await wave(page).boundingBox())!.height).toBeGreaterThan(40);
  expect(errors).toEqual([]);
});

test("the divider sets the height; the switch and height are kept after a reload", async ({ page }) => {
  const errors = await open(page);
  await turnOn(page);
  const height = async () => (await wave(page).boundingBox())!.height;
  const h0 = await height();
  const d = (await divider(page).boundingBox())!;
  await page.mouse.move(d.x + d.width / 2, d.y + 2);
  await page.mouse.down();
  await page.mouse.move(d.x + d.width / 2, d.y - 98, { steps: 5 });
  await page.mouse.up();
  // The pointer went up by 100 px, and so did the pane's upper edge.
  const h1 = await height();
  expect(Math.abs(h1 - h0 - 100)).toBeLessThan(1);
  await sameBursts(page);

  await page.reload();
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await load(page);
  await expect(wave(page)).toBeVisible();
  expect(Math.abs((await height()) - h1)).toBeLessThan(1);
  await divider(page).dblclick();
  await expect.poll(async () => Math.abs((await height()) - h0)).toBeLessThan(2);

  await specButton(page).click();
  await toggle(page).click();
  await expect(wave(page)).toHaveCount(0);
  await expect(divider(page)).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("a long file's bands are split for the part in view only", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("oversample_wave_mode", "triple"));
  // 5.8 million samples: over WHOLE_SPLIT_MAX in waveform.rs.
  const errors = await open(page, 60);
  await turnOn(page);
  const mode = () =>
    page.evaluate(
      () =>
        (window as unknown as { __oversample_test: () => { waveView: { mode: string } | null } }).__oversample_test()
          .waveView?.mode,
    );
  await expect.poll(mode).toBe("split");
  await expect(wave(page)).toHaveAttribute("data-triple-lanes", /kHz/);
  // Every burst is in the middle lane at its own time. The dashed play mark
  // counts as one more bright column there, so the lists are not compared
  // one to one.
  await expect
    .poll(
      async () => {
        const [s, w] = [await bursts(page, "spec"), await bursts(page, "wave")];
        return s.length > 5 && s.every((x) => w.some((y) => Math.abs(x - y) <= 4));
      },
      { timeout: 20_000 },
    )
    .toBe(true);
  expect(errors).toEqual([]);
});

test("a timeline's clips are on one time scale, whatever their sample rates", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles([
      { name: "a 64 kHz.wav", mimeType: "audio/wav", buffer: burstWav(3, 64_000) },
      { name: "b 96 kHz.wav", mimeType: "audio/wav", buffer: burstWav(3) },
    ]);
  await expect(page.locator(".file-item:not(.loading)")).toHaveCount(2, { timeout: 30_000 });
  await turnOn(page);
  await page.getByRole("button", { name: /^Project/ }).first().click();
  await page.getByRole("button", { name: "Create project" }).click();
  const rows = page.locator(".project-file-item");
  await expect(rows).toHaveCount(2);
  await rows.nth(0).click();
  await rows.nth(1).click({ modifiers: ["Control"] });
  await page.getByRole("button", { name: "Create Timeline" }).click();
  await sameTimeScale(page);
  await expect
    .poll(
      async () => {
        const [s, w] = [await bursts(page, "spec"), await bursts(page, "wave")];
        const found = s.filter((x) => w.some((y) => Math.abs(x - y) <= 4)).length;
        return s.length >= 12 && found === s.length ? "same" : `spectrogram ${s}, waveform ${w}`;
      },
      { timeout: 20_000 },
    )
    .toBe("same");
  expect(errors).toEqual([]);
});

test("the pane keeps the waveform in ZC playback", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("oversample_wave_mode", "simple"));
  const errors = await open(page);
  await turnOn(page);
  await sameBursts(page);
  const before = await bursts(page, "wave");
  await page.getByRole("button", { name: "ZC", exact: true }).click();
  await expect(page.locator(".mode-radio-btn.selected", { hasText: "ZC" })).toBeVisible();
  await page.waitForTimeout(500);
  expect(await bursts(page, "wave")).toEqual(before);
  expect(errors).toEqual([]);
});

test("the switch is in the menus of the views that show the pane", async ({ page }) => {
  const errors = await open(page);
  await turnOn(page);
  await specButton(page).click();
  for (const [tab, has] of [["Flow", 1], ["Resonators", 1], ["Chromagram", 0], ["Spectrogram", 1]] as const) {
    await page.getByRole("tab", { name: tab }).click();
    await expect(toggle(page)).toHaveCount(has);
    await expect(wave(page)).toHaveCount(has);
  }
  // The Wave view's own settings are under the switch while it is on.
  await expect(page.getByText("Waveform Mode")).toHaveCount(1);
  await toggle(page).click();
  await expect(page.getByText("Waveform Mode")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("while listening, the pane draws the live sound", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.addInitScript(() => localStorage.setItem("oversample_wave_below", "true"));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('button[title="Toggle live listening (L)"]').first().click();
  await expect.poll(async () => (await snap(page)).liveTotalTime, { timeout: 25_000 }).toBeGreaterThan(1);
  await sameTimeScale(page);
  const picture = () => wave(page).evaluate((c) => (c as HTMLCanvasElement).toDataURL());
  const first = await picture();
  await expect.poll(async () => (await picture()) !== first).toBe(true);
  // Zoomed in to under 256 samples per pixel the wave is drawn from the
  // samples themselves.
  const box = (await wave(page).boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  const z0 = (await snap(page)).zoom;
  await page.keyboard.down("Control");
  for (let i = 0; i < 25; i++) await page.mouse.wheel(0, -100);
  await page.keyboard.up("Control");
  await expect.poll(async () => (await snap(page)).zoom).toBeGreaterThan(z0 * 5);
  const zoomed = await picture();
  await expect.poll(async () => (await picture()) !== zoomed).toBe(true);
  await page.locator('button[title="Toggle live listening (L)"]').first().click();
  expect(errors).toEqual([]);
});
