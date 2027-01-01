import { test, expect, type Page } from "@playwright/test";
import fs from "node:fs";

/**
 * Where Source layers (src/source_layers/) are drawn, in the flat view and on
 * the 3D surface. The model file is 55 MB and not in the repository, so a fake
 * worker answers instead: in every tile it draws a Lines line at half of the
 * highest frequency and a Clicks line at the tile's start. The recording
 * is silent, so the whole 3D surface is at height 0 and every position on the
 * screen is known. Headless Chromium has no GPU, so WebGL runs on SwiftShader.
 */
test.use({
  launchOptions: {
    args: [
      "--use-angle=swiftshader",
      "--enable-unsafe-swiftshader",
      "--autoplay-policy=no-user-gesture-required",
    ],
  },
  viewport: { width: 1440, height: 900 },
});

const RATE = 192_000;
const TILE_SAMPLES = 256 * 128;

// 3 pictures x 1024 rows x 384 columns. The app keeps the middle 256, so the
// 13 columns round a tile's start are partly in the tile before it. They are
// about 3 px wide at the first zoom, and thinner at the back in 3D.
const FAKE_WORKER = `
self.onmessage = (ev) => {
  if (ev.data.type === "load") return self.postMessage({ type: "loaded", ms: 1 });
  const layers = new Uint8Array(3 * 1024 * 384);
  for (let row = 510; row <= 514; row++) layers.fill(255, row * 384, (row + 1) * 384);
  for (let row = 0; row < 1024; row++) {
    for (const column of [64, 320]) {
      const at = (1024 + row) * 384 + column;
      layers.fill(255, at - 6, at + 7);
    }
  }
  self.postMessage({ type: "done", req: ev.data.req, ms: 1, layers }, [layers.buffer]);
};`;

function silentWav(seconds: number) {
  const n = RATE * seconds;
  const b = Buffer.alloc(44 + n * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(n * 2, 40);
  return { name: "silent.wav", mimeType: "audio/wav", buffer: b };
}

const surface = (page: Page) => page.locator("canvas.view-3d-canvas");
const tiltButton = (page: Page) => page.locator(".view-3d-switch .switch-btn-value");
const specButton = (page: Page) => page.locator(".view-radio-group button", { hasText: "Spec" });
const layerRow = (page: Page, name: string) => page.locator(".source-layers-layer", { hasText: name });

/** Closes the View menu. (Escape does nothing while a checkbox has the focus.) */
async function closeMenu(page: Page) {
  await specButton(page).click();
  await expect(page.locator(".source-layers-switch")).toHaveCount(0);
}

/**
 * Opens the file with Source layers on and gives the two layers' colours.
 */
async function open(page: Page, wav = silentWav(12), worker = FAKE_WORKER) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => {
    if (/3D spectrogram|WebGL: INVALID/.test(m.text())) errors.push(m.text());
  });
  await page.route("**/dev-models/source_layers.onnx", (route) =>
    route.fulfill({
      status: 200,
      headers: { "content-type": "application/octet-stream", "content-length": "2000000" },
    }),
  );
  await page.route("**/source-layers-worker.js", (route) =>
    route.fulfill({ contentType: "text/javascript", body: worker }),
  );
  // "Best" uses this worker. The fast network is real, and draws nothing for silence.
  await page.addInitScript(() => localStorage.setItem("oversample_source_layers_quality", "best"));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(wav);
  await expect(page.locator(".main-view .chart-stage > canvas").first()).toBeVisible({ timeout: 30_000 });
  await specButton(page).click();
  await page.locator(".source-layers-switch [role=switch]").check();
  const colour = (name: string) =>
    layerRow(page, name)
      .locator(".source-layers-swatch")
      .evaluate((el) => getComputedStyle(el).backgroundColor.match(/\d+/g)!.slice(0, 3).map(Number));
  const colours = { lines: await colour("Tones"), transients: await colour("Clicks") };
  await closeMenu(page);
  return { errors, colours };
}

/** Ticks or unticks a layer in the View menu. */
async function setLayer(page: Page, name: string, on: boolean) {
  await specButton(page).click();
  await layerRow(page, name).locator("input").setChecked(on);
  await closeMenu(page);
}

/** The seconds at the left edge, and from there to the right edge. */
const timeInView = (page: Page) =>
  page.evaluate(() => {
    type View = { scrollOffset: number; visibleTime: number };
    const { scrollOffset, visibleTime } = (window as unknown as { __oversample_test: () => View }).__oversample_test();
    return { scrollOffset, visibleTime };
  });

