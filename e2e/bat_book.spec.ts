import { test, expect, type Page } from "@playwright/test";

/**
 * The Bat book: the View bar's control, its species menu, the lane of drawn
 * typical calls between the kHz scale and the spectrogram, the Bat book tab
 * in the right sidebar, and on phones the floating drawn calls.
 *
 * Each test opens a demo recording with generated audio (no network) and
 * Xeno-canto metadata naming Myotis myotis, recorded in the Netherlands.
 */

/** Mono 16-bit WAV: 5 ms bursts at `toneHz` every 100 ms. */
function wav(rate: number, seconds: number, toneHz: number): Buffer {
  const n = Math.round(rate * seconds);
  const data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) {
    const t = i / rate;
    const on = t % 0.1 < 0.005;
    const v = on ? Math.sin(2 * Math.PI * toneHz * t) * 8000 : 0;
    data.writeInt16LE(Math.round(v), i * 2);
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

/** Opens demo XC815138 as a Greater Mouse-eared Bat from the Netherlands. */
async function openGreaterMyotis(page: Page) {
  const sidecar = {
    id: "815138",
    en: "Greater Mouse-eared Bat",
    gen: "Myotis",
    sp: "myotis",
    rec: "Test",
    cnt: "Netherlands",
    method: "field recording",
    rmk: "",
    url: "https://xeno-canto.org/815138",
  };
  const audio = wav(384_000, 3, 40_000);
  const handler = async (route: any) => {
    const url: string = route.request().url();
    if (url.endsWith("/index.json")) {
      return route.fulfill({
        contentType: "application/json",
        body: JSON.stringify({
          version: 1,
          sounds: [
            {
              en: sidecar.en,
              filename: "XC815138 demo.wav",
              metadata: "XC815138 demo.xc.json",
              source: "xeno-canto",
              species: "Myotis myotis",
              xc_id: 815138,
            },
          ],
        }),
      });
    }
    if (url.endsWith(".xc.json")) {
      return route.fulfill({ contentType: "application/json", body: JSON.stringify(sidecar) });
    }
    if (url.endsWith(".wav")) return route.fulfill({ contentType: "audio/wav", body: audio });
    return route.fulfill({ status: 404, body: "" });
  };
  await page.route("https://archive.oversample.com/**", handler);
  await page.route("https://cdn.jsdelivr.net/gh/pengowray/bat-demo-sounds@main/**", handler);
  await page.goto("/#XC815138");
  await expect(page.locator(".toolbar-badge-row .badge-sample-rate")).toBeVisible({
    timeout: 30_000,
  });
}

const switchTop = (page: Page) => page.locator(".bat-book-switch .switch-btn-top");
const switchValue = (page: Page) => page.locator(".bat-book-switch .switch-btn-value");
const menu = (page: Page) => page.locator(".bb-menu").first();

/** Parses a lane's "top,bottom" data attribute. */
function span(v: string | null): [number, number] | null {
  if (!v) return null;
  const [a, b] = v.split(",").map(Number);
  return [a, b];
}

test.describe("Bat book on a desktop", () => {
  test.use({ viewport: { width: 1440, height: 900 } });

  test("the lane sits between the kHz scale and the spectrogram and covers none of it", async ({
    page,
  }) => {
    await openGreaterMyotis(page);
    await switchTop(page).click();
    await expect(switchValue(page)).toContainText("Greater Mouse-eared Bat");
    // The recording names its species, so the menu stays closed.
    await expect(page.locator(".bb-menu")).toHaveCount(0);
    const lane = page.locator(".species-lane");
    await expect(lane).toBeVisible();

    const box = async (sel: string) => (await page.locator(sel).first().boundingBox())!;
    const gutter = await box(".spectrogram-container .band-gutter");
    const laneBox = (await lane.boundingBox())!;
    const canvas = await box(".spectrogram-container .chart-stage > canvas");
    const time = await box(".spectrogram-container .time-gutter");
    // The lane starts after the kHz scale and the recording after the lane.
    expect(laneBox.x).toBeGreaterThanOrEqual(gutter.x + gutter.width);
    expect(canvas.x).toBeCloseTo(laneBox.x + laneBox.width, 0);
    // The time axis lines up with the spectrogram, not with the lane.
    expect(time.x).toBeCloseTo(canvas.x, 0);
    expect(laneBox.width).toBeGreaterThanOrEqual(44);
    expect(laneBox.width).toBeLessThanOrEqual((laneBox.width + canvas.width) * 0.25 + 1);

    // The name is never on the drawn calls.
    const band = span(await lane.getAttribute("data-band"));
    const label = span(await lane.getAttribute("data-label"));
    expect(band, "calls in view").not.toBeNull();
    if (label && band) {
      expect(label[1] <= band[0] || label[0] >= band[1], `${label} clear of ${band}`).toBe(true);
    }

    // Pressing the lane opens the Bat book tab.
    await lane.click({ position: { x: laneBox.width / 2, y: laneBox.height - 40 } });
    await expect(page.locator(".right-sidebar .sidebar-tab-dropdown")).toContainText("Bat book");
    await expect(page.locator(".bat-book-panel .species-name")).toHaveText("Greater Mouse-eared Bat");

    // The close button hides the lane; the switch shows it again.
    await lane.locator(".species-lane-close").click();
    await expect(lane).toHaveCount(0);
    await switchTop(page).click();
    await expect(page.locator(".species-lane")).toBeVisible();
  });

  test("the species menu lists the recording's species and the region's, and picks one", async ({
    page,
  }) => {
    await openGreaterMyotis(page);
    await switchValue(page).click();
    const m = menu(page);
    await expect(m).toBeVisible();
    await expect(m.locator(".bb-heading").first()).toHaveText("Species in this audio");
    const meta = m.locator(".bb-row", { hasText: "Greater Mouse-eared Bat" }).first();
    await expect(meta.locator(".bb-row-note")).toHaveText("metadata");
    await expect(m.locator(".bb-heading", { hasText: "Common bats in Netherlands" })).toBeVisible();
    await expect(m.locator(".bb-row", { hasText: "Region: Netherlands (from the recording)" })).toBeVisible();
    // Rows are big enough for a finger.
    expect((await meta.boundingBox())!.height).toBeGreaterThanOrEqual(36);

    // The rest of the region's bats.
    await m.locator(".bb-more").click();
    await expect(m.locator(".bb-row", { hasText: "Pond Bat" })).toBeVisible();

    // Ctrl+press adds a species and leaves the menu open.
    await m.locator(".bb-row", { hasText: "Common Pipistrelle" }).first().click({ modifiers: ["Control"] });
    await m.locator(".bb-row", { hasText: "Serotine" }).first().click({ modifiers: ["Control"] });
    await expect(m).toBeVisible();
    await expect(m.locator(".bb-row.sel", { hasText: "Common Pipistrelle" }).first()).toBeVisible();
    await expect(m.locator(".bb-row.sel", { hasText: "Serotine" }).first()).toBeVisible();

    // A press chooses one species and closes the menu.
    await m.locator(".bb-row", { hasText: "Pond Bat" }).first().click();
    await expect(page.locator(".bb-menu")).toHaveCount(0);
    await expect(switchValue(page)).toContainText("Pond Bat");
    await switchValue(page).click();
    await expect(menu(page).locator(".bb-row.sel", { hasText: "Serotine" })).toHaveCount(0);
    await page.keyboard.press("Escape");

    // Escape closes the menu.
    await switchValue(page).click();
    await expect(menu(page)).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.locator(".bb-menu")).toHaveCount(0);
  });

  test("species found in the search are added to Chosen species and kept", async ({ page }) => {
    await openGreaterMyotis(page);
    await switchValue(page).click();
    await menu(page).locator(".bb-row", { hasText: "Choose species to list" }).click();
    const search = page.locator(".bb-search");
    await expect(search).toBeFocused();
    // Typing "b" in the search box doesn't toggle the Bat book (the B key).
    const on = await switchTop(page).getAttribute("aria-checked");
    await search.fill("");
    await search.pressSequentially("hoary b");
    expect(await switchTop(page).getAttribute("aria-checked")).toBe(on);
    await page.locator(".bb-row", { hasText: "Hoary Bat" }).first().click();
    await expect(switchValue(page)).toContainText("Hoary Bat");
    expect(await page.evaluate(() => localStorage.getItem("oversample_bat_book_chosen"))).toBe(
      "aeorestes_cinereus",
    );

    // The list is read back after a reload.
    await page.reload();
    await expect(switchValue(page)).toBeVisible({ timeout: 30_000 });
    await switchValue(page).click();
    await expect(menu(page).locator(".bb-heading", { hasText: "Chosen species" })).toBeVisible();
    const row = menu(page).locator(".bb-row-wrap", { hasText: "Hoary Bat" });
    await row.locator(".bb-row-remove").click();
    await expect(menu(page).locator(".bb-heading", { hasText: "Chosen species" })).toHaveCount(0);

    // A search with no match says so.
    await menu(page).locator(".bb-row", { hasText: "Choose species to list" }).click();
    await page.locator(".bb-search").fill("zzzz");
    await expect(page.locator(".bb-empty")).toHaveText("No species match “zzzz”");
    // Escape in the search box closes the menu.
    await page.keyboard.press("Escape");
    await expect(page.locator(".bb-menu")).toHaveCount(0);
  });

  test("with no recording open the control still chooses a species and shows its text", async ({
    page,
  }) => {
    await page.goto("/");
    await expect(page.locator(".bat-book-switch")).toBeVisible({ timeout: 30_000 });
    await switchValue(page).click();
    await menu(page).locator(".bb-row", { hasText: "Choose species to list" }).click();
    await page.locator(".bb-search").fill("myotis myotis");
    await page.locator(".bb-row", { hasText: "Greater Mouse-eared Bat" }).first().click();
    await expect(page.locator(".bat-book-panel .species-name")).toHaveText("Greater Mouse-eared Bat");
  });
});

