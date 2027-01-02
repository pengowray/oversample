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

/** The main view's scale, CSS px per second. */
async function pxPerSecond(page: Page): Promise<number> {
  return page.evaluate(() => {
    const s = (window as any).__oversample_test();
    return s.zoom / s.timeRes;
  });
}

/** One Ctrl+wheel step over the middle of the spectrogram: zooms time by 10%. */
async function ctrlWheel(page: Page, zoomIn: boolean) {
  await page.evaluate((dy) => {
    const c = document.querySelector(".main-view .chart-stage > canvas")!;
    const r = c.getBoundingClientRect();
    c.dispatchEvent(
      new WheelEvent("wheel", {
        deltaY: dy,
        ctrlKey: true,
        bubbles: true,
        cancelable: true,
        clientX: r.left + r.width / 2,
        clientY: r.top + r.height / 2,
      }),
    );
  }, zoomIn ? -100 : 100);
}

/** Zooms in or out in Ctrl+wheel steps until the view is about `pps` px per second. */
async function zoomTo(page: Page, pps: number) {
  for (let i = 0; i < 200; i++) {
    const now = await pxPerSecond(page);
    if (Math.abs(Math.log(now / pps)) < Math.log(1.1) / 2) return;
    await ctrlWheel(page, now < pps);
  }
}

/** Myotis myotis' search call, ms (call_sketches.json). */
const CALL_MS = 6;
/** Narrowest lane, and the space either side of the drawn call, CSS px. */
const LANE_MIN = 48;
const PAD = 12;

