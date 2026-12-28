import { test, expect, type Page } from "@playwright/test";
import { execFileSync } from "child_process";
import fs from "fs";
import os from "os";
import path from "path";
import { openIn } from "./streamed_util";
import { setRows, xformSwitch } from "./xform_util";
import { LEFT, RATE, RIGHT, readingOf, storeModels, V3_BYTES, V3_CLASSES, V3_FILE, wav } from "./fake_classifier";

/**
 * The Abstract view (src/abstract_view.rs) with a stand-in for BirdNET+ V3.0, which has a level
 * line at 0.6 of the model's frequency axis in every 1/3 s: 2.02 kHz, or 20.2 kHz when it gets
 * the recording 10 times slower.
 */

const LINE_HZ = 100 * 150 ** 0.6;
const FILE = path.join(os.tmpdir(), `abstract-${process.pid}.wav`);
test.beforeAll(() => fs.writeFileSync(FILE, wav([LEFT], 1)));
test.afterAll(() => fs.rmSync(FILE, { force: true }));

// A mic without a permission question, for "New live recording".
test.use({
  launchOptions: { args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream"] },
});

const steps = { left: readingOf(0), right: readingOf(8), neither: readingOf(9) };
const worker = { analyse: false, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, steps };
const stage = (page: Page) => page.locator(".chart-stage");
const note = (page: Page) => page.locator(".abstract-note");
const button = (page: Page) => page.locator(".view-radio-group button").first();

async function open(page: Page, stored = true) {
  const asked = await storeModels(page, worker, stored ? [{ name: V3_FILE, bytes: V3_BYTES }] : []);
  await page.goto("/");
  await openIn(page, FILE, null);
  await button(page).click();
  await page.getByRole("tab", { name: "Abstract" }).click();
  return asked;
}

/** The share of the columns of the spectrogram that have a light grey or white px, as the model's
 * level lines are, near `hz`, with `top` Hz at the canvas's top. */
const whiteAt = (page: Page, hz: number, top: number) =>
  page.evaluate(({ hz, top }) => {
    const c = document.querySelector<HTMLCanvasElement>(".chart-stage > canvas")!;
    const y = Math.round(c.height * (1 - hz / top));
    const d = c.getContext("2d")!.getImageData(0, y - 4, c.width, 9).data;
    let n = 0;
    for (let x = 0; x < c.width; x++) {
      for (let r = 0; r < 9; r++) {
        const i = (r * c.width + x) * 4;
        if (Math.min(d[i], d[i + 1], d[i + 2]) > 110) { n++; break; }
      }
    }
    return n / c.width;
  }, { hz, top });

test("Abstract is between Spectrogram and Flow, and asks for its model", async ({ page }) => {
  await open(page, false);
  const tabs = page.getByRole("tab");
  await expect(tabs).toHaveText(["Spectrogram", "Abstract", "Flow", "Chromagram", "Resonators"]);
  await expect(button(page)).toHaveText(/Abstract/);
  await expect(stage(page).locator(".abstract-card")).toContainText("The Abstract view needs an AI model");
  await expect(stage(page).getByRole("button", { name: "Download BirdNET+ V3.0 (72 MB)" })).toBeVisible();
  await page.getByRole("tab", { name: "Spectrogram" }).click();
  await expect(stage(page).locator(".abstract-card")).toHaveCount(0);
});

test("the model's lines are drawn at their frequencies, and the settings change them", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const asked = await open(page);
  const top = RATE / 2;
  // Most of 0 to 96 kHz is above 15 kHz: the model gets the recording 10 times slower.
  await expect.poll(() => whiteAt(page, 10 * LINE_HZ, top), { timeout: 40_000 }).toBeGreaterThan(0.7);
  await expect(note(page)).toHaveCount(0);
  const rates = () => [...new Set(asked.filter((a) => a.startsWith("steps-at-")))];
  expect(rates()).toEqual([`steps-at-${RATE / 10}`]);
  await expect(page.locator(".abstract-hears")).toContainText("Auto (150\u00a0kHz)");

  const level = page.locator(".line-part[data-part=level] button");
  await level.click();
  await expect(level).toHaveAttribute("aria-checked", "false");
  await expect.poll(() => whiteAt(page, 10 * LINE_HZ, top)).toBeLessThan(0.1);
  await level.click();

  await page.getByRole("button", { name: "15\u00a0kHz", exact: true }).click();
  await expect.poll(() => whiteAt(page, LINE_HZ, top), { timeout: 40_000 }).toBeGreaterThan(0.7);
  expect(rates()).toEqual([`steps-at-${RATE / 10}`, `steps-at-${RATE}`]);

  // Both settings are kept, and the readings are made once for each.
  await page.reload();
  await openIn(page, FILE, null);
  await button(page).click();
  await page.getByRole("tab", { name: "Abstract" }).click();
  await expect(page.getByRole("button", { name: "15\u00a0kHz", exact: true })).toHaveAttribute("aria-pressed", "true");
  expect(errors).toEqual([]);
});

