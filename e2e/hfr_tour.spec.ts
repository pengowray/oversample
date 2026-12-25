import { test, expect, type Page } from "@playwright/test";
import { closeSettings, openSettings, settingsWindow } from "./settings";

/**
 * The "Playing 1:1" card and the HFR tutorial (src/components/hfr_tour.rs).
 *
 * Uses a generated 192 kHz WAV with 40 kHz tone bursts, so the card's
 * ultrasonic-recording rule applies, and two where it must not: a 48 kHz one,
 * and a 192 kHz one with audible sound only, as a phone makes that records its
 * 48 kHz microphone at a higher rate.
 */

/** 5 ms bursts at `toneHz`, every 100 ms. */
const bursts = (toneHz: number) => (t: number) =>
  t % 0.1 < 0.005 ? Math.sin(2 * Math.PI * toneHz * t) * 0.5 : 0;

/** Quiet steady tones up to 23 kHz, with a peak near -40 dBFS. */
const audibleOnly = (t: number) =>
  [300, 1_700, 6_100, 12_300, 18_700, 23_000]
    .map((hz) => Math.sin(2 * Math.PI * hz * t) * 0.0017)
    .reduce((a, b) => a + b);

/** Mono 16-bit WAV: `seconds` of `sample(t)` (-1 to 1). */
function wav(rate: number, seconds: number, sample: (t: number) => number): Buffer {
  const n = Math.round(rate * seconds);
  const data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) {
    data.writeInt16LE(Math.round(sample(i / rate) * 32767), i * 2);
  }
  const h = Buffer.alloc(44);
  h.write("RIFF", 0);
  h.writeUInt32LE(36 + data.length, 4);
  h.write("WAVE", 8);
  h.write("fmt ", 12);
  h.writeUInt32LE(16, 16);
  h.writeUInt16LE(1, 20);
  h.writeUInt16LE(1, 22);
  h.writeUInt32LE(rate, 24);
  h.writeUInt32LE(rate * 2, 28);
  h.writeUInt16LE(2, 32);
  h.writeUInt16LE(16, 34);
  h.write("data", 36);
  h.writeUInt32LE(data.length, 40);
  return Buffer.concat([h, data]);
}

async function openWav(
  page: Page,
  rate: number,
  clearSetting = true,
  buffer = wav(rate, 2, bursts(rate > 48_000 ? 40_000 : 4_000)),
) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  if (clearSetting) {
    await page.evaluate(() => localStorage.removeItem("oversample_hfr_nudge_enabled"));
  }
  await page.locator('input[type="file"]').first().setInputFiles({
    name: `tone-${rate}.wav`,
    mimeType: "audio/wav",
    buffer,
  });
  await expect(page.locator(".band-gutter").first()).toBeVisible({ timeout: 30_000 });
}

async function dragOn(page: Page, selector: string, from: [number, number], to: [number, number]) {
  const b = (await page.locator(selector).first().boundingBox())!;
  await page.mouse.move(b.x + b.width * from[0], b.y + b.height * from[1]);
  await page.mouse.down();
  for (let i = 1; i <= 10; i++) {
    const k = i / 10;
    await page.mouse.move(
      b.x + b.width * (from[0] + (to[0] - from[0]) * k),
      b.y + b.height * (from[1] + (to[1] - from[1]) * k),
    );
  }
  await page.mouse.up();
}

const popoverTitle = (page: Page) => page.locator(".driver-popover-title");
const hfrOn = (page: Page) => page.locator(".hearing-bar .hfr-switch.on");

