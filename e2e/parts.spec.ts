import { test, expect, type Page } from "@playwright/test";
import { wav, callTimes, LEFT, RATE } from "./fake_classifier";

/**
 * The bar at the top of the sidebar tabs that says which part of the
 * recording they are about (src/region, src/components/part_bar.rs): one
 * choice for all tabs, Lock, pulses, and what the tabs make of it.
 */

const SECS = 4;
/** One channel of bat calls from 50 to 34 kHz, about 10 a second. */
const CALLS = wav([LEFT], 4, SECS);

type Snap = {
  partKind: string | null;
  partStart: number | null;
  partEnd: number | null;
  zoom: number;
  sampleRate: number;
  scrollOffset: number;
};
const snap = (page: Page): Promise<Snap> => page.evaluate(() => (window as any).__oversample_test());

async function opens(page: Page, tab: string, buffer = CALLS) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "calls.wav", mimeType: "audio/wav", buffer });
  await expect(page.locator(".file-item", { hasText: "calls.wav" })).toBeVisible({ timeout: 30_000 });
  await page.locator('button[title="Show info panel"]').first().click({ timeout: 30_000 });
  await opensTab(page, tab);
}

async function opensTab(page: Page, name: string) {
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option").getByText(name, { exact: true }).click();
}

async function picks(page: Page, kind: string) {
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: kind }).last().click();
}

/** Draws a selection from `t0` to `t1` seconds and `f0` to `f1` kHz. */
async function selects(page: Page, t0: number, t1: number, f0: number, f1: number) {
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  const box = (await page.locator(".main-view .chart-stage > canvas").boundingBox())!;
  const s = await snap(page);
  const pxPerSec = s.zoom / (512 / s.sampleRate);
  const x = (secs: number) => box.x + (secs - s.scrollOffset) * pxPerSec;
  const y = (khz: number) => box.y + box.height * (1 - khz / (RATE / 2000));
  await page.mouse.move(x(t0), y(f1));
  await page.mouse.down();
  await page.mouse.move(x(t1), y(f0), { steps: 5 });
  await page.mouse.up();
}

const name = (page: Page) => page.locator(".part-name");
const facts = (page: Page) => page.locator(".part-facts");

/** `CALLS` with silence before the first call at or after `secs`. */
function silentUntil(secs: number): Buffer {
  const b = Buffer.from(CALLS);
  b.fill(0, 68, 68 + 2 * Math.round(secs * RATE));
  return b;
}

test("parts: one choice for all tabs, and the whole file without losing the selection", async ({ page }) => {
  await opens(page, "Power spectrum");
  await expect(name(page)).toHaveText("Whole file");
  await expect(facts(page)).toHaveText(/^Auto\s\u00b7 4\.0s$/);
  await selects(page, 0.5, 0.9, 20, 60);
  await expect(name(page)).toHaveText("Selection");
  await expect(facts(page)).toHaveText(/^Auto.*kHz$/);

  await picks(page, "Whole file");
  await expect(name(page)).toHaveText("Whole file");
  await expect(facts(page)).toHaveText("4.0s");
  await expect.poll(async () => (await snap(page)).partEnd).toBeCloseTo(SECS, 3);
  await opensTab(page, "Data analysis");
  await expect(name(page)).toHaveText("Whole file");

  await picks(page, "Selection");
  await expect(name(page)).toHaveText("Selection");
  const part = await snap(page);
  expect(part.partStart).toBeCloseTo(0.5, 1);
  expect(part.partEnd).toBeCloseTo(0.9, 1);
  await opensTab(page, "Voice (beta)");
  await expect(name(page)).toHaveText("Selection");
});

test("parts: a locked part stays when another area is selected", async ({ page }) => {
  await opens(page, "Power spectrum");
  await selects(page, 0.5, 0.9, 20, 60);
  await expect(name(page)).toHaveText("Selection");
  const before = await snap(page);
  await page.locator(".part-lock").click();
  await expect(page.locator(".part-lock")).toHaveText("Unlock");
  await selects(page, 0.1, 0.3, 20, 60);
  await page.waitForTimeout(300);
  expect((await snap(page)).partStart).toBe(before.partStart);
  await page.locator(".part-lock").click();
  await expect.poll(async () => (await snap(page)).partStart).toBeCloseTo(0.1, 1);
});

