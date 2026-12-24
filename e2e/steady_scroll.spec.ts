import { test, expect, type Page } from "@playwright/test";

/**
 * The spectrogram keeps its picture while it scrolls, also where several of
 * its columns fall on one pixel (src/canvas/tile_blit.rs, `TileBlitCoords`).
 * Headless Chromium has no GPU, so WebGL runs on SwiftShader.
 */
test.use({
  launchOptions: { args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] },
  viewport: { width: 700, height: 700 },
});

const RATE = 192_000;

/** Quiet noise with a 3 ms burst of sound from 20 to 60 kHz at uneven times,
 * about 6 a second. 8 bits, to keep the file small. */
function burstsWav(seconds: number) {
  const n = RATE * seconds;
  const b = Buffer.alloc(44 + n);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE, 28);
  b.writeUInt16LE(1, 32);
  b.writeUInt16LE(8, 34);
  b.write("data", 36);
  b.writeUInt32LE(n, 40);
  let x = 1;
  const random = () => {
    x = (Math.imul(x, 1103515245) + 12345) & 0x7fffffff;
    return x / 0x7fffffff;
  };
  for (let i = 0; i < n; i++) b[44 + i] = 126 + Math.floor(random() * 5);
  const burst = Math.round(RATE * 0.003);
  for (let at = 1000; at + burst < n; at += Math.round(RATE * (0.03 + random() * 0.27))) {
    const loud = 20 + random() * 80;
    for (let i = 0; i < burst; i++) {
      const hz = 60_000 - (40_000 * i) / burst;
      b[44 + at + i] = 128 + Math.round(loud * Math.sin((2 * Math.PI * hz * i) / RATE));
    }
  }
  return { name: "bursts.wav", mimeType: "audio/wav", buffer: b };
}

type Snapshot = { currentFile: string | null; scrollOffset: number; zoom: number };
const snapshot = (page: Page) =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snapshot }).__oversample_test());

/** Zooms with the wheel over the zoom corner until `done`. */
async function zoomTo(page: Page, wheel: number, done: (zoom: number) => boolean) {
  const half = (await page.locator(".main-view .zoom-half-time button").boundingBox())!;
  await page.mouse.move(half.x + half.width / 2, half.y + half.height / 2);
  for (let i = 0; i < 80 && !done((await snapshot(page)).zoom); i++) {
    await page.mouse.wheel(0, wheel);
    await page.waitForTimeout(60);
  }
}

/**
 * Scrolls in small steps. For each step: how much the picture differs from
 * the one before (`still`, of 255), and how much is left when that is moved
 * by the whole number of pixels that fits best (`moved`, by `by` px). `part`
 * is the same for the 20 px wide part that changed the most.
 */
