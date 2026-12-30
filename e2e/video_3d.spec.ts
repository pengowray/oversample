import { test, expect, type Page } from "@playwright/test";

/**
 * MP4 export in 3D and at 30 or 60 fps (src/audio/video_export.rs), and the
 * 3D surface keeping its heights while the picture scrolls (src/view_3d.rs).
 * Headless Chromium has no GPU, so WebGL runs on SwiftShader.
 */
test.use({
  launchOptions: { args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] },
  viewport: { width: 1400, height: 850 },
});

const surface = (page: Page) => page.locator("canvas.view-3d-canvas");
const mp4Options = (page: Page) => page.locator(".export-mp4-options");
const tick3d = (page: Page) => mp4Options(page).locator(".export-radio", { hasText: "3D" }).locator("input");

/** Quiet noise at 192 kHz with a 2 ms burst of a 40 kHz tone every 70 ms. */
function burstsWav(seconds: number) {
  const rate = 192_000;
  const n = rate * seconds;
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
  const every = Math.round(rate * 0.07);
  const burst = Math.round(rate * 0.002);
  let x = 1;
  for (let i = 0; i < n; i++) {
    x = (Math.imul(x, 1103515245) + 12345) & 0x7fffffff;
    let s = (x >> 16) % 300;
    if (i % every < burst) s += 12_000 * Math.sin((2 * Math.PI * 40_000 * i) / rate);
    b.writeInt16LE(Math.round(s), 44 + i * 2);
  }
  return { name: "bursts.wav", mimeType: "audio/wav", buffer: b };
}

async function open(page: Page, seconds: number) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(burstsWav(seconds));
  await expect(page.locator(".main-view .chart-stage > canvas").first()).toBeVisible({ timeout: 30_000 });
}

async function openMp4Options(page: Page) {
  const showInfo = page.locator('button[title="Show info panel"]').first();
  if (await showInfo.count()) await showInfo.click();
  await page.locator(".sidebar-tab-dropdown").first().click();
  await page.locator(".sidebar-tab-option", { hasText: /^Export$/ }).first().click();
  await page.locator(".export-radio", { hasText: "MP4" }).locator("input").check();
  await expect(mp4Options(page)).toBeVisible();
}

