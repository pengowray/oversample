import { test, expect, type Page } from "@playwright/test";

/**
 * The play controls under the overview: Play and Pause, Rewind, Stop, and the marks
 * (src/components/play_buttons.rs, src/audio/playback.rs, src/marks.rs).
 */

test.use({
  permissions: ["microphone"],
  launchOptions: {
    args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream", "--autoplay-policy=no-user-gesture-required"],
  },
});

const LENGTH = 20;
const PHONE = {
  isMobile: true,
  hasTouch: true,
  userAgent:
    "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36",
};

type Snap = {
  currentFile: string | null;
  isPlaying: boolean;
  paused: boolean;
  recording: boolean;
  listening: boolean;
  playheadTime: number;
  lastPlayStart: number | null;
  lastStream: { startSecs: number } | null;
  bookmarks: number[];
  annotations?: number;
  scrollOffset: number;
};
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

function wav(rate: number, seconds: number): Buffer {
  const n = rate * seconds;
  const data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) data.writeInt16LE(Math.round(3000 * Math.sin(i * 0.4)), i * 2);
  const header = Buffer.alloc(44);
  header.write("RIFF", 0);
  header.writeUInt32LE(36 + data.length, 4);
  header.write("WAVEfmt ", 8);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(rate, 24);
  header.writeUInt32LE(rate * 2, 28);
  header.writeUInt16LE(2, 32);
  header.writeUInt16LE(16, 34);
  header.write("data", 36);
  header.writeUInt32LE(data.length, 40);
  return Buffer.concat([header, data]);
}

const play = (page: Page) => page.locator(".play-main-btn");
const stop = (page: Page) => page.locator(".stop-btn");
const canvas = (page: Page) => page.locator(".main-view .chart-stage > canvas").first();
const flags = (page: Page) => page.locator(".chart-stage .mark-flag");

async function open(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "bar.wav", mimeType: "audio/wav", buffer: wav(48_000, LENGTH) });
  await expect.poll(async () => (await snap(page)).currentFile).toBe("bar.wav");
  await expect(canvas(page)).toBeVisible({ timeout: 30_000 });
}

async function plays(page: Page) {
  await expect.poll(async () => (await snap(page)).isPlaying).toBe(true);
}
async function silent(page: Page) {
  await expect.poll(async () => (await snap(page)).isPlaying).toBe(false);
}
/** The playhead is at `secs` or later. */
async function reaches(page: Page, secs: number) {
  await expect.poll(async () => (await snap(page)).playheadTime, { timeout: 15_000 }).toBeGreaterThan(secs);
}

test("Pause keeps the place, Continue goes on from there, and Stop goes back", async ({ page }) => {
  await open(page);
  await play(page).click();
  await reaches(page, 1);
  await expect(play(page)).toHaveText("Pause");
  await play(page).click();
  await silent(page);
  const paused = await snap(page);
  expect(paused.paused).toBe(true);
  expect(paused.playheadTime).toBeGreaterThan(1);
  await expect(play(page)).toHaveText("Continue");
  await page.waitForTimeout(500);
  expect((await snap(page)).playheadTime).toBe(paused.playheadTime);

  // Space does the same as the button.
  await page.keyboard.press("Space");
  await plays(page);
  expect((await snap(page)).lastStream!.startSecs).toBeCloseTo(paused.playheadTime, 1);
  await reaches(page, paused.playheadTime + 0.3);
  await page.keyboard.press("Space");
  await silent(page);

  await stop(page).click();
  const stopped = await snap(page);
  expect(stopped.paused).toBe(false);
  await expect(play(page)).toHaveText("Play");
  await expect(stop(page)).toBeDisabled();
  await play(page).click();
  await plays(page);
  expect((await snap(page)).lastStream!.startSecs).toBeCloseTo(0, 1);
});

