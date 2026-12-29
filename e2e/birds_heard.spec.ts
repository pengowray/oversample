import fs from "fs";
import os from "os";
import path from "path";
import { test, expect, type Page } from "@playwright/test";
import { GEO_FILES, HEARS, LEFT, RIGHT, V3_BYTES, V3_CLASSES, V3_FILE, annotations, status, storeModels } from "./fake_classifier";

/**
 * The list of birds that the live mic heard (src/birds_heard.rs), the Location menu
 * (src/classifier/my_place.rs) and the Latent space tab. A stand-in for the worker
 * names two birds by their tones. The mic plays, over and over: 4 s of the first
 * tone, 7 s of noise, 2 s of the second tone, 7 s of noise.
 */

const RATE = 48_000;
const SECS = 20;
const mic = path.join(os.tmpdir(), "oversample-two-birds.wav");
{
  const n = RATE * SECS;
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
  let seed = 7;
  for (let i = 0; i < n; i++) {
    const t = i / RATE;
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    const hz = t < 4 ? LEFT.tone : t >= 11 && t < 13 ? RIGHT.tone : 0;
    b.writeInt16LE(Math.round(6000 * Math.sin(2 * Math.PI * hz * t) + (seed / 0xffffffff - 0.5) * 60), 44 + i * 2);
  }
  fs.writeFileSync(mic, b);
}