test("parts: a pulse is the part in every tab, and the arrows go to the next one", async ({ page }) => {
  await opens(page, "Power spectrum");
  await picks(page, "Pulse");
  const kind = async () => (await snap(page)).partKind;
  await expect.poll(kind, { timeout: 30_000 }).toBe("Pulse");
  const first = await snap(page);
  const starts = callTimes(LEFT, SECS);
  const nearest = (t: number) => starts.reduce((a, b) => (Math.abs(b - t) < Math.abs(a - t) ? b : a));
  expect(Math.abs(nearest(first.partStart!) - first.partStart!)).toBeLessThan(0.005);
  expect(first.partEnd! - first.partStart!).toBeLessThan(0.015);
  await expect(page.locator(".psd-peak-table tbody tr").first()).toBeVisible({ timeout: 10_000 });

  await page.locator('.part-step[title="Next pulse"]').click();
  await expect.poll(async () => (await snap(page)).partStart).toBeGreaterThan(first.partEnd!);
  const second = await snap(page);
  expect(nearest(second.partStart!)).toBe(starts[starts.indexOf(nearest(first.partStart!)) + 1]);
  for (const tab of ["Voice (beta)", "Data analysis", "Calls", "Stereo image"]) {
    await opensTab(page, tab);
    await expect(name(page)).toHaveText("Pulse");
    expect((await snap(page)).partStart).toBe(second.partStart);
  }
});

test("parts: Data analysis measures the part, and an open row stays open", async ({ page }) => {
  // The second half is at 1/8 of the level: 18 dB lower.
  const quiet = Buffer.from(CALLS);
  for (let at = 68 + (RATE * SECS * 2) / 2; at < quiet.length; at += 2) {
    quiet.writeInt16LE(Math.round(quiet.readInt16LE(at) / 8), at);
  }
  await opens(page, "Data analysis", quiet);
  const peak = page.locator(".data-analysis details.da-row", { hasText: /^Peak/ }).first();
  const level = async () => Number((await peak.innerText()).match(/[-\u2212](\d+(\.\d+)?)/)![1]);
  await expect(peak).toBeVisible({ timeout: 30_000 });
  const whole = await level();
  await peak.locator("summary").click();
  await expect(peak).toHaveAttribute("open", "");
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: "In view" }).click();
  // Go to the end of the recording.
  await page.keyboard.press("Control+End");
  await expect.poll(async () => (await snap(page)).partStart, { timeout: 10_000 }).toBeGreaterThan(SECS / 2);
  await expect.poll(level, { timeout: 15_000 }).toBeGreaterThan(whole + 15);
  await expect(peak).toHaveAttribute("open", "");
  await expect(page.getByText("Analyse whole file")).toHaveCount(0);
});

test("parts: the Calls tab lists the calls of the part", async ({ page }) => {
  await opens(page, "Calls");
  await page.locator(".cd-method-btn").click();
  await page.locator(".cd-method-opt .preset-main").getByText("In-built bat call detection", { exact: true }).click();
  const rows = page.locator(".cf-list tr.detection-row");
  await picks(page, "Whole file");
  await expect.poll(() => rows.count(), { timeout: 30_000 }).toBeGreaterThan(25);
  const all = await rows.count();
  await selects(page, 0.5, 0.9, 20, 60);
  // A selection does not change the list of the whole file.
  await expect(rows).toHaveCount(all);
  await picks(page, "Selection");
  await expect.poll(() => rows.count()).toBeLessThan(8);
  const { partStart, partEnd } = await snap(page);
  const within = callTimes(LEFT, SECS).filter((t) => t + 0.005 > partStart! && t < partEnd!);
  await expect.poll(() => rows.count()).toBeGreaterThanOrEqual(within.length - 1);
  expect(await rows.count()).toBeLessThanOrEqual(within.length + 1);
  await picks(page, "Whole file");
  await expect(rows).toHaveCount(all);
});

test("parts: the results do not move when another part is chosen", async ({ page }) => {
  await opens(page, "Power spectrum");
  const group = page.locator(".right-sidebar .setting-group-title").first();
  const top = async () => {
    let y = 0;
    // There is no place to read while the results are being built again.
    await expect.poll(async () => (y = (await group.boundingBox())?.y ?? 0)).toBeGreaterThan(0);
    return y;
  };
  await expect(group).toBeVisible();
  const before = await top();
  for (const kind of ["In view", "Pulse", "Play position", "Whole file"]) {
    await picks(page, kind);
    await expect(name(page)).toHaveText(kind);
    expect(await top()).toBe(before);
  }
});

