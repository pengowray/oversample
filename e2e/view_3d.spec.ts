import { test, expect, type Page } from "@playwright/test";
import * as fs from "node:fs";

/**
 * The 3D spectrogram in the main view (src/view_3d.rs), the playhead position
 * (Left, Centre, Right), and the VIEW and HEAR bars sharing a line. Headless
 * Chromium has no GPU, so WebGL runs on SwiftShader.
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

const surface = (page: Page) => page.locator("canvas.view-3d-canvas");
const switch3d = (page: Page) => page.locator(".view-3d-switch .switch-btn-top");
const playhead = (page: Page) => page.locator(".main-view .chart-stage .playhead-line");

/** 12 s of quiet noise at 192 kHz: several screens wide at the default zoom. */
function longWav() {
  const rate = 192_000;
  const n = rate * 12;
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
  let x = 1;
  for (let i = 0; i < n; i++) {
    x = (Math.imul(x, 1103515245) + 12345) & 0x7fffffff;
    b.writeInt16LE((x >> 16) % 600, 44 + i * 2);
  }
  return { name: "long.wav", mimeType: "audio/wav", buffer: b };
}

async function open(page: Page, file: string | ReturnType<typeof longWav> = "e2e/fixtures/fake-audio.wav") {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => {
    if (/3D spectrogram|WebGL: INVALID/.test(m.text())) errors.push(m.text());
  });
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles(file);
  await expect(page.locator(".main-view .chart-stage > canvas").first()).toBeVisible({ timeout: 30_000 });
  return errors;
}

/** How many different colours a screenshot of the surface's lower half has. */
async function colours(page: Page) {
  const box = (await surface(page).boundingBox())!;
  const png = await page.screenshot({
    clip: { x: box.x, y: box.y + box.height / 2, width: box.width, height: box.height / 2 },
  });
  return page.evaluate(async (b64) => {
    const img = new Image();
    img.src = `data:image/png;base64,${b64}`;
    await img.decode();
    const c = document.createElement("canvas");
    c.width = img.width;
    c.height = img.height;
    const ctx = c.getContext("2d")!;
    ctx.drawImage(img, 0, 0);
    const d = ctx.getImageData(0, 0, c.width, c.height).data;
    const seen = new Set<number>();
    for (let i = 0; i < d.length; i += 4) seen.add((d[i] << 16) | (d[i + 1] << 8) | d[i + 2]);
    return seen.size;
  }, png.toString("base64"));
}

test("the 3D switch draws the spectrogram as a surface, and is remembered", async ({ page }) => {
  const errors = await open(page);
  await expect(surface(page)).toHaveCount(0);
  await switch3d(page).click();
  await expect(surface(page)).toBeVisible();
  await expect.poll(() => colours(page)).toBeGreaterThan(500);

  // The menu's sliders.
  await page.locator(".view-3d-switch .switch-btn-value").click();
  const tilt = page.getByRole("slider", { name: "Tilt" });
  await tilt.fill("60");
  await expect(page.locator(".view-3d-switch .switch-btn-value")).toContainText("Tilt 60°");
  // Escape closes the menu while a slider has the focus.
  await tilt.focus();
  await page.keyboard.press("Escape");
  await expect(tilt).toHaveCount(0);

  // Views without 3D are flat, and 3D comes back with the spectrogram.
  await page.locator(".view-radio-group button", { hasText: "Wave" }).click();
  await expect(surface(page)).toHaveCount(0);
  await expect(page.locator(".view-3d-switch")).toHaveClass(/disabled/);
  await page.locator(".view-radio-group button", { hasText: "Spec" }).click();
  await expect(surface(page)).toBeVisible();

  await page.reload();
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles("e2e/fixtures/fake-audio.wav");
  await expect(surface(page)).toBeVisible({ timeout: 30_000 });
  await expect(page.locator(".view-3d-switch .switch-btn-value")).toContainText("Tilt 60°");
  expect(errors).toEqual([]);
});