test("an empty entry that waits for a recording has no progress note", async ({ page }) => {
  await open(page);
  await expect.poll(() => whiteAt(page, 10 * LINE_HZ, RATE / 2), { timeout: 40_000 }).toBeGreaterThan(0.7);
  await page.getByRole("button", { name: "New live recording" }).click();
  await expect(page.locator(".file-item")).toHaveCount(2);
  // Longer than a read goes on before its note comes up.
  await page.waitForTimeout(2500);
  await expect(note(page)).toHaveCount(0);
});

test("it is drawn during playback, without XForm, and zoomed far out nothing is read", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const asked = await open(page);
  const lines = () => whiteAt(page, 10 * LINE_HZ, RATE / 2);
  await expect.poll(lines, { timeout: 40_000 }).toBeGreaterThan(0.7);
  await page.keyboard.press("Escape");
  await expect(page.locator(".xform-switch [aria-disabled=true], .xform-switch[aria-disabled=true]").first()).toBeVisible();
  await page.keyboard.press("Space");
  await page.waitForTimeout(1500);
  expect(await lines()).toBeGreaterThan(0.6);
  await page.keyboard.press("Space");

  // The card "Playing 1:1" is over the zoom corner.
  await page.getByRole("button", { name: "Don't show again" }).click();
  // Under 4 px for each second that the model gets.
  const half = (await page.locator(".main-view .zoom-half-time button").boundingBox())!;
  await page.mouse.move(half.x + half.width / 2, half.y + half.height / 2);
  const zoomIn = note(page).filter({ hasText: "Zoom in to see the Abstract view" });
  for (let i = 0; i < 80 && !(await zoomIn.isVisible()); i++) {
    await page.mouse.wheel(0, 100);
    await page.waitForTimeout(60);
  }
  await expect(zoomIn).toBeVisible();
  const read = asked.length;
  await page.waitForTimeout(1000);
  expect(asked.length).toBe(read);
  expect(errors).toEqual([]);
});

test("with Waveform below, XForm changes the waveform and not the picture", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await open(page);
  const lines = () => whiteAt(page, 10 * LINE_HZ, RATE / 2);
  await expect.poll(lines, { timeout: 40_000 }).toBeGreaterThan(0.7);
  await page.keyboard.press("Escape");
  await expect(xformSwitch(page)).toHaveAttribute("aria-disabled", "true");
  await expect(xformSwitch(page)).toHaveAttribute(
    "title",
    /\nXForm doesn't change the Abstract view, only "Waveform below"\.$/,
  );
  await button(page).click();
  await page.getByRole("switch", { name: "Waveform below" }).click();
  await page.keyboard.press("Escape");
  const pixels = (canvas: string) =>
    page.locator(canvas).first().evaluate((c: HTMLCanvasElement) => {
      const px = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
      let lit = 0;
      for (let i = 0; i < px.length; i += 4) if (Math.max(px[i], px[i + 1], px[i + 2]) > 90) lit++;
      return lit / (px.length / 4);
    });
  const wave = ".wave-below-stage > canvas";
  await expect.poll(() => pixels(wave)).toBeGreaterThan(0.02);
  await expect.poll(lines, { timeout: 40_000 }).toBeGreaterThan(0.7);
  // Until the pictures for the lower view are made.
  await page.waitForTimeout(1500);
  const [picture, before] = [await pixels(".chart-stage > canvas"), await pixels(wave)];

  // PASS from 16 kHz up takes out the file's tone.
  const pass = page.locator(".switch-btn", { has: page.locator(".switch-btn-name", { hasText: /^PASS$/ }) });
  await pass.locator(".switch-btn-value").click();
  await page.locator(".pass-list").getByRole("radio", { name: /^HFR band/ }).click();
  await page.keyboard.press("Escape");
  await xformSwitch(page).click();
  await expect(xformSwitch(page)).toHaveAttribute("aria-checked", "true");
  await setRows(page, { "PASS filter": "As heard", "Playback mode": "Off", Gain: "Off", Resampling: "As heard" });
  await expect.poll(() => pixels(wave), { timeout: 40_000 }).toBeLessThan(0.5 * before);
  await page.getByTitle("XForm settings").click();
  await expect(page.locator(".layer-panel-title", { hasText: "Show in the waveform below" })).toBeVisible();
  await page.keyboard.press("Escape");
  expect(await lines()).toBeGreaterThan(0.7);
  expect(Math.abs((await pixels(".chart-stage > canvas")) - picture)).toBeLessThan(0.02);
  expect(errors).toEqual([]);
});

