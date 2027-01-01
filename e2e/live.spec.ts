import { test, expect, type Page } from "@playwright/test";
import path from "path";
import { pinch, drag, zoomIn, changed } from "./touch";

/**
 * Live-listening behaviour, driven by Chromium's fake-audio capture (a chirp
 * generated in global-setup) so the web getUserMedia path produces a real,
 * varying mic stream. Reads state via the `window.__oversample_test()` hook.
 *
 * Covers:
 *  - the live overview repaints faster than 1/s (cadence fix),
 *  - a pinch keeps the waterfall scrolling (live pinch fix),
 *  - panning to the live edge re-engages auto-follow (pan-to-edge fix).
 */
const wavPath = path.resolve(process.cwd(), "e2e", "fixtures", "fake-audio.wav");

test.use({
  hasTouch: true,
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${wavPath}`,
    ],
  },
});

type Snap = {
  zoom: number;
  currentFile?: string | null;
  minFreq: number | null;
  maxFreq: number | null;
  scrollOffset: number;
  listening: boolean;
  recording: boolean;
  liveActive: boolean;
  liveTotalTime: number;
  liveDataCols: number;
  following: boolean;
  recordingTargetScroll: number;
  scrollUserPanUntil: number;
  overviewAxisStart?: number;
  overviewSpan?: number;
};

function snapshot(page: Page): Promise<Snap> {
  return page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());
}

async function startListening(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(
    () => typeof (window as { __oversample_test?: unknown }).__oversample_test === "function",
    undefined,
    { timeout: 15_000 },
  );
  const listenBtn = page.locator(".listen-btn");
  await expect(listenBtn).toBeVisible({ timeout: 10_000 });
  await listenBtn.click();
  // Wait for the live waterfall to start producing real columns from the
  // fake-audio stream.
  await page.waitForFunction(
    () => {
      const s = (window as unknown as { __oversample_test: () => { liveActive: boolean; liveTotalTime: number } }).__oversample_test();
      return s.liveActive && s.liveTotalTime > 0.05;
    },
    undefined,
    { timeout: 25_000 },
  );
}

test.describe("live listening", () => {
  test("the waveform overview repaints faster than once per second", async ({ page }) => {
    test.setTimeout(60_000);
    await startListening(page);

    // Toggle the overview to the waveform view. The toggle now lives in the
    // overview toolbar and previews the OTHER view, so it reads "Waveform"
    // while the spectrogram is shown — click it then to switch.
    const ovBtn = page.locator(".overview-layer-btn").first();
    await expect(ovBtn).toBeVisible({ timeout: 5_000 });
    if (((await ovBtn.textContent()) ?? "").includes("Wave")) {
      await ovBtn.click();
    }

    const cols0 = (await snapshot(page)).liveDataCols;

    // Sample the overview background canvas over ~1.2 s.
    const frames: string[] = [];
    for (let i = 0; i < 6; i++) {
      frames.push(
        await page.evaluate(() => {
          const c = document.querySelector(".overview-strip canvas") as HTMLCanvasElement;
          return c.toDataURL();
        }),
      );
      await page.waitForTimeout(200);
    }
    const cols1 = (await snapshot(page)).liveDataCols;

    // The capture pipeline advanced many columns in ~1.2 s (far more than 1/s).
    expect(cols1 - cols0, `liveDataCols should grow fast (${cols0} -> ${cols1})`).toBeGreaterThan(10);
    // The overview actually repainted multiple distinct frames — i.e. it is not
    // frozen between the old ~1 Hz snapshots.
    const distinct = new Set(frames).size;
    expect(distinct, `overview should repaint >1x/s (got ${distinct} distinct frames)`).toBeGreaterThanOrEqual(3);
  });

  test("a pinch does not stop the live scroll", async ({ page }) => {
    test.setTimeout(60_000);
    await startListening(page);

    // Following by default (no pan yet).
    await expect.poll(async () => (await snapshot(page)).following, { timeout: 5_000 }).toBe(true);

    const before = await snapshot(page);
    await pinch(page, "x", 120, 280);
    const after = await snapshot(page);

    expect(after.following, "a live pinch must NOT freeze the waterfall follow").toBe(true);
    expect(changed(before.zoom, after.zoom), "the pinch should still change zoom").toBe(true);
  });

  test("panning to the live edge re-engages auto-follow", async ({ page }) => {
    test.setTimeout(60_000);
    await startListening(page);
    await expect.poll(async () => (await snapshot(page)).following, { timeout: 5_000 }).toBe(true);

    // Wait until enough audio has streamed that there is real history to pan
    // INTO — i.e. the live edge (recordingTargetScroll == max_scroll) is well
    // past zero. Until then panning back trivially lands at the edge.
    await expect
      .poll(async () => (await snapshot(page)).recordingTargetScroll, { timeout: 30_000, intervals: [250] })
      .toBeGreaterThan(2.0);

    // Pan back into history (finger moves right) → follow suspends.
    await drag(page, 400);
    await expect.poll(async () => (await snapshot(page)).following, { timeout: 4_000 }).toBe(false);

    // Pan hard toward the live edge (finger moves far left) → follow re-engages.
    await drag(page, -2000);
    await expect.poll(async () => (await snapshot(page)).following, { timeout: 4_000 }).toBe(true);
  });

  test("a pinch while parked in history stays put (no jump to the start)", async ({ page }) => {
    test.setTimeout(60_000);
    await startListening(page);
    await expect.poll(async () => (await snapshot(page)).following, { timeout: 5_000 }).toBe(true);
    // Zoom in so the main view shows far less than the buffer — i.e. there is
    // real room to pan back into history (at the default live zoom the whole
    // ring fits on screen, so nothing is "history").
    await zoomIn(page, 14);
    await expect
      .poll(async () => (await snapshot(page)).recordingTargetScroll, { timeout: 30_000, intervals: [250] })
      .toBeGreaterThan(1.0);

    // Park the view back in history.
    await drag(page, 200);
    await expect.poll(async () => (await snapshot(page)).following, { timeout: 4_000 }).toBe(false);
    const before = await snapshot(page);
    expect(before.scrollOffset, "should be genuinely parked in history").toBeGreaterThan(0.1);

    // A pinch must anchor-zoom in place — not re-follow, not jump to 0.
    await pinch(page, "x", 120, 280);
    const after = await snapshot(page);
    expect(after.following, "a pinch in history must not re-engage follow").toBe(false);
    expect(
      after.scrollOffset,
      `pinch must not jump to the start (${before.scrollOffset} -> ${after.scrollOffset})`,
    ).toBeGreaterThan(before.scrollOffset * 0.5);
  });

  test("scrubbing the overview far-left lines up and doesn't snap back", async ({ page }) => {
    test.setTimeout(60_000);
    await startListening(page);
    // Zoom in so the main view is narrower than the overview window — otherwise
    // the whole ring is already on screen and any scrub trivially stays "live".
    await zoomIn(page, 14);
    // Wait until the ring has trimmed so the overview window's left edge
    // (axisStart) is well past 0 — only then can centering-vs-aligning differ.
    await expect
      .poll(async () => (await snapshot(page)).overviewAxisStart ?? 0, { timeout: 40_000, intervals: [300] })
      .toBeGreaterThan(0.5);

    const axisStart = (await snapshot(page)).overviewAxisStart!;

    // Click the far-left of the overview overlay canvas (the 2nd canvas).
    await page.evaluate(() => {
      const c = document.querySelector(".overview-strip canvas:nth-of-type(2)") as HTMLElement;
      const r = c.getBoundingClientRect();
      const x = r.left + 3;
      const y = r.top + r.height / 2;
      const opts = { clientX: x, clientY: y, bubbles: true, cancelable: true, pointerId: 1 };
      c.dispatchEvent(new PointerEvent("pointerdown", opts));
      c.dispatchEvent(new PointerEvent("pointerup", opts));
    });

    const after = await snapshot(page);
    // Far-left click should land at the window's left edge, not centered to its right.
    expect(
      Math.abs(after.scrollOffset - axisStart),
      `far-left scrub should align to axisStart (scroll ${after.scrollOffset} vs ${axisStart})`,
    ).toBeLessThan(0.6);
    // Scrubbing suspends follow (no immediate snap-back to the live edge).
    expect(after.following, "scrubbing must suspend the waterfall follow").toBe(false);
    await page.waitForTimeout(800);
    expect((await snapshot(page)).following, "must stay parked within the grace window").toBe(false);
  });
});

test("Speed and Frequency say what live audio gets: no time expansion", async ({ page }) => {
  await startListening(page);
  const open = async (mode: string) => {
    const button = page.locator(".mode-radio-btn", { hasText: mode }).first();
    await expect(async () => {
      await button.click();
      await expect(page.locator(".mode-settings")).toBeVisible({ timeout: 1_000 });
    }).toPass();
  };
  const result = page.locator(".mode-result dd");
  await open("TE");
  await expect(result).toHaveText(["unchanged for the live mic", "unchanged for the live mic"]);
  // TE's own settings do not change live audio: its diagram has no handles.
  const head = page.locator(".fine-out-head");
  if ((await head.getAttribute("aria-expanded")) !== "true") await head.click();
  await expect(page.locator(".fine-out-diagram.fine-out-fixed")).toBeVisible();
  await expect(page.locator(".fine-out-handle").first()).toBeHidden();
  await page.keyboard.press("Escape");

  // ZC ÷8 with a time expansion of 2 added: live audio is only divided by 8,
  // and the line under the rows says the same.
  await open("ZC");
  await page.locator("#after-te").fill("2");
  await page.locator("#after-te").press("Enter");
  await expect(result).toHaveText(["unchanged for the live mic", "8× lower for the live mic"]);
  // The diagram also divides by 8 only.
  if ((await head.getAttribute("aria-expanded")) !== "true") await head.click();
  await expect(page.locator(".fine-out-handle").first()).toBeVisible();
  const band = await page.locator(".fine-out-in").first().textContent();
  const top = await page.locator(".fine-out-value").first().textContent();
  const khz = (text: string | null) => {
    const [, n, unit] = (text ?? "").replace(/\s/g, " ").match(/([\d.]+) (kHz|Hz)/) ?? [];
    return Number(n) * (unit === "Hz" ? 0.001 : 1);
  };
  expect(Math.abs(khz(top) - khz(band) / 8)).toBeLessThan(0.11);
  await head.click();
  const text = (await page.locator(".freq-summary").textContent()) ?? "";
  const m = text.replace(/\u2060/g, "").replace(/\s/g, " ").match(/^([\d.]+)–([\d.]+) kHz is heard at ([\d.]+)–([\d.]+) kHz/);
  expect(m, text).not.toBeNull();
  expect(Math.abs(Number(m![4]) - Number(m![2]) / 8)).toBeLessThan(0.11);
});

test("a diagram drag ends when live listening stops", async ({ page }) => {
  await startListening(page);
  const button = page.locator(".mode-radio-btn", { hasText: "ZC" }).first();
  await expect(async () => {
    await button.click();
    await expect(page.locator(".mode-settings")).toBeVisible({ timeout: 1_000 });
  }).toPass();
  // With a time expansion of 2 added, live audio and a recording are heard
  // at different frequencies, so the diagram's picture changes when
  // listening stops.
  await page.locator("#after-te").fill("2");
  await page.locator("#after-te").press("Enter");
  const head = page.locator(".fine-out-head");
  if ((await head.getAttribute("aria-expanded")) !== "true") await head.click();
  const division = page.locator("#zc-division");
  const knob = page.locator(".fine-out-handle .fine-out-knob").first();
  await knob.scrollIntoViewIfNeeded();
  const box = (await knob.boundingBox())!;
  const x = box.x + box.width / 2;
  const y = box.y + box.height / 2;
  // The page gets pointer moves once per frame, so on a busy computer the last
  // ones come after `mouse.move` has returned.
  await page.evaluate(() => {
    window.addEventListener("pointermove", (e) => { (window as any).__pointerY = e.clientY; });
  });
  await page.mouse.move(x, y);
  await page.mouse.down();
  // A short way, so that the division is not yet at its highest (32): then it
  // would stay the same if the drag went on.
  for (let i = 1; i <= 6; i++) await page.mouse.move(x, y + i);
  await expect.poll(() => page.evaluate(() => (window as any).__pointerY)).toBeCloseTo(y + 6, 0);
  await expect(division).not.toHaveValue("8");
  // The value follows the pointer a little later.
  let during = "";
  await expect
    .poll(async () => {
      const before = during;
      during = await division.inputValue();
      return during === before;
    }, { intervals: [300] })
    .toBe(true);
  expect(Number(during)).toBeLessThan(32);
  // Stop listening with its key, then keep moving: the drag has ended.
  await page.keyboard.press("l");
  await expect.poll(async () => (await snapshot(page)).listening).toBe(false);
  for (let i = 7; i <= 60; i++) await page.mouse.move(x, y + i);
  await page.mouse.up();
  await page.waitForTimeout(500);
  await expect(division).toHaveValue(during);
});

test.describe("one sound at a time", () => {
  test("while listening, Play is off and Space stops listening", async ({ page }) => {
    await startListening(page);
    await expect(page.locator(".play-main-btn")).toHaveClass(/\bdisabled\b/);
    await expect(page.locator(".play-main-btn")).toHaveAttribute("title", /\nCan't play while "Monitor" is on\. Press L to turn it off\.$/);
    // The tooltip shows on hover only if the button still takes the pointer.
    expect(await page.locator(".play-main-btn").evaluate((el) => getComputedStyle(el).pointerEvents)).not.toBe("none");
    await page.keyboard.press(" ");
    await expect.poll(async () => (await snapshot(page)).listening).toBe(false);
    expect((await snapshot(page) as Snap & { isPlaying: boolean }).isPlaying).toBe(false);
  });

  // Record while listening turns the listening session into the recording.
  test("while recording, Space stops the recording and does not play it", async ({ page }) => {
    await startListening(page);
    await page.keyboard.press("r");
    await expect
      .poll(async () => (await snapshot(page)).recording)
      .toBe(true);
    await page.waitForTimeout(500);
    await page.keyboard.press(" ");
    await expect.poll(async () => (await snapshot(page)).recording).toBe(false);
    await page.waitForTimeout(300);
    expect(((await snapshot(page)) as Snap & { isPlaying: boolean }).isPlaying).toBe(false);
  });

  test("while recording with Monitor off, Play is off for every file and Stop ends the recording", async ({ page }) => {
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    await page.locator('input[type="file"]').first().setInputFiles(wavPath);
    await expect(page.locator(".band-gutter").first()).toBeVisible({ timeout: 30_000 });
    const playing = async () => ((await snapshot(page)) as Snap & { isPlaying: boolean }).isPlaying;
    const play = page.locator(".play-main-btn");
    await play.click();
    await expect.poll(playing).toBe(true);

    // The recording that plays stops when the new one starts.
    await page.keyboard.press("r");
    await expect
      .poll(async () => (await snapshot(page)).recording)
      .toBe(true);
    expect((await snapshot(page)).listening).toBe(false);
    await expect.poll(playing).toBe(false);

    // Also with another file open.
    for (const file of ["batcap_", "fake-audio"]) {
      await page.locator(".file-item", { hasText: file }).first().click();
      await expect.poll(async () => (await snapshot(page)).currentFile).toContain(file);
      await expect(play).toHaveClass(/\bdisabled\b/);
      await expect(play).toHaveAttribute("title", /\nStop recording first\.$/);
      await play.click({ force: true });
      await page.waitForTimeout(200);
      expect(await playing()).toBe(false);
    }
    const stop = page.locator(".stop-btn");
    await expect(stop).toBeEnabled();
    await expect(stop).toHaveAttribute("title", "Stop recording (Space)");
    await stop.click();
    await expect.poll(async () => (await snapshot(page)).recording).toBe(false);
    await expect(play).not.toHaveClass(/\bdisabled\b/);
  });

  test("the Stop button ends listening", async ({ page }) => {
    await startListening(page);
    const stop = page.locator(".stop-btn");
    await expect(stop).toHaveAttribute("title", "Stop monitoring (Space)");
    await stop.click();
    await expect.poll(async () => (await snapshot(page)).listening).toBe(false);
  });

  test("starting to listen stops a recording that is playing", async ({ page }) => {
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    await page.locator('input[type="file"]').first().setInputFiles(wavPath);
    await expect(page.locator(".band-gutter").first()).toBeVisible({ timeout: 30_000 });
    const playing = async () => ((await snapshot(page)) as Snap & { isPlaying: boolean }).isPlaying;
    await page.locator(".play-main-btn").click();
    await expect.poll(playing).toBe(true);
    await page.locator(".listen-btn").click();
    await expect.poll(async () => (await snapshot(page)).listening).toBe(true);
    await expect.poll(playing).toBe(false);
  });

  test("the heard frequencies are live audio's while listening", async ({ page }) => {
    await startListening(page);
    const heard = async () =>
      (await snapshot(page)) as Snap & { hearingLive: boolean; heardScale: number };
    const button = page.locator(".mode-radio-btn", { hasText: "TE" }).first();
    await expect(async () => {
      await button.click();
      await expect(page.locator(".mode-settings")).toBeVisible({ timeout: 1_000 });
    }).toPass();
    // Live TE plays at 1:1; a recording would be heard lower.
    await expect.poll(async () => (await heard()).hearingLive).toBe(true);
    expect((await heard()).heardScale).toBe(1);
    await page.keyboard.press("Escape");
    await page.keyboard.press("l");
    await expect.poll(async () => (await heard()).hearingLive).toBe(false);
    expect((await heard()).heardScale).toBeLessThan(1);
  });
});

test("the live view keeps running when a recording stops while listening", async ({ page }) => {
  test.setTimeout(90_000);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => typeof (window as any).__oversample_test === "function");

  // Record first, then turn on Monitor during the recording.
  const record = page.locator(".rec-btn");
  const listen = page.locator(".listen-btn");
  await record.click();
  await expect
    .poll(async () => (await snapshot(page)).recording)
    .toBe(true);
  await expect.poll(async () => (await snapshot(page)).liveTotalTime, { timeout: 25_000 }).toBeGreaterThan(1);
  await listen.click();
  await expect.poll(async () => (await snapshot(page)).listening).toBe(true);

  await record.click();
  await expect.poll(async () => (await snapshot(page)).recording).toBe(false);

  // The finished recording is processed within this time.
  await page.waitForTimeout(3000);
  const a = await snapshot(page);
  expect(a.listening).toBe(true);
  expect(a.liveActive).toBe(true);
  await page.waitForTimeout(1000);
  const b = await snapshot(page);
  expect(b.liveTotalTime).toBeGreaterThan(a.liveTotalTime + 0.5);
  expect(b.following).toBe(true);
  // The view follows the newest sound, and the zoom is still the live one.
  expect(b.zoom).toBeCloseTo(a.zoom, 5);
  expect(Math.abs(b.scrollOffset - b.recordingTargetScroll)).toBeLessThan(0.5);

  // The recording is in the file list, and opens after listening.
  await listen.click();
  await expect.poll(async () => (await snapshot(page)).liveActive).toBe(false);
  await page.locator(".file-item", { hasText: "batcap_" }).first().click();
  await expect.poll(async () => (await snapshot(page)).currentFile).toContain("batcap_");
});

test("Monitor goes on after a recording that was started from it", async ({ page }) => {
  test.setTimeout(90_000);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => typeof (window as any).__oversample_test === "function");
  const record = page.locator(".rec-btn");
  const listen = page.locator(".listen-btn");
  await listen.click();
  await expect.poll(async () => (await snapshot(page)).liveTotalTime, { timeout: 25_000 }).toBeGreaterThan(1);
  for (const made of [1, 2]) {
    await record.click();
    await expect.poll(async () => (await snapshot(page)).recording).toBe(true);
    expect((await snapshot(page)).listening).toBe(false);
    await page.waitForTimeout(1500);
    await record.click();
    await expect.poll(async () => (await snapshot(page)).recording).toBe(false);
    await expect.poll(async () => (await snapshot(page)).listening).toBe(true);
    await expect(page.locator(".file-item", { hasText: "batcap_" })).toHaveCount(made);
    await page.waitForTimeout(1500);
    const a = await snapshot(page);
    expect(a.listening).toBe(true);
    await page.waitForTimeout(1000);
    const b = await snapshot(page);
    expect(b.liveTotalTime).toBeGreaterThan(a.liveTotalTime + 0.5);
    expect(b.following).toBe(true);
  }
  await listen.click();
  await expect.poll(async () => (await snapshot(page)).liveActive).toBe(false);
  // Each recording has its sound.
  for (const n of [0, 1]) {
    await page.locator(".file-item", { hasText: "batcap_" }).nth(n).click();
    await expect(page.locator(".play-main-btn")).toBeEnabled();
    await expect.poll(async () => (await snapshot(page)).duration).toBeGreaterThan(1);
  }
});

// ── Chromagram ──────────────────────────────────────────────────────────

async function openChromagram(page: Page) {
  await page.locator(".view-radio-group .mode-radio-btn").first().click();
  await page.getByRole("tab", { name: "Chromagram" }).click();
  await page.keyboard.press("Escape");
}

/** The times in seconds of the first and the last column with a note, and the
 * newest time there is. */
function notesSeen(page: Page) {
  return page.evaluate(() => {
    const canvas = document.querySelector(".main-view .chart-stage canvas") as HTMLCanvasElement;
    const { width, height } = canvas;
    const px = canvas.getContext("2d")!.getImageData(0, 0, width, height).data;
    const lit = (x: number) => {
      for (let y = 0; y < height; y += 2) {
        const i = 4 * (y * width + x);
        if (px[i] + px[i + 1] + px[i + 2] > 200) return true;
      }
      return false;
    };
    let [first, last] = [60, width - 1];
    while (first < last && !lit(first)) first++;
    while (last > first && !lit(last)) last--;
    const s = (window as any).__oversample_test();
    const at = (x: number) => s.scrollOffset + (x * s.timeRes) / s.zoom;
    return { first: at(first), last: at(last), now: s.liveTotalTime as number };
  });
}

/** How far the newest note in the picture is behind the newest sound (s). */
async function behind(page: Page) {
  const seen = await notesSeen(page);
  return seen.now - seen.last;
}

test("the Chromagram shows a recording's notes as they come in, at the right times", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.waitForFunction(() => typeof (window as any).__oversample_test === "function");
  const record = page.locator(".rec-btn");
  await record.click();
  await expect
    .poll(async () => (await snapshot(page)).recording)
    .toBe(true);
  await openChromagram(page);
  for (const time of [4, 7]) {
    await expect
      .poll(async () => (await snapshot(page)).liveTotalTime, { timeout: 25_000 })
      .toBeGreaterThan(time);
    // The notes need 0.4 s of sound. The rest is for a slow computer.
    await expect.poll(() => behind(page)).toBeLessThan(0.9);
    expect(await behind(page)).toBeGreaterThan(-0.2);
  }
  expect((await notesSeen(page)).first).toBeLessThan(1.5);

  // The finished recording has all of it.
  await record.click();
  await expect.poll(async () => (await snapshot(page)).recording).toBe(false);
  const canvas = page.locator(".main-view .chart-stage canvas").first();
  await expect(canvas).toHaveAttribute("data-ready", "true", { timeout: 20_000 });
});

test("the Chromagram keeps the notes heard while listening", async ({ page }) => {
  test.setTimeout(90_000);
  await startListening(page);
  await openChromagram(page);
  // The mic's buffer has the last 12 s at most.
  await expect
    .poll(async () => (await snapshot(page)).liveTotalTime, { timeout: 60_000 })
    .toBeGreaterThan(20);
  await expect.poll(() => behind(page)).toBeLessThan(0.9);

  // Back to the start, by dragging. The view stays there for 2 s.
  const box = (await page.locator(".main-view .chart-stage canvas").first().boundingBox())!;
  const y = box.y + box.height / 2;
  for (let i = 0; i < 4; i++) {
    await page.mouse.move(box.x + 80, y);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width - 20, y, { steps: 4 });
    await page.mouse.up();
  }
  expect((await snapshot(page)).scrollOffset).toBeLessThan(0.5);
  expect((await notesSeen(page)).first).toBeLessThan(2.5);
  await expect.poll(() => behind(page), { timeout: 15_000 }).toBeLessThan(0.9);
});