test("parts: at the first pulse, the button for the one before it turns off and says why", async ({ page }) => {
  await opens(page, "Power spectrum");
  await picks(page, "Pulse");
  await expect.poll(async () => (await snap(page)).partKind, { timeout: 30_000 }).toBe("Pulse");
  const previous = page.locator(".part-step").first();
  for (let i = 0; i < 50; i++) {
    const { partStart } = await snap(page);
    await previous.click();
    await expect
      .poll(async () => (await previous.getAttribute("aria-disabled")) === "true" || (await snap(page)).partStart !== partStart)
      .toBe(true);
    if ((await previous.getAttribute("aria-disabled")) === "true") break;
  }
  await expect(previous).toHaveAttribute("title", /There are no more in this direction\.$/);
  expect((await snap(page)).partStart!).toBeLessThan(0.15);
  // The next one is still there, and from it the way back is open again.
  await page.locator('.part-step[title="Next pulse"]').click();
  await expect(previous).not.toHaveAttribute("aria-disabled", "true");
});

test("parts: a pulse locked in one recording leaves other recordings free", async ({ page }) => {
  await opens(page, "Power spectrum");
  await picks(page, "Pulse");
  await expect.poll(async () => (await snap(page)).partKind, { timeout: 30_000 }).toBe("Pulse");
  const locked = await snap(page);
  await page.locator(".part-lock").click();
  await expect(page.locator(".part-lock")).toHaveText("Unlock");

  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "other.wav", mimeType: "audio/wav", buffer: CALLS });
  await page.locator(".file-item", { hasText: "other.wav" }).click();
  await expect(page.locator(".part-lock")).toHaveText("Lock");
  await expect(page.locator(".psd-peak-table tbody tr").first()).toBeVisible({ timeout: 15_000 });
  await page.locator('.part-step[title="Next pulse"]').click();
  await expect(page.locator(".part-lock")).toHaveText("Lock");

  await page.locator(".file-item", { hasText: "calls.wav" }).click();
  await expect(page.locator(".part-lock")).toHaveText("Unlock");
  expect((await snap(page)).partStart).toBe(locked.partStart);
});

test("parts: a click in the calls list keeps the list of a selection", async ({ page }) => {
  await opens(page, "Calls");
  await page.locator(".cd-method-btn").click();
  await page.locator(".cd-method-opt .preset-main").getByText("In-built bat call detection", { exact: true }).click();
  const rows = page.locator(".cf-list tr.detection-row");
  await expect.poll(() => rows.count(), { timeout: 30_000 }).toBeGreaterThan(15);
  await selects(page, 0.5, 0.9, 20, 60);
  await picks(page, "Selection");
  await expect.poll(() => rows.count()).toBeLessThan(8);
  const before = await rows.count();
  const { partStart } = await snap(page);
  await rows.nth(1).click();
  await page.waitForTimeout(400);
  await expect(rows).toHaveCount(before);
  expect((await snap(page)).partStart).toBe(partStart);
});

test("parts: a click in the calls list keeps the list, with Selection chosen and nothing selected", async ({ page }) => {
  await opens(page, "Calls");
  await page.locator(".cd-method-btn").click();
  await page.locator(".cd-method-opt .preset-main").getByText("In-built bat call detection", { exact: true }).click();
  const rows = page.locator(".cf-list tr.detection-row");
  await expect.poll(() => rows.count(), { timeout: 30_000 }).toBeGreaterThan(15);
  await selects(page, 0.5, 0.9, 20, 60);
  await picks(page, "Selection");
  const box = (await page.locator(".main-view .chart-stage > canvas").boundingBox())!;
  await page.mouse.click(box.x + box.width * 0.8, box.y + box.height * 0.5);
  await expect(name(page)).toHaveText("In view");
  await expect.poll(() => rows.count()).toBeGreaterThan(15);
  const all = await rows.count();
  await rows.nth(1).click();
  await page.waitForTimeout(400);
  await expect(rows).toHaveCount(all);
});

test("parts: a locked part stays when the time expansion is corrected", async ({ page }) => {
  await opens(page, "Power spectrum");
  await selects(page, 0.5, 0.9, 20, 60);
  await expect(name(page)).toHaveText("Selection");
  await page.locator(".part-lock").click();
  const before = await snap(page);
  const band = async () => (await facts(page).textContent())!.replace(/\u2060/g, "").match(/([\d.]+)\u2013([\d.]+)\skHz/)!.slice(1).map(Number);
  const [lo, hi] = await band();
  await opensTab(page, "Info");
  await page.locator(".te-factor-input").fill("10");
  await page.locator(".te-factor-input").press("Enter");
  await expect.poll(async () => (await snap(page)).sampleRate).toBe(10 * RATE);
  await opensTab(page, "Power spectrum");
  await expect(page.locator(".part-lock")).toHaveText("Unlock");
  await expect(name(page)).toHaveText("Selection");
  const after = await snap(page);
  expect(after.partStart).toBeCloseTo(before.partStart! / 10, 4);
  expect(after.partEnd).toBeCloseTo(before.partEnd! / 10, 4);
  const [lo10, hi10] = await band();
  expect(Math.abs(lo10 - 10 * lo)).toBeLessThan(1);
  expect(Math.abs(hi10 - 10 * hi)).toBeLessThan(1);
});