const W = 1280;
const H = 720;

/** Exports an MP4. Gives its picture at `t` seconds: the share of the columns that are light near
 * `hz`, and how many px have a colour. */
async function video(page: Page) {
  const started = page.waitForEvent("download", { timeout: 240_000 });
  await page.locator(".export-panel button", { hasText: /^Export .*\(\./ }).first().click();
  const mp4 = await (await started).path();
  return (t: number) => {
    const px = execFileSync(
      "ffmpeg",
      ["-loglevel", "error", "-i", mp4, "-ss", String(t), "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"],
      { maxBuffer: 1 << 26 },
    );
    const at = (x: number, y: number) => [...px.subarray((y * W + x) * 3, (y * W + x) * 3 + 3)];
    const light = (hz: number, top: number) => {
      const y0 = Math.round(H * (1 - hz / top));
      let n = 0;
      for (let x = 0; x < W; x++) {
        if (Array.from({ length: 9 }, (_, r) => Math.min(...at(x, y0 - 4 + r))).some((v) => v > 110)) n++;
      }
      return n / W;
    };
    // Right of the kHz labels, whose flags have colours.
    let coloured = 0;
    for (let y = 0; y < H; y++) {
      for (let x = 100; x < W; x++) {
        const c = at(x, y);
        if (Math.max(...c) - Math.min(...c) > 60) coloured++;
      }
    }
    const save = (name: string) => {
      fs.mkdirSync("test-results", { recursive: true });
      const size = ["-f", "rawvideo", "-pix_fmt", "rgb24", "-s", `${W}x${H}`];
      execFileSync("ffmpeg", ["-y", "-loglevel", "error", ...size, "-i", "-", `test-results/${name}.png`], { input: px });
    };
    return { light, coloured, save };
  };
}

async function openMp4Options(page: Page) {
  const showInfo = page.locator('button[title="Show info panel"]').first();
  if (await showInfo.count()) await showInfo.click();
  await page.locator(".sidebar-tab-dropdown").first().click();
  await page.locator(".sidebar-tab-option", { hasText: /^Export$/ }).first().click();
  await page.locator(".export-radio", { hasText: "MP4" }).locator("input").check();
  await expect(page.locator(".export-mp4-options")).toBeVisible();
}

test("an MP4 has the Abstract view, in one picture and scrolling, and the spectrogram from other views", async ({
  page,
}) => {
  test.setTimeout(400_000);
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await open(page);
  await page.keyboard.press("Escape");
  await openMp4Options(page);
  const threeD = page.locator(".export-mp4-options .export-radio", { hasText: "3D" });
  await expect(threeD).toHaveCount(0);
  const top = RATE / 2;
  const fixed = (await video(page))(0.1);
  fixed.save("abstract-video-fixed");
  expect(fixed.light(10 * LINE_HZ, top)).toBeGreaterThan(0.7);
  expect(fixed.coloured).toBeLessThan(200);

  const view = page.locator(".export-mp4-options .setting-row", { hasText: "View:" }).locator("select");
  await view.selectOption("scroll");
  const scrolling = await video(page);
  scrolling(0.5).save("abstract-video-scroll");
  for (const t of [0.1, 0.8]) expect(scrolling(t).light(10 * LINE_HZ, top), `${t} s`).toBeGreaterThan(0.7);
  await expect(page.locator(".export-panel")).not.toContainText("The Abstract view");

  await view.selectOption("static");
  await button(page).click();
  await page.getByRole("tab", { name: "Spectrogram" }).click();
  await page.keyboard.press("Escape");
  await expect(threeD).toHaveCount(1);
  const plain = (await video(page))(0.1);
  expect(plain.light(10 * LINE_HZ, top)).toBeLessThan(0.1);
  expect(plain.coloured).toBeGreaterThan(200);
  expect(errors).toEqual([]);
});

test("without the model an MP4 has the spectrogram, and the export says why", async ({ page }) => {
  test.setTimeout(240_000);
  await open(page, false);
  await page.keyboard.press("Escape");
  await openMp4Options(page);
  const picture = (await video(page))(0.1);
  await expect(page.locator(".export-panel")).toContainText(
    "The Abstract view is not in the video: BirdNET+ V3.0 is not downloaded.",
  );
  expect(picture.coloured).toBeGreaterThan(200);
});