test("a selection dragged in 3D has the times under the pointer", async ({ page }) => {
  const errors = await open(page);
  await switch3d(page).click();
  await expect(surface(page)).toBeVisible();
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  const box = (await surface(page).boundingBox())!;
  await page.mouse.move(box.x + box.width * 0.4, box.y + box.height * 0.5);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.6, box.y + box.height * 0.85, { steps: 5 });
  await page.mouse.up();

  // The menu button is at the selection, in the 3D picture.
  const menu = page.locator('.canvas-overflow-btn[title="Selection options"]');
  await expect(menu).toBeVisible();
  const at = (await menu.boundingBox())!;
  expect(at.x).toBeGreaterThan(box.x + box.width * 0.35);
  expect(at.x).toBeLessThan(box.x + box.width * 0.6);
  expect(at.y).toBeGreaterThan(box.y + box.height * 0.4);
  expect(at.y).toBeLessThan(box.y + box.height * 0.9);
  expect(errors).toEqual([]);
});

/** Whether the surface is seen at the left and at the right edge near its back. The
 *  background is grey, the surface is not. */
async function edges(page: Page) {
  const png = await surface(page).screenshot();
  return page.evaluate(async (b64) => {
    const img = new Image();
    img.src = `data:image/png;base64,${b64}`;
    await img.decode();
    const c = document.createElement("canvas");
    [c.width, c.height] = [img.width, img.height];
    const ctx = c.getContext("2d")!;
    ctx.drawImage(img, 0, 0);
    const coloured = (x: number) => {
      const d = ctx.getImageData(x, Math.round(c.height * 0.2), 4, 20).data;
      let sum = 0;
      for (let i = 0; i < d.length; i += 4) sum += Math.max(d[i], d[i + 1], d[i + 2]) - Math.min(d[i], d[i + 1], d[i + 2]);
      return sum / (d.length / 4) > 20;
    };
    return { left: coloured(1), right: coloured(c.width - 5) };
  }, png.toString("base64"));
}

test("the 3D surface fills the view to its left and right edges", async ({ page }) => {
  const errors = await open(page, longWav());
  await switch3d(page).click();
  await expect(surface(page)).toBeVisible();
  // There is no sound before the start of the recording.
  await expect.poll(() => edges(page), { timeout: 30_000 }).toEqual({ left: false, right: true });

  const box = (await surface(page).boundingBox())!;
  const at = () => page.evaluate(() => (window as any).__oversample_test());
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(600, 0);
  await expect.poll(async () => (await at()).scrollOffset).toBeGreaterThan(0.5);
  await expect.poll(() => edges(page), { timeout: 30_000 }).toEqual({ left: true, right: true });

  // A selection there has the times of the sound that is seen there: before the
  // start of the time axis below, and after its end.
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  await page.mouse.move(box.x + 4, box.y + box.height * 0.2);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width - 4, box.y + box.height * 0.5, { steps: 5 });
  await page.mouse.up();
  const { selection, scrollOffset, visibleTime } = await at();
  const from = (selection.timeStart - scrollOffset) / visibleTime;
  expect(from).toBeLessThan(-0.08);
  expect(from).toBeGreaterThan(-0.17);
  expect((selection.timeEnd - scrollOffset) / visibleTime).toBeGreaterThan(1.03);
  // Its buttons are at its corner.
  const menu = (await page.locator('.canvas-overflow-btn[title="Selection options"]').boundingBox())!;
  expect(menu.x - box.x).toBeGreaterThanOrEqual(0);
  expect(menu.x - box.x).toBeLessThan(40);
  expect(errors).toEqual([]);
});