/** A point of the flat picture on the 3D one: `Floor::project` in view_3d.rs. */
function project(x: number, y: number, w: number, h: number, tiltDeg: number) {
  const [sin, cos] = [Math.sin((tiltDeg * Math.PI) / 180), Math.cos((tiltDeg * Math.PI) / 180)];
  const distance = 3 * h;
  const back = h * (1 - 0.2 * sin);
  const depth = (back * distance) / (cos * distance - (back - h / 2) * sin);
  const along = (1 - y / h) * depth;
  const scale = distance / (distance + along * sin);
  return [w / 2 + (x - w / 2) * scale, h - (h / 2 + (along * cos - h / 2) * scale)];
}

/**
 * Looks for the lines of the layers in `colours` where they should be, and
 * gives how far off the farthest one is, in px. Infinity when a line is
 * missing. `tilt` is null in the flat view.
 */
async function linesOff(page: Page, colours: Record<string, number[]>, tilt: number | null) {
  const view = await timeInView(page);
  const stage = page.locator(".main-view .chart-stage");
  const { width, height } = (await stage.boundingBox())!;
  const at = (x: number, y: number) => (tilt === null ? [x, y] : project(x, y, width, height, tilt));
  const starts = [];
  for (let t = 0; t * RATE < 12 * RATE; t += TILE_SAMPLES / RATE) {
    const x = ((t - view.scrollOffset) / view.visibleTime) * width;
    // Not at the edges, where the frequency axis and buttons are.
    if (x > width * 0.2 && x < width * 0.8) starts.push(x);
  }
  expect(starts.length).toBeGreaterThan(1);
  const half = (starts[1] - starts[0]) / 2;
  const points = starts.flatMap((x) => [
    { name: "lines", dx: 0, dy: 1, at: at(x + half, height / 2) },
    { name: "transients", dx: 1, dy: 0, at: at(x, height * 0.3) },
    { name: "transients", dx: 1, dy: 0, at: at(x, height * 0.75) },
  ]).filter((p) => p.name in colours);
  const png = await stage.screenshot();
  return page.evaluate(
    async ({ b64, points, colours }) => {
      const img = new Image();
      img.src = `data:image/png;base64,${b64}`;
      await img.decode();
      const c = document.createElement("canvas");
      [c.width, c.height] = [img.width, img.height];
      const ctx = c.getContext("2d")!;
      ctx.drawImage(img, 0, 0);
      const { data } = ctx.getImageData(0, 0, c.width, c.height);
      // This colour or a darker shade of it: a thin line is mixed with the
      // black beside it.
      const has = (x: number, y: number, rgb: number[]) => {
        const i = (Math.round(y) * c.width + Math.round(x)) * 4;
        const px = [data[i], data[i + 1], data[i + 2]];
        const dot = px[0] * rgb[0] + px[1] * rgb[1] + px[2] * rgb[2];
        return Math.max(...px) > 80 && dot / (Math.hypot(...px) * Math.hypot(...rgb)) > 0.97;
      };
      let worst = 0;
      for (const p of points) {
        // The middle of the pixels of this colour within 15 px.
        const hits = [];
        for (let d = -15; d <= 15; d++) {
          if (has(p.at[0] + d * p.dx, p.at[1] + d * p.dy, colours[p.name])) hits.push(d);
        }
        if (!hits.length) return Infinity;
        worst = Math.max(worst, Math.abs(hits.reduce((a, b) => a + b, 0) / hits.length));
      }
      return worst;
    },
    { b64: png.toString("base64"), points, colours },
  );
}

test("Source layers lie on the 3D surface at their times and frequencies", async ({ page }) => {
  const { errors, colours } = await open(page);
  const inPlace = (tilt: number | null) =>
    expect.poll(() => linesOff(page, colours, tilt), { timeout: 20_000 }).toBeLessThan(2);
  await inPlace(null);

  await page.locator(".view-3d-switch .switch-btn-top").click();
  await expect(surface(page)).toBeVisible();
  await inPlace(45);
  for (const tilt of [20, 60]) {
    await tiltButton(page).click();
    await page.getByRole("slider", { name: "Tilt" }).fill(String(tilt));
    await page.keyboard.press("Escape");
    await inPlace(tilt);
  }

  const before = await timeInView(page);
  // Scrolled to tiles that have not been computed, and zoomed in.
  const box = (await surface(page).boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.1, box.y + box.height / 2, { steps: 5 });
  await page.mouse.up();
  await expect.poll(async () => (await timeInView(page)).scrollOffset).toBeGreaterThan(before.scrollOffset + 0.5);
  await inPlace(60);
  await page.keyboard.down("Control");
  await page.mouse.wheel(0, -100);
  await page.keyboard.up("Control");
  await expect.poll(async () => (await timeInView(page)).visibleTime).toBeLessThan(before.visibleTime * 0.95);
  await inPlace(60);
  expect(errors).toEqual([]);
});