test("a click on the spectrogram moves playback, and makes no mark", async ({ page }) => {
  await open(page);
  await play(page).click();
  await plays(page);
  const box = (await canvas(page).boundingBox())!;
  const from = (await snap(page)).playheadTime;
  await page.mouse.click(box.x + box.width * 0.8, box.y + box.height / 2);
  await expect.poll(async () => (await snap(page)).playheadTime).toBeGreaterThan(from + 0.2);
  const moved = await snap(page);
  expect(moved.isPlaying).toBe(true);
  expect(moved.bookmarks).toEqual([]);

  // Paused: the place changes, and nothing plays until Continue.
  await play(page).click();
  await silent(page);
  await page.mouse.click(box.x + box.width * 0.2, box.y + box.height / 2);
  await page.waitForTimeout(500);
  const place = await snap(page);
  expect(place.isPlaying).toBe(false);
  expect(place.paused).toBe(true);
  expect(place.playheadTime).not.toBeCloseTo(moved.playheadTime, 1);
  await play(page).click();
  await plays(page);
  expect((await snap(page)).lastStream!.startSecs).toBeCloseTo(place.playheadTime, 1);
});

test("a press on the overview moves playback there", async ({ page }) => {
  await open(page);
  await play(page).click();
  await plays(page);
  const strip = (await page.locator(".overview-strip").boundingBox())!;
  await page.mouse.click(strip.x + strip.width * 0.7, strip.y + strip.height / 2);
  await expect.poll(async () => (await snap(page)).playheadTime).toBeGreaterThan(LENGTH * 0.65);
  const now = await snap(page);
  expect(now.playheadTime).toBeLessThan(LENGTH * 0.8);
  expect(now.isPlaying).toBe(true);
});

const rewind = (page: Page) => page.locator(".rewind-btn");
const rewindTo = (page: Page) => page.locator(".go-to-btn");

/** Playback from the middle of the recording: when it started. */
async function playsFromMiddle(page: Page): Promise<number> {
  const strip = (await page.locator(".overview-strip").boundingBox())!;
  await page.mouse.click(strip.x + strip.width * 0.5, strip.y + strip.height / 2);
  await play(page).click();
  await plays(page);
  const start = (await snap(page)).lastPlayStart!;
  expect(start).toBeGreaterThan(LENGTH * 0.2);
  return start;
}

test("nothing is written under Pause, and the button keeps its size", async ({ page }) => {
  await open(page);
  const from = page.locator(".play-from-btn");
  await expect(from).toHaveText(/^From start/);
  const before = await page.locator(".play-action").boundingBox();
  await play(page).click();
  await plays(page);
  await expect(from.locator(".switch-btn-value-text")).toHaveText("");
  expect(await page.locator(".play-action").boundingBox()).toEqual(before);
  await play(page).click();
  await silent(page);
  await expect(from).toHaveText(/^From \d/);
});

test("Rewind in a pause: once to where playback started, twice to the start of the recording", async ({ page }) => {
  await open(page);
  await expect(rewindTo(page)).toHaveText(/^To start/);
  const start = await playsFromMiddle(page);
  await reaches(page, start + 0.5);
  await play(page).click();
  await silent(page);
  await expect(rewindTo(page)).toHaveText(new RegExp(`^To ${start.toFixed(2)}s`));
  await rewind(page).click();
  expect((await snap(page)).playheadTime).toBeCloseTo(start, 2);
  await expect(rewindTo(page)).toHaveText(/^To start/);
  await page.waitForTimeout(1500);
  await page.keyboard.press("Home");
  expect((await snap(page)).playheadTime).toBe(0);
  expect((await snap(page)).isPlaying).toBe(false);
  // Playback that goes on from there has started there.
  await play(page).click();
  await reaches(page, 0.5);
  await play(page).click();
  await silent(page);
  await expect(rewindTo(page)).toHaveText(/^To start/);
});

test("Rewind goes to the start when the playhead was moved during the pause", async ({ page }) => {
  await open(page);
  const start = await playsFromMiddle(page);
  await play(page).click();
  await silent(page);
  const strip = (await page.locator(".overview-strip").boundingBox())!;
  await page.mouse.click(strip.x + strip.width * 0.8, strip.y + strip.height / 2);
  await expect.poll(async () => (await snap(page)).playheadTime).toBeGreaterThan(start + 1);
  await expect(rewindTo(page)).toHaveText(/^To start/);
  await rewind(page).click();
  expect((await snap(page)).playheadTime).toBe(0);
});