test("Shift+drag tilts the 3D picture and leaves the scroll and selection alone", async ({ page }) => {
  const errors = await open(page, longWav());
  await switch3d(page).click();
  await expect(surface(page)).toBeVisible();
  const value = page.locator(".view-3d-switch .switch-btn-value");
  await expect(value).toContainText("Tilt 45°");
  const box = (await surface(page).boundingBox())!;
  const drag = async (dy: number) => {
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width / 2 + 20, box.y + box.height / 2 + dy, { steps: 5 });
    await page.mouse.up();
  };
  const scroll = () =>
    page.evaluate(
      () => (window as unknown as { __oversample_test: () => { scrollOffset: number } }).__oversample_test().scrollOffset,
    );
  const before = await scroll();

  await page.keyboard.down("Shift");
  await drag(40);
  await expect(value).toContainText("Tilt 55°");
  await drag(-400);
  await expect(value).toContainText("Tilt 20°");
  // The same with the Selection tool: nothing is selected.
  await page.keyboard.up("Shift");
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  await page.keyboard.down("Shift");
  await drag(80);
  await page.keyboard.up("Shift");
  await expect(value).toContainText("Tilt 40°");
  await expect(page.locator('.canvas-overflow-btn[title="Selection options"]')).toHaveCount(0);
  expect(await scroll()).toBe(before);
  expect(errors).toEqual([]);
});

/** Opens 12 s of sound in 3D, scrolled so that the surface fills the view. */
async function openScrolled(page: Page) {
  const errors = await open(page, longWav());
  await switch3d(page).click();
  await expect(surface(page)).toBeVisible();
  const box = (await surface(page).boundingBox())!;
  const middle = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  await page.mouse.move(middle.x, middle.y);
  await page.mouse.wheel(600, 0);
  await expect.poll(() => edges(page), { timeout: 30_000 }).toEqual({ left: true, right: true });
  // Until the picture has all its tiles.
  let was = await surface(page).screenshot();
  await expect
    .poll(async () => {
      const now = await surface(page).screenshot();
      const same = now.equals(was);
      was = now;
      return same;
    }, { intervals: [500], timeout: 30_000 })
    .toBe(true);
  const view = () =>
    page.evaluate(() => {
      const { scrollOffset, visibleTime } = (window as any).__oversample_test();
      return { scrollOffset, visibleTime } as { scrollOffset: number; visibleTime: number };
    });
  return { errors, middle, rest: was, view };
}

const spinning = (page: Page) => page.locator("canvas.view-3d-canvas[data-spinning]");

test("Shift+drag to the side spins the 3D picture, which then swings back", async ({ page }) => {
  test.setTimeout(120_000);
  const { errors, middle, rest, view } = await openScrolled(page);
  const before = await view();
  const labels = page.locator("canvas.view-3d-labels");

  await page.keyboard.down("Shift");
  await page.mouse.down();
  // A quarter of a turn, with the small drift up and down of a hand.
  await page.mouse.move(middle.x + 257, middle.y + 20, { steps: 8 });
  await expect(spinning(page)).toHaveCount(1);
  // Now the frequencies go across the view, and they don't fill it. The labels for the
  // surface's usual place are hidden.
  await expect.poll(() => edges(page)).toEqual({ left: false, right: false });
  await expect(labels).toHaveCSS("opacity", "0");
  // It stays turned for as long as the button is down.
  await page.waitForTimeout(1500);
  await expect(spinning(page)).toHaveCount(1);
  await page.mouse.up();
  await page.keyboard.up("Shift");

  await expect(spinning(page)).toHaveCount(0);
  await expect(labels).toHaveCSS("opacity", "1");
  await expect(page.locator(".view-3d-switch .switch-btn-value")).toContainText("Tilt 45°");
  expect(await view()).toEqual(before);
  await page.mouse.move(middle.x, middle.y);
  await expect.poll(async () => (await surface(page).screenshot()).equals(rest)).toBe(true);

  // A drag that the browser ends has no mouse-up. The surface swings back all the same.
  await page.keyboard.down("Shift");
  await page.mouse.down();
  await page.mouse.move(middle.x - 150, middle.y, { steps: 5 });
  await expect(spinning(page)).toHaveCount(1);
  await page.locator(".main-view .chart-stage > canvas").first().dispatchEvent("lostpointercapture");
  await expect(spinning(page)).toHaveCount(0);
  await page.mouse.up();
  await page.keyboard.up("Shift");
  expect(errors).toEqual([]);
});