test("in 3D, ticking a layer and turning Source layers off take effect at once", async ({ page }) => {
  // Without a GPU, drawing the 3D surface once takes about 0.6 s, and longer on
  // a busy computer. Every tick below draws it again, and the next step waits
  // for that.
  test.setTimeout(120_000);
  const { errors, colours } = await open(page);
  // Wait in the flat view until the layers have been read. In 3D the surface is
  // drawn again for each tile that arrives, and until the last tile the page
  // can take several seconds to answer each call from the test.
  await expect.poll(() => linesOff(page, colours, null), { timeout: 20_000 }).toBeLessThan(2);
  await page.locator(".view-3d-switch .switch-btn-top").click();
  await expect(surface(page)).toBeVisible();
  const { lines, transients } = colours;
  const off = (c: Record<string, number[]>) => linesOff(page, c, 45);
  await expect.poll(() => off(colours), { timeout: 20_000 }).toBeLessThan(2);

  await setLayer(page, "Tones", false);
  await expect.poll(() => off({ lines })).toBe(Infinity);
  expect(await off({ transients })).toBeLessThan(2);
  await setLayer(page, "Tones", true);
  await expect.poll(() => off(colours)).toBeLessThan(2);

  await specButton(page).click();
  await page.locator(".source-layers-switch [role=switch]").uncheck();
  await closeMenu(page);
  await expect.poll(() => off({ lines })).toBe(Infinity);
  expect(await off({ transients })).toBe(Infinity);
  await expect(page.locator("canvas.source-layers-canvas")).toHaveCount(0);
  expect(errors).toEqual([]);
});

/** Quiet noise with a sweep from 80 to 20 kHz in 3 ms, 1 s from the start. */
function sweepWav() {
  const wav = silentWav(2);
  const from = RATE;
  const n = RATE * 0.003;
  let x = 1;
  for (let i = 0; i < RATE * 2; i++) {
    x = (Math.imul(x, 1103515245) + 12345) & 0x7fffffff;
    let s = ((x >> 16) % 9) - 4;
    const at = i - from;
    if (at >= 0 && at < n) {
      const t = at / RATE;
      s += 12_000 * Math.sin(2 * Math.PI * (80_000 * t - (60_000 / 0.003) * (t * t) / 2));
    }
    wav.buffer.writeInt16LE(Math.round(s), 44 + i * 2);
  }
  return { ...wav, name: "sweep.wav" };
}

// Lines: the sweep as the network draws it, in each column a bar over every
// frequency that the sweep passes in the column's 128 samples. The worker
// finds the sweep's start in its samples: the first loud one.
const SWEEP_WORKER = `
self.onmessage = (ev) => {
  if (ev.data.type === "load") return self.postMessage({ type: "loaded", ms: 1 });
  const { req, samples } = ev.data;
  const layers = new Uint8Array(3 * 1024 * 384);
  const start = samples.findIndex((s) => Math.abs(s) > 0.1);
  // The network's row at a sample of the sweep, which is 576 samples long.
  const row = (s) => ((80 - (60 * s) / 576) / 96) * 1024;
  for (let column = 0; start >= 0 && column < 384; column++) {
    const from = Math.max(0, column * 128 - 64 - start);
    const to = Math.min(576, column * 128 + 64 - start);
    if (to <= from) continue;
    for (let r = Math.floor(row(to)); r <= row(from); r++) layers[r * 384 + column] = 255;
  }
  self.postMessage({ type: "done", req, ms: 1, layers }, [layers.buffer]);
};`;

