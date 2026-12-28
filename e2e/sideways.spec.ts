import { test, expect, type Locator, type Page } from "@playwright/test";
import fs from "fs";
import os from "os";
import path from "path";

/**
 * Phones held sideways (`.app.sideways` in style.css): the buttons of the
 * bottom toolbar in a column at the left, VIEW and HEAR on one line, menus
 * and sidebars beside the column.
 */

const UPRIGHT = { width: 375, height: 812 };
// An 800 px wide phone, less the browser's own bar.
const SIDEWAYS = { width: 800, height: 336 };
const COLUMN = 108;

test.use({
  viewport: UPRIGHT,
  hasTouch: true,
  isMobile: true,
  userAgent:
    "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36",
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${path.resolve(process.cwd(), "e2e", "fixtures", "fake-audio.wav")}`,
    ],
  },
});

type Snap = { currentFile: string | null; listening: boolean; timelineFiles: string[] | null };
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

const app = (page: Page) => page.locator(".app").first();
const toolbar = (page: Page) => page.locator(".bottom-toolbar");
const stage = (page: Page) => page.locator(".main-view .chart-stage").first();
const files = (page: Page) => page.locator(".toolbar-sidebar-tab-left");
const box = async (l: Locator) => (await l.boundingBox())!;

const RATE = 192_000;

/** Two seconds of a tone, 16-bit mono, as a file input's file. */
function tone(name: string, hz = 40_000) {
  const n = RATE * 2;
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
  for (let i = 0; i < n; i++) {
    b.writeInt16LE(Math.round(6_000 * Math.sin((2 * Math.PI * hz * i) / RATE)), 44 + i * 2);
  }
  return { name, mimeType: "audio/wav", buffer: b };
}

async function open(page: Page, ...names: string[]): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto("/");
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles((names.length ? names : ["tone.wav"]).map((n, i) => tone(n, 30_000 + 5_000 * i)));
  await expect(page.locator(".file-item:not(.loading)")).toHaveCount(names.length || 1, {
    timeout: 60_000,
  });
  return errors;
}

/** The whole of `l` is in the window and right of the column. */
async function besideTheColumn(page: Page, l: Locator) {
  await expect
    .poll(async () => {
      const r = await l.boundingBox();
      if (!r) return "not shown";
      const { width, height } = page.viewportSize()!;
      const inside =
        r.x >= COLUMN - 1 && r.y >= -1 && r.x + r.width <= width + 1 && r.y + r.height <= height + 1;
      return inside ? "beside" : JSON.stringify(r);
    })
    .toBe("beside");
}

/** What a tap in the middle of `l` hits is `l` or something in it. */
const onTop = (l: Locator) =>
  l.evaluate((e) => {
    const r = e.getBoundingClientRect();
    const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
    return e.contains(hit);
  });

test("turning a phone sideways puts the buttons in a column and gives the spectrogram the height", async ({
  page,
}) => {
  const errors = await open(page);
  await expect(app(page)).not.toHaveClass(/sideways/);
  const upright = await box(toolbar(page));
  expect(upright.width).toBe(UPRIGHT.width);

  // 932 px is wider than the 768 px where other windows get the desktop layout.
  for (const [width, height, least] of [
    [667, 280, 180],
    [800, 336, 235],
    [932, 430, 320],
  ]) {
    await page.setViewportSize({ width, height });
    await expect(app(page)).toHaveClass("app mobile sideways");
    await expect(page.locator(".sidebar").first()).toHaveClass(/collapsed/);
    const column = await box(toolbar(page));
    expect(column.x).toBe(0);
    expect(column.width).toBe(COLUMN);
    expect(column.y + column.height).toBe(height);
    await expect.poll(async () => (await box(stage(page))).height).toBeGreaterThan(least);
    expect((await box(stage(page))).x).toBeGreaterThanOrEqual(COLUMN);
    // Every button of the column is on the screen, without scrolling.
    expect(await toolbar(page).evaluate((e) => e.scrollHeight - e.clientHeight)).toBeLessThanOrEqual(0);
    // No name of a button, and no option under one, is cut off.
    for (const text of await toolbar(page).locator(".action-btn-name, .switch-btn-value-text").all())
      expect(await text.evaluate((e) => e.scrollWidth - e.clientWidth), (await text.textContent()) ?? "").toBeLessThanOrEqual(0);
    // Nothing is wider than the window.
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
  }

  await page.setViewportSize(UPRIGHT);
  await expect(app(page)).toHaveClass("app mobile");
  await expect.poll(async () => (await box(toolbar(page))).y).toBe(upright.y);
  expect((await box(toolbar(page))).height).toBe(upright.height);
  await expect(page.locator(".overview-row")).toBeVisible();
  expect(errors).toEqual([]);
});

test("a short desktop window and a tablet keep their layout", async ({ browser }) => {
  for (const [viewport, hasTouch] of [
    [SIDEWAYS, false],
    [{ width: 1024, height: 768 }, true],
  ] as const) {
    const page = await browser.newPage({
      viewport,
      hasTouch,
      isMobile: false,
      userAgent: "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36",
    });
    await page.goto("/");
    await expect(app(page)).toHaveClass("app");
    await page.close();
  }
});

test("sideways, the menus of the column open beside it", async ({ page }) => {
  await page.setViewportSize(SIDEWAYS);
  const errors = await open(page);
  const panel = page.locator(".layer-panel");
  for (const button of [
    toolbar(page).locator(".play-from-btn"),
    toolbar(page).locator(".go-to-btn"),
    toolbar(page).locator(".marks-list-btn"),
    toolbar(page).locator(".mic-options-btn"),
    toolbar(page).locator(".record-to-btn"),
  ]) {
    await button.tap();
    await expect(panel).toHaveCount(1);
    await besideTheColumn(page, panel);
    expect(await onTop(panel)).toBe(true);
    await button.tap();
    await expect(panel).toHaveCount(0);
  }

  // Undo, Redo and Settings, which has no button of its own here.
  await page.locator(".toolbar-overflow-btn").tap();
  const settings = page.locator(".toolbar-overflow-menu").getByText("Settings");
  expect(await onTop(settings)).toBe(true);
  await settings.tap();
  await expect(page.locator(".settings-modal")).toBeVisible();
  expect(errors).toEqual([]);
});

test("sideways, Files and Info open beside the column and close with the same button", async ({ page }) => {
  await page.setViewportSize(SIDEWAYS);
  const errors = await open(page);
  for (const [button, sidebar] of [
    [files(page), page.locator(".sidebar:not(.right-sidebar)")],
    [page.locator(".toolbar-sidebar-tab-right"), page.locator(".right-sidebar")],
  ]) {
    await expect(sidebar).toHaveClass(/collapsed/);
    await button.tap();
    await besideTheColumn(page, sidebar);
    expect((await box(sidebar)).height).toBe(SIDEWAYS.height);
    expect(await onTop(button)).toBe(true);
    await button.tap();
    await expect(sidebar).toHaveClass(/collapsed/);
  }
  expect(errors).toEqual([]);
});

test("sideways, VIEW and HEAR are one line that scrolls to the tool", async ({ page }) => {
  await page.setViewportSize(SIDEWAYS);
  const errors = await open(page);
  const line = page.locator(".bars-row");
  expect((await box(line)).height).toBeLessThan(60);
  const [hfr, tool] = [page.locator(".hearing-bar .switch-btn").first(), page.locator(".tool-combo-btn")];
  expect((await box(hfr)).y).toBeLessThan(57);
  expect((await box(tool)).x).toBeGreaterThan(SIDEWAYS.width);
  await line.evaluate((e) => (e.scrollLeft = e.scrollWidth));
  await expect.poll(async () => (await box(tool)).x + 30).toBeLessThan(SIDEWAYS.width);
  // The tool is after the last of HEAR's controls.
  const noise = page.locator(".hearing-bar .switch-btn").last();
  expect((await box(tool)).x).toBeGreaterThan((await box(noise)).x);

  await tool.tap();
  const selection = page.locator(".layer-panel").getByRole("button", { name: "Selection" });
  expect(await onTop(selection)).toBe(true);
  await selection.tap();
  await expect(tool).toHaveAttribute("title", "Tool: Selection");
  expect(errors).toEqual([]);
});

test("on an upright phone the tool's menu is over the bars below it", async ({ page }) => {
  await open(page);
  await page.locator(".tool-combo-btn").tap();
  const selection = page.locator(".layer-panel").getByRole("button", { name: "Selection" });
  await expect(selection).toBeVisible();
  expect(await onTop(selection)).toBe(true);
  await selection.tap();
  await expect(page.locator(".tool-combo-btn")).toHaveAttribute("title", "Tool: Selection");
});

test("listening goes on while the phone is turned", async ({ page }) => {
  const errors = await open(page);
  const listen = page.locator(".listen-btn");
  await listen.tap();
  await expect.poll(async () => (await snap(page)).listening, { timeout: 15_000 }).toBe(true);
  await page.setViewportSize(SIDEWAYS);
  await expect(app(page)).toHaveClass(/sideways/);
  await expect.poll(async () => (await box(stage(page))).height).toBeGreaterThan(200);
  expect((await snap(page)).listening).toBe(true);
  // The button has its whole word.
  const label = listen.locator(".action-btn-name");
  await expect(label).toHaveText("Monitor");
  expect(await label.evaluate((e) => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(0);
  await listen.tap();
  await expect.poll(async () => (await snap(page)).listening).toBe(false);
  expect(errors).toEqual([]);
});

test("sideways, the Record button shows the length of the recording", async ({ page }) => {
  await page.setViewportSize(SIDEWAYS);
  const errors = await open(page);
  const record = page.locator(".rec-btn");
  await record.tap();
  await page.locator('.modal-dialog button:text-is("Record")').first().tap();
  const value = record.locator(".action-btn-name");
  await expect(value).toHaveText(/^Stop [2-9]\.\ds$/, { timeout: 20_000 });
  expect(await value.evaluate((e) => [e.scrollWidth - e.clientWidth, e.scrollHeight - e.clientHeight])).toEqual([0, 0]);
  await record.tap();
  await expect(record).not.toHaveClass(/mic-recording/);
  expect(errors).toEqual([]);
});

test("sideways, the picture-in-picture boxes are over the spectrogram", async ({ page }) => {
  const errors = await open(page);
  const layer = page.locator(".pip-layer");
  await page.locator(".overlays-btn").tap();
  for (const key of ["pulse", "spectrum", "drawing"]) {
    await page.locator(`[data-pip-row="${key}"] [role="switch"]`).tap();
  }
  await page.keyboard.press("Escape");
  await expect(layer).toHaveClass(/strip/);
  await page.setViewportSize(SIDEWAYS);
  await expect(layer).not.toHaveClass(/strip/);
  const view = await box(stage(page));
  expect(view.height).toBeGreaterThan(235);
  for (const key of ["pulse", "spectrum", "drawing"]) {
    const r = await box(page.locator(`.pip-box[data-pip="${key}"]`));
    expect(r.x).toBeGreaterThanOrEqual(view.x);
    expect(r.x + r.width).toBeLessThanOrEqual(view.x + view.width + 1);
    expect(r.y).toBeGreaterThanOrEqual(view.y);
    expect(r.y + r.height).toBeLessThanOrEqual(view.y + view.height + 1);
    // The title bar's controls are inside the box.
    const close = await box(page.locator(`.pip-box[data-pip="${key}"] .pip-close`));
    expect(close.x + close.width).toBeLessThanOrEqual(r.x + r.width);
  }
  // This box is too narrow for a list of styles: they are in its Show menu, which
  // is beside the box.
  const drawing = page.locator('.pip-box[data-pip="drawing"]');
  await drawing.getByRole("button", { name: "Show" }).tap();
  const menu = page.locator(".line-parts-menu");
  const traces = menu.getByRole("menuitemradio", { name: "Traces", exact: true });
  await traces.tap();
  await expect(traces).toHaveAttribute("aria-checked", "true");
  const [m, d] = [await box(menu), await box(drawing)];
  expect(m.x + m.width <= d.x || m.x >= d.x + d.width).toBe(true);
  await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);
  // The picture has at least half of the box.
  const picture = page.locator('.pip-box[data-pip="pulse"] .pip-picture');
  expect((await box(picture)).height).toBeGreaterThan(60);
  // Side by side: one above the other they would overlap.
  const [pulse, spectrum] = [
    await box(page.locator('.pip-box[data-pip="pulse"]')),
    await box(page.locator('.pip-box[data-pip="spectrum"]')),
  ];
  expect(spectrum.x + spectrum.width).toBeLessThanOrEqual(pulse.x);
  expect(spectrum.y).toBeCloseTo(pulse.y, 0);
  await page.setViewportSize(UPRIGHT);
  await expect(layer).toHaveClass(/strip/);
  expect(errors).toEqual([]);
});

test("sideways, a timeline's Order button is in the column, which scrolls", async ({ page }) => {
  // Two files on a timeline, made on the upright phone.
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "oversample-sideways-"));
  const paths = ["alpha.wav", "bravo.wav"].map((n, i) => {
    const p = path.join(dir, n);
    fs.writeFileSync(p, tone(n, 30_000 + 5_000 * i).buffer);
    return p;
  });
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto("/");
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(paths);
  await expect(page.locator(".file-item:not(.loading)")).toHaveCount(2, { timeout: 60_000 });
  if (await page.locator(".sidebar:not(.right-sidebar)").evaluate((e) => e.classList.contains("collapsed"))) {
    await files(page).tap();
  }
  await page.getByRole("button", { name: /^Project/ }).first().tap();
  await page.getByRole("button", { name: "Create project" }).tap();
  const row = (name: string) => page.locator(".project-file-item", { hasText: name });
  await row("alpha.wav").click();
  await row("bravo.wav").click({ modifiers: ["Control"] });
  await page.getByRole("button", { name: "Create Timeline" }).tap();
  await expect.poll(async () => (await snap(page)).timelineFiles?.length).toBe(2);

  await page.setViewportSize(SIDEWAYS);
  await expect(app(page)).toHaveClass(/sideways/);
  if (!(await page.locator(".sidebar:not(.right-sidebar)").evaluate((e) => e.classList.contains("collapsed")))) {
    await files(page).tap();
  }
  const order = page.locator(".timeline-order-chip > button");
  await order.scrollIntoViewIfNeeded();
  await order.tap();
  const panel = page.locator(".layer-panel");
  await besideTheColumn(page, panel);
  expect(await onTop(panel)).toBe(true);
  // The last button can be reached.
  const listen = page.locator(".listen-btn");
  await listen.scrollIntoViewIfNeeded();
  const r = await box(listen);
  expect(r.y + r.height).toBeLessThanOrEqual(SIDEWAYS.height + 1);
  expect(errors).toEqual([]);
});