/** How far a mark's yellow line is from the middle of the screenshot `png`, in px. */
async function yellowFromMiddle(page: Page, png: Buffer) {
  return page.evaluate(async (b64) => {
    const img = new Image();
    img.src = `data:image/png;base64,${b64}`;
    await img.decode();
    const c = document.createElement("canvas");
    [c.width, c.height] = [img.width, img.height];
    const ctx = c.getContext("2d")!;
    ctx.drawImage(img, 0, 0);
    const d = ctx.getImageData(0, 0, c.width, c.height).data;
    let near = Infinity;
    for (let i = 0; i < d.length / 4; i++) {
      if (d[4 * i] < 190 || d[4 * i + 1] < 130 || d[4 * i + 2] > 120) continue;
      near = Math.min(near, Math.hypot((i % c.width) - c.width / 2, Math.floor(i / c.width) - c.height / 2));
    }
    return near;
  }, png.toString("base64"));
}

test("the 3D picture spins around the point where the drag began", async ({ page }) => {
  test.setTimeout(120_000);
  const { errors } = await openScrolled(page);
  const box = (await surface(page).boundingBox())!;
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  for (const [x, y] of [[0.25, 0.75], [0.7, 0.3]]) {
    const at = { x: Math.round(box.x + box.width * x), y: Math.round(box.y + box.height * y) };
    // A mark's line through the point: it is set at the start of the selection.
    await page.mouse.move(at.x, at.y);
    await page.mouse.down();
    await page.mouse.move(at.x + 60, at.y + 40, { steps: 3 });
    await page.mouse.up();
    await page.keyboard.press("m");
    const around = { x: at.x - 40, y: at.y - 40, width: 80, height: 80 };
    const line = async () => yellowFromMiddle(page, await page.screenshot({ clip: around }));
    await expect.poll(line).toBeLessThan(4);
    await page.mouse.move(at.x, at.y);
    await page.keyboard.down("Shift");
    await page.mouse.down();
    // The line lies across the view after a quarter of a turn, and still goes through the
    // point, also with the surface leaning.
    for (const [dx, dy] of [[257, 0], [-120, 40]]) {
      await page.mouse.move(at.x + dx, at.y + dy, { steps: 5 });
      await expect.poll(line, { message: `${x}, ${y}, moved by ${dx}, ${dy}` }).toBeLessThan(4);
    }
    await page.mouse.up();
    await page.keyboard.up("Shift");
    await expect(spinning(page)).toHaveCount(0);
  }
  expect(errors).toEqual([]);
});

test("the 3D picture stays as it is when it is grabbed while it swings back", async ({ page }) => {
  test.setTimeout(120_000);
  const { errors, middle, rest } = await openScrolled(page);
  // The page's clock for the spring can be stopped.
  await page.evaluate(() => {
    const now = performance.now.bind(performance);
    let stopped: number | null = null;
    performance.now = () => stopped ?? now();
    (window as any).stopClock = (after: number | null) => (stopped = after === null ? null : now() + after);
  });
  await page.keyboard.down("Shift");
  await page.mouse.down();
  await page.mouse.move(middle.x + 220, middle.y + 60, { steps: 5 });
  await page.waitForTimeout(200);
  // 120 ms after it is let go.
  await page.evaluate(() => {
    (window as any).stopClock(0);
    addEventListener("pointerup", () => (window as any).stopClock(120), { once: true });
  });
  await page.mouse.up();
  await page.waitForTimeout(500);
  const before = await surface(page).screenshot();
  expect(before.equals(rest)).toBe(false);
  // Grabbed at another point, and moved there and back.
  await page.mouse.move(middle.x - 250, middle.y + 90);
  await page.mouse.down();
  await page.mouse.move(middle.x - 230, middle.y + 90);
  await page.mouse.move(middle.x - 250, middle.y + 90);
  await page.waitForTimeout(500);
  const held = await surface(page).screenshot();
  const change = await page.evaluate(async ([a, b]) => {
    const pixels = async (b64: string) => {
      const img = new Image();
      img.src = `data:image/png;base64,${b64}`;
      await img.decode();
      const c = document.createElement("canvas");
      [c.width, c.height] = [img.width, img.height];
      const ctx = c.getContext("2d")!;
      ctx.drawImage(img, 0, 0);
      return ctx.getImageData(0, 0, c.width, c.height).data;
    };
    const [p, q] = [await pixels(a), await pixels(b)];
    let sum = 0;
    for (let i = 0; i < p.length; i++) sum += Math.abs(p[i] - q[i]);
    return sum / p.length;
  }, [before.toString("base64"), held.toString("base64")]);
  expect(change).toBeLessThan(0.5);
  await page.evaluate(() => (window as any).stopClock(null));
  await page.mouse.up();
  await page.keyboard.up("Shift");
  await expect(spinning(page)).toHaveCount(0);
  await page.mouse.move(middle.x, middle.y);
  await expect.poll(async () => (await surface(page).screenshot()).equals(rest)).toBe(true);
  expect(errors).toEqual([]);
});