test("Rewind while playing: a second press soon after goes to the start, a later one goes back again", async ({ page }) => {
  await open(page);
  const start = await playsFromMiddle(page);
  await reaches(page, start + 0.8);
  await rewind(page).click();
  await expect.poll(async () => (await snap(page)).playheadTime).toBeLessThan(start + 0.7);
  await reaches(page, start + 1.3);
  await expect(rewindTo(page)).toHaveText(/^To \d/);
  await rewind(page).click();
  const again = await snap(page);
  expect(again.isPlaying).toBe(true);
  expect(again.playheadTime).toBeGreaterThanOrEqual(start - 0.01);
  expect(again.playheadTime).toBeLessThan(start + 0.5);
  await rewind(page).click();
  await expect.poll(async () => (await snap(page)).playheadTime).toBeLessThan(1);
  expect((await snap(page)).isPlaying).toBe(true);
});

test("Rewind stops at the start of a selection that is in view", async ({ page }) => {
  await open(page);
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).first().click();
  const r = (await canvas(page).boundingBox())!;
  await page.mouse.move(r.x + r.width * 0.3, r.y + r.height * 0.3);
  await page.mouse.down();
  await page.mouse.move(r.x + r.width * 0.5, r.y + r.height * 0.7, { steps: 6 });
  await page.mouse.up();
  const selected = await page.evaluate(
    () => (window as unknown as { __oversample_test: () => { selection: { timeStart: number } } }).__oversample_test().selection.timeStart,
  );
  // Playback starts before the selection, at the start of the recording.
  await page.locator(".play-from-btn").click();
  await page.locator(".layer-panel button", { hasText: "Start of recording" }).click();
  await play(page).click();
  await reaches(page, selected + 0.3);
  await play(page).click();
  await silent(page);
  await expect(rewindTo(page)).toHaveText(/^To selection/);
  await rewind(page).click();
  expect((await snap(page)).playheadTime).toBeCloseTo(selected, 2);
  await expect(rewindTo(page)).toHaveText(/^To start/);
  await rewind(page).click();
  expect((await snap(page)).playheadTime).toBe(0);
  await rewindTo(page).click();
  await page.locator(".selection-start-opt").click();
  await expect.poll(async () => (await snap(page)).playheadTime).toBeCloseTo(selected, 2);
});

test("the Rewind menu has no last play start before anything has played", async ({ page }) => {
  await open(page);
  await rewindTo(page).click();
  await expect(page.locator(".last-start-opt")).toBeDisabled();
  await expect(page.locator(".selection-start-opt")).toBeDisabled();
});

test("Last play start goes back to where Play was pressed", async ({ page }) => {
  await open(page);
  await play(page).click();
  await plays(page);
  const start = (await snap(page)).lastPlayStart!;
  await reaches(page, start + 1);
  await page.locator(".go-to-btn").click();
  await page.locator(".last-start-opt").click();
  await expect(page.locator(".layer-panel")).toHaveCount(0);
  await expect.poll(async () => (await snap(page)).playheadTime).toBeLessThan(start + 0.9);
  expect((await snap(page)).isPlaying).toBe(true);
});

test("marks are numbered in time order, can be gone to, deleted and kept", async ({ page }) => {
  await open(page);
  const strip = (await page.locator(".overview-strip").boundingBox())!;
  const pressAt = (share: number) => page.mouse.click(strip.x + strip.width * share, strip.y + strip.height / 2);
  await play(page).click();
  await plays(page);
  await pressAt(0.6);
  await reaches(page, LENGTH * 0.55);
  await page.locator(".mark-btn").click();
  await pressAt(0.2);
  await expect.poll(async () => (await snap(page)).playheadTime).toBeLessThan(LENGTH * 0.3);
  await page.keyboard.press("m");
  const [first, second] = (await snap(page)).bookmarks;
  expect(first).toBeLessThan(LENGTH * 0.3);
  expect(second).toBeGreaterThan(LENGTH * 0.55);
  await expect(page.locator(".marks-list-btn")).toHaveText(/2 marks/);
  await expect(page.locator(".overview-strip .mark-flag")).toHaveCount(2);
  await play(page).click();
  await silent(page);

  const rows = page.locator(".mark-row-go");
  await page.locator(".marks-list-btn").click();
  await expect(rows).toHaveCount(2);
  await expect(rows.nth(0)).toHaveText(/^1/);
  await rows.nth(1).click();
  await expect.poll(async () => (await snap(page)).playheadTime).toBeCloseTo(second, 2);
  await expect(flags(page)).not.toHaveCount(0);

  if ((await page.locator(".mark-row-delete").count()) === 0) await page.locator(".marks-list-btn").click();
  await page.locator(".mark-row-delete").first().click();
  await expect(page.locator(".marks-list-btn")).toHaveText(/1 mark/);
  await page.locator(".marks-keep").click();
  expect((await snap(page)).bookmarks).toEqual([]);
  await expect(page.locator(".marks-list-btn")).toHaveText(/No marks/);
  await expect(page.locator(".app-toast-container, .status-toast").filter({ hasText: "Kept 1 mark as an annotation" }).first()).toBeVisible();
});

