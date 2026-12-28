import { expect, test, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";
import { openIn } from "./streamed_util";
import { openSettings, typeInto } from "./tone";
import { drawnNow, numberLabels, recordCanvasText, setRows, xformSwitch } from "./xform_util";

/**
 * XForm on the waveform (src/canvas/wave_xform.rs): the Wave view and the
 * pane below the spectrogram draw the signal after XForm's stages. The test
 * file has a 5 kHz tone in even seconds and a 40 kHz tone in odd seconds, at
 * 0.5 of full scale on the left and 0.25 on the right. PASS removes the 5 kHz
 * tone: with HFR just turned on, its band goes from 16 kHz to the top. The
 * view is of the first 2 s or more.
 */
const RATE = 192_000;
const SECONDS = 6;

type Col = [number, number] | null;
type WaveView = {
  fileId: number;
  mode: string;
  draws: number;
  firstTime: number;
  secsPerPx: number;
  bands: Col[][];
  standIn: boolean;
};
type Snap = { currentFileId: number | null; scrollOffset: number; visibleTime: number; waveView: WaveView | null };
const snap = (page: Page) =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

function twoToneWav(): Buffer {
  const n = RATE * SECONDS;
  const b = Buffer.alloc(44 + n * 4);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n * 4, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(2, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 4, 28);
  b.writeUInt16LE(4, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(n * 4, 40);
  for (let i = 0; i < n; i++) {
    const hz = Math.floor(i / RATE) % 2 ? 40_000 : 5_000;
    const s = 0.5 * Math.sin((2 * Math.PI * hz * i) / RATE);
    b.writeInt16LE(Math.round(s * 32767), 44 + i * 4);
    b.writeInt16LE(Math.round(s * 16384), 46 + i * 4);
  }
  return b;
}

/** The loudest value of each band, drawn wholly inside `from..to` s. */
function loudest(w: WaveView, from: number, to: number): number[] {
  return w.bands.map((band) => {
    const cols = band.filter((_, k) => {
      const t = w.firstTime + k * w.secsPerPx;
      return t >= from && t + w.secsPerPx <= to;
    });
    if (!cols.length || cols.some((c) => c === null)) return NaN;
    return Math.max(...cols.map((c) => Math.max(Math.abs(c![0]), Math.abs(c![1]))));
  });
}

/** The loudest values in the seconds with the 5 kHz and the 40 kHz tone, once
 * the wave of the present settings is drawn in mode `mode`. */
async function tones(page: Page, mode: string): Promise<{ low: number[]; high: number[] }> {
  let out = { low: [NaN], high: [NaN] };
  await expect
    .poll(
      async () => {
        const { waveView: w, currentFileId } = await snap(page);
        if (!w || w.mode !== mode || w.standIn || w.fileId !== currentFileId) return "not drawn";
        out = { low: loudest(w, 0.2, 0.8), high: loudest(w, 1.2, 1.8) };
        return [...out.low, ...out.high].some(Number.isNaN) ? "partly drawn" : "drawn";
      },
      { timeout: 60_000 },
    )
    .toBe("drawn");
  return out;
}

const switchOf = (page: Page, name: string) =>
  page.locator(".switch-btn", { has: page.locator(".switch-btn-name", { hasText: new RegExp(`^${name}$`) }) });

/** PASS on, which turns HFR on. */
async function passOn(page: Page) {
  await switchOf(page, "PASS").locator(".switch-btn-value").click();
  await page.locator(".pass-list").getByRole("radio", { name: /^HFR band/ }).click();
  await page.keyboard.press("Escape");
}

async function waveView(page: Page) {
  await page.locator(".view-radio-group button", { hasText: /^Wave/ }).click();
  await expect(page.locator(".waveform-container .chart-stage canvas").first()).toBeVisible();
}

/** Picks a mode in the menu of the Wave view, or with `pane` in the
 * spectrogram's, which has the settings of the pane. */
async function waveMode(page: Page, mode: string, pane = false) {
  const button = page.getByRole("button", { name: mode, exact: true });
  const views = page.locator(".view-radio-group button");
  await expect(async () => {
    if (!(await button.isVisible())) await (pane ? views.first() : views.filter({ hasText: /^Wave/ })).click();
    await expect(button).toBeVisible({ timeout: 500 });
  }).toPass();
  await button.click();
  await page.keyboard.press("Escape");
}

async function paneOn(page: Page) {
  await page.locator(".view-radio-group button").first().click();
  await page.getByRole("switch", { name: "Waveform below" }).click();
  await page.keyboard.press("Escape");
  await expect(page.locator(".wave-below-stage > canvas")).toBeVisible();
}

const NO_STAGES = {
  "PASS filter": "Off",
  "Notch filter": "Off",
  "Noise reduction": "Off",
  "Playback mode": "Off",
  Gain: "Off",
  Resampling: "Off",
};
const only = (label: string) => ({ ...NO_STAGES, [label]: "As heard" });

/** The frequency of the wave as drawn, from its zero crossings. */
async function drawnHz(page: Page): Promise<number> {
  const { waveView: w } = await snap(page);
  if (!w || w.standIn || !w.bands[0].length || w.bands[0].some((c) => c === null)) return NaN;
  const mid = w.bands[0].map((c) => (c![0] + c![1]) / 2);
  const crossings = mid.filter((v, i) => i > 0 && mid[i - 1] < 0 !== v < 0).length;
  return crossings / 2 / (mid.length * w.secsPerPx);
}

let dir = "";
let file = "";
test.beforeAll(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-xform-wave-"));
  file = path.join(dir, "tones.wav");
  fs.writeFileSync(file, twoToneWav());
});
test.afterAll(() => fs.rmSync(dir, { recursive: true, force: true }));

for (const [where, threshold] of [["held in memory", null], ["streamed", 1]] as const) {
  test(`PASS under XForm takes the low tone out of the wave of a file ${where}`, async ({ page }) => {
    test.setTimeout(180_000);
    await page.goto("/");
    await openIn(page, file, threshold);
    await passOn(page);

    // The Wave view, in each of its modes.
    await waveView(page);
    await expect(xformSwitch(page)).not.toHaveAttribute("aria-disabled", "true");
    await xformSwitch(page).click();
    await setRows(page, only("PASS filter"));
    await waveMode(page, "Simple");
    // The mix of the channels: 0.375.
    let t = await tones(page, "wave");
    expect(t.low[0]).toBeLessThan(0.01);
    expect(t.high[0]).toBeGreaterThan(0.33);
    expect(t.high[0]).toBeLessThan(0.42);
    for (const [mode, drawn] of [["Band wave", "split"], ["Triple", "split"], ["Stacked bands", "lanes"]]) {
      await waveMode(page, mode);
      t = await tones(page, drawn);
      expect(Math.max(...t.low), `${mode}, 5 kHz`).toBeLessThan(0.02);
      // In Stacked bands 40 kHz is the edge between two lanes.
      expect(Math.max(...t.high), `${mode}, 40 kHz`).toBeGreaterThan(0.2);
    }
    await waveMode(page, "Simple");
    await page.locator(".view-radio-group button", { hasText: /^Wave/ }).click();
    await page.getByLabel("Overlay left and right channels").check();
    await page.keyboard.press("Escape");
    t = await tones(page, "left-right");
    expect(Math.max(...t.low)).toBeLessThan(0.01);
    expect(t.high[0]).toBeGreaterThan(0.45);
    expect(t.high[1]).toBeLessThan(0.28);

    // The pane, whose wave is the recording's again with the row off.
    await page.locator(".view-radio-group button", { hasText: /^Wave/ }).click();
    await page.getByLabel("Overlay left and right channels").uncheck();
    await page.keyboard.press("Escape");
    await page.locator(".view-radio-group button").first().click();
    await page.keyboard.press("Escape");
    await paneOn(page);
    t = await tones(page, "wave");
    expect(t.low[0]).toBeLessThan(0.01);
    expect(t.high[0]).toBeGreaterThan(0.33);
    if (threshold) {
      await setRows(page, NO_STAGES);
      await expect.poll(async () => (await tones(page, "wave")).low[0], { timeout: 30_000 }).toBeGreaterThan(0.33);
    }
  });

  test(`HET under XForm draws the tone it plays, of a file ${where}`, async ({ page }) => {
    test.setTimeout(180_000);
    await page.goto("/");
    await openIn(page, file, threshold);
    await openSettings(page, "HET");
    await page.locator(".het-carriers").getByRole("button", { name: "1", exact: true }).click();
    await typeInto(page, "#het-carrier", "36");
    await page.keyboard.press("Escape");
    await xformSwitch(page).click();
    await setRows(page, only("Playback mode"));
    await waveView(page);
    await waveMode(page, "Simple");
    await tones(page, "wave");
    // Band wave draws all of what HET makes, which is not in the HFR band.
    const { draws } = (await snap(page)).waveView!;
    await waveMode(page, "Band wave");
    await expect.poll(async () => (await snap(page)).waveView!.draws).toBeGreaterThan(draws);
    expect((await tones(page, "wave")).high[0]).toBeGreaterThan(0.1);
    await waveMode(page, "Simple");
    await tones(page, "wave");
    // Zoomed in on the 40 kHz tone at 1.5 s.
    const canvas = ".waveform-container .chart-stage canvas";
    const box = (await page.locator(canvas).first().boundingBox())!;
    const s = await snap(page);
    const x = box.x + (box.width * (1.5 - s.scrollOffset)) / s.visibleTime;
    await page.mouse.move(x, box.y + box.height / 2);
    await page.keyboard.down("Control");
    await expect
      .poll(async () => {
        await page.mouse.wheel(0, -300);
        return (await snap(page)).visibleTime / box.width;
      }, { timeout: 30_000, intervals: [50] })
      .toBeLessThan(0.00001);
    await page.keyboard.up("Control");
    // 40 kHz less the carrier.
    await expect.poll(async () => Math.abs((await drawnHz(page)) - 4_000), { timeout: 30_000 }).toBeLessThan(200);
    // Another carrier, while the wave is on screen.
    await openSettings(page, "HET");
    await typeInto(page, "#het-carrier", "38");
    await page.keyboard.press("Escape");
    await expect.poll(async () => Math.abs((await drawnHz(page)) - 2_000), { timeout: 30_000 }).toBeLessThan(200);
  });
}

test("PS under XForm: Triple draws one wave, and Stacked bands labels the frequencies heard", async ({ page }) => {
  await page.addInitScript(recordCanvasText);
  await page.goto("/");
  await openIn(page, file, null);
  await openSettings(page, "PS");
  await page.keyboard.press("Escape");
  await waveView(page);
  await waveMode(page, "Triple");
  const canvas = page.locator(".waveform-container .chart-stage canvas").first();
  await expect(canvas).toHaveAttribute("data-triple-lanes", /kHz/);
  await xformSwitch(page).click();
  await setRows(page, only("Playback mode"));
  // The 40 kHz tone, at 4 kHz after ÷10, is not in the HFR band's lane.
  const t = await tones(page, "wave");
  expect(t.high).toHaveLength(1);
  expect(t.high[0]).toBeGreaterThan(0.1);
  await expect(canvas).not.toHaveAttribute("data-triple-lanes");
  const lanes = async () => {
    const drawn = (await drawnNow(page)).filter((d) => d.where.includes("chart-stage") && /\skHz$/.test(d.text));
    return new Set(drawn.map((d) => d.text));
  };
  await waveMode(page, "Stacked bands");
  await tones(page, "lanes");
  let labels = await lanes();
  expect(labels.size).toBeGreaterThan(2);
  expect([...labels].filter((l) => !/^heard [\d.]+–[\d.]+\skHz$/.test(l))).toEqual([]);
  await xformSwitch(page).click();
  labels = await lanes();
  expect(labels.size).toBeGreaterThan(2);
  expect([...labels].filter((l) => l.includes("heard"))).toEqual([]);
});

test("the wave under XForm waits until the HFR band has been dragged", async ({ page }) => {
  await page.goto("/");
  await openIn(page, file, null);
  await passOn(page);
  await waveView(page);
  await waveMode(page, "Simple");
  await xformSwitch(page).click();
  await setRows(page, only("PASS filter"));
  expect((await tones(page, "wave")).high[0]).toBeGreaterThan(0.33);
  // The strip shows 0 to 96 kHz. The band's low edge goes from 16 to 70 kHz.
  const strip = (await page.locator(".band-gutter canvas").first().boundingBox())!;
  const y = (khz: number) => strip.y + strip.height * (1 - khz / 96);
  await page.mouse.move(strip.x + strip.width / 2, y(16));
  await page.keyboard.down("Shift");
  await page.mouse.down();
  await page.keyboard.up("Shift");
  await page.mouse.move(strip.x + strip.width / 2, y(70), { steps: 20 });
  await page.waitForTimeout(1_000);
  expect((await tones(page, "wave")).high[0], "while dragged").toBeGreaterThan(0.33);
  await page.mouse.up();
  await expect.poll(async () => (await tones(page, "wave")).high[0], { timeout: 30_000 }).toBeLessThan(0.02);
});

test("ZC under XForm: the pane draws the clicks, and the Wave view keeps its chart", async ({ page }) => {
  await page.goto("/");
  await openIn(page, file, null);
  await page.locator(".mode-radio-btn", { hasText: "ZC" }).first().click();
  await paneOn(page);
  await xformSwitch(page).click();
  await setRows(page, only("Playback mode"));
  const t = await tones(page, "wave");
  expect(t.high[0]).toBeGreaterThan(0.05);
  await waveView(page);
  await expect(xformSwitch(page)).toHaveAttribute("aria-disabled", "true");
  await expect(xformSwitch(page)).toHaveAttribute("title", /\nIn ZC mode, XForm works only in a spectrogram view\. Click "Spec"\.$/);
});

test("the wave does not go blank when XForm or a setting of it changes", async ({ page }) => {
  test.setTimeout(120_000);
  await page.goto("/");
  await openIn(page, file, null);
  await openSettings(page, "HET");
  await page.locator(".het-carriers").getByRole("button", { name: "1", exact: true }).click();
  await page.keyboard.press("Escape");
  await xformSwitch(page).click();
  await setRows(page, only("Playback mode"));
  await xformSwitch(page).click();
  await waveView(page);
  await waveMode(page, "Simple");
  await page.waitForTimeout(500);
  // In each frame, the pixels of the wave in the second with the 40 kHz tone.
  await page.evaluate(() => {
    const seen: number[] = [];
    (window as any).__green = seen;
    const c = document.querySelector(".waveform-container .chart-stage canvas") as HTMLCanvasElement;
    const look = () => {
      const d = c.getContext("2d")!.getImageData(Math.round(c.width * 0.6), 0, 20, c.height).data;
      let n = 0;
      for (let i = 0; i < d.length; i += 4) if (d[i + 1] > 80 && d[i + 1] > d[i] + 25) n++;
      seen.push(n);
      requestAnimationFrame(look);
    };
    look();
  });
  const least = async () => {
    await page.waitForTimeout(1_500);
    return page.evaluate(() => Math.min(...((window as any).__green as number[]).splice(0)));
  };
  const before = await least();
  expect(before).toBeGreaterThan(200);
  await xformSwitch(page).click();
  expect(await least(), "XForm on").toBeGreaterThan(200);
  await openSettings(page, "HET");
  for (const khz of ["36", "37", "38"]) await typeInto(page, "#het-carrier", khz);
  expect(await least(), "HET frequency changed").toBeGreaterThan(200);
  await xformSwitch(page).click();
  expect(await least(), "XForm off").toBeGreaterThan(200);
});

test("TE under XForm changes the time labels of the Wave view and not the wave", async ({ page }) => {
  await page.addInitScript(recordCanvasText);
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto("/");
  await openIn(page, file, null);
  await openSettings(page, "TE");
  await typeInto(page, "#te-factor", "10");
  await page.keyboard.press("Escape");
  await waveView(page);
  await waveMode(page, "Simple");
  const picture = () =>
    page.evaluate(() =>
      (document.querySelector(".waveform-container .chart-stage canvas") as HTMLCanvasElement).toDataURL(),
    );
  const before = numberLabels(await drawnNow(page), "time-gutter", "s");
  const raw = await picture();
  await xformSwitch(page).click();
  await setRows(page, only("Playback mode"));
  const after = numberLabels(await drawnNow(page), "time-gutter", "s");
  // The view ends 2 to 3 s into the recording.
  expect(Math.max(...before.keys())).toBeLessThanOrEqual(3);
  expect(Math.max(...after.keys())).toBeGreaterThanOrEqual(20);
  expect(await picture()).toBe(raw);
  await page.getByTitle("XForm settings").click();
  await expect(page.locator(".xform-blurb")).toHaveText(
    "This is the recording itself. The time axis shows heard time: recording ×10.",
  );
});

test("the kHz strip keeps the recording's range in the Wave view when XForm resamples", async ({ page }) => {
  await page.addInitScript(recordCanvasText);
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto("/");
  await openIn(page, file, null);
  await xformSwitch(page).click();
  await setRows(page, only("Resampling"));
  const top = async () => Math.max(...numberLabels(await drawnNow(page), "band-gutter").keys());
  expect(await top()).toBeLessThanOrEqual(24);
  await waveView(page);
  expect(await top()).toBeGreaterThanOrEqual(80);
});

test("on a timeline XForm changes the waveform of each clip, in the Wave view and below the spectrogram", async ({
  page,
}) => {
  test.setTimeout(180_000);
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  const files = ["one.wav", "two.wav"].map((name, i) => {
    const file = path.join(dir, name);
    const wav = twoToneWav();
    wav.writeInt16LE(i + 1, 44);
    fs.writeFileSync(file, wav);
    return file;
  });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(files);
  await expect(page.locator(".file-item:not(.loading)")).toHaveCount(2, { timeout: 60_000 });
  await page.getByRole("button", { name: /^Project/ }).first().click();
  await page.getByRole("button", { name: "Create project" }).click();
  const item = (name: string) => page.locator(".project-file-item", { hasText: name });
  await expect(item("two.wav")).toBeVisible({ timeout: 30_000 });
  await item("one.wav").click();
  await item("two.wav").click({ modifiers: ["Control"] });
  await page.getByRole("button", { name: "Create Timeline" }).click();
  await passOn(page);
  await paneOn(page);

  /** For each tenth of the canvas's width, the mean share of its height that the wave covers. */
  const heights = (canvas: string) =>
    page.locator(canvas).first().evaluate((c: HTMLCanvasElement) => {
      const { width, height } = c;
      const px = c.getContext("2d")!.getImageData(0, 0, width, height).data;
      const out = new Array<number>(10).fill(0);
      for (let x = 0; x < width; x++) {
        let n = 0;
        for (let y = 0; y < height; y++) {
          const i = (y * width + x) * 4;
          if (Math.max(px[i], px[i + 1], px[i + 2]) > 90) n++;
        }
        out[Math.min(9, Math.floor((x / width) * 10))] += n / height / (width / 10);
      }
      return out;
    });
  /** How much the seconds differ: 1 when some have no wave. */
  const unlike = async (canvas: string) => {
    const h = await heights(canvas);
    return 1 - Math.min(...h) / Math.max(...h);
  };
  const [pane, wave] = [".wave-below-stage > canvas", ".waveform-container .chart-stage canvas"];
  // Both tones are equally loud.
  await expect.poll(() => unlike(pane), { timeout: 60_000 }).toBeLessThan(0.3);
  await xformSwitch(page).click();
  await setRows(page, only("PASS filter"));
  await expect.poll(() => unlike(pane), { timeout: 60_000 }).toBeGreaterThan(0.6);
  await waveView(page);
  await expect(xformSwitch(page)).not.toHaveAttribute("aria-disabled", "true");
  await expect.poll(() => unlike(wave), { timeout: 60_000 }).toBeGreaterThan(0.6);
  await xformSwitch(page).click();
  await expect.poll(() => unlike(wave), { timeout: 60_000 }).toBeLessThan(0.3);
  expect(errors).toEqual([]);
});