test("the Spin slider turns the 3D picture while it is held", async ({ page }) => {
  test.setTimeout(120_000);
  const { errors } = await openScrolled(page);
  await page.locator(".view-3d-switch .switch-btn-value").click();
  const slider = page.getByRole("slider", { name: "Spin" });
  const tilt = page.locator(".dsp-custom-slider-row", { has: page.getByRole("slider", { name: "Tilt" }) });
  await expect(slider).toHaveValue("0");
  const box = (await slider.boundingBox())!;
  const y = box.y + box.height / 2;
  await page.mouse.move(box.x + box.width / 2, y);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.75, y, { steps: 5 });
  await expect(spinning(page)).toHaveCount(1);
  expect(Number(await slider.inputValue())).toBeGreaterThan(60);
  // The rest of the menu doesn't cover the surface meanwhile.
  await expect(tilt).toHaveCSS("opacity", "0");
  await page.mouse.up();
  await expect(spinning(page)).toHaveCount(0);
  await expect(slider).toHaveValue("0");
  await expect(tilt).toHaveCSS("opacity", "1");

  // An arrow key spins it for as long as it is down.
  await slider.focus();
  await page.keyboard.down("ArrowRight");
  await expect(slider).toHaveValue("1");
  await page.waitForTimeout(1500);
  await expect(spinning(page)).toHaveCount(1);
  await page.keyboard.up("ArrowRight");
  await expect(spinning(page)).toHaveCount(0);
  await expect(slider).toHaveValue("0");
  expect(errors).toEqual([]);
});

test.describe("with two fingers", () => {
  test.use({ hasTouch: true });

  test("a twist spins the 3D picture, and a pinch still zooms", async ({ page }) => {
    test.setTimeout(120_000);
    const { errors, middle, view } = await openScrolled(page);
    const before = await view();
    const cdp = await page.context().newCDPSession(page);
    // Two fingers `dist` px apart around the middle of the view.
    const fingers = (type: string, dist: number, deg: number) => {
      const [dx, dy] = [Math.cos((deg * Math.PI) / 180), Math.sin((deg * Math.PI) / 180)].map((v) => (v * dist) / 2);
      return cdp.send("Input.dispatchTouchEvent", {
        type: type as "touchStart",
        touchPoints: [
          { x: middle.x - dx, y: middle.y - dy, id: 1 },
          { x: middle.x + dx, y: middle.y + dy, id: 2 },
        ],
      });
    };
    const lift = () => cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });

    await fingers("touchStart", 200, 0);
    for (let deg = 5; deg <= 80; deg += 5) await fingers("touchMove", 200, deg);
    await expect(spinning(page)).toHaveCount(1);
    await expect.poll(() => edges(page)).toEqual({ left: false, right: false });
    expect(await view()).toEqual(before);
    await lift();
    await expect(spinning(page)).toHaveCount(0);
    expect(await view()).toEqual(before);

    await fingers("touchStart", 200, 0);
    for (let dist = 210; dist <= 400; dist += 10) await fingers("touchMove", dist, 2);
    await expect(spinning(page)).toHaveCount(0);
    await expect.poll(async () => (await view()).visibleTime).toBeLessThan(before.visibleTime * 0.7);
    await lift();
    expect(errors).toEqual([]);
  });
});

