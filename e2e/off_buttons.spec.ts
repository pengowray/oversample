import { test, expect, type Locator, type Page } from "@playwright/test";

/**
 * Plain buttons that are off (dimmed) say why (src/components/off_button.rs):
 * in the tooltip for a mouse, and in a bubble after a tap. Pressing them does
 * nothing.
 *
 * Off controls have aria-disabled="true", which Playwright treats as not
 * enabled, so presses on them use `force` (still a real press at the centre).
 */

type Snap = {
  currentFile: string | null;
  zoom: number;
  sampleRate: number;
  duration: number;
  regions: unknown[];
};
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

const NO_RECORDING = 'No recording is open. Click "Open files".';
const TIMELINE = 'Not available for timelines. Click "Files", then a recording.';

/** A mono 16-bit WAV, 96 kHz: noise with a 20 kHz tone. */
function wav(seconds: number, seed: number): Buffer {
  const rate = 96_000;
  const n = rate * seconds;
  const out = Buffer.alloc(44 + n * 2);
  out.write("RIFF", 0);
  out.writeUInt32LE(36 + n * 2, 4);
  out.write("WAVEfmt ", 8);
  out.writeUInt32LE(16, 16);
  out.writeUInt16LE(1, 20);
  out.writeUInt16LE(1, 22);
  out.writeUInt32LE(rate, 24);
  out.writeUInt32LE(rate * 2, 28);
  out.writeUInt16LE(2, 32);
  out.writeUInt16LE(16, 34);
  out.write("data", 36);
  out.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    const s = (seed / 0xffffffff - 0.5) * 0.05 + 0.2 * Math.sin((2 * Math.PI * 20_000 * i) / rate);
    out.writeInt16LE(Math.round(s * 32767), 44 + i * 2);
  }
  return out;
}

async function start(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => typeof (window as { __oversample_test?: unknown }).__oversample_test === "function");
}

async function open(page: Page, ...names: string[]) {
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles(names.map((name, i) => ({ name, mimeType: "audio/wav", buffer: wav(2, 100 + i) })));
  await expect(page.locator(".file-item:not(.loading)")).toHaveCount(names.length, { timeout: 30_000 });
}

async function openTab(page: Page, name: string) {
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  if (!((await tabs.textContent()) ?? "").includes(name)) {
    await tabs.click();
    await page.locator(".sidebar-tab-option", { hasText: name }).dispatchEvent("mousedown");
  }
}

/** The button is off and its tooltip ends with `why`. */
async function isOff(button: Locator, why: string) {
  await expect(button).toHaveAttribute("aria-disabled", "true");
  await expect(button).toHaveClass(/\bdisabled\b/);
  const title = (await button.getAttribute("title")) ?? "";
  expect(title.split("\n").pop()).toBe(why);
  expect(Number(await button.evaluate((el) => getComputedStyle(el).opacity)) < 1
    || (await button.evaluate((el) => getComputedStyle(el).color)) === "rgb(102, 102, 102)").toBe(true);
}
const isOn = (button: Locator) => expect(button).not.toHaveAttribute("aria-disabled", "true");

/** Draws a selection over part of the view and makes it an annotation. */
async function annotate(page: Page) {
  const before = (await snap(page)).regions.length;
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  const box = (await page.locator(".main-view .chart-stage > canvas").first().boundingBox())!;
  await page.mouse.move(box.x + box.width * 0.2, box.y + box.height * 0.3);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.4, box.y + box.height * 0.6, { steps: 5 });
  await page.mouse.up();
  await page.locator('.canvas-overflow-btn[title="Selection options"]').click();
  await page.locator(".canvas-overflow-item", { hasText: "Annotate Region" }).click();
  await expect(page.locator(".annotation-inline-label-editor")).toBeVisible();
  await page.keyboard.press("Enter");
  await expect.poll(async () => (await snap(page)).regions.length).toBe(before + 1);
}