function scrollSteps(page: Page, in3d: boolean) {
  return page.evaluate(async (in3d) => {
    const stage = document.querySelector(".main-view .chart-stage")!;
    const flat = stage.querySelector("canvas")!;
    const shown = in3d ? document.querySelector<HTMLCanvasElement>("canvas.view-3d-canvas")! : flat;
    // A zoomed-out tile is drawn from a quick picture first, which its full
    // one replaces: both are steady, but the full one is brighter.
    const tilesDone = async () => {
      const w = window as unknown as { __oversample_view_tiles: (n: number) => { full: number } | null };
      while (w.__oversample_view_tiles(100)?.full !== 100) await new Promise((done) => setTimeout(done, 50));
      await new Promise((done) => setTimeout(done, 300));
    };
    // The frequency labels at the left do not move with the picture. In 3D
    // only the front edge is as wide as the flat picture.
    const edge = 100;
    const top = in3d ? shown.height - 8 : Math.round(shown.height * 0.3);
    const height = in3d ? 8 : Math.round(shown.height * 0.4);
    const copy = () => {
      const c = document.createElement("canvas");
      c.width = shown.width;
      c.height = height;
      const ctx = c.getContext("2d")!;
      ctx.drawImage(shown, 0, top, shown.width, height, 0, 0, shown.width, height);
      return ctx.getImageData(0, 0, c.width, height);
    };
    const diff = (a: ImageData, b: ImageData, k: number) => {
      let sum = 0;
      let n = 0;
      for (let y = 0; y < height; y++) {
        for (let x = edge; x < a.width - edge; x++) {
          const i = (y * a.width + x) * 4;
          const j = i + k * 4;
          for (let c = 0; c < 3; c++) sum += Math.abs(a.data[i + c] - b.data[j + c]);
          n += 3;
        }
      }
      return sum / n;
    };
    const worstPart = (a: ImageData, b: ImageData, k: number) => {
      let worst = 0;
      for (let from = edge; from + 20 <= a.width - edge; from += 20) {
        let sum = 0;
        for (let y = 0; y < height; y++) {
          for (let x = from; x < from + 20; x++) {
            const i = (y * a.width + x) * 4;
            for (let c = 0; c < 3; c++) sum += Math.abs(a.data[i + c] - b.data[i + k * 4 + c]);
          }
        }
        worst = Math.max(worst, sum / (height * 60));
      }
      return worst;
    };
    const r = flat.getBoundingClientRect();
    const out: { still: number; moved: number; by: number; part: number }[] = [];
    let before: ImageData | null = null;
    for (let step = 0; step < 20; step++) {
      flat.dispatchEvent(
        new WheelEvent("wheel", {
          deltaY: 3 + (step % 5) * 2.3,
          clientX: r.left + 300,
          clientY: r.top + 200,
          bubbles: true,
          cancelable: true,
        }),
      );
      await tilesDone();
      await new Promise((done) => requestAnimationFrame(done));
      const now = copy();
      if (before) {
        let best = { moved: Infinity, by: 0 };
        for (let k = -40; k <= 40; k++) {
          const d = diff(before, now, k);
          if (d < best.moved) best = { moved: d, by: k };
        }
        out.push({ still: diff(before, now, 0), ...best, part: worstPart(before, now, best.by) });
      }
      before = now;
    }
    return out;
  }, in3d);
}

for (const in3d of [false, true]) {
  test(`the ${in3d ? "3D" : "flat"} spectrogram keeps its picture while it scrolls`, async ({ page }) => {
    test.setTimeout(240_000);
    // The 3D surface's canvas is read after the frame is shown.
    await page.addInitScript(() => {
      const get = HTMLCanvasElement.prototype.getContext as (this: HTMLCanvasElement, ...a: unknown[]) => unknown;
      (HTMLCanvasElement.prototype as { getContext: unknown }).getContext = function (
        this: HTMLCanvasElement,
        type: string,
        options?: object,
      ) {
        return get.call(this, type, type === "webgl2" ? { ...options, preserveDrawingBuffer: true } : options);
      };
    });
    await page.goto("/");
    const input = page.locator('input[type="file"][accept*=".wav"]').first();
    await input.waitFor({ state: "attached" });
    await input.setInputFiles(burstsWav(120));
    await expect.poll(async () => (await snapshot(page)).currentFile, { timeout: 60_000 }).toBe("bursts.wav");
    if (in3d) {
      await page.locator(".view-3d-switch .switch-btn-top").click();
      await expect(page.locator("canvas.view-3d-canvas")).toBeVisible();
    }
    // Pixels for each baseline column: 3, 1.2 and 1.4 columns of the view's
    // tiles fall on a pixel. 0.02 is as far out as the view zooms.
    for (const zoom of [0.02, 0.2, 0.7]) {
      await zoomTo(page, 100, (z) => z <= zoom * 1.01);
      await zoomTo(page, -100, (z) => z >= zoom * 0.95);
      const steps = await scrollSteps(page, in3d);
      const figures = steps.map((s) => `${s.moved.toFixed(2)}/${s.part.toFixed(1)}`).join(" ");
      console.log(`${in3d ? "3D" : "flat"}, zoom ${zoom}, change/worst part: ${figures}`);
      for (const step of steps) {
        // The picture did scroll, and the bursts make it differ from itself.
        expect(step.by).not.toBe(0);
        expect(step.still).toBeGreaterThan(3);
        // Up to v0.5.599 `part` was up to 31 in the flat view and 16 in 3D.
        expect.soft(step.part, `zoom ${zoom}`).toBeLessThan(in3d ? 3 : 0.5);
      }
    }
  });
}