async function exportMp4(page: Page): Promise<Buffer> {
  const started = page.waitForEvent("download", { timeout: 240_000 });
  await page.locator(".export-panel button", { hasText: /^Export .*\(\./ }).first().click();
  const path = await (await started).path();
  return (await import("fs")).readFileSync(path);
}

/** Video frames in an MP4 from the app: the sample count of its first track. */
function videoFrames(mp4: Buffer) {
  const at = mp4.indexOf("stsz");
  expect(at).toBeGreaterThan(0);
  return mp4.readUInt32BE(at + 12);
}

test("the 3D tick follows the main view until it is changed, and 60 fps has twice the frames", async ({ page }) => {
  test.setTimeout(300_000);
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await open(page, 2);
  await openMp4Options(page);

  // Flat main view: not ticked. In 3D: ticked.
  await expect(tick3d(page)).not.toBeChecked();
  await page.locator(".view-3d-switch .switch-btn-top").click();
  await expect(surface(page)).toBeVisible();
  await expect(tick3d(page)).toBeChecked();

  const fps = mp4Options(page).locator(".setting-row", { hasText: "Frame rate:" }).locator("select");
  await expect(fps).toHaveValue("30");
  const at30 = videoFrames(await exportMp4(page));
  expect(at30).toBeGreaterThanOrEqual(58);
  expect(at30).toBeLessThanOrEqual(62);

  await fps.selectOption("60");
  await mp4Options(page).locator(".setting-row", { hasText: "View:" }).locator("select").selectOption("scroll");
  const at60 = videoFrames(await exportMp4(page));
  expect(at60).toBeGreaterThanOrEqual(118);
  expect(at60).toBeLessThanOrEqual(122);

  // The user's own untick stays when the main view is still in 3D.
  await tick3d(page).uncheck();
  await expect(surface(page)).toBeVisible();
  await expect(tick3d(page)).not.toBeChecked();
  expect(videoFrames(await exportMp4(page))).toBe(at60);
  await expect(page.locator(".export-panel")).not.toContainText("WebGL");
  expect(errors).toEqual([]);
});

test("the 3D surface fills a video to its left and right edges", async ({ page }) => {
  test.setTimeout(300_000);
  // How colourful each frame is at both edges near the back. The background is grey.
  await page.addInitScript(() => {
    const seen: number[][] = [];
    (window as any).__edges = seen;
    window.VideoFrame = new Proxy(window.VideoFrame, {
      construct(Frame, args: [HTMLCanvasElement, VideoFrameInit]) {
        const { width, height } = args[0];
        const ctx = args[0].getContext("2d")!;
        const colour = (x: number) => {
          const d = ctx.getImageData(x, Math.round(height * 0.2), 4, 20).data;
          let sum = 0;
          for (let i = 0; i < d.length; i += 4) sum += Math.max(d[i], d[i + 1], d[i + 2]) - Math.min(d[i], d[i + 1], d[i + 2]);
          return Math.round(sum / (d.length / 4));
        };
        seen.push([colour(1), colour(width - 5)]);
        return new Frame(...args);
      },
    });
  });
  await open(page, 6);
  await openMp4Options(page);
  await tick3d(page).check();
  await mp4Options(page).locator(".setting-row", { hasText: "View:" }).locator("select").selectOption("scroll");
  await exportMp4(page);
  const seen = await page.evaluate(() => (window as any).__edges as number[][]);
  expect(seen.length).toBeGreaterThan(170);
  // The start of the recording has nothing before it, and its end nothing after it.
  expect(seen[0][0]).toBeLessThan(10);
  expect(seen[0][1]).toBeGreaterThan(20);
  const middle = seen[Math.floor(seen.length / 2)];
  expect(middle[0]).toBeGreaterThan(20);
  expect(middle[1]).toBeGreaterThan(20);
  expect(seen[seen.length - 1][1]).toBeLessThan(10);
});

test("the 3D surface keeps its heights while the picture scrolls", async ({ page }) => {
  // The surface's canvas is read after the frame is shown.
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
  await open(page, 12);
  await page.locator(".view-3d-switch .switch-btn-top").click();
  await expect(surface(page)).toBeVisible();
  await page.waitForTimeout(3000);

  // The front edge of the surface is as wide as the flat picture, so there
  // a scroll of k px moves the surface k px. After moving it back, what is
  // left is how much the surface itself changed. It was about 3.4 (of 255)
  // when each point read different pixels at each scroll position.
  const changes = await page.evaluate(async () => {
    const gl = document.querySelector<HTMLCanvasElement>("canvas.view-3d-canvas")!;
    const flat = gl.parentElement!.querySelector("canvas")!;
    const H = 8;
    const edge = 250;
    const copy = () => {
      const c = document.createElement("canvas");
      c.width = gl.width;
      c.height = H;
      const ctx = c.getContext("2d")!;
      ctx.drawImage(gl, 0, gl.height - H, gl.width, H, 0, 0, gl.width, H);
      return ctx.getImageData(0, 0, gl.width, H);
    };
    const diff = (a: ImageData, b: ImageData, k: number) => {
      let sum = 0;
      let n = 0;
      for (let y = 0; y < H; y++) {
        for (let x = edge; x < a.width - edge; x++) {
          const i = (y * a.width + x) * 4;
          const j = (y * a.width + x + k) * 4;
          for (let c = 0; c < 3; c++) sum += Math.abs(a.data[i + c] - b.data[j + c]);
          n += 3;
        }
      }
      return sum / n;
    };
    const r = flat.getBoundingClientRect();
    const out: { still: number; moved: number; by: number }[] = [];
    let before: ImageData | null = null;
    for (let step = 0; step < 14; step++) {
      flat.dispatchEvent(
        new WheelEvent("wheel", {
          deltaY: 2 + (step % 5),
          clientX: r.left + 300,
          clientY: r.top + 200,
          bubbles: true,
          cancelable: true,
        }),
      );
      await new Promise((done) => setTimeout(done, 250));
      await new Promise((done) => requestAnimationFrame(done));
      const now = copy();
      if (before) {
        let best = { moved: Infinity, by: 0 };
        for (let k = -40; k <= 40; k++) {
          const d = diff(before, now, k);
          if (d < best.moved) best = { moved: d, by: k };
        }
        out.push({ still: diff(before, now, 0), ...best });
      }
      before = now;
    }
    return out;
  });

  expect(changes.length).toBe(13);
  for (const step of changes) {
    // The picture did scroll, and the bursts make it differ from itself.
    expect(step.by).not.toBe(0);
    expect(step.still).toBeGreaterThan(2);
    expect(step.moved).toBeLessThan(1);
  }
});