test("a mark can be made while recording, and stays at its sound", async ({ page }) => {
  test.setTimeout(60_000);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator(".rec-btn").click();
  await expect
    .poll(async () => (await snap(page)).recording, { timeout: 25_000 })
    .toBe(true);
  await page.waitForTimeout(1_500);
  await page.keyboard.press("m");
  await expect(flags(page)).toHaveCount(1);
  await page.waitForTimeout(500);
  await page.keyboard.press("r");
  await expect.poll(async () => (await snap(page)).recording).toBe(false);
  await expect.poll(async () => (await snap(page)).currentFile).toMatch(/\.wav$/);
  await expect.poll(async () => (await snap(page)).bookmarks.length).toBe(1);
  expect((await snap(page)).bookmarks[0]).toBeGreaterThan(0.5);
});

test("each chosen mode has a Play button, and pressing the one that plays pauses it", async ({ page }) => {
  await open(page);
  await page.locator(".hearing-bar .hfr-switch .switch-btn-top").click();
  const mode = (name: string) => page.locator(".hearing-bar .mode-radio-btn", { hasText: name });
  await mode("HET").click();
  await mode("TE").click({ modifiers: ["Control"] });
  const extra = page.locator(".play-mode-extra");
  await expect(extra).toHaveCount(1);
  await extra.click();
  await plays(page);
  // The mode that plays is on the main button now; the other one has the extra button.
  await expect(extra).toHaveCount(1);
  await reaches(page, 0.05);
  await play(page).click();
  await silent(page);
  expect((await snap(page)).paused).toBe(true);
});

test.describe("on a phone", () => {
  test.use({ ...PHONE, viewport: { width: 375, height: 812 } });
  test("the overview is right over the buttons, and every button fits", async ({ page }) => {
    await open(page);
    const overview = (await page.locator(".overview-row").boundingBox())!;
    const bar = (await page.locator(".bottom-toolbar").boundingBox())!;
    const view = (await canvas(page).boundingBox())!;
    expect(overview.y).toBeGreaterThanOrEqual(view.y + view.height - 1);
    expect(overview.y + overview.height).toBeLessThanOrEqual(bar.y + 1);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(375);
    for (const name of [".play-main-btn", ".rewind-btn", ".stop-btn", ".mark-btn", ".listen-btn", ".rec-btn"]) {
      const r = (await page.locator(name).boundingBox())!;
      expect(r.x, name).toBeGreaterThanOrEqual(0);
      expect(r.x + r.width, name).toBeLessThanOrEqual(375);
      expect(r.y + r.height, name).toBeLessThanOrEqual(812);
    }
    await play(page).tap();
    await plays(page);
    await page.locator(".mark-btn").tap();
    await expect(flags(page)).toHaveCount(1);
    await play(page).tap();
    await silent(page);
    expect((await snap(page)).paused).toBe(true);
  });
});

test("Stop goes back to the last press on the picture, until that is scrolled away", async ({ page }) => {
  await open(page);
  await play(page).click();
  await plays(page);
  const strip = (await page.locator(".overview-strip").boundingBox())!;
  await page.mouse.click(strip.x + strip.width * 0.3, strip.y + strip.height / 2);
  await expect.poll(async () => (await snap(page)).playheadTime).toBeGreaterThan(LENGTH * 0.28);
  const pressed = (await snap(page)).lastPlayStart!;
  await reaches(page, pressed + 0.5);
  await stop(page).click();
  await silent(page);
  expect((await snap(page)).playheadTime).toBeCloseTo(pressed, 2);
  await play(page).click();
  await plays(page);
  expect((await snap(page)).lastStream!.startSecs).toBeCloseTo(pressed, 1);
  await stop(page).click();
  await silent(page);

  // The view is dragged elsewhere: Play starts in the view again.
  await page.mouse.move(strip.x + strip.width * 0.5, strip.y + strip.height / 2);
  await page.mouse.down();
  await page.mouse.move(strip.x + strip.width * 0.99, strip.y + strip.height / 2, { steps: 6 });
  await page.mouse.up();
  await expect(page.locator(".play-from-btn")).toHaveText(/From here/);
});