test("zoomed in, a sweep has the spectrogram's detail, or the model's columns with \"Sharpen when zoomed in\" off", async ({ page }) => {
  const { errors } = await open(page, sweepWav(), SWEEP_WORKER);
  // How opaque the layers are, 0 to 1, at samples counted from the moment
  // the sweep passes 48 kHz, in the middle of the picture's height. The
  // network's column there is 51 samples before that moment.
  const opacity = async (samples: number[]) => {
    const view = await timeInView(page);
    const passes = 1 + (0.003 * (80 - 48)) / 60;
    const at = samples.map((s) => (passes + s / RATE - view.scrollOffset) / view.visibleTime);
    return page.locator("canvas.source-layers-canvas").evaluate((el, at) => {
      const c = el as HTMLCanvasElement;
      const y = Math.round(c.height / 2);
      return at.map((x) => c.getContext("2d")!.getImageData(Math.round(x * c.width), y, 1, 1).data[3] / 255);
    }, at);
  };
  const stage = (await page.locator(".main-view .chart-stage").boundingBox())!;
  await page.keyboard.down("Control");
  for (let i = 0; i < 80; i++) {
    const view = await timeInView(page);
    if (view.visibleTime < 0.02) break;
    const x = (1.0016 - view.scrollOffset) / view.visibleTime;
    await page.mouse.move(stage.x + x * stage.width, stage.y + stage.height / 2);
    await page.mouse.wheel(0, -100);
    await page.waitForTimeout(30);
  }
  await page.keyboard.up("Control");
  expect((await timeInView(page)).visibleTime).toBeLessThan(0.02);

  // Full at the moment the sweep passes, and none 130 samples before it,
  // where the network's column is a third as bright as in its middle.
  const places = [-230, -130, 0, 230];
  const detailed = async () => {
    const [before, near, at, after] = await opacity(places);
    return at > 0.95 && Math.max(before, near, after) < 0.1;
  };
  const plain = async () => {
    const [before, near, at, after] = await opacity(places);
    return near > 0.3 && near < 0.5 && at > 0.5 && at < 0.7 && Math.max(before, after) < 0.1;
  };
  await expect.poll(detailed, { timeout: 20_000 }).toBe(true);

  const sharpen = async (on: boolean) => {
    await specButton(page).click();
    const box = page.getByRole("checkbox", { name: "Sharpen when zoomed in" });
    await expect(box).toBeChecked({ checked: !on });
    await box.setChecked(on);
    await closeMenu(page);
  };
  await sharpen(false);
  await expect.poll(plain).toBe(true);
  expect(await page.evaluate(() => localStorage.getItem("oversample_source_layers_detail"))).toBe("model");
  await sharpen(true);
  await expect.poll(detailed).toBe(true);
  expect(errors).toEqual([]);
});

test("the pulse close-up has the layers of the main view", async ({ page }) => {
  const { errors, colours } = await open(page, sweepWav(), SWEEP_WORKER);
  await page.locator(".overlays-btn").click();
  await page.locator('[data-pip-row="pulse"] [role="switch"]').click();
  await page.keyboard.press("Escape");
  const picture = page.locator('.pip-box[data-pip="pulse"] canvas');
  await expect(picture).toHaveAttribute("data-detail", "full", { timeout: 20_000 });
  // The picture's pixels: how many have the colour of Lines, with the first and
  // last rows of those, and how many have any colour.
  const look = () =>
    picture.evaluate((el, lines) => {
      const c = el as HTMLCanvasElement;
      // Without the kHz axis at the left.
      const left = Math.round((40 / c.clientWidth) * c.width);
      const { data, width } = c.getContext("2d")!.getImageData(left, 0, c.width - left, c.height);
      const found = { lines: 0, coloured: 0, columns: new Map<number, number[]>() };
      for (let i = 0; i < data.length; i += 4) {
        const px = [data[i], data[i + 1], data[i + 2]];
        if (Math.max(...px) - Math.min(...px) < 40) continue;
        found.coloured++;
        if (!lines.every((v, k) => Math.abs(px[k] - v) < 40)) continue;
        found.lines++;
        const x = (i / 4) % width;
        found.columns.set(x, [...(found.columns.get(x) ?? []), Math.floor(i / 4 / width)]);
      }
      const xs = [...found.columns.keys()].sort((a, b) => a - b);
      const middle = (x: number) => found.columns.get(x)!.reduce((a, b) => a + b, 0) / found.columns.get(x)!.length;
      return {
        lines: found.lines,
        coloured: found.coloured,
        falls: xs.length > 1 ? (middle(xs.at(-1)!) - middle(xs[0])) / c.height : 0,
      };
    }, colours.lines);
  // The sweep is a cyan line from the top to the bottom, on grey.
  await expect.poll(async () => (await look()).lines, { timeout: 20_000 }).toBeGreaterThan(50);
  expect((await look()).falls).toBeGreaterThan(0.4);
  if (process.env.SHOT) await page.screenshot({ path: `${process.env.SHOT}/pulse-layers.png` });

  await setLayer(page, "Tones", false);
  await expect.poll(async () => (await look()).lines).toBe(0);
  expect((await look()).coloured, "grey while the main view is grey").toBeLessThan(20);

  // Without Source layers it has the colours of the spectrogram again.
  await specButton(page).click();
  await page.locator(".source-layers-switch [role=switch]").uncheck();
  await closeMenu(page);
  await expect.poll(async () => (await look()).coloured).toBeGreaterThan(200);
  expect(errors).toEqual([]);
});

// Lines over the whole picture.
const FULL_WORKER = `
self.onmessage = (ev) => {
  if (ev.data.type === "load") return self.postMessage({ type: "loaded", ms: 1 });
  const layers = new Uint8Array(3 * 1024 * 384).fill(255, 0, 1024 * 384);
  self.postMessage({ type: "done", req: ev.data.req, ms: 1, layers }, [layers.buffer]);
};`;

