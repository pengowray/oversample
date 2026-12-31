import { test, expect, type Page } from "@playwright/test";
import { LEFT, RATE, V3_BYTES, V3_CLASSES, V3_FILE, readingOf, stayLocal, storeModels, wav } from "./fake_classifier";

/**
 * Bats in the Line drawing box (src/components/pip/drawing_bats.rs): with HFR on, the
 * drawing has the sound from 1 to 150 kHz in real time, and 10 times slower while playback
 * is slowed. A stand-in worker takes the place of BirdNET, and gets the sound 10 times slower
 * in both. The script's side: line_drawing.spec.ts. The video: video_panes.spec.ts.
 */

const box = (page: Page) => page.locator('.pip-box[data-pip="drawing"]');
const facts = (page: Page) => box(page).locator(".pip-facts");
const hfr = (page: Page) => page.locator(".hearing-bar .hfr-switch .switch-btn-top");

/** 2 s with calls of 50 to 34 kHz, then 2 s of a little noise. */
function calls(): Buffer {
  const sound = wav([LEFT], 0x4, 4), quiet = wav([null], 0x4, 4);
  const middle = 68 + 2 * RATE * 2;
  quiet.copy(sound, middle, middle);
  return sound;
}

/** Opens the recording with the box, and keeps what the script is started with. */
async function open(page: Page): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.addInitScript(() => {
    localStorage.setItem("oversample_pip_drawing", "true");
    const kept = ((window as any).kept = { starts: [] as number[][], layers: new Set<number>(), t: 0 });
    let real: any;
    Object.defineProperty(window, "oversampleLineDrawing", {
      configurable: true,
      get: () => real,
      set(o) {
        real = {
          ...o,
          start: (el: unknown, ...a: number[]) => (kept.starts.push(a), kept.layers.clear(), o.start(el, ...a)),
          frame: (el: unknown, t: number, ...a: unknown[]) => ((kept.t = t), o.frame(el, t, ...a)),
          layers: (el: unknown, m: number, ...a: unknown[]) => (kept.layers.add(m), o.layers(el, m, ...a)),
        };
      },
    });
  });
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "bat.wav", mimeType: "audio/wav", buffer: calls() });
  await expect(box(page)).toBeVisible({ timeout: 30_000 });
  return errors;
}

/** What the script was last started with: the sample rate, how many times as high the axis is,
 * and how many times slower the sound. */
const started = (page: Page) =>
  page.evaluate(() => {
    const [, rate, , , axis, slower] = (window as any).kept.starts.at(-1) ?? [];
    return [rate, axis, slower];
  });

const at = (page: Page, s: string) => box(page).getByRole("slider", { name: "Play position" }).fill(s);

const drawn = (page: Page) =>
  box(page)
    .locator(".pip-drawing-host canvas")
    .evaluate((c: HTMLCanvasElement) => {
      const px = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
      let lit = 0;
      for (let i = 0; i < px.length; i += 4) lit += px[i + 3] > 40 && px[i] + px[i + 1] + px[i + 2] > 120 ? 1 : 0;
      return lit / (px.length / 4);
    });