test("the 3D picture goes back at once when the system asks for reduced motion", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  const { middle } = await openScrolled(page);
  await page.keyboard.down("Shift");
  await page.mouse.down();
  await page.mouse.move(middle.x + 257, middle.y, { steps: 8 });
  await expect(spinning(page)).toHaveCount(1);
  await page.mouse.up();
  await page.keyboard.up("Shift");
  expect(await spinning(page).count()).toBe(0);
});

/** 6 s at 48 kHz of loud noise below about 2 kHz, over faint noise. */
function loudLowWav() {
  const rate = 48_000;
  const n = rate * 6;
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
  let x = 1;
  let low = [0, 0, 0];
  for (let i = 0; i < n; i++) {
    x = (Math.imul(x, 1103515245) + 12345) & 0x7fffffff;
    const noise = ((x >> 16) % 2000) - 1000;
    let v = noise * 12;
    low = low.map((was) => (v = was + 0.2 * (v - was)));
    b.writeInt16LE(Math.max(-32768, Math.min(32767, Math.round(v * 5 + noise * 0.02))), 44 + i * 2);
  }
  return { name: "low.wav", mimeType: "audio/wav", buffer: b };
}

test("See-through shows the sounds behind loud low frequencies, and the pointer reaches them", async ({ page }) => {
  test.setTimeout(180_000);
  const errors = await open(page, loudLowWav());
  await switch3d(page).click();
  await page.locator(".view-3d-switch .switch-btn-value").click();
  await page.getByRole("slider", { name: "Tilt" }).fill("70");
  await page.getByRole("slider", { name: "Height" }).fill("80");
  const slider = page.getByRole("slider", { name: "See-through" });
  const front = page.getByRole("slider", { name: "Front opacity" });
  const shown = (of: typeof slider) => page.locator(".dsp-custom-slider-row", { has: of }).locator(".view-3d-value");
  await expect(slider).toHaveAttribute("aria-valuetext", "Off");
  await expect(front).toBeDisabled();
  await page.keyboard.press("Escape");
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();

  // The frequencies of a selection dragged over the low frequencies' front.
  const box = (await surface(page).boundingBox())!;
  const select = async () => {
    await page.mouse.move(box.x + box.width * 0.15, box.y + box.height * 0.62);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width * 0.3, box.y + box.height * 0.7, { steps: 5 });
    await page.mouse.up();
    const { selection } = await page.evaluate(() => (window as any).__oversample_test());
    return selection.freqHigh as number;
  };
  await expect.poll(() => colours(page)).toBeGreaterThan(500);
  const solid = await select();
  expect(solid).toBeLessThan(3000);

  await page.locator(".view-3d-switch .switch-btn-value").click();
  await slider.fill("50");
  await expect(shown(slider)).toHaveText(/^0–\u2060?12\s?kHz$/);
  await page.keyboard.press("Escape");
  expect(await select()).toBeGreaterThan(solid + 1500);

  // With a front that is more solid than see-through, the pointer is on the front again.
  await page.locator(".view-3d-switch .switch-btn-value").click();
  await front.fill("80");
  await expect(shown(front)).toHaveText("80%");
  await page.keyboard.press("Escape");
  expect(await select()).toBe(solid);

  // It is kept for the next visit.
  await open(page, loudLowWav());
  await page.locator(".view-3d-switch .switch-btn-value").click();
  await expect(slider).toHaveValue("50");
  await expect(front).toHaveValue("80");
  expect(errors).toEqual([]);
});