test("the formant dots are drawn over Source layers in their own colours", async ({ page }) => {
  // 2 s of a piano, then 2 s of speech.
  const wav = { name: "speech.wav", mimeType: "audio/wav", buffer: fs.readFileSync("research/small-models/app/test.wav") };
  const { errors, colours } = await open(page, wav, FULL_WORKER);
  await page.locator('button[title="Show info panel"]').first().click();
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: /^Voice \(beta\)$/ }).click();
  await expect(page.locator(".pitch-strip-row")).toBeVisible({ timeout: 30_000 });
  await page.mouse.move(5, 5);
  // How many of the stage's pixels have this colour.
  const pixels = async (rgb: number[]) => {
    const png = await page.locator(".main-view .chart-stage").screenshot();
    return page.evaluate(
      async ({ b64, rgb }) => {
        const img = new Image();
        img.src = `data:image/png;base64,${b64}`;
        await img.decode();
        const c = document.createElement("canvas");
        [c.width, c.height] = [img.width, img.height];
        const ctx = c.getContext("2d")!;
        ctx.drawImage(img, 0, 0);
        const { data } = ctx.getImageData(0, 0, c.width, c.height);
        let n = 0;
        for (let i = 0; i < data.length; i += 4) {
          if (rgb.every((v, k) => Math.abs(data[i + k] - v) < 6)) n++;
        }
        return n;
      },
      { b64: png.toString("base64"), rgb },
    );
  };
  // F2 is green over the layers, where pink is Clicks, and pink without them.
  const GREEN = [0x35, 0xd9, 0x5f];
  const PINK = [0xff, 0x5c, 0xe1];
  await expect.poll(() => pixels(colours.lines), { timeout: 30_000 }).toBeGreaterThan(100_000);
  await expect.poll(() => pixels(GREEN), { timeout: 30_000 }).toBeGreaterThan(50);
  const over = await pixels(GREEN);
  if (process.env.SHOT) await page.screenshot({ path: `${process.env.SHOT}/over.png` });

  // The dots when the layers are turned off.
  await specButton(page).click();
  await page.locator(".source-layers-switch [role=switch]").uncheck();
  await closeMenu(page);
  await page.mouse.move(5, 5);
  await expect(page.locator("canvas.marks-canvas")).toHaveCount(0);
  await expect.poll(() => pixels(PINK)).toBeGreaterThan(50);
  if (process.env.SHOT) await page.screenshot({ path: `${process.env.SHOT}/off.png` });
  // And back on, with a canvas that is new.
  await specButton(page).click();
  await page.locator(".source-layers-switch [role=switch]").check();
  await closeMenu(page);
  await page.mouse.move(5, 5);
  await expect.poll(async () => Math.abs((await pixels(GREEN)) - over) / over).toBeLessThan(0.1);
  expect(errors).toEqual([]);
});

/** A steady call every 100 ms: 8 ms at 40 kHz, on faint noise. */
function calls(seconds: number) {
  const wav = silentWav(seconds);
  let seed = 1;
  for (let i = 0; i < RATE * seconds; i++) {
    seed = (seed * 16807) % 2147483647;
    const t = i / RATE;
    const at = (t % 0.1) / 0.008;
    const call = at < 1 ? 0.4 * Math.sin(Math.PI * at) ** 2 * Math.sin(2 * Math.PI * 40_000 * t) : 0;
    wav.buffer.writeInt16LE(Math.round(32767 * (call + 0.002 * (seed / 2147483647 - 0.5))), 44 + i * 2);
  }
  return { ...wav, name: "calls.wav" };
}

test("quiet calls have their colours in a file that is loud somewhere else, and hiss has none", async ({ page }) => {
  // The calls of `calls`, 50 dB quieter, then a second of someone touching the recorder.
  const wav = calls(12);
  for (let i = 0; i < RATE * 12; i++) {
    const t = i / RATE;
    const touch = t > 10 && t < 11 ? 20_000 * Math.sin(2 * Math.PI * 150 * t) : 0;
    const quiet = wav.buffer.readInt16LE(44 + i * 2) / 300;
    wav.buffer.writeInt16LE(Math.round(quiet + 2 * (Math.random() - 0.5) + touch), 44 + i * 2);
  }
  await page.goto("/");
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(wav);
  await expect(page.locator(".main-view .chart-stage > canvas").first()).toBeVisible({ timeout: 30_000 });
  await specButton(page).click();
  await page.locator(".source-layers-switch [role=switch]").check();
  await closeMenu(page);
  expect((await timeInView(page)).visibleTime).toBeLessThan(9);
  const drawn = (khz: number) =>
    page.locator("canvas.source-layers-canvas").evaluate((el, y) => {
      const c = el as HTMLCanvasElement;
      const at = Math.round(c.height * y);
      const { data } = c.getContext("2d")!.getImageData(0, at - 4, c.width, 9);
      return data.filter((v, i) => i % 4 === 3 && v > 40).length;
    }, 1 - khz / (RATE / 2000));
  await expect.poll(() => drawn(40), { timeout: 30_000 }).toBeGreaterThan(50);
  expect(await drawn(70)).toBe(0);
  expect(await drawn(20)).toBe(0);
});