test("with HFR on a bat is drawn in real time, and 10 times slower while playback is", async ({ page }) => {
  test.setTimeout(180_000);
  // The calls are at 5 to 3.4 kHz in the sound 10 times slower, and sound like insects.
  const steps = { left: readingOf(0), right: readingOf(8), neither: readingOf(9) };
  const worker = { analyse: false, waitMs: 0, tones: [4200, 12_000], classes: V3_CLASSES, steps };
  const asked = await storeModels(page, worker, [{ name: V3_FILE, bytes: V3_BYTES }]);
  const errors = await open(page);
  await box(page).getByRole("button", { name: "Fill the window" }).click();
  await at(page, "1.2");
  await expect(facts(page)).toHaveText(/^Below 15\u00a0kHz:/, { timeout: 60_000 });
  await page.keyboard.press("Escape");

  await hfr(page).click();
  await expect.poll(() => started(page), { timeout: 30_000 }).toEqual([RATE, 10, 1]);
  await box(page).getByRole("button", { name: "Fill the window" }).click();
  await at(page, "1.2");
  await expect(facts(page)).toHaveText(/^Slowed 10×, sounds like insects\s*$/, { timeout: 60_000 });
  expect(asked).toContain(`steps-at-${RATE / 10}`);
  await expect.poll(() => drawn(page), { timeout: 30_000 }).toBeGreaterThan(0.01);
  // The moments that BirdNET was asked about have strokes: only those with calls.
  await expect.poll(() => page.evaluate(() => (window as any).kept.layers.size), { timeout: 30_000 }).toBeGreaterThan(2);
  await page.screenshot({ path: "test-results/line-bats-real.png" });
  await at(page, "3.5");
  await expect(facts(page)).toHaveText("Only faint or steady sound above 12\u00a0kHz", { timeout: 30_000 });
  expect(await page.evaluate(() => Math.max(...(window as any).kept.layers))).toBeLessThanOrEqual(6);
  await page.keyboard.press("Escape");

  await page.locator(".hearing-bar button", { hasText: /^TE/ }).first().click();
  await expect.poll(() => started(page), { timeout: 30_000 }).toEqual([RATE / 10, 1, 10]);
  await box(page).getByRole("button", { name: "Fill the window" }).click();
  // The play bar has the recording's own time.
  await at(page, "1.2");
  await expect(facts(page)).toHaveText(/^Slowed 10×, sounds like /, { timeout: 60_000 });
  await expect.poll(() => drawn(page), { timeout: 30_000 }).toBeGreaterThan(0.01);
  await page.screenshot({ path: "test-results/line-bats-slowed.png" });
  await page.keyboard.press("Escape");

  await hfr(page).click();
  await expect.poll(async () => (await started(page)).slice(1), { timeout: 30_000 }).toEqual([1, 1]);
  expect(errors).toEqual([]);
});

test("the box stays at the call that was pointed at when HFR or the speed changes", async ({ page }) => {
  test.setTimeout(120_000);
  await stayLocal(page);
  const errors = await open(page);
  const show = box(page).locator(".line-parts-button"), flags = page.locator('.line-parts-menu [data-part="flags"] .line-part-flags');
  const colours = async (words: RegExp) => {
    await show.click();
    await expect(flags).toHaveText(words);
    await page.keyboard.press("Escape");
  };
  await colours(/^\s*1\s*2\s.*8\s*9\u00a0kHz\s*$/);
  // The moment on show, in seconds of the recording.
  const moment = () =>
    page.evaluate(() => {
      const { t, starts } = (window as any).kept;
      return t / starts.at(-1)[5];
    });
  const view = (await page.locator(".chart-stage > canvas").first().boundingBox())!;
  await page.mouse.move(view.x + 0.2 * view.width, view.y + view.height / 3, { steps: 3 });
  await page.waitForTimeout(300);
  const pointed = await moment();
  expect(pointed).toBeLessThan(1.5);
  await hfr(page).click();
  await expect.poll(() => started(page), { timeout: 30_000 }).toEqual([RATE, 10, 1]);
  await page.waitForTimeout(300);
  expect(await moment()).toBeCloseTo(pointed, 1);
  await colours(/^\s*10\s*20\s.*80\s*90\u00a0kHz\s*$/);
  await page.locator(".hearing-bar button", { hasText: /^TE/ }).first().click();
  await expect.poll(() => started(page), { timeout: 30_000 }).toEqual([RATE / 10, 1, 10]);
  await page.waitForTimeout(300);
  expect(await moment()).toBeCloseTo(pointed, 1);
  expect(errors).toEqual([]);
});

test("a bat is drawn without BirdNET too, and nothing says what it is", async ({ page }) => {
  test.setTimeout(120_000);
  await stayLocal(page);
  const errors = await open(page);
  await hfr(page).click();
  await expect.poll(() => started(page), { timeout: 30_000 }).toEqual([RATE, 10, 1]);
  const offer = box(page).getByRole("button", { name: "Download BirdNET+ V3.0 (72 MB)" });
  await expect(offer).toBeVisible();
  await box(page).getByRole("button", { name: "Fill the window" }).click();
  await at(page, "1.2");
  await expect.poll(() => drawn(page), { timeout: 30_000 }).toBeGreaterThan(0.01);
  await expect(box(page).locator(".pip-empty")).toHaveCount(0);
  await expect(facts(page)).toHaveText("");
  await page.screenshot({ path: "test-results/line-bats-without-birdnet.png" });
  await box(page).getByRole("button", { name: "Strokes", exact: true }).click();
  await expect(box(page).locator(".pip-empty")).toContainText("Needs an AI model.");
  await expect(offer).toHaveCount(1);
  expect(errors).toEqual([]);
});