/** The lane's width, and what it should be at the view's scale now. */
async function laneWidths(page: Page) {
  const lane = (await page.locator(".species-lane").boundingBox())!;
  const canvas = (await page.locator(".spectrogram-container .chart-stage > canvas").first().boundingBox())!;
  const pps = await pxPerSecond(page);
  const cap = Math.floor(((lane.width + canvas.width) * 0.25) / 8) * 8;
  const needed = Math.ceil(((CALL_MS / 1000) * pps + 2 * PAD) / 8) * 8;
  return { width: lane.width, expected: Math.max(LANE_MIN, Math.min(needed, cap)), canvasX: canvas.x };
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
    expect(laneBox.width).toBeGreaterThanOrEqual(LANE_MIN);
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

  test("the search box at the top of the menu finds any species and adds it to Chosen species", async ({
    page,
  }) => {
    await openGreaterMyotis(page);
    await switchValue(page).click();
    const search = page.locator(".bb-search");
    // On a desktop the box has the focus as the menu opens.
    await expect(search).toBeFocused();
    await expect(menu(page).locator(".bb-heading").first()).toHaveText("Species in this audio");

    // Typing "b" in the search box doesn't toggle the Bat book (the B key).
    const on = await switchTop(page).getAttribute("aria-checked");
    await search.pressSequentially("hoary b");
    expect(await switchTop(page).getAttribute("aria-checked")).toBe(on);
    // The matches take the lists' place.
    await expect(menu(page).locator(".bb-heading")).toHaveCount(0);
    await expect(menu(page).locator(".bb-row", { hasText: "Hoary Bat" }).first()).toBeVisible();

    // Escape clears the text first and brings the lists back; the next
    // Escape closes the menu.
    await page.keyboard.press("Escape");
    await expect(search).toHaveValue("");
    await expect(menu(page).locator(".bb-heading").first()).toHaveText("Species in this audio");
    await page.keyboard.press("Escape");
    await expect(page.locator(".bb-menu")).toHaveCount(0);

    // Picking a match chooses it and adds it to Chosen species.
    await switchValue(page).click();
    await page.locator(".bb-search").fill("hoary");
    await menu(page).locator(".bb-row", { hasText: "Hoary Bat" }).first().click();
    await expect(page.locator(".bb-menu")).toHaveCount(0);
    await expect(switchValue(page)).toContainText("Hoary Bat");
    expect(await page.evaluate(() => localStorage.getItem("oversample_bat_book_chosen"))).toBe(
      "aeorestes_cinereus",
    );
    await switchValue(page).click();
    await expect(menu(page).locator(".bb-heading", { hasText: "Chosen species" })).toBeVisible();
    await expect(menu(page).locator(".bb-row-wrap", { hasText: "Hoary Bat" })).toBeVisible();

    // The arrow keys move between the box and the rows, and Enter picks a row.
    await expect(page.locator(".bb-search")).toBeFocused();
    const rows = menu(page).locator("button.bb-row");
    await page.keyboard.press("ArrowDown");
    await expect(rows.first()).toBeFocused();
    await page.keyboard.press("ArrowDown");
    await expect(rows.nth(1)).toBeFocused();
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("ArrowUp");
    await expect(page.locator(".bb-search")).toBeFocused();
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(page.locator(".bb-menu")).toHaveCount(0);
    await expect(switchValue(page)).toContainText("Greater Mouse-eared Bat");

    // Enter in the box picks the first match.
    await switchValue(page).click();
    await expect(page.locator(".bb-search")).toBeFocused();
    await page.keyboard.type("serotine");
    await page.keyboard.press("Enter");
    await expect(switchValue(page)).toContainText("Serotine");

    // The Chosen species list is read back after a reload.
    await page.reload();
    await expect(switchValue(page)).toBeVisible({ timeout: 30_000 });
    await switchValue(page).click();
    await expect(menu(page).locator(".bb-heading", { hasText: "Chosen species" })).toBeVisible();
    const row = menu(page).locator(".bb-row-wrap", { hasText: "Hoary Bat" });
    await row.locator(".bb-row-remove").click();
    await expect(menu(page).locator(".bb-row-wrap", { hasText: "Hoary Bat" })).toHaveCount(0);

    // A search with no match says so.
    await page.locator(".bb-search").fill("zzzz");
    await expect(page.locator(".bb-empty")).toHaveText("No species match “zzzz”");
  });

  test("with no recording open the control still chooses a species and shows its text", async ({
    page,
  }) => {
    await page.goto("/");
    await expect(page.locator(".bat-book-switch")).toBeVisible({ timeout: 30_000 });
    await switchValue(page).click();
    await page.locator(".bb-search").fill("myotis myotis");
    await page.locator(".bb-row", { hasText: "Greater Mouse-eared Bat" }).first().click();
    await expect(page.locator(".bat-book-panel .species-name")).toHaveText("Greater Mouse-eared Bat");
  });

  test("with a long list the region row stays in view and the lists scroll", async ({ page }) => {
    await page.goto("/");
    await expect(page.locator(".bat-book-switch")).toBeVisible({ timeout: 30_000 });
    await switchValue(page).click();
    await menu(page).locator(".bb-row.bb-action", { hasText: "Region:" }).click();
    await page.locator(".bat-book-region-opt", { hasText: "South America" }).first().click();
    const m = menu(page);
    await expect(m.locator(".bb-heading", { hasText: "Common bats in South America" })).toBeVisible();
    await m.locator(".bb-more").click();
    const lists = m.locator(".bb-lists");
    expect(await lists.evaluate((el) => el.scrollHeight > el.clientHeight + 100)).toBe(true);
    // The search box and the region row are inside the menu and on top.
    for (const sel of [".bb-search", ".bb-row.bb-action"]) {
      const onTop = await m.locator(sel).last().evaluate((el) => {
        const r = el.getBoundingClientRect();
        const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
        return r.bottom <= window.innerHeight && !!hit && el.contains(hit);
      });
      expect(onTop, sel).toBe(true);
    }
    await m.locator(".bb-row.bb-action", { hasText: "Region: South America" }).click();
    await expect(page.locator(".bat-book-region-opt").first()).toBeVisible();
  });

  test("the lane is 48 px wide until one call needs more, at four zoom levels", async ({ page }) => {
    await openGreaterMyotis(page);
    await switchTop(page).click();
    const lane = page.locator(".species-lane");
    await expect(lane).toBeVisible();
    const canvasW = (await page.locator(".spectrogram-container .chart-stage > canvas").first().boundingBox())!.width;

    // The whole file (3 s) in view, as it opens.
    await expect.poll(async () => (await laneWidths(page)).width).toBe(LANE_MIN);
    // Zoomed all the way out.
    for (let i = 0; i < 60; i++) await ctrlWheel(page, false);
    await expect.poll(async () => (await laneWidths(page)).width).toBe(LANE_MIN);
    // Half a second in view.
    await zoomTo(page, canvasW / 0.5);
    await expect.poll(async () => (await laneWidths(page)).width).toBe(LANE_MIN);
    // One call fills a quarter of the view: the lane grows with the call, up
    // to a quarter of the width.
    await zoomTo(page, canvasW / 4 / (CALL_MS / 1000));
    await expect
      .poll(async () => {
        const w = await laneWidths(page);
        return w.width - w.expected;
      })
      .toBe(0);
    expect((await laneWidths(page)).width).toBeGreaterThan(LANE_MIN);

    // The name stays off the drawn call.
    const band = span(await lane.getAttribute("data-band"));
    const label = span(await lane.getAttribute("data-label"));
    if (label && band) {
      expect(label[1] <= band[0] || label[0] >= band[1], `${label} clear of ${band}`).toBe(true);
    }
  });

  test("the lane keeps its width during a wheel zoom and changes once it stops", async ({ page }) => {
    await openGreaterMyotis(page);
    await switchTop(page).click();
    await expect(page.locator(".species-lane")).toBeVisible();
    const canvasW = (await page.locator(".spectrogram-container .chart-stage > canvas").first().boundingBox())!.width;
    await zoomTo(page, canvasW / 0.5);
    await expect.poll(async () => (await laneWidths(page)).width).toBe(LANE_MIN);
    const before = await laneWidths(page);

    // 25 steps, 50 ms apart: about 11 times closer, where one call needs
    // more than 48 px. Neither the lane nor the spectrogram's left edge moves
    // until the zoom has been still for 250 ms. The steps run in the page and
    // are timed there: on a busy computer they can be further apart than that,
    // and the lane may then change during the zoom.
    const steps = await page.evaluate(async () => {
      const canvas = document.querySelector(".main-view .chart-stage > canvas")!;
      const lane = document.querySelector(".species-lane")!;
      const steps: { width: number; canvasX: number; ms: number }[] = [];
      let wheel = performance.now();
      // The last step only waits.
      for (let i = 0; i <= 25; i++) {
        const before = wheel;
        if (i < 25) {
          const r = canvas.getBoundingClientRect();
          wheel = performance.now();
          canvas.dispatchEvent(
            new WheelEvent("wheel", {
              deltaY: -100,
              ctrlKey: true,
              bubbles: true,
              cancelable: true,
              clientX: r.left + r.width / 2,
              clientY: r.top + r.height / 2,
            }),
          );
        }
        await new Promise((done) => setTimeout(done, 50));
        steps.push({
          width: lane.getBoundingClientRect().width,
          canvasX: canvas.getBoundingClientRect().x,
          ms: Math.max(wheel - before, performance.now() - wheel),
        });
      }
      return steps;
    });
    const late = steps.findIndex((s) => s.ms >= 250);
    for (const [i, now] of steps.slice(0, late < 0 ? undefined : late).entries()) {
      expect(now.width, `step ${i}`).toBe(LANE_MIN);
      expect(now.canvasX, `step ${i}`).toBe(before.canvasX);
    }
    await expect
      .poll(async () => {
        const w = await laneWidths(page);
        return w.width > LANE_MIN && w.width === w.expected;
      })
      .toBe(true);
  });

  test("the View bar stays clickable while the pointer rests on the spectrogram's left edge", async ({
    page,
  }) => {
    await openGreaterMyotis(page);
    const canvas = (await page.locator(".spectrogram-container .chart-stage > canvas").first().boundingBox())!;
    // The frequency label strip at the spectrogram's left edge.
    await page.mouse.move(canvas.x + 10, canvas.y + canvas.height / 2);
    const before = await switchTop(page).getAttribute("aria-checked");
    await switchTop(page).click({ timeout: 5_000 });
    await expect(switchTop(page)).not.toHaveAttribute("aria-checked", before!);
  });
});