test("parts: pulses are looked for again when the HFR band changes", async ({ page }) => {
  await opens(page, "Power spectrum");
  // An HFR band from 80 to 92 kHz, where no call is.
  const strip = (await page.locator(".band-gutter canvas").first().boundingBox())!;
  const y = (khz: number) => strip.y + strip.height * (1 - khz / (RATE / 2000));
  await page.mouse.move(strip.x + strip.width * 0.6, y(80));
  await page.mouse.down();
  await page.mouse.move(strip.x + strip.width * 0.6, y(92), { steps: 5 });
  await page.mouse.up();
  const band = async () => (await snap(page)) as Snap & { hfrOn: boolean; hfrBandLo: number };
  expect((await band()).hfrBandLo).toBeGreaterThan(75_000);
  await picks(page, "Pulse");
  await expect(facts(page)).toHaveText(/^No pulse within 1\ss of the play position\.$/, { timeout: 30_000 });
  await page.locator(".hfr-switch .switch-btn-top").click();
  await expect.poll(async () => (await band()).hfrOn).toBe(false);
  await expect.poll(async () => (await snap(page)).partKind, { timeout: 15_000 }).toBe("Pulse");
});

test("parts: results keep coming while the view follows playback", async ({ page }) => {
  await opens(page, "Voice (beta)");
  await picks(page, "In view");
  const result = page.locator(".voice-panel .part-result");
  await expect(result).not.toHaveClass(/\bold\b/, { timeout: 30_000 });
  // Close in, so that the view moves on with the play position.
  await page.locator(".main-view .zoom-half-time button").first().hover();
  for (let i = 0; i < 12; i++) await page.mouse.wheel(0, -100);
  await page.keyboard.press("Space");
  await expect.poll(async () => (await snap(page)).scrollOffset, { timeout: 15_000 }).toBeGreaterThan(0.5);
  const old = await page.evaluate(async () => {
    const panel = document.querySelector(".voice-panel .part-result")!;
    let n = 0;
    for (let i = 0; i < 40; i++) {
      if (panel.classList.contains("old")) n++;
      await new Promise((done) => setTimeout(done, 50));
    }
    return n / 40;
  });
  expect(old).toBeLessThan(0.5);
});

// A change with each frame can't be read, and costs a layout of the page.
test("parts: the bar's times follow playback at a pace that can be read", async ({ page }) => {
  await opens(page, "Power spectrum", wav([LEFT], 4, 12));
  await picks(page, "In view");
  const plus = page.locator(".main-view .zoom-half-time button");
  const half = (await plus.boundingBox())!;
  await page.mouse.move(half.x + half.width / 2, half.y + half.height / 2);
  for (let i = 0; i < 4; i++) await page.mouse.wheel(0, -100);
  await page.mouse.move(2, 2);
  const times = page.locator(".part-times");
  await page.keyboard.press("Space");
  const before = await times.innerText();
  await expect(times).not.toHaveText(before);
  const changes = await times.evaluate(
    (el) =>
      new Promise<number>((done) => {
        let n = 0;
        const seen = new MutationObserver(() => n++);
        seen.observe(el, { characterData: true, childList: true, subtree: true });
        setTimeout(() => done(n), 3000);
      }),
  );
  expect(changes).toBeGreaterThan(3);
  expect(changes).toBeLessThan(13);
  // The user's own choice shows at once, also just after the times have changed.
  await page.locator(".part-button").click();
  const shown = await times.evaluate(
    (el) =>
      new Promise<string>((done) => {
        const options = [...document.querySelectorAll<HTMLElement>(".part-menu .part-opt")];
        const seen = new MutationObserver(() => {
          seen.disconnect();
          options.filter((o) => o.textContent!.includes("Whole file")).at(-1)!.click();
          requestAnimationFrame(() => requestAnimationFrame(() => done(el.textContent!)));
        });
        seen.observe(el, { characterData: true, childList: true, subtree: true });
      }),
  );
  expect(shown).toContain("12.0s");
  await page.keyboard.press("Space");
});