test("Fast quality needs no download, and has drawn what is in view all the time a recording plays", async ({ page }) => {
  const outside: string[] = [];
  page.on("request", (r) => {
    if (/\.onnx|onnxruntime/.test(r.url()) && !/source-layers-fast|dev-models/.test(r.url())) outside.push(r.url());
  });
  await page.route("https://**/*.onnx*", (route) => route.abort());
  // A checkout can have the model of "Best" in dev-models/, and then "Best" needs no download.
  await page.route("**/dev-models/source_layers.onnx", (route) => route.fulfill({ status: 404 }));
  await page.goto("/");
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(calls(12));
  const canvas = page.locator(".main-view .chart-stage > canvas");
  await expect(canvas.first()).toBeVisible({ timeout: 30_000 });
  await specButton(page).click();
  await page.locator(".source-layers-switch [role=switch]").check();
  const quality = page.getByRole("group", { name: "Echo separation quality" });
  await expect(quality.getByRole("button", { name: "Fast" })).toHaveAttribute("aria-pressed", "true");
  const tiles = () =>
    page.evaluate(() => {
      type Tiles = { layerTiles: number; layerTilesDrawn: number };
      const s = (window as unknown as { __oversample_test: () => Tiles }).__oversample_test();
      return { all: s.layerTiles, drawn: s.layerTilesDrawn };
    });
  await expect.poll(async () => (await tiles()).drawn / (await tiles()).all, { timeout: 30_000 }).toBe(1);

  // Without the download, "Best" goes back to "Fast" and says so.
  await quality.getByRole("button", { name: "Best" }).click();
  await expect(page.locator(".source-layers-status", { hasText: "the model could not be downloaded" })).toBeVisible();
  await expect(quality.getByRole("button", { name: "Fast" })).toHaveAttribute("aria-pressed", "true");
  outside.length = 0;
  await closeMenu(page);

  // The calls have a line at 40 kHz, and there is nothing at 70 kHz.
  const cyan = (khz: number) =>
    page.locator("canvas.source-layers-canvas").evaluate((el, y) => {
      const c = el as HTMLCanvasElement;
      const at = Math.round(c.height * y);
      const { data } = c.getContext("2d")!.getImageData(0, at - 4, c.width, 9);
      return data.filter((v, i) => i % 4 === 3 && v > 100).length;
    }, 1 - khz / (RATE / 2000));
  expect(await cyan(40)).toBeGreaterThan(50);
  expect(await cyan(70)).toBe(0);

  const start = (await timeInView(page)).scrollOffset;
  await page.locator(".play-main-btn").click();
  await expect.poll(async () => (await timeInView(page)).scrollOffset, { timeout: 10_000 }).toBeGreaterThan(start + 0.5);
  let all = 0;
  let drawn = 0;
  for (let i = 0; i < 40; i++) {
    const t = await tiles();
    all += t.all;
    drawn += t.drawn;
    await page.waitForTimeout(100);
  }
  // Some room for a busy computer: on a quiet one it is 1.
  expect(drawn / all).toBeGreaterThan(0.9);
  expect(outside).toEqual([]);
});