test("without WebGL the view stays flat and says why", async ({ page }) => {
  await page.addInitScript(() => {
    const get = HTMLCanvasElement.prototype.getContext;
    HTMLCanvasElement.prototype.getContext = function (this: HTMLCanvasElement, ...a: unknown[]) {
      return a[0] === "webgl2" ? null : (get as (...b: unknown[]) => unknown).apply(this, a);
    } as typeof get;
  });
  await open(page);
  await switch3d(page).click();
  await expect(page.getByText("The 3D view needs WebGL 2")).toBeVisible();
  await expect(surface(page)).toHaveCount(0);
  await expect(switch3d(page)).toHaveAttribute("aria-checked", "false");

  // Opening the app again doesn't turn it on and fail again.
  await open(page);
  await expect(switch3d(page)).toHaveAttribute("aria-checked", "false");
  await expect(page.getByText("The 3D view needs WebGL 2")).toHaveCount(0);
});

/** Where the playhead is across the view, 0 to 1. */
async function playheadFraction(page: Page) {
  return page.evaluate(() => {
    const line = document.querySelector(".main-view .chart-stage .playhead-line")!.getBoundingClientRect();
    const stage = document.querySelector(".main-view .chart-stage")!.getBoundingClientRect();
    return (line.left - stage.left) / stage.width;
  });
}

for (const [name, fraction] of [["Left", 0.1], ["Centre", 0.5], ["Right", 0.9]] as const) {
  test(`playhead position ${name}: the spectrogram scrolls under the playhead`, async ({ page }) => {
    await open(page, longWav());
    await page.locator(".play-from-btn").click();
    const button = page.locator(".playhead-position button", { hasText: name });
    await button.click();
    await expect(button).toHaveAttribute("aria-pressed", "true");
    await page.keyboard.press("Escape");
    await page.locator(".play-main-btn").click();
    await expect(playhead(page)).toBeVisible();
    await expect.poll(() => playheadFraction(page), { timeout: 15_000 }).toBeCloseTo(fraction, 1);
    await page.waitForTimeout(300);
    expect(await playheadFraction(page)).toBeCloseTo(fraction, 1);
  });
}

test("VIEW and HEAR share a line when both fit", async ({ page }) => {
  // With the Files sidebar open (220 px) the two bars fit 1440 px with 2 px
  // to spare: the Bat book control is 82 px and the Overlays control 32 px.
  // A new or wider control in either bar splits them at this size.
  await page.setViewportSize({ width: 1440, height: 900 });
  await open(page);
  const tops = async () => {
    const view = (await page.locator(".view-bar").boundingBox())!;
    const hear = (await page.locator(".hearing-bar").boundingBox())!;
    return { same: Math.abs(view.y - hear.y) < 1, view, hear };
  };
  expect((await tops()).same).toBe(true);
  await page.setViewportSize({ width: 1100, height: 900 });
  await expect.poll(async () => (await tops()).same).toBe(false);
  // On a phone both bars stay inside the screen and scroll sideways.
  await page.setViewportSize({ width: 375, height: 812 });
  await expect.poll(async () => (await tops()).view.width).toBeLessThanOrEqual(375);
  expect((await tops()).hear.width).toBeLessThanOrEqual(375);
});

/** The speech in the small models' test file, at a quarter of its rate, so that formants fill the picture. */
function speechWav() {
  const wav = fs.readFileSync("research/small-models/app/test.wav");
  const at = wav.indexOf("data") + 8;
  const n = Math.floor((wav.length - at) / 2 / 8);
  const b = Buffer.alloc(44 + n * 2);
  wav.copy(b, 0, 0, 44);
  b.writeUInt32LE(36 + n * 2, 4);
  b.writeUInt32LE(wav.readUInt32LE(24) / 4, 24);
  b.writeUInt32LE(wav.readUInt32LE(28) / 4, 28);
  b.write("data", 36);
  b.writeUInt32LE(n * 2, 40);
  // The second half of the file.
  for (let i = 0; i < n; i++) {
    let sum = 0;
    for (let k = 0; k < 4; k++) sum += wav.readInt16LE(at + ((n + i) * 4 + k) * 2);
    b.writeInt16LE(Math.round(sum / 4), 44 + i * 2);
  }
  return { name: "speech.wav", mimeType: "audio/wav", buffer: b };
}