test("a press on the overview during a pause is where Continue starts and Stop goes back to", async ({ page }) => {
  await open(page);
  await play(page).click();
  await reaches(page, 0.3);
  await play(page).click();
  await silent(page);
  const strip = (await page.locator(".overview-strip").boundingBox())!;
  await page.mouse.click(strip.x + strip.width * 0.6, strip.y + strip.height / 2);
  const pressed = (await snap(page)).playheadTime;
  expect(pressed).toBeGreaterThan(LENGTH * 0.55);
  expect((await snap(page)).paused).toBe(true);
  await play(page).click();
  await reaches(page, pressed + 0.4);
  await stop(page).click();
  await silent(page);
  expect((await snap(page)).playheadTime).toBeCloseTo(pressed, 2);
  expect((await snap(page)).lastPlayStart).toBeCloseTo(pressed, 2);
});

test("HFR comes back at Stop after 1:1 from its own Play button, also after a press on the picture", async ({ page }) => {
  await open(page);
  const hfrOn = () => page.evaluate(() => (window as unknown as { __oversample_test: () => { hfrOn: boolean } }).__oversample_test().hfrOn);
  await page.locator(".hearing-bar .hfr-switch .switch-btn-top").click();
  const mode = (name: string) => page.locator(".hearing-bar .mode-radio-btn", { hasText: name });
  await mode("HET").click();
  await mode("1:1").click({ modifiers: ["Control"] });
  await page.locator(".play-mode-extra").click();
  await plays(page);
  await expect.poll(hfrOn).toBe(false);
  const strip = (await page.locator(".overview-strip").boundingBox())!;
  await page.mouse.click(strip.x + strip.width * 0.4, strip.y + strip.height / 2);
  await reaches(page, LENGTH * 0.39);
  await play(page).click();
  await silent(page);
  expect(await hfrOn()).toBe(false);
  await stop(page).click();
  await expect.poll(hfrOn).toBe(true);
});

test("a selection made during a pause is what Play plays", async ({ page }) => {
  await open(page);
  await play(page).click();
  await reaches(page, 0.3);
  await play(page).click();
  await expect(play(page)).toHaveText(/Continue/);
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).first().click();
  const r = (await canvas(page).boundingBox())!;
  await page.mouse.move(r.x + r.width * 0.5, r.y + r.height * 0.3);
  await page.mouse.down();
  await page.mouse.move(r.x + r.width * 0.7, r.y + r.height * 0.7, { steps: 6 });
  await page.mouse.up();
  await expect(play(page)).toHaveText(/Play/);
  await expect(page.locator(".play-from-btn")).toHaveText(/Selection/);
  await play(page).click();
  await plays(page);
  const selection = await page.evaluate(
    () => (window as unknown as { __oversample_test: () => { selection: { timeStart: number } } }).__oversample_test().selection,
  );
  expect((await snap(page)).lastStream!.startSecs).toBeCloseTo(selection.timeStart, 1);
});

test("a mark chosen in the list while listening stays in view for a moment", async ({ page }) => {
  await open(page);
  await page.keyboard.press("l");
  await expect.poll(async () => (await snap(page)).listening, { timeout: 25_000 }).toBe(true);
  await page.waitForTimeout(500);
  await page.keyboard.press("m");
  const mark = (await expect.poll(async () => (await snap(page)).bookmarks.length).toBe(1), (await snap(page)).bookmarks[0]);
  const view = () =>
    page.evaluate(() => {
      const s = (window as unknown as { __oversample_test: () => { scrollOffset: number; visibleTime: number } }).__oversample_test();
      return [s.scrollOffset, s.scrollOffset + s.visibleTime];
    });
  await expect.poll(async () => (await view())[0], { timeout: 40_000 }).toBeGreaterThan(mark);
  await page.locator(".marks-list-btn").click();
  await page.locator(".mark-rows button").first().click();
  await page.waitForTimeout(800);
  const [from, to] = await view();
  expect(from).toBeLessThanOrEqual(mark);
  expect(to).toBeGreaterThan(mark);
});