test("a part of a streamed file that can't be read has no layers, and the rest keeps them", async ({ page }) => {
  await page.addInitScript(() => {
    // Reads of the file's bytes from `failFrom` to `failTo` give nothing back.
    const w = window as unknown as { failFrom: number; failTo: number; failed: number };
    w.failed = 0;
    const slice = File.prototype.slice;
    File.prototype.slice = function (from = 0, to = this.size, type) {
      const bad = from < w.failTo && to > w.failFrom;
      if (bad) w.failed++;
      return bad ? new Blob([]) : slice.call(this, from, to, type);
    };
  });
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  // The last 20 s can't be read.
  await page.evaluate((from) => {
    const w = window as any;
    w.__oversample_set_stream_threshold(1000);
    w.failFrom = from;
    w.failTo = 1e12;
  }, 44 + 40 * RATE * 2);
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(calls(60));
  await expect(page.locator(".main-view .chart-stage > canvas").first()).toBeVisible({ timeout: 30_000 });
  await specButton(page).click();
  const layers = page.locator(".source-layers-switch [role=switch]");
  await layers.check();
  const tiles = () =>
    page.evaluate(() => {
      const s = (window as any).__oversample_test();
      return s.layerTiles > 0 ? s.layerTilesDrawn / s.layerTiles : 0;
    });
  await expect.poll(tiles, { timeout: 30_000 }).toBe(1);
  await page.keyboard.press("Escape");
  await page.keyboard.press("Control+End");
  await expect.poll(() => page.evaluate(() => (window as any).failed), { timeout: 20_000 }).toBeGreaterThan(0);
  await page.waitForTimeout(1500);
  expect(await tiles()).toBeLessThan(1);
  await page.keyboard.press("Control+Home");
  await expect.poll(tiles, { timeout: 20_000 }).toBe(1);
  await specButton(page).click();
  await expect(layers).toBeChecked();
});

test("a selection is drawn over Source layers", async ({ page }) => {
  // The layers cover the whole picture and nothing shows through them.
  const { errors, colours } = await open(page, silentWav(2), FULL_WORKER);
  const stage = page.locator(".main-view .chart-stage");
  const box = (await stage.boundingBox())!;
  // How much of the stage has the layers' colour, 0 to 1.
  const share = async () => {
    const png = await stage.screenshot();
    return page.evaluate(
      async ({ b64, rgb }) => {
        const img = new Image();
        img.src = `data:image/png;base64,${b64}`;
        await img.decode();
        const c = document.createElement("canvas");
        [c.width, c.height] = [img.width, img.height];
        const ctx = c.getContext("2d")!;
        ctx.drawImage(img, 0, 0);
        const { data } = ctx.getImageData(0, 0, c.width, c.height);
        let n = 0;
        for (let i = 0; i < data.length; i += 4) if (rgb.every((v, k) => Math.abs(data[i + k] - v) < 6)) n++;
        return n / (c.width * c.height);
      },
      { b64: png.toString("base64"), rgb: colours.lines },
    );
  };
  await page.mouse.move(5, 5);
  let before = 0;
  await expect.poll(async () => (before = await share()), { timeout: 30_000 }).toBeGreaterThan(0.2);
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  await page.mouse.move(box.x + box.width * 0.15, box.y + box.height * 0.3);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.3, box.y + box.height * 0.7, { steps: 5 });
  await page.mouse.up();
  await page.mouse.move(5, 5);
  await expect.poll(share).toBeLessThan(before * 0.95);
  if (process.env.SHOT) await page.screenshot({ path: `${process.env.SHOT}/selection.png` });
  expect(errors).toEqual([]);
});

test("only the Spectrogram and Resonators views are grey under Source layers", async ({ page }) => {
  const { errors } = await open(page);
  const filter = () =>
    page
      .locator(".main-view .chart-stage > canvas")
      .first()
      .evaluate((el) => getComputedStyle(el).filter);
  const view = page.locator(".view-radio-group button").first();
  await expect.poll(filter).toContain("grayscale");
  for (const [name, grey] of [["Abstract", false], ["Flow", false], ["Resonators", true]] as const) {
    await view.click();
    await page.locator(".layer-panel").getByText(name, { exact: true }).click();
    await view.click();
    await expect(view).toContainText(name.slice(0, 4));
    if (grey) await expect.poll(filter, name).toContain("grayscale");
    else await expect.poll(filter, name).toBe("none");
  }
  await view.click();
  await page.locator(".layer-panel").getByText("Spectrogram", { exact: true }).click();
  await expect.poll(filter).toContain("grayscale");
  expect(errors).toEqual([]);
});