test.describe("Bat book on a phone", () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true });

  test("the drawn calls float over the spectrogram and can be dragged sideways", async ({
    page,
  }) => {
    await openGreaterMyotis(page);
    await switchTop(page).tap();
    const float = page.locator(".species-float");
    await expect(float).toBeVisible();
    await expect(page.locator(".species-lane")).toHaveCount(0);

    const canvas = (await page.locator(".chart-stage > canvas").first().boundingBox())!;
    const before = (await float.boundingBox())!;
    // It starts at the right of the view, not over the recording's start.
    expect(before.x + before.width).toBeGreaterThan(canvas.x + canvas.width * 0.75);

    const view = () =>
      page.evaluate(() => {
        const s = (window as any).__oversample_test();
        return { scroll: s.scrollOffset, visible: s.visibleTime, selection: s.selection };
      });
    const viewBefore = await view();

    // A real finger drag (pointer and touch events), diagonally: only the
    // sideways part moves the drawing.
    const cdp = await page.context().newCDPSession(page);
    const x0 = before.x + before.width / 2;
    const y0 = before.y + before.height / 2;
    await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x: x0, y: y0 }] });
    for (let i = 1; i <= 8; i++) {
      await cdp.send("Input.dispatchTouchEvent", {
        type: "touchMove",
        touchPoints: [{ x: x0 - (120 * i) / 8, y: y0 + (40 * i) / 8 }],
      });
    }
    await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });

    const after = (await float.boundingBox())!;
    expect(after.x).toBeLessThan(before.x - 60);
    expect(after.y).toBeCloseTo(before.y, 0);
    // The drag moved the drawing, not the recording.
    expect(await view()).toEqual(viewBefore);
    // It didn't count as a tap.
    await expect(page.locator(".species-card.open")).toHaveCount(0);

    const cb = (await float.locator(".species-float-close").boundingBox())!;
    // In headless Chrome a tap straight after the drag gave no click event.
    await page.waitForTimeout(500);
    await float.locator(".species-float-close").tap();
    await expect(float).toHaveCount(0);
    expect(await view()).toEqual(viewBefore);
    // The View bar's switch brings it back.
    await switchTop(page).tap();
    await expect(float).toBeVisible();
  });
});