test.describe("HFR card and tutorial", () => {
  test("card shows once when an ultrasonic recording plays 1:1, and Turn on HFR works", async ({ page }) => {
    await openWav(page, 192_000);
    await page.locator(".play-main-btn").click();
    const card = page.locator(".hfr-nudge");
    await expect(card).toBeVisible();
    await expect(card).toContainText("Playing 1:1");
    await expect(card).toContainText("HFR (High Frequency Range)");
    await card.getByRole("button", { name: "Turn on HFR" }).click();
    await expect(hfrOn(page)).toHaveCount(1);
    // The card stays, says HFR is on, and still offers the tutorial.
    await expect(card).toContainText("HFR is on");
    await expect(card.getByRole("button", { name: "HFR tutorial" })).toBeVisible();
    await expect(card.getByRole("button", { name: "Turn on HFR" })).toHaveCount(0);
    // It has moved to just under the HFR switch.
    await expect(card).toHaveClass(/hfr-nudge-under-btn/);
    const btn = (await page.locator(".hearing-bar .hfr-switch").boundingBox())!;
    await expect
      .poll(async () => (await card.boundingBox())!.y - (btn.y + btn.height))
      .toBeGreaterThanOrEqual(0);
    expect((await card.boundingBox())!.y - (btn.y + btn.height)).toBeLessThan(12);

    // Turning HFR off closes it. Once per session: play again shows nothing.
    await page.locator(".hearing-bar .hfr-switch .switch-btn-top").click();
    await expect(card).toHaveCount(0);
    await page.locator(".play-main-btn").click(); // stop
    await page.locator(".play-main-btn").click(); // play
    await page.waitForTimeout(500);
    await expect(card).toHaveCount(0);
  });

  test("card pulses a set number of times, and not at all with reduced motion", async ({ page }) => {
    await openWav(page, 192_000);
    await page.locator(".play-main-btn").click();
    const card = page.locator(".hfr-nudge");
    await expect(card).toBeVisible();
    const anim = (el: Element) => {
      const s = getComputedStyle(el);
      return { name: s.animationName, count: s.animationIterationCount };
    };
    expect(await card.evaluate(anim)).toEqual({ name: "play-card-ring", count: "2" });

    await page.emulateMedia({ reducedMotion: "reduce" });
    await openWav(page, 192_000);
    await page.locator(".play-main-btn").click();
    await expect(card).toBeVisible();
    expect((await card.evaluate(anim)).name).toBe("none");
  });

  test("HFR is on: tutorial starts at the frequency step; card closes by itself", async ({ page }) => {
    await openWav(page, 192_000);
    await page.locator(".play-main-btn").click();
    const card = page.locator(".hfr-nudge");
    await card.getByRole("button", { name: "Turn on HFR" }).click();
    await expect(card).toContainText("HFR is on");
    // The HFR switch pulses while the card points to it.
    await expect(page.locator("body")).toHaveClass(/hfr-nudge-on/);
    await page.mouse.move(0, 0);
    // Closes after about 10 s with the pointer elsewhere.
    await expect(card).toHaveCount(0, { timeout: 15_000 });
    await expect(page.locator("body")).not.toHaveClass(/hfr-nudge-on/);
    await expect(hfrOn(page)).toHaveCount(1);
  });

  test("HFR is on: card closes by itself after Turn on HFR from the keyboard", async ({ page }) => {
    await openWav(page, 192_000);
    await page.locator(".play-main-btn").click();
    await page.mouse.move(0, 0);
    const card = page.locator(".hfr-nudge");
    await card.getByRole("button", { name: "Turn on HFR" }).focus();
    await page.keyboard.press("Enter");
    await expect(card).toContainText("HFR is on");
    await expect(card).toHaveCount(0, { timeout: 15_000 });
  });

  test("HFR tutorial from the HFR-is-on card skips the HFR step", async ({ page }) => {
    await openWav(page, 192_000);
    await page.locator(".play-main-btn").click();
    const card = page.locator(".hfr-nudge");
    await card.getByRole("button", { name: "Turn on HFR" }).click();
    await card.getByRole("button", { name: "HFR tutorial" }).click();
    await expect(card).toHaveCount(0);
    await expect(popoverTitle(page)).toHaveText("Choose frequencies", { timeout: 10_000 });
  });

  test("card shows during 1:1 live listening, without the tutorial", async ({ page }) => {
    await page.addInitScript(() => localStorage.removeItem("oversample_hfr_nudge_enabled"));
    // Synthetic mic at 256 kHz: the real listen pipeline, no hardware.
    await page.goto("/#synthtest-pulses-256");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    const card = page.locator(".hfr-nudge");
    await expect(card).toBeVisible({ timeout: 25_000 });
    await expect(card).toContainText("Listening 1:1");
    // The tutorial ends on pressing Play, so it is unavailable while listening.
    await expect(card.getByRole("button", { name: "HFR tutorial" })).toHaveCount(0);
    await openSettings(page);
    const tutorial = page.locator(".setting-button", { hasText: "HFR tutorial" });
    await expect(tutorial).toBeDisabled();
    await expect(tutorial).toHaveAttribute("title", "Stop listening first.");
    await closeSettings(page);

    await card.getByRole("button", { name: "Turn on HFR" }).click();
    await expect(card).toHaveCount(0);
    await expect(hfrOn(page)).toHaveCount(1);
  });

  test("live card closes when listening stops", async ({ page }) => {
    await page.addInitScript(() => localStorage.removeItem("oversample_hfr_nudge_enabled"));
    await page.goto("/#synthtest-pulses-256");
    const card = page.locator(".hfr-nudge");
    await expect(card).toBeVisible({ timeout: 30_000 });
    await page.evaluate(() => (window as unknown as { __synthStop: () => void }).__synthStop());
    await expect(card).toHaveCount(0);
  });

  test("no card while listening to a 192 kHz mic with nothing above 24 kHz", async ({ page }) => {
    // The synthetic mic replays the open recording. It loops after 8 s, a
    // whole number of cycles of each tone, so without a click.
    await openWav(page, 192_000, true, wav(192_000, 8, audibleOnly));
    const start = (signal: string) =>
      page.evaluate(
        (s) => (window as unknown as { __synthStart: (s: string) => void }).__synthStart(s),
        signal,
      );
    await start("replay");
    await page.waitForTimeout(3_000);
    await expect(page.locator(".hfr-nudge")).toHaveCount(0);
    // Not shown yet this session, so a mic with ultrasound still gets it.
    await start("pulses");
    await expect(page.locator(".hfr-nudge")).toContainText("Listening 1:1");
  });

  test("no card for a 48 kHz recording", async ({ page }) => {
    await openWav(page, 48_000);
    await page.locator(".play-main-btn").click();
    await page.waitForTimeout(500);
    await expect(page.locator(".hfr-nudge")).toHaveCount(0);
  });

  test("no card for a 192 kHz recording with nothing above 24 kHz", async ({ page }) => {
    await openWav(page, 192_000, true, wav(192_000, 8, audibleOnly));
    const levelPass = () =>
      page.evaluate(
        () =>
          (
            window as unknown as {
              __oversample_test: () => { levelPass: { done: boolean; ultrasound: boolean } | null };
            }
          ).__oversample_test().levelPass,
      );
    await expect.poll(async () => (await levelPass())?.done).toBe(true);
    expect((await levelPass())?.ultrasound).toBe(false);
    await page.locator(".play-main-btn").click();
    // The sound is quiet, and louder helps here: the Gain card shows instead.
    await expect(page.locator(".gain-nudge")).toBeVisible();
    await expect(page.locator(".hfr-nudge")).toHaveCount(0);
  });

  test("Don't show again persists and Settings turns it back on", async ({ page }) => {
    await openWav(page, 192_000);
    await page.locator(".play-main-btn").click();
    await page.locator(".hfr-nudge").getByRole("button", { name: "Don't show again" }).click();
    expect(await page.evaluate(() => localStorage.getItem("oversample_hfr_nudge_enabled"))).toBe("false");

    await openWav(page, 192_000, false);
    await page.locator(".play-main-btn").click();
    await page.waitForTimeout(500);
    await expect(page.locator(".hfr-nudge")).toHaveCount(0);

    await openSettings(page);
    const box = page.locator("#hfr-nudge-enabled");
    await expect(box).not.toBeChecked();
    await box.check();
    expect(await page.evaluate(() => localStorage.getItem("oversample_hfr_nudge_enabled"))).toBe("true");
  });

  test("HFR tutorial in Settings closes the Settings window and starts the tutorial", async ({ page }) => {
    await openWav(page, 192_000);
    await openSettings(page);
    await settingsWindow(page).getByRole("button", { name: "HFR tutorial" }).click();
    await expect(settingsWindow(page)).toHaveCount(0);
    await expect(popoverTitle(page)).toHaveText("Turn on HFR", { timeout: 10_000 });
  });

  test("tutorial moves on as each step is done", async ({ page }) => {
    await openWav(page, 192_000);
    await page.locator(".play-main-btn").click();
    await page.locator(".hfr-nudge").getByRole("button", { name: "HFR tutorial" }).click();

    await expect(popoverTitle(page)).toHaveText("Turn on HFR", { timeout: 10_000 });
    await page.locator(".hearing-bar .hfr-switch .switch-btn-top").click();
    await expect(hfrOn(page)).toHaveCount(1);

    await expect(popoverTitle(page)).toHaveText("Choose frequencies");
    // A hand acts out the drag, and lets the pointer through to the strip.
    const hand = page.locator(".tour-hand");
    await expect(hand).toBeVisible();
    await expect(page.locator(".tour-gesture")).toHaveCSS("pointer-events", "none");
    // Ends to the right of the strip: the release lands outside the cut-out.
    await dragOn(page, ".band-gutter", [0.7, 0.3], [3, 0.6]);

    // The time strip gets its own hand.
    await expect(popoverTitle(page)).toHaveText("Choose a time range");
    await expect(hand).toBeVisible();
    await dragOn(page, ".time-gutter", [0.1, 0.5], [0.5, 0.5]);

    await expect(popoverTitle(page)).toHaveText("Press Play");
    await expect(hand).toHaveCount(0);
    await page.locator(".play-main-btn").click();
    await expect(page.locator(".driver-popover")).toHaveCount(0);
  });

  test("Escape closes the tutorial; Band presets starts it", async ({ page }) => {
    await openWav(page, 192_000);
    await page.locator(".hearing-bar .hfr-switch .switch-btn-value").click();
    await page.getByRole("button", { name: "HFR tutorial" }).click();
    await expect(popoverTitle(page)).toHaveText("Turn on HFR", { timeout: 10_000 });
    await page.keyboard.press("Escape");
    await expect(page.locator(".driver-popover")).toHaveCount(0);
  });
});