test.describe("Bat book on a phone", () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true });

  test("Choose species in the sidebar opens the menu in front of it", async ({ page }) => {
    await openGreaterMyotis(page);
    await page.locator("button.toolbar-sidebar-tab-right").tap();
    await page.locator(".right-sidebar .sidebar-tab-dropdown").tap();
    await page.locator(".sidebar-tab-option", { hasText: /^Bat book$/ }).tap();
    await page.getByRole("button", { name: "Choose species" }).first().tap();
    await page.locator(".bb-row", { hasText: "Greater Mouse-eared Bat" }).first().tap({ timeout: 5_000 });
    await expect(page.locator(".species-float")).toBeVisible();
  });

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

  test("the floating drawing has one call", async ({ page }) => {
    await openGreaterMyotis(page);
    await switchTop(page).tap();
    const float = page.locator(".species-float");
    await expect(float).toBeVisible();
    // One 6 ms call and 12 px either side, at least 36 px.
    const pps = await pxPerSecond(page);
    const expected = Math.max(36, (CALL_MS / 1000) * pps + 2 * PAD);
    expect((await float.boundingBox())!.width).toBeCloseTo(expected, 0);
  });

  test("the species menu opens without the on-screen keyboard and fits the screen", async ({ page }) => {
    await openGreaterMyotis(page);
    await switchValue(page).tap();
    const m = menu(page);
    await expect(m).toBeVisible();
    await page.waitForTimeout(300);
    // The search box doesn't take the focus on a touch screen.
    await expect(page.locator(".bb-search")).not.toBeFocused();
    const box = (await page.locator(".layer-panel:has(.bb-menu)").boundingBox())!;
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(375);
    expect(box.y + box.height).toBeLessThanOrEqual(812);
    // Typing still searches.
    await page.locator(".bb-search").tap();
    await page.keyboard.type("noctule");
    await expect(m.locator(".bb-heading")).toHaveCount(0);
    await expect(m.locator(".bb-row", { hasText: "Noctule" }).first()).toBeVisible();
  });
});
