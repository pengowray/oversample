import { test, expect, type Page, type ConsoleMessage } from "@playwright/test";

/**
 * Smoke tests for the Oversample web build.
 *
 * These are deliberately shallow — they verify the WASM bundle loads, Leptos
 * mounts the root `<App>`, the toolbar/sidebar render, and the obvious empty
 * state appears when no file has been opened. They do NOT exercise audio
 * decoding, playback, or microphone capture, which need real files and user
 * gestures that don't survive headless Chromium runs cleanly.
 *
 * If WASM compile output ever changes the bundle name, no test selectors here
 * depend on it — we drive the UI via stable CSS classes and visible text.
 */

// Errors we treat as fatal. Anything else (favicon 404s, harmless deprecation
// warnings, etc.) is recorded but doesn't fail the test.
const FATAL_PATTERNS = [
  /uncaught/i,
  /panicked/i,
  /panic at/i,
  /RuntimeError/i,
  /wasm.*aborted/i,
  /expect_context/i,
];

// Patterns we expect and silently ignore.
const IGNORED_PATTERNS = [
  /Failed to load resource.*favicon/i,
  /AudioContext was not allowed to start/i, // expected without user gesture
];

interface PageErrors {
  console: string[];
  pageerrors: string[];
}

function attachErrorRecorder(page: Page): PageErrors {
  const errors: PageErrors = { console: [], pageerrors: [] };
  page.on("console", (msg: ConsoleMessage) => {
    if (msg.type() !== "error") return;
    const text = msg.text();
    if (IGNORED_PATTERNS.some((p) => p.test(text))) return;
    errors.console.push(text);
  });
  page.on("pageerror", (err) => {
    const text = err.message;
    if (IGNORED_PATTERNS.some((p) => p.test(text))) return;
    errors.pageerrors.push(text);
  });
  return errors;
}

/** Mono 16-bit WAV at 192 kHz: 5 ms bursts at 40 kHz every 100 ms, like a bat
 *  passing. Opened from the file input, so the test needs no network. */
function batWav(seconds = 3, rate = 192_000, toneHz = 40_000): Buffer {
  const n = Math.round(rate * seconds);
  const data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) {
    const t = i / rate;
    const v = t % 0.1 < 0.005 ? Math.sin(2 * Math.PI * toneHz * t) * 0.5 : 0;
    data.writeInt16LE(Math.round(v * 32767), i * 2);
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

async function openBatFile(page: Page) {
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "bat-passes.wav", mimeType: "audio/wav", buffer: batWav() });
}

function failOnFatal(errors: PageErrors) {
  const all = [...errors.console, ...errors.pageerrors];
  const fatal = all.filter((e) => FATAL_PATTERNS.some((p) => p.test(e)));
  expect(fatal, `Unexpected fatal errors:\n${fatal.join("\n")}`).toEqual([]);
}