test.describe("with a mouse", () => {
  test.use({ viewport: { width: 1440, height: 900 } });

  test("with nothing open, Create project and Export say what to open", async ({ page }) => {
    await start(page);
    await openTab(page, "Export");
    const exportButton = page.locator(".sidebar-btn", { hasText: /^Export \(/ });
    await isOff(exportButton, NO_RECORDING);

    await page.getByRole("button", { name: /^Project/ }).first().click();
    const create = page.getByRole("button", { name: "Create project" });
    await isOff(create, 'No recording is open. Click "Files", then "Open files".');
    await create.click({ force: true });
    await page.waitForTimeout(300);
    await expect(page.getByText("No project open")).toBeVisible();
  });

  test("annotation buttons say what they need, and turn on", async ({ page }) => {
    await start(page);
    await open(page, "one.wav");
    await openTab(page, "Annotations");
    const files = page.locator(".export-section-header", { hasText: "Annotation files" });
    const body = page.locator(".export-section-body");
    if (!((await body.getAttribute("class")) ?? "").includes("open")) await files.click();
    const save = body.locator("button", { hasText: "Export .batm" });
    const xc = body.locator("button", { hasText: "Export for XC" });
    const none = "This recording has no annotations.";
    await isOff(save, none);
    await isOff(xc, none);
    // The XC form does not open.
    const inside = await body.locator("input, select, textarea").count();
    await xc.click({ force: true });
    await page.waitForTimeout(300);
    expect(await body.locator("input, select, textarea").count()).toBe(inside);

    const more = page.getByTitle("More actions");
    const undo = page.locator(".toolbar-overflow-item", { hasText: "Undo" });
    await more.click();
    await isOff(undo, "No annotation changes to undo.");
    await isOff(page.locator(".toolbar-overflow-item", { hasText: "Redo" }), "No annotation changes to redo.");
    // A press does nothing, and leaves the menu open.
    await undo.click({ force: true });
    await expect(undo).toBeVisible();
    await page.keyboard.press("Escape");
    if (await undo.isVisible()) await page.locator(".toolbar-overflow-backdrop").click();

    await annotate(page);
    await isOn(save);
    await isOn(xc);
    await more.click();
    await isOn(undo);
    await page.locator(".toolbar-overflow-backdrop").click();

    const group = page.locator(".annotation-toolbar-btn", { hasText: /^Group$/ });
    const ungroup = page.locator(".annotation-toolbar-btn", { hasText: /^Ungroup$/ });
    // The new annotation is selected, but it is no group.
    await isOn(group);
    await isOff(ungroup, "First select one group in the list above, and nothing else.");
    // A Ctrl-click takes it out of the selection.
    const item = page.locator(".annotation-tree-item").first();
    await item.click({ modifiers: ["Control"] });
    await isOff(group, "First select one or more annotations in the list above.");
    await item.click();
    await isOn(group);
    // The layout style of a button moved to OffButton is still there.
    expect(await save.evaluate((el) => getComputedStyle(el).flexGrow)).toBe("1");
  });

  test("on a timeline, the Noise menu's buttons ask for a single recording", async ({ page }) => {
    test.setTimeout(90_000);
    await start(page);
    await open(page, "a.wav", "b.wav");
    await page.getByRole("button", { name: /^Project/ }).first().click();
    await page.getByRole("button", { name: "Create project" }).click();
    const row = (name: string) => page.locator(".project-file-item", { hasText: name });
    await expect(row("b.wav")).toBeVisible({ timeout: 30_000 });

    // The project saves itself, and Save then says so.
    const save = page.locator(".project-panel-actions .project-btn", { hasText: /^Save$/ });
    await expect(save).toHaveAttribute("title", "All changes to this project are saved.", { timeout: 15_000 });

    await row("a.wav").click();
    await row("b.wav").click({ modifiers: ["Control"] });
    await page.getByRole("button", { name: "Create Timeline" }).click();
    await page.locator('button[title="Noise filter settings"]').click();
    const menu = page.locator(".layer-panel");
    for (const name of [/^Detect$/, /^Learn$/, /^Make denoised copy/]) {
      const button = menu.locator(".noise-btn", { hasText: name });
      await isOff(button, TIMELINE);
      await button.click({ force: true });
    }
    // Neither filter has anything to use yet, and the switches can't measure it.
    const reduction = menu.locator(".switch-row", { hasText: "Noise reduction" });
    const notch = menu.locator(".switch-row", { hasText: "Notch filter" });
    const noise = page.locator(".switch-btn-top", { hasText: /^Noise$/ });
    await isOff(reduction, TIMELINE);
    await isOff(notch, TIMELINE);
    await expect(noise).toHaveAttribute("title", `Turn noise filtering on or off\n${TIMELINE}`);
    for (const toggle of [reduction, notch, noise]) {
      await toggle.click({ force: true });
      await expect(toggle).toHaveAttribute("aria-checked", "false");
    }
    await page.waitForTimeout(300);
    await expect(page.getByText("No file loaded")).toHaveCount(0);

    // With a noise floor, learned on a recording, noise reduction can be turned
    // on and off on the timeline. The notch filter still has no bands.
    await page.keyboard.press("Escape");
    // The first "Files" closes the sidebar, the second is the sidebar's tab.
    await page.getByRole("button", { name: /^Files/ }).nth(1).click();
    await page.locator(".file-item", { hasText: "a.wav" }).click();
    await isOn(noise);
    await page.locator('button[title="Noise filter settings"]').click();
    await isOn(notch);
    await menu.locator(".noise-btn", { hasText: /^Learn$/ }).click();
    await expect(reduction).toHaveAttribute("aria-checked", "true", { timeout: 15_000 });
    await page.keyboard.press("Escape");
    await page.getByRole("button", { name: /^Project/ }).first().click();
    await page.locator(".project-timeline-item").first().click();
    await page.locator('button[title="Noise filter settings"]').click();
    await isOff(notch, TIMELINE);
    await isOn(reduction);
    for (const on of ["false", "true"]) {
      await noise.click();
      await expect(reduction).toHaveAttribute("aria-checked", on);
    }
  });

  test("Show clock time is always on, and says when it has no effect", async ({ page }) => {
    await start(page);
    await page.locator('button[title="Settings"], .toolbar button:has-text("Settings")').first().click();
    const box = page.locator("label.setting-row", { hasText: "Show clock time" }).locator("input");
    await expect(box).toBeEnabled();
    const hint = page.locator(".setting-hint", { hasText: /clock time|set Order/i });
    await expect(hint).toHaveCount(0);
    await page.keyboard.press("Escape");

    // Files placed one after another: the timeline has no clock time.
    await open(page, "a.wav", "b.wav");
    await page.getByRole("button", { name: /^Project/ }).first().click();
    await page.getByRole("button", { name: "Create project" }).click();
    const row = (name: string) => page.locator(".project-file-item", { hasText: name });
    await expect(row("b.wav")).toBeVisible({ timeout: 30_000 });
    await row("a.wav").click();
    await row("b.wav").click({ modifiers: ["Control"] });
    await page.getByRole("button", { name: "Create Timeline" }).click();
    const order = page.locator(".layer-btn", {
      has: page.locator(".layer-btn-category", { hasText: /^Order$/ }),
    });
    const place = async (option: string) => {
      await order.click();
      await page.locator(".layer-panel").getByRole("button", { name: option, exact: true }).click();
      await page.locator('button[title="Settings"], .toolbar button:has-text("Settings")').first().click();
      await expect(box).toBeEnabled();
    };
    await place("One after another");
    await expect(hint).toHaveText('For this timeline, set Order to "At their recorded times".');
    await page.keyboard.press("Escape");
    await place("At their recorded times");
    await expect(hint).toHaveCount(0);
  });
});

test.describe("with a finger", () => {
  test.use({ hasTouch: true, viewport: { width: 375, height: 812 } });

  test("Undo says why in a bubble, over its open menu", async ({ page }, testInfo) => {
    await start(page);
    const backdrop = page.locator(".sidebar-backdrop.open");
    if (await backdrop.count()) {
      await backdrop.tap({ position: { x: 340, y: 400 } });
      await expect(backdrop).toHaveCount(0);
    }
    await page.getByTitle("More actions").tap();
    const undo = page.locator(".toolbar-overflow-item", { hasText: "Undo" });
    await undo.tap({ force: true });
    const bubble = page.locator(".off-bubble.shown");
    await expect(bubble).toHaveText("No annotation changes to undo.");
    await expect(undo).toBeVisible();
    await page.waitForTimeout(250);
    // Nothing covers the bubble, and it is on the screen.
    const seen = await bubble.evaluate((el: HTMLElement) => {
      const r = el.getBoundingClientRect();
      // The bubble lets presses through: elementFromPoint would skip it.
      el.style.pointerEvents = "auto";
      const top = document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2);
      el.style.pointerEvents = "";
      return {
        onScreen: r.left >= 0 && r.right <= innerWidth && r.top >= 0 && r.bottom <= innerHeight,
        onTop: top !== null && el.contains(top),
      };
    });
    expect(seen).toEqual({ onScreen: true, onTop: true });
    await page.screenshot({ path: testInfo.outputPath("undo.png") });
  });
});