test("parts: the keyboard reaches every line of the menu", async ({ page }) => {
  await opens(page, "Power spectrum");
  await page.locator(".part-button").focus();
  await page.keyboard.press("Enter");
  await page.waitForTimeout(150);
  for (let i = 0; i < 15; i++) await page.keyboard.press("ArrowDown");
  await expect(page.locator(".part-menu .part-opt", { hasText: "Zoom to this part" })).toBeFocused();
});

test("parts: without a pulse near the play position, the arrow goes on to the next one", async ({ page }) => {
  await opens(page, "Power spectrum", silentUntil(2.5));
  await picks(page, "Pulse");
  await expect(facts(page)).toHaveText(/^No pulse within 1\ss of the play position\.$/, { timeout: 30_000 });
  await expect(name(page)).toHaveText("Pulse");
  await page.locator('.part-step[title="Next pulse"]').click();
  await expect.poll(async () => (await snap(page)).partStart, { timeout: 15_000 }).toBeGreaterThan(2.45);
  // The sound's sudden start at 2.5 s can be a pulse too.
  const first = callTimes(LEFT, SECS).find((t) => t >= 2.5)!;
  expect((await snap(page)).partStart!).toBeLessThan(first + 0.005);
});

test("parts: the bar says why it shows another part than the one chosen", async ({ page }) => {
  await opens(page, "Power spectrum");
  const chosen = page.locator('.part-menu .part-opt[aria-selected="true"]');
  await selects(page, 0.5, 0.9, 20, 60);
  await picks(page, "Selection");
  await expect(facts(page)).not.toContainText("No area selected");
  await page.locator(".part-button").click();
  await expect(chosen).toContainText("Selection");
  await page.keyboard.press("Escape");

  // A click with the Selection tool clears the selection.
  const box = (await page.locator(".main-view .chart-stage > canvas").boundingBox())!;
  await page.mouse.click(box.x + box.width * 0.8, box.y + box.height * 0.5);
  await expect(name(page)).toHaveText("Whole file");
  await expect(page.locator(".part-note")).toHaveText("No area selected");
  await page.locator(".part-button").click();
  await expect(chosen).toContainText("Auto");
  await page.keyboard.press("Escape");

  await picks(page, "Play position");
  await opensTab(page, "Voice (beta)");
  await expect(name(page)).toHaveText("In view");
  await expect(page.locator(".part-note")).toHaveText('This tab can\'t use "Play position"');
});

test("parts: Unlock says what comes back", async ({ page }) => {
  await opens(page, "Power spectrum");
  await picks(page, "In view");
  const lock = page.locator(".part-lock");
  await lock.click();
  await expect(lock).toHaveAttribute("title", 'Go back to "In view"');
});

test.describe("parts on a phone", () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true });

  test("a pulse is tapped with the sidebar closed", async ({ page }) => {
    await opens(page, "Power spectrum");
    await picks(page, "Pulse");
    await expect.poll(async () => (await snap(page)).partKind, { timeout: 30_000 }).toBe("Pulse");
    const before = (await snap(page)).partStart!;
    // The strip of the main view beside the sidebar closes it.
    await page.locator(".sidebar-backdrop").tap({ position: { x: 20, y: 400 } });
    await expect(page.locator(".right-sidebar")).toHaveClass(/collapsed/);
    const s = await snap(page);
    const box = (await page.locator(".main-view .chart-stage > canvas").boundingBox())!;
    const pxPerSec = s.zoom / (512 / s.sampleRate);
    const target = callTimes(LEFT, SECS).find((t) => (t - s.scrollOffset) * pxPerSec > box.width * 0.7)!;
    await page.touchscreen.tap(box.x + (target + 0.0025 - s.scrollOffset) * pxPerSec, box.y + box.height * 0.6);
    await page.locator('button[title="Show info panel"]').first().tap();
    await expect.poll(async () => Math.abs(((await snap(page)).partStart ?? 99) - target)).toBeLessThan(0.02);
    expect((await snap(page)).partStart).not.toBe(before);
  });

  test("Zoom to this part closes the sidebar", async ({ page }) => {
    await opens(page, "Power spectrum");
    await picks(page, "Pulse");
    await expect.poll(async () => (await snap(page)).partKind, { timeout: 30_000 }).toBe("Pulse");
    const { zoom } = await snap(page);
    await picks(page, "Zoom to this part");
    await expect(page.locator(".right-sidebar")).toHaveClass(/collapsed/);
    expect((await snap(page)).zoom).toBeGreaterThan(zoom);
  });
});