test.describe("Oversample web smoke", () => {
  test("loads index and serves the page", async ({ page }) => {
    const response = await page.goto("/");
    expect(response?.status(), "GET / returns 2xx").toBeLessThan(400);
    await expect(page).toHaveTitle(/Oversample/);
  });

  test("WASM boots and mounts the root <App>", async ({ page }) => {
    const errors = attachErrorRecorder(page);
    await page.goto("/");
    // .app is the root element Leptos mounts inside <body>. If we can see it,
    // the WASM module initialised and components rendered.
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    // The start-up screen from index.html is removed once the app mounts.
    await expect(page.locator("#boot-splash")).toHaveCount(0);
    failOnFatal(errors);
  });

  test("start-up screen shows before the app mounts", async ({ page }) => {
    // Hold the WASM back, so the page stays at the start-up screen.
    await page.route(/_bg\.wasm$/, () => {});
    await page.goto("/");
    const splash = page.locator("#boot-splash");
    await expect(splash).toBeVisible();
    await expect(splash).toContainText("Oversample");
    await expect(splash.locator(".boot-bar")).toBeVisible();
    expect(await page.evaluate(() => getComputedStyle(document.body).backgroundColor)).toBe("rgb(26, 26, 26)");
  });

  test("toolbar renders with brand", async ({ page }) => {
    await page.goto("/");
    await expect(page.locator(".toolbar")).toBeVisible();
    // The brand contains "Oversample" plus a "beta" italic span; match loosely.
    await expect(page.locator(".toolbar-brand")).toContainText("Oversample");
  });

  test("sidebar renders with Files tab", async ({ page }) => {
    await page.goto("/");
    // The left sidebar is `.sidebar` (gets `collapsed` / `mobile-overlay`
    // modifiers depending on state — we don't care about those here).
    await expect(page.locator(".sidebar").first()).toBeAttached();
    await expect(
      page.locator(".sidebar-header-label", { hasText: "Files" }).first(),
    ).toBeVisible();
  });

  test("empty state appears when no file is loaded", async ({ page }) => {
    await page.goto("/");
    // Desktop viewport (Playwright default) — empty state text is the desktop
    // hint about dropping files. On mobile widths it changes to a hamburger hint.
    const empty = page.locator(".empty-state");
    await expect(empty).toBeVisible({ timeout: 30_000 });
    await expect(empty).toContainText(/Drop|Tap/);
  });

  test("clicking the brand opens the About dialog", async ({ page }) => {
    await page.goto("/");
    await page.locator(".toolbar-brand").click();
    // The About dialog mounts `.about-overlay > .about-dialog` (toolbar.rs).
    await expect(page.locator(".about-dialog")).toBeVisible({ timeout: 5_000 });
    // Close button restores normal state — sanity-check the close path too.
    await page.locator(".about-close").click();
    await expect(page.locator(".about-dialog")).toHaveCount(0);
  });

  test("unknown URL hash does not crash the app", async ({ page }) => {
    const errors = attachErrorRecorder(page);
    // A hash that won't resolve to a demo entry; the app should show a toast
    // (or silently no-op) but not throw.
    await page.goto("/#XC0000001");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    // Allow the spawn_local hash handler time to run its fetch + toast logic.
    await page.waitForTimeout(500);
    failOnFatal(errors);
  });

  test("loading a bat recording + clicking HFR does not hang", async ({ page }) => {
    // Regression guard for the HFR-click freeze where Effect B subscribed to
    // het_cutoff while also writing it, looping until the page locked up.
    test.setTimeout(60_000);
    const errors = attachErrorRecorder(page);
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });

    await openBatFile(page);

    // Spectrogram should mount after decode (canvas inside the container).
    await expect(page.locator(".spectrogram-container").first()).toBeVisible({
      timeout: 30_000,
    });

    // The HFR on/off switch is the top row of the HFR control at the start
    // of the Hear bar (HfrSwitch in hfr_button.rs).
    const hfr = page.locator(".hearing-bar .hfr-switch .switch-btn-top").first();
    await expect(hfr).toBeVisible({ timeout: 5_000 });
    await hfr.click();

    // Probe page responsiveness: a hung WASM event loop would block
    // waitForFunction's polling. The explicit timeout fails the test rather
    // than hanging the runner forever.
    await page.waitForFunction(() => Date.now() > 0, undefined, {
      timeout: 5_000,
    });

    failOnFatal(errors);
  });

  test("cycling spectrogram view modes exercises the tile caches without crashing", async ({ page }) => {
    // Regression guard for the tile-cache consolidation (TileCache<K> +
    // CacheCtx). Each view drives a different schedule_* path / tile cache:
    // Flow -> flow cache, Chroma -> chroma cache, Reson -> resonator cache,
    // Spec -> magnitude cache. A scheduling regression (reentrant RefCell
    // borrow panic, hung yield loop, lost generation guard) surfaces here as a
    // fatal console error or a blocked responsiveness poll.
    test.setTimeout(90_000);
    const errors = attachErrorRecorder(page);
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });

    // Any bat file drives all the caches.
    await openBatFile(page);
    await expect(page.locator(".spectrogram-container").first()).toBeVisible({
      timeout: 30_000,
    });

    // The spectrogram kinds are tabs in the menu of the View bar's first
    // button (label() values from MainView). Open the menu, then cycle
    // through the cache-backed kinds and end back on the plain spectrogram.
    const specBtn = page.locator(".view-radio-group .mode-radio-btn").first();
    await expect(specBtn).toBeVisible({ timeout: 10_000 });
    await specBtn.click();
    for (const label of ["Flow", "Chromagram", "Resonators", "Spectrogram"]) {
      const btn = page.locator(".view-kind-tab", { hasText: new RegExp(`^${label}$`) });
      await expect(btn, `view tab "${label}" present`).toBeVisible({ timeout: 10_000 });
      await btn.click();
      // Let the cache's schedule_* loop run several yield ticks and render tiles.
      await page.waitForTimeout(1200);
      // A hung schedule loop would block this poll; a panic would already have
      // been recorded as a fatal console error.
      await page.waitForFunction(() => Date.now() > 0, undefined, { timeout: 5_000 });
      failOnFatal(errors);
    }

    // Back on the spectrogram the main canvas must be mounted and painting.
    await expect(page.locator(".spectrogram-container .chart-stage canvas").first()).toBeVisible();
    failOnFatal(errors);
  });

  test("zoom-out button is hidden when not pinch-zoomed", async ({ page }) => {
    // Sanity check: the `.zoom-out-btn` only renders when
    // `state.viewport_zoomed.get()` is true, which is gated on
    // `visualViewport.scale > 1.05`. In headless Chromium that never
    // happens (no real touch input), so the button must be absent.
    //
    // We can't write a richer test for the actual unzoom click — pinch
    // can't be simulated in Playwright, and `visualViewport.scale` is
    // read-only so we have no way to *force* the button to appear from
    // JS. Real-device verification is required for the click behaviour.
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    await expect(page.locator(".zoom-out-btn")).toHaveCount(0);
    // And: the `viewport-zoomed` body class must not be present either.
    const hasClass = await page.evaluate(() =>
      document.body.classList.contains("viewport-zoomed"),
    );
    expect(hasClass).toBe(false);
  });

  test("debug-build banner is absent in release build", async ({ page }) => {
    // The dev-helper banner only renders when cfg!(debug_assertions); the
    // webServer in playwright.config.ts launches trunk with --release, so this
    // should never appear. If it does, someone changed how we serve tests.
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    await expect(page.locator(".debug-build-banner")).toHaveCount(0);
  });
});