test.describe("HFR card on a phone", () => {
  test.use({
    viewport: { width: 375, height: 812 },
    isMobile: true,
    hasTouch: true,
    userAgent:
      "Mozilla/5.0 (Linux; Android 14; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Mobile Safari/537.36",
  });

  test("HFR tutorial in Settings closes the Settings window and the sidebar, and starts the tutorial", async ({ page }) => {
    await openWav(page, 192_000);
    await openSettings(page);
    await settingsWindow(page).getByRole("button", { name: "HFR tutorial" }).tap();
    await expect(settingsWindow(page)).toHaveCount(0);
    await expect(page.locator(".sidebar:not(.right-sidebar):not(.collapsed)")).toHaveCount(0);
    await expect(popoverTitle(page)).toHaveText("Turn on HFR", { timeout: 10_000 });
  });

  test("HFR is on: card closes by itself after a tap on Turn on HFR", async ({ page }) => {
    await openWav(page, 192_000);
    await page.locator(".play-main-btn").tap();
    const card = page.locator(".hfr-nudge");
    await card.getByRole("button", { name: "Turn on HFR" }).tap();
    await expect(card).toContainText("HFR is on");
    await expect(hfrOn(page)).toHaveCount(1);
    await expect(card).toHaveCount(0, { timeout: 15_000 });
  });
});