test.use({
  viewport: { width: 1280, height: 800 },
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${mic}`,
    ],
  },
});

let pageErrors: string[] = [];
test.beforeEach(({ page }) => {
  pageErrors = [];
  page.on("pageerror", (e) => pageErrors.push(e.message));
});
test.afterEach(() => {
  expect(pageErrors).toEqual([]);
});

async function open(page: Page, method: string, occurrence = [0.5, 0.001]) {
  const asked = await storeModels(
    page,
    { analyse: true, waitMs: 0, tones: [LEFT.tone, RIGHT.tone], classes: V3_CLASSES, passes: true, occurrence },
    [{ name: V3_FILE, bytes: V3_BYTES }, ...GEO_FILES],
  );
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await openTab(page, "Call detection");
  await pickMethod(page, method);
  return asked;
}

async function pickMethod(page: Page, name: string) {
  await page.locator(".cd-method-btn").click();
  await expect(page.locator(".cd-method-menu")).toBeVisible();
  // By the option's name only: a description can name another method.
  await page.locator(".cd-method-opt .preset-main").getByText(name, { exact: true }).click();
  await expect(page.locator(".cd-method-menu")).toBeHidden();
  await expect(page.locator(".cd-method-name")).toHaveText(name);
}

async function openTab(page: Page, name: string) {
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  if (!((await tabs.textContent()) ?? "").includes(name)) {
    await tabs.click();
    await page.locator(".sidebar-tab-option", { hasText: name }).dispatchEvent("mousedown");
  }
  await expect(tabs).toContainText(name);
}

const list = (page: Page) => page.locator(".heard-section .heard-list");
const bird = (page: Page, name: string) => list(page).locator("tbody tr", { hasText: name });

for (const method of ["BirdNET+ V3.0", "Birds and bats"]) {
  test(`${method}: a bird that called once stays in the list and can be played`, async ({ page }, info) => {
    test.setTimeout(120_000);
    await open(page, method);
    await page.locator(".listen-btn").click();
    await expect(page.locator(".heard-section .cd-head-title")).toHaveText(/^Heard since \d\d:\d\d$/, { timeout: 30_000 });
    // Heard now, then after it stops, with the time it was last heard.
    const brief = bird(page, HEARS.right);
    await expect(brief).toBeVisible({ timeout: 40_000 });
    await expect(brief).toContainText("once");
    await expect(brief).toContainText(/\d\d:\d\d:\d\d/, { timeout: 20_000 });
    await expect(brief).toContainText("0.90");
    await expect(bird(page, HEARS.left)).toBeVisible();
    await page.screenshot({ path: info.outputPath("heard.png") });
    // ▶ while listening: it plays about 3 s, then the button is ▶ again.
    const play = brief.locator(".heard-play");
    await expect(play).toHaveAttribute("title", `Play the sound heard as ${HEARS.right}`);
    await play.click();
    await expect(play).toHaveAttribute("title", "Stop");
    await expect(play).toHaveAttribute("title", /^Play/, { timeout: 8000 });
    // The list stays after the mic is off, until Clear.
    await page.locator(".listen-btn").click();
    await expect(brief).toBeVisible();
    await page.locator(".heard-section").getByRole("button", { name: "Clear" }).click();
    await expect(page.locator(".heard-section")).toHaveCount(0);
  });
}

test("the Birds heard box has the same list, with the sidebar closed", async ({ page }, info) => {
  test.setTimeout(120_000);
  await open(page, "None");
  await page.locator(".toolbar-sidebar-tab-right").click();
  await page.locator(".listen-btn").click();
  await page.locator(".overlays-btn").click();
  await page.locator('[data-pip-row="birds"] [role="switch"]').click();
  await page.keyboard.press("Escape");
  const box = page.locator('.pip-box[data-pip="birds"]');
  await expect(box.locator("tbody tr", { hasText: HEARS.right })).toContainText(/\d\d:\d\d:\d\d/, { timeout: 50_000 });
  await page.screenshot({ path: info.outputPath("box.png") });
});

const otherFile = path.resolve(process.cwd(), "e2e", "fixtures", "fake-audio.wav");
const file = (page: Page, name: string | RegExp) => page.locator(".file-item").filter({ hasText: name });
const birdsBox = (page: Page) => page.locator('.pip-box[data-pip="birds"]');
const title = (page: Page) => page.locator(".toolbar-title-filename");

async function openBirdsBox(page: Page) {
  await page.locator(".overlays-btn").click();
  await page.locator('[data-pip-row="birds"] [role="switch"]').click();
  await page.keyboard.press("Escape");
  await expect(birdsBox(page)).toBeVisible();
}

/** Opens another file while the mic is on, which stays on. */
async function openOther(page: Page) {
  await file(page, "fake-audio").click();
  await expect(title(page)).toContainText("fake-audio");
}

for (const method of ["BirdNET+ V3.0", "Birds and bats"]) {
  test(`${method}: the list of birds is that of the open file`, async ({ page }, info) => {
    test.setTimeout(150_000);
    await open(page, method);
    await page.locator('input[type="file"]').first().setInputFiles(otherFile);
    await expect(file(page, "fake-audio")).toBeVisible();
    await page.locator(".listen-btn").click();
    await openBirdsBox(page);
    await expect(bird(page, HEARS.left)).toBeVisible({ timeout: 40_000 });
    await expect(birdsBox(page).locator("tbody tr", { hasText: HEARS.left })).toBeVisible();

    // Another file while the mic is on: nothing of what the mic hears.
    await openOther(page);
    await expect(page.locator(".heard-section")).toHaveCount(0);
    await expect(birdsBox(page).locator("tbody tr")).toHaveCount(0);
    await expect(page.locator(".cd-head-title", { hasText: "Now" })).toHaveCount(0);
    await expect(birdsBox(page)).toContainText("Another file is open");
    await page.screenshot({ path: info.outputPath("other-file.png") });

    // The mic's list goes on meanwhile: the second bird calls 11 s after the first.
    await page.waitForTimeout(21_000);
    await birdsBox(page).getByRole("button", { name: "Show live mic" }).click();
    await expect(title(page)).toHaveText("Monitoring live mic");
    await expect(bird(page, HEARS.right)).toBeVisible({ timeout: 500 });
    await expect(bird(page, HEARS.left)).toBeVisible();
    await page.screenshot({ path: info.outputPath("live-again.png") });

    // Turning Monitor off with the other file open leaves that file open.
    await openOther(page);
    await page.locator(".listen-btn").click();
    await expect(birdsBox(page)).toContainText("Turn on Monitor");
    await expect(title(page)).toContainText("fake-audio");
    await file(page, "Live mic").click();
    await expect(bird(page, HEARS.right)).toBeVisible();
    await expect(birdsBox(page).locator("tbody tr", { hasText: HEARS.right })).toBeVisible();
  });
}

async function record(page: Page) {
  await page.locator(".rec-btn").click();
  const confirm = page.locator('.modal-dialog button:text-is("Record")').first();
  await expect(async () => {
    if (await confirm.isVisible()) await confirm.click().catch(() => {});
    await expect(file(page, /batcap/)).toBeVisible({ timeout: 500 });
  }).toPass();
}

for (const method of ["BirdNET+ V3.0", "Birds and bats"]) {
  // With another tab open, nothing is analysed by itself.
  test(`${method}: the birds heard during a recording are in its results, and can be kept`, async ({ page }, info) => {
    test.setTimeout(150_000);
    const asked = await open(page, method);
    await openTab(page, "Info");
    await page.locator(".listen-btn").click();
    await openBirdsBox(page);
    const inBox = (name: string) => birdsBox(page).locator("tbody tr", { hasText: name });
    await expect(inBox(HEARS.left)).toBeVisible({ timeout: 40_000 });
    await record(page);
    await expect(inBox(HEARS.right)).toBeVisible({ timeout: 40_000 });
    await page.waitForTimeout(3000);
    await page.locator(".stop-btn").click();
    await expect.poll(async () => (await status(page)).results.length, { timeout: 30_000 }).toBe(1);
    expect(asked.filter((a) => a === "analyse")).toEqual([]);
    await expect(inBox(HEARS.right)).toBeVisible();
    await page.locator(".overlays-btn").click();
    await page.locator('[data-overlay="Detections"] .overlay-row-keep').click();
    await page.screenshot({ path: info.outputPath("kept.png") });
    await expect.poll(async () => JSON.stringify(await annotations(page))).toContain(HEARS.right);
    // One for each bird in a row, not one for each second.
    expect((await annotations(page)).length).toBeLessThan(6);
    await page.keyboard.press("Escape");
    // The results and Keep are above the list of birds heard.
    await openTab(page, "Call detection");
    const keep = page.locator("summary, button").filter({ hasText: "Keep as annotations" }).first();
    await expect(keep).toBeVisible();
    await page.screenshot({ path: info.outputPath("tab.png") });
    const top = async (l: ReturnType<Page["locator"]>) => (await l.boundingBox())!.y;
    expect(await top(keep)).toBeLessThan(await top(page.locator(".heard-section")));
  });
}

test("Location: off at the start, then marks, then hides the unlikely bird", async ({ page, context }, info) => {
  test.setTimeout(150_000);
  await context.grantPermissions(["geolocation"]);
  await context.setGeolocation({ latitude: -33.87, longitude: 151.21 });
  const asked = await open(page, "BirdNET+ V3.0");
  await page.locator(".listen-btn").click();
  const brief = bird(page, HEARS.right);
  await expect(brief).toBeVisible({ timeout: 40_000 });
  await expect(brief.locator(".unlikely-flag")).toHaveCount(0);
  expect(asked.filter((a) => a === "occurrence")).toEqual([]);

  await page.locator(".cd-gear").click();
  const where = page.locator("#cd-location");
  await expect(where).toHaveValue("off");
  await expect(page.getByText("Hide birds unlikely here")).toHaveCount(0);
  await where.selectOption({ label: "My location" });
  const hide = page.getByRole("checkbox", { name: /Hide birds unlikely here/ });
  await expect(hide).toBeVisible();
  await expect.poll(() => asked.filter((a) => a === "occurrence").length, { timeout: 20_000 }).toBeGreaterThan(0);
  await expect(brief.locator(".unlikely-flag")).toBeVisible({ timeout: 20_000 });
  await page.screenshot({ path: info.outputPath("marked.png") });
  await hide.check();
  await expect(brief).toHaveCount(0);
  await expect(bird(page, HEARS.left)).toBeVisible();
  await expect(page.locator(".heard-section")).toContainText("1 bird hidden: unlikely here");
  await expect(page.locator(".cd-in-force")).toContainText("unlikely birds hidden");
  await page.screenshot({ path: info.outputPath("hidden.png") });
  // Off takes away the marks and the check box.
  await where.selectOption({ label: "Off" });
  await expect(brief).toBeVisible();
  await expect(hide).toHaveCount(0);
});

test("Latent space is a tab of its own", async ({ page }, info) => {
  test.setTimeout(90_000);
  await open(page, "None");
  await openTab(page, "Latent space");
  await page.locator(".listen-btn").click();
  await expect(page.locator(".live-emb-maphost canvas").first()).toBeVisible({ timeout: 40_000 });
  await expect(page.locator(".latent-line")).not.toBeEmpty();
  await page.waitForTimeout(1500);
  await page.screenshot({ path: info.outputPath("latent.png") });
  await openTab(page, "Call detection");
  await expect(page.locator(".live-emb-maphost")).toHaveCount(0);
});