test("the formants are round balls on the 3D surface", async ({ page }) => {
  const errors = await open(page, speechWav());
  await page.locator('button[title="Show info panel"]').first().click();
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: /^Voice \(beta\)$/ }).click();
  await expect(page.locator(".pitch-strip-row")).toBeVisible({ timeout: 30_000 });
  const stage = page.locator(".main-view .chart-stage");
  const box = (await stage.boundingBox())!;
  const visible = () => page.evaluate(() => (window as any).__oversample_test().visibleTime as number);
  await page.mouse.move(box.x + 5, box.y + box.height / 2);
  await page.keyboard.down("Control");
  for (let i = 0; i < 40 && (await visible()) > 1.5; i++) {
    await page.mouse.wheel(0, -100);
    await page.waitForTimeout(30);
  }
  await page.keyboard.up("Control");
  await switch3d(page).click();
  await expect(surface(page)).toBeVisible();
  // Height divided by width of each spot in F2's colour. Spots that touch are
  // side by side, so they are wider.
  const shapes = async () => {
    const png = await stage.screenshot();
    return page.evaluate(async (b64) => {
      const img = new Image();
      img.src = `data:image/png;base64,${b64}`;
      await img.decode();
      const c = document.createElement("canvas");
      const [w, h] = [(c.width = img.width), (c.height = img.height)];
      const ctx = c.getContext("2d")!;
      ctx.drawImage(img, 0, 0);
      const d = ctx.getImageData(0, 0, w, h).data;
      const left = new Uint8Array(w * h);
      for (let i = 0; i < w * h; i++) {
        const [r, g, b] = [d[4 * i], d[4 * i + 1], d[4 * i + 2]];
        left[i] = r > 130 && b > 110 && r - g > 50 && b - g > 40 ? 1 : 0;
      }
      const out: number[] = [];
      for (let i = 0; i < w * h; i++) {
        if (!left[i]) continue;
        let [x0, x1, y0, y1, n] = [w, 0, h, 0, 0];
        const todo = [i];
        left[i] = 0;
        while (todo.length) {
          const p = todo.pop()!;
          const [x, y] = [p % w, Math.floor(p / w)];
          [x0, x1, y0, y1, n] = [Math.min(x0, x), Math.max(x1, x), Math.min(y0, y), Math.max(y1, y), n + 1];
          for (const q of [p - 1, p + 1, p - w, p + w]) {
            if (left[q]) {
              left[q] = 0;
              todo.push(q);
            }
          }
        }
        if (n >= 6) out.push((y1 - y0 + 1) / (x1 - x0 + 1));
      }
      return out.sort((a, b) => a - b);
    }, png.toString("base64"));
  };
  await expect.poll(async () => (await shapes()).length, { timeout: 30_000 }).toBeGreaterThan(12);
  const found = await shapes();
  expect(found[Math.floor(found.length * 0.8)], found.map((v) => v.toFixed(1)).join(" ")).toBeLessThan(1.35);

  // See-through hills hide none of the balls behind them.
  await page.locator(".view-3d-switch .switch-btn-value").click();
  await page.getByRole("slider", { name: "See-through" }).fill("100");
  await page.keyboard.press("Escape");
  await page.waitForTimeout(500);
  const clear = await shapes();
  await stage.screenshot({ path: test.info().outputPath("see-through.png") });
  expect(clear.length).toBeGreaterThanOrEqual(found.length);
  expect(clear[Math.floor(clear.length * 0.8)]).toBeLessThan(1.35);
  expect(errors).toEqual([]);
});