test("the sliders set how strong each layer is and how bright the spectrogram behind them, and are kept", async ({ page }) => {
  const { errors } = await open(page);
  const stage = page.locator(".main-view .chart-stage");
  const brightness = () =>
    stage.locator("> canvas").first().evaluate((el) => getComputedStyle(el).filter.match(/brightness\(([\d.]+)/)?.[1]);
  /** The most opaque pixel of the layers: 255 is the Lines line at full strength. */
  const opacity = () =>
    stage.locator("canvas.source-layers-canvas").evaluate((el) => {
      const c = el as HTMLCanvasElement;
      const { data } = c.getContext("2d")!.getImageData(0, 0, c.width, c.height);
      let most = 0;
      for (let i = 3; i < data.length; i += 4) most = Math.max(most, data[i]);
      return most;
    });
  await expect.poll(opacity, { timeout: 30_000 }).toBe(255);
  await expect.poll(brightness).toBe("0.55");

  await specButton(page).click();
  const slider = (name: string) => page.getByRole("slider", { name });
  for (const name of ["Tones", "Clicks", "Echo"]) await expect(slider(`${name} strength`)).toHaveValue("100");
  await slider("Tones strength").fill("40");
  await slider("Clicks strength").fill("20");
  // Where the two lines cross: 40% over 18% of the 60% that is left.
  await expect.poll(opacity).toBeLessThan(140);
  expect(await opacity()).toBeGreaterThan(120);
  await slider("Background brightness").fill("15");
  await expect.poll(brightness).toBe("0.15");
  // A layer that is not drawn has no strength to set.
  await layerRow(page, "Tones").locator("input").uncheck();
  await expect(slider("Tones strength")).toBeDisabled();
  await expect.poll(opacity).toBeLessThan(60);
  await layerRow(page, "Tones").locator("input").check();
  await slider("Clicks strength").dblclick();
  await expect(slider("Clicks strength")).toHaveValue("100");
  await page.screenshot({ path: "test-results/source-layers-sliders.png" });

  await page.reload();
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(silentWav(2));
  await expect.poll(brightness, { timeout: 30_000 }).toBe("0.15");
  await specButton(page).click();
  await expect(slider("Tones strength")).toHaveValue("40");
  await expect(slider("Background brightness")).toHaveValue("15");
  expect(errors).toEqual([]);
});

/** A WAV of a steady 40 kHz tone over quiet noise. */
function toneWav(seconds: number) {
  const wav = silentWav(seconds);
  for (let i = 0; i < RATE * seconds; i++) {
    const noise = 6 * Math.sin(i * i * 0.37);
    wav.buffer.writeInt16LE(Math.round(12_000 * Math.sin((2 * Math.PI * 40_000 * i) / RATE) + noise), 44 + i * 2);
  }
  return { ...wav, name: "tone.wav" };
}

test("a zoomed band of the Resonators view has thin lines at the tone's frequency", async ({ page }) => {
  // The network says "line" in rows 422 to 431, which is 39.6 to 40.4 kHz.
  const worker = FAKE_WORKER.replace("row = 510; row <= 514", "row = 422; row <= 431");
  const { errors, colours } = await open(page, toneWav(3), worker);
  await specButton(page).click();
  await page.locator(".layer-panel").getByText("Resonators", { exact: true }).click();
  await page.keyboard.press("Escape");
  // Zoomed in to a band round 40 kHz with Shift+wheel on the frequency axis.
  const box = (await page.locator(".main-view .chart-stage").boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height * (1 - 40_000 / (RATE / 2)));
  await page.keyboard.down("Shift");
  const band = () =>
    page.evaluate(() => {
      type Snap = { displayFreqLo: number; displayFreqHi: number };
      const s = (window as unknown as { __oversample_test: () => Snap }).__oversample_test();
      return [s.displayFreqLo, s.displayFreqHi];
    });
  for (let i = 0; i < 40; i++) {
    const [lo, hi] = await band();
    if (hi - lo < 10_000) break;
    await page.mouse.wheel(0, -100);
    await page.waitForTimeout(30);
  }
  await page.keyboard.up("Shift");
  const [lo, hi] = await band();
  expect(hi - lo).toBeLessThan(10_000);
  /** The rows of the picture with the colour of lines in the middle of the view, in Hz. */
  const lines = () =>
    page.locator(".source-layers-canvas").evaluate((el, { rgb, lo, hi }) => {
      const c = el as HTMLCanvasElement;
      const x = Math.round(c.width / 2);
      const rows = new Set<number>();
      const { data } = c.getContext("2d")!.getImageData(x - 60, 0, 120, c.height);
      for (let y = 0; y < c.height; y++)
        for (let i = 0; i < 120; i++) {
          const at = (y * 120 + i) * 4;
          if (data[at + 3] > 150 && rgb.every((v, k) => Math.abs(data[at + k] - v) < 30)) rows.add(y);
        }
      const ys = [...rows].sort((a, b) => a - b);
      const hz = (y: number) => hi - (y / c.height) * (hi - lo);
      return ys.length ? { from: hz(ys[ys.length - 1] + 1), to: hz(ys[0]) } : null;
    }, { rgb: colours.lines, lo, hi });
  // The network's own line is 1,000 Hz thick.
  await expect
    .poll(
      async () => {
        const l = await lines();
        return l ? l.to - l.from : Infinity;
      },
      { timeout: 60_000 },
    )
    .toBeLessThan(600);
  const l = (await lines())!;
  expect(Math.abs((l.from + l.to) / 2 - 40_000)).toBeLessThan(100);
  expect(errors).toEqual([]);
});
