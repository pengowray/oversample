import { test, expect, Page, Route } from "@playwright/test";

/**
 * Find recordings dialog against a stubbed `/search/*` server: the Soundscapes and All
 * recordings rows, lists that load their next page as they scroll, sorting by column
 * heading, the two quality orders of the Quality heading, the sample-rate and Source
 * filters, older servers that take neither `sort` nor `min_smp`, or no `sources`, a
 * server that cannot be reached, and Random species and Random recording.
 */

type Seen = { species: URL[]; recordings: URL[]; facets: URL[] };

const SPECIES_TOTAL = 250;
const RECORDINGS_TOTAL = 120;

function json(route: Route, body: unknown, status = 200) {
  return route.fulfill({
    status,
    contentType: "application/json",
    headers: { "Access-Control-Allow-Origin": "*" },
    body: JSON.stringify(body),
  });
}

function species(i: number) {
  return {
    key: `b:Genus${i} sp${i}`,
    gen: `Genus${i}`,
    sp: `sp${i}`,
    rank: 0,
    grp: "bats",
    en: `Test Bat ${i}`,
    n: 1000 - i,
    sources: { xc: 1000 - i },
  };
}

function recording(i: number) {
  return {
    id: `xc:${100000 + i}`,
    source: "xc",
    gen: "Myotis",
    sp: "daubentonii",
    en: "Daubenton's Bat",
    cc: "GB",
    country: "United Kingdom",
    place: `Pond ${i}`,
    smp: 384000,
    len_s: 10 + i,
    date: "2024-06-01",
    recordist: "A Recordist",
    licence: "//creativecommons.org/licenses/by-nc-sa/4.0/",
    quality: "A",
    page_url: `https://xeno-canto.org/${100000 + i}`,
    audio_url: "",
    audio_via: "xc",
  };
}

/** A silent mono 16-bit WAV, for the preview's audio element. */
function silentWav(seconds: number, rate = 8000): Buffer {
  const bytes = seconds * rate * 2;
  const b = Buffer.alloc(44 + bytes);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + bytes, 4);
  b.write("WAVE", 8);
  b.write("fmt ", 12);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(rate, 24);
  b.writeUInt32LE(rate * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(bytes, 40);
  return b;
}

/** A mono 16-bit WAV with 5 ms bursts of a `hz` tone every 100 ms, silent between:
 *  bat-like calls for the ultrasonic preview. */
function burstWav(seconds: number, rate: number, hz: number): Buffer {
  const n = Math.floor(seconds * rate);
  const b = Buffer.alloc(44 + n * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n * 2, 4);
  b.write("WAVE", 8);
  b.write("fmt ", 12);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(rate, 24);
  b.writeUInt32LE(rate * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) {
    const t = i / rate;
    const v = t % 0.1 < 0.005 ? 0.5 * Math.sin(2 * Math.PI * hz * t) : 0;
    b.writeInt16LE(Math.round(v * 32767), 44 + i * 2);
  }
  return b;
}

/** Serves `items` as the recordings list, the details of each Xeno-canto recording,
 *  and `audio` for every file; returns the audio URLs asked for. */
async function stubUltrasonic(page: Page, items: object[], audio: Buffer): Promise<string[]> {
  await page.route("**/search/recordings**", (route) =>
    json(route, {
      total: items.length,
      total_exact: true,
      by_source: { xc: items.length },
      cursor: null,
      truncated: false,
      items,
      status: { xc: "ready" },
    }),
  );
  await page.route("**/xc/recording/*", (route) => {
    const id = route.request().url().split("/").pop()!;
    return json(route, {
      id,
      gen: "Myotis",
      sp: "daubentonii",
      en: "Daubenton's Bat",
      file: `https://xeno-canto.org/${id}/download`,
      "file-name": `XC${id}.wav`,
      smp: "384000",
      length: "0:02",
    });
  });
  const asked: string[] = [];
  await page.route("**/xc/audio/**", (route) => {
    asked.push(route.request().url());
    return serveAudio(route, audio);
  });
  return asked;
}

/** The Find recordings preview fields of the test hook. */
async function findPreview(page: Page) {
  return page.evaluate(() => (window as any).__oversample_test().findPreview);
}

/** Answers an audio request with `body`, honouring a Range header so the audio
 *  element can seek, as real file servers do. */
function serveAudio(route: Route, body: Buffer, contentType = "audio/wav") {
  const range = route.request().headers()["range"];
  const headers: Record<string, string> = {
    "Access-Control-Allow-Origin": "*",
    "Accept-Ranges": "bytes",
  };
  const m = range?.match(/bytes=(\d+)-(\d*)/);
  if (!m) return route.fulfill({ status: 200, contentType, headers, body });
  const start = Number(m[1]);
  const end = m[2] ? Math.min(Number(m[2]), body.length - 1) : body.length - 1;
  headers["Content-Range"] = `bytes ${start}-${end}/${body.length}`;
  return route.fulfill({ status: 206, contentType, headers, body: body.subarray(start, end + 1) });
}

/**
 * Serves species in pages of 100 and recordings in pages of 50 (cursors are offsets).
 * `modern` servers list `rates` in their facets; `sources` servers also list `sorts`
 * with `source_grade`, take the `sources` filter and have three sources;
 * `failSecondRecordingsPage` fails the first request for the second page of recordings.
 */
async function stubSearch(
  page: Page,
  opts: { modern: boolean; sources?: boolean; failSecondRecordingsPage?: boolean },
): Promise<Seen> {
  const seen: Seen = { species: [], recordings: [], facets: [] };
  let failed = false;
  await page.route("**/search/**", (route) => {
    const url = new URL(route.request().url());
    const path = url.pathname;
    if (!opts.modern && (url.searchParams.has("sort") || url.searchParams.has("min_smp"))) {
      return json(route, { error: "Unknown parameter" }, 400);
    }
    if (
      !opts.sources &&
      (url.searchParams.has("sources") || url.searchParams.get("sort") === "source_grade")
    ) {
      return json(route, { error: "Unknown parameter" }, 400);
    }
    if (path.endsWith("/search/facets")) {
      seen.facets.push(url);
      return json(route, {
        groups: [{ grp: "bats", n: 5000, species: SPECIES_TOTAL }],
        // Near a point the server counts only the countries round it.
        countries: [
          { cc: "AU", name: "Australia", n: 41200, species: 90 },
          { cc: "GB", name: "United Kingdom", n: 5000, species: SPECIES_TOTAL },
        ].filter((c) => !url.searchParams.has("near") || c.cc === "GB"),
        sources: opts.sources
          ? [
              { source: "inat", n: 1200 },
              { source: "rbins", n: 40 },
              { source: "xc", n: 5000 },
            ]
          : [{ source: "xc", n: 5000 }],
        ...(opts.sources
          ? {
              sorts: [
                "best",
                "source_grade",
                "nearest",
                "newest",
                "oldest",
                "longest",
                "shortest",
                "rate_high",
                "rate_low",
              ],
            }
          : {}),
        ...(opts.modern
          ? {
              rates: [
                { min_smp: 96000, n: 4000, species: 200 },
                { min_smp: 192000, n: 3500, species: 180 },
              ],
            }
          : {}),
        status: { xc: "ready" },
      });
    }
    if (path.endsWith("/search/species")) {
      seen.species.push(url);
      const offset = Number(url.searchParams.get("cursor") ?? 0);
      const end = Math.min(offset + 100, SPECIES_TOTAL);
      const list = [];
      for (let i = offset; i < end; i++) list.push(species(i));
      return json(route, {
        total: SPECIES_TOTAL,
        cursor: end < SPECIES_TOTAL ? String(end) : null,
        species: list,
        status: { xc: "ready" },
        approx: false,
      });
    }
    if (path.endsWith("/search/recordings")) {
      seen.recordings.push(url);
      const offset = Number(url.searchParams.get("cursor") ?? 0);
      if (opts.failSecondRecordingsPage && offset === 50 && !failed) {
        failed = true;
        return json(route, { error: "The server is busy." }, 500);
      }
      const end = Math.min(offset + 50, RECORDINGS_TOTAL);
      const items = [];
      for (let i = offset; i < end; i++) items.push(recording(i));
      return json(route, {
        total: RECORDINGS_TOTAL,
        total_exact: true,
        by_source: { xc: RECORDINGS_TOTAL },
        cursor: end < RECORDINGS_TOTAL ? String(end) : null,
        truncated: false,
        items,
        status: { xc: "ready" },
        ...(url.searchParams.has("min_smp") ? { no_rate: { inat: 4 } } : {}),
      });
    }
    return json(route, { error: "not stubbed" }, 404);
  });
  return seen;
}

/** The filter row's menus. */
function menus(page: Page) {
  return {
    where: page.locator("select.find-where-select"),
    within: page.locator("select.find-within-select"),
    star: page.locator(".find-where-group .find-star"),
  };
}

async function openDialog(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  const open = page.locator("button.add-files-btn", { hasText: "Recordings library" });
  await expect(open).toBeVisible({ timeout: 15_000 });
  await open.click();
  await expect(page.locator(".find-modal")).toBeVisible();
}

/** Scrolls a pane to its end. The scroll event is sent too, since a page in a hidden
 *  window gets none for a scroll made by script. */
async function scrollToEnd(page: Page, pane: string) {
  await page.locator(pane).evaluate((el) => {
    el.scrollTop = el.scrollHeight;
    el.dispatchEvent(new Event("scroll"));
  });
}

test.describe("Find recordings", () => {
  test("Soundscapes comes first, All recordings is selected on open", async ({ page }) => {
    const seen = await stubSearch(page, { modern: true });
    await openDialog(page);
    const fixed = page.locator(".find-species .find-fixed-row");
    await expect(fixed).toHaveCount(2);
    await expect(fixed.nth(0)).toHaveText("Soundscapes");
    await expect(fixed.nth(1)).toContainText("All recordings");
    await expect(fixed.nth(1)).toHaveClass(/selected/);
    await expect(page.locator(".find-detail-head h3")).toHaveText("All recordings");
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    expect(seen.recordings.at(-1)?.searchParams.has("species")).toBe(false);

    await fixed.nth(0).click();
    await expect
      .poll(() => seen.recordings.at(-1)?.searchParams.get("species"))
      .toBe("b:Sonus naturalis");
    await expect(fixed.nth(0)).toHaveClass(/selected/);
    await expect(page.locator(".find-detail-head h3")).toHaveText("Soundscapes");
    await expect(page.locator(".find-detail-head")).toContainText("120 recordings");
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    // One species (none), so no species column.
    await expect(page.locator(".find-rec-row.with-species")).toHaveCount(0);

    // The next page and the filters keep the species key.
    await scrollToEnd(page, ".find-detail");
    await expect(page.locator(".find-rec-row")).toHaveCount(100);
    expect(seen.recordings.at(-1)?.searchParams.get("species")).toBe("b:Sonus naturalis");
    await menus(page).where.selectOption("GB");
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("country")).toBe("GB");
    expect(seen.recordings.at(-1)?.searchParams.get("species")).toBe("b:Sonus naturalis");
  });

  test("search server unreachable: the notice replaces the lists", async ({ page }) => {
    await page.route("**/search/**", (route) => route.abort("connectionrefused"));
    await openDialog(page);
    const notice = page.locator(".find-species .find-notice");
    await expect(notice).toContainText("Species search is unavailable");
    await expect(notice.locator("button", { hasText: "Try again" })).toBeVisible();
    await expect(page.locator(".find-fixed-row")).toHaveCount(0);
    // No "0 recordings" or "No recordings match" for a list that never arrived.
    await expect(page.locator(".find-detail-head")).toHaveCount(0);
    await expect(page.locator(".find-empty")).toHaveCount(0);
  });

  test("species list loads the next page as it scrolls, with a count at the end", async ({
    page,
  }) => {
    const seen = await stubSearch(page, { modern: true });
    await openDialog(page);
    const rows = page.locator(".find-species .find-species-row:not(.find-fixed-row)");
    const end = page.locator(".find-species .find-list-end");
    await expect(rows).toHaveCount(100);
    await expect(end).toContainText("100 of 250 species");

    await scrollToEnd(page, ".find-species");
    await expect(rows).toHaveCount(200);
    await expect(end).toContainText("200 of 250 species");
    await scrollToEnd(page, ".find-species");
    await expect(rows).toHaveCount(250);
    await expect(end).toHaveText("250 species");
    expect(seen.species.map((u) => u.searchParams.get("cursor"))).toEqual([null, "100", "200"]);
    await expect(page.locator(".find-more")).toHaveCount(0);
  });

  test("species sort by name, recordings sort by column heading", async ({ page }) => {
    const seen = await stubSearch(page, { modern: true });
    await openDialog(page);
    await expect(page.locator(".find-species-row:not(.find-fixed-row)")).toHaveCount(100);

    await page.locator(".find-list-head .find-sort", { hasText: "Species" }).click();
    await expect.poll(() => seen.species.at(-1)?.searchParams.get("sort")).toBe("name");
    // Sorted by scientific name, rows lead with it.
    await expect(page.locator(".find-species-row:not(.find-fixed-row) .find-sp-name i").first()).toHaveText(
      "Genus0 sp0",
    );

    await page.locator(".find-fixed-row", { hasText: "All recordings" }).click();
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    expect(seen.recordings.at(-1)?.searchParams.has("sort")).toBe(false);
    const quality = page.locator(".find-rec-head .find-sort", { hasText: "Quality" });
    await expect(quality).toHaveClass(/active/);

    const date = page.locator(".find-rec-head .find-sort", { hasText: "Date" });
    await date.click();
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("sort")).toBe("newest");
    await expect(date).toHaveClass(/active/);
    await date.click();
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("sort")).toBe("oldest");

    // The next page keeps the order.
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    await scrollToEnd(page, ".find-detail");
    await expect(page.locator(".find-rec-row")).toHaveCount(100);
    const last = seen.recordings.at(-1)!;
    expect(last.searchParams.get("cursor")).toBe("50");
    expect(last.searchParams.get("sort")).toBe("oldest");
  });

  test("sample-rate filter is sent with every request and notes what it left out", async ({
    page,
  }) => {
    const seen = await stubSearch(page, { modern: true });
    await openDialog(page);
    const rate = page.locator("label", { hasText: "Sample rate" }).locator("select");
    await expect(rate).toBeVisible();
    await expect(rate.locator("option")).toHaveText([
      "Any",
      "96 kHz or more (4,000)",
      "192 kHz or more (3,500)",
    ]);
    await page.locator(".find-fixed-row", { hasText: "All recordings" }).click();
    await expect(page.locator(".find-rec-row")).toHaveCount(50);

    await rate.selectOption("96000");
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("min_smp")).toBe("96000");
    await expect.poll(() => seen.species.at(-1)?.searchParams.get("min_smp")).toBe("96000");
    await expect.poll(() => seen.facets.at(-1)?.searchParams.get("min_smp")).toBe("96000");
    await expect(page.locator(".find-detail-head")).toContainText("at 96 kHz or more");
    await expect(page.locator(".find-detail-head")).toContainText(
      "Left out: 4 recordings with an unknown sample rate (iNaturalist).",
    );
  });

  test("a failed page offers Try again", async ({ page }) => {
    await stubSearch(page, { modern: true, failSecondRecordingsPage: true });
    await openDialog(page);
    await page.locator(".find-fixed-row", { hasText: "All recordings" }).click();
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    await scrollToEnd(page, ".find-detail");
    const end = page.locator(".find-detail .find-list-end");
    await expect(end).toContainText("Couldn't load more");
    await expect(end).toContainText("50 of 120 recordings");
    await end.locator("button", { hasText: "Try again" }).click();
    await expect(page.locator(".find-rec-row")).toHaveCount(100);
    await expect(end).not.toContainText("Couldn't load more");
  });

  test("near me: refused location lists recordings again", async ({ page }) => {
    await stubSearch(page, { modern: true });
    await openDialog(page);
    await page.locator(".find-fixed-row", { hasText: "All recordings" }).click();
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    await menus(page).where.selectOption("me");
    await expect(page.locator(".xc-error")).toContainText("Location access denied");
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    await expect(page.locator(".find-detail .xc-loading")).toHaveCount(0);
  });

  test("near me: distance sorts first, other sorts keep the point", async ({ page, context }) => {
    await context.grantPermissions(["geolocation"]);
    await context.setGeolocation({ latitude: 51.5, longitude: -0.12 });
    const seen = await stubSearch(page, { modern: true });
    await openDialog(page);
    await page.locator(".find-fixed-row", { hasText: "All recordings" }).click();
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    await menus(page).where.selectOption("me");
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("near")).toBe("51.5,-0.1");
    expect(seen.recordings.at(-1)?.searchParams.has("sort")).toBe(false);
    const distance = page.locator(".find-rec-head .find-sort", { hasText: "Distance" });
    await expect(distance).toHaveClass(/active/);
    // Distance is a column of its own: every row has its cell, before the place.
    await expect(page.locator(".find-rec-row.with-dist .find-rec-dist")).toHaveCount(50);
    const [dist, place] = await Promise.all([
      page.locator(".find-rec-row .find-rec-dist").first().boundingBox(),
      page.locator(".find-rec-row .find-rec-place").first().boundingBox(),
    ]);
    expect(dist!.x + dist!.width).toBeLessThanOrEqual(place!.x);
    await page.locator(".find-rec-head .find-sort", { hasText: "Quality" }).click();
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("sort")).toBe("best");
    expect(seen.recordings.at(-1)?.searchParams.get("near")).toBe("51.5,-0.1");
    await distance.click();
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.has("sort")).toBe(false);
  });

  test("near me within the whole country sends country and no point", async ({
    page,
    context,
  }) => {
    await context.grantPermissions(["geolocation"]);
    // Sydney.
    await context.setGeolocation({ latitude: -33.87, longitude: 151.21 });
    const seen = await stubSearch(page, { modern: true });
    await openDialog(page);
    await page.locator(".find-fixed-row", { hasText: "All recordings" }).click();
    await menus(page).where.selectOption("me");
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("near")).toBe("-33.9,151.2");
    const within = menus(page).within;
    await expect(within.locator('option[value="country"]')).toHaveText("Australia");
    await within.selectOption("country");
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("country")).toBe("AU");
    for (const list of [seen.recordings, seen.species, seen.facets]) {
      expect(list.at(-1)?.searchParams.has("near")).toBe(false);
      expect(list.at(-1)?.searchParams.has("km")).toBe(false);
      expect(list.at(-1)?.searchParams.get("country")).toBe("AU");
    }
    // Where stays on the point, with no star: the country is the point's.
    await expect(menus(page).where).toHaveValue("me");
    await expect(menus(page).star).toHaveCount(0);
    // No distances: the Distance heading and the nearest-first order are gone.
    await expect(page.locator(".find-rec-head .find-sort", { hasText: "Distance" })).toHaveCount(0);
    await expect(page.locator(".find-detail-head")).toContainText("in Australia");
    // A distance again: the point is sent, and no country.
    await within.selectOption("100");
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("near")).toBe("-33.9,151.2");
    expect(seen.recordings.at(-1)?.searchParams.has("country")).toBe(false);
    await expect(menus(page).where).toHaveValue("me");
  });

  test("a point chosen on the map is sent; Escape closes only the map", async ({ page }) => {
    const errors: string[] = [];
    page.on("console", (m) => {
      if (m.type() === "error") errors.push(m.text());
    });
    page.on("pageerror", (e) => errors.push(String(e)));
    const leaflet: number[] = [];
    page.on("response", (r) => {
      if (r.url().includes("leaflet-1.9.4")) leaflet.push(r.status());
    });
    const seen = await stubSearch(page, { modern: true });
    await openDialog(page);
    await page.locator(".find-fixed-row", { hasText: "All recordings" }).click();
    const near = menus(page).where;
    const dialog = page.locator(".map-pick-dialog");

    // Opened and cancelled twice, by Escape and by Cancel: the Where menu goes back to
    // Anywhere and the Find recordings dialog stays open.
    for (const close of ["Escape", "Cancel"]) {
      await near.selectOption("choose");
      await expect(dialog).toBeVisible();
      await expect(dialog.locator(".leaflet-container")).toBeVisible({ timeout: 15_000 });
      if (close === "Escape") await page.keyboard.press("Escape");
      else await dialog.locator("button", { hasText: "Cancel" }).click();
      await expect(dialog).toHaveCount(0);
      await expect(page.locator(".find-modal")).toBeVisible();
      await expect(near).toHaveValue("");
    }

    await near.selectOption("choose");
    const map = dialog.locator(".map-pick-map");
    await expect(dialog.locator(".leaflet-container")).toBeVisible({ timeout: 15_000 });
    const box = (await map.boundingBox())!;
    await page.mouse.click(box.x + box.width * 0.55, box.y + box.height * 0.4);
    const line = dialog.locator(".map-pick-point");
    await expect(line).toHaveClass(/chosen/);
    // "France · 48.9° N, 2.4° E · within 100 km" gives "48.9,2.4".
    const m = (await line.textContent())!.match(/([\d.]+)°\s([NS]),\s([\d.]+)°\s([EW])/)!;
    const lat = (m[2] === "S" ? "-" : "") + m[1];
    const lon = (m[4] === "W" ? "-" : "") + m[3];
    const want = `${Number(lat).toFixed(1)},${Number(lon).toFixed(1)}`;
    await dialog.locator("button", { hasText: "Use this location" }).click();
    await expect(dialog).toHaveCount(0);
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("near")).toBe(want);
    await expect(near).toHaveValue("map");
    await expect(near.locator('option[value="map"]')).toContainText(`${m[1]}°`);
    await expect(page.locator(".find-detail-head")).toContainText(`within 100 km of ${m[1]}°`);

    // The point's country is the entry after the point. Choosing it searches the
    // whole country, and the point stays in the menu.
    const pointCountry = near.locator('option[value="map"] + option');
    await expect(pointCountry).toHaveClass(/find-where-point-country/);
    const cc = (await pointCountry.getAttribute("value"))!;
    expect(cc).toMatch(/^[A-Z]{2}$/);
    await near.selectOption({ value: cc });
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("country")).toBe(cc);
    expect(seen.recordings.at(-1)?.searchParams.has("near")).toBe(false);
    await expect(near).toHaveValue(cc);
    await expect(near.locator('option[value="map"]')).toHaveCount(1);
    await near.selectOption("map");
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("near")).toBe(want);

    expect(leaflet.length).toBeGreaterThan(0);
    expect(leaflet.every((s) => s === 200 || s === 304)).toBe(true);
    expect(errors.filter((e) => /closure|dropped|panicked/i.test(e))).toEqual([]);
  });

  test("a starred species is listed under Favourite species, also after a reload", async ({
    page,
  }) => {
    const seen = await stubSearch(page, { modern: true });
    await openDialog(page);
    const species = page.locator(".find-species");
    await species
      .locator(".find-species-row")
      .filter({ has: page.locator(".find-sp-name", { hasText: /^Test Bat 3$/ }) })
      .click();
    const star = page.locator(".find-detail-head .find-star");
    await expect(star).toHaveAttribute("aria-label", "Add to favourites");
    await star.click();
    await expect(star).toHaveAttribute("aria-label", "Remove from favourites");
    await expect(star).toHaveClass(/active/);

    // Closed and opened again, then after a reload: listed from storage, no count.
    for (const reload of [false, true]) {
      if (reload) await openDialog(page);
      else {
        await page.locator(".find-modal .modal-close").click();
        await page.locator("button.add-files-btn", { hasText: "Recordings library" }).click();
      }
      await expect(species.locator(".find-list-subhead", { hasText: "Favourite species" })).toBeVisible();
      const fav = species
        .locator(".find-list-subhead", { hasText: "Favourite species" })
        .locator("xpath=following-sibling::*[1]");
      await expect(fav).toContainText("Test Bat 3");
      await expect(fav.locator(".find-sp-count")).toHaveCount(0);
    }
    await species.locator(".find-list-subhead", { hasText: "Favourite species" })
      .locator("xpath=following-sibling::*[1]").click();
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("species")).toBe("b:Genus3 sp3");
    await expect(page.locator(".find-detail-head h3")).toContainText("Test Bat 3");

    // Unstarred from the heading: the section goes.
    await page.locator(".find-detail-head .find-star").click();
    await expect(species.locator(".find-list-subhead", { hasText: "Favourite species" })).toHaveCount(0);
  });

  test("a species with no common name shows its scientific name, then its kind", async ({
    page,
  }) => {
    await stubSearch(page, { modern: true });
    const cycad = {
      key: "b:Cycas revoluta",
      gen: "Cycas",
      sp: "revoluta",
      rank: 0,
      grp: "plants",
      en: "",
      kind: "cycad",
      n: 3,
      sources: { inat: 3 },
    };
    const hopper = {
      ...cycad,
      key: "b:Chorthippus biguttulus",
      gen: "Chorthippus",
      sp: "biguttulus",
      grp: "grasshoppers",
      kind: "grasshopper",
    };
    // Registered after stubSearch, so they answer first.
    await page.route("**/search/species**", (route) =>
      json(route, {
        total: 3,
        cursor: null,
        species: [species(0), cycad, hopper],
        status: { xc: "ready" },
        approx: false,
      }),
    );
    await page.route("**/search/recordings**", (route) =>
      json(route, {
        total: 2,
        total_exact: true,
        by_source: { xc: 1, inat: 1 },
        cursor: null,
        truncated: false,
        items: [
          { ...recording(0), kind: "bat" },
          { ...recording(1), id: "inat:9/0", source: "inat", gen: "Cycas", sp: "revoluta", en: "", kind: "cycad" },
        ],
        status: { xc: "ready" },
      }),
    );
    await openDialog(page);
    const rows = page.locator(".find-species .find-species-row:not(.find-fixed-row)");
    await expect(rows).toHaveCount(3);
    // A common name: the kind is not shown.
    await expect(rows.nth(0).locator(".find-sp-name")).toHaveText("Test Bat 0");
    await expect(rows.nth(0).locator(".find-sp-sci")).toHaveText("Genus0 sp0 · Bats");
    await expect(rows.nth(1).locator(".find-sp-name i")).toHaveText("Cycas revoluta");
    await expect(rows.nth(1).locator(".find-sp-sci")).toHaveText("cycad · Plants");
    // The group repeats the kind, so the kind is shown alone.
    await expect(rows.nth(2).locator(".find-sp-sci")).toHaveText("grasshopper");

    // All recordings: the species column.
    const cells = page.locator(".find-rec-row .find-rec-species");
    await expect(cells.nth(0)).toHaveText("Daubenton's Bat");
    await expect(cells.nth(1).locator("i")).toHaveText("Cycas revoluta");
    await expect(cells.nth(1).locator(".find-rec-kind")).toHaveText("cycad");

    // Sorted by scientific name: the same second line.
    await page.locator(".find-list-head .find-sort", { hasText: "Species" }).click();
    await expect(rows.nth(1).locator(".find-sp-sci")).toHaveText("cycad · Plants");
    await expect(rows.nth(0).locator(".find-sp-sci")).toHaveText("Test Bat 0 · Bats");

    // The heading, and the favourite drawn from storage.
    await rows.nth(1).click();
    await expect(page.locator(".find-detail-head h3 i")).toHaveText("Cycas revoluta");
    await expect(page.locator(".find-detail-kind")).toHaveText("cycad");
    await page.locator(".find-detail-head .find-star").click();
    const stored = await page.evaluate(() => localStorage.getItem("oversample_find_saved"));
    expect(JSON.parse(stored!).species[0].kind).toBe("cycad");
    await page.locator(".find-save-search").click();
    await expect(page.locator(".find-saved-row")).toContainText("Cycas revoluta (cycad)");
    await openDialog(page);
    const fav = page
      .locator(".find-list-subhead", { hasText: "Favourite species" })
      .locator("xpath=following-sibling::*[1]");
    await expect(fav.locator(".find-sp-name i")).toHaveText("Cycas revoluta");
    await expect(fav.locator(".find-sp-sci")).toHaveText("cycad · Plants");
  });

  test("Where: a country, a point, and each replacing the other", async ({ page, context }) => {
    await context.grantPermissions(["geolocation"]);
    // Sydney.
    await context.setGeolocation({ latitude: -33.87, longitude: 151.21 });
    const seen = await stubSearch(page, { modern: true });
    await openDialog(page);
    const { where, within, star } = menus(page);
    await expect(where).toHaveValue("");
    await expect(within).toHaveCount(0);
    await expect(star).toHaveCount(0);
    await expect(where.locator('optgroup[label="All countries"] option')).toHaveText([
      "Australia (41,200)",
      "United Kingdom (5,000)",
    ]);

    // A country: sent, with its star and no "within".
    await where.selectOption("GB");
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("country")).toBe("GB");
    expect(seen.recordings.at(-1)?.searchParams.has("near")).toBe(false);
    await expect(star).toHaveCount(1);
    await expect(within).toHaveCount(0);

    // A point replaces the country; then a distance.
    await where.selectOption("me");
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("near")).toBe("-33.9,151.2");
    expect(seen.recordings.at(-1)?.searchParams.has("country")).toBe(false);
    await expect(star).toHaveCount(0);
    await within.selectOption("50");
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("km")).toBe("50");
    expect(seen.recordings.at(-1)?.searchParams.get("near")).toBe("-33.9,151.2");
    // With a point, the menu lists the countries as they are with no point, not
    // only the one round the point.
    await expect(where.locator('optgroup[label="All countries"] option')).toHaveText([
      "Australia (41,200)",
      "United Kingdom (5,000)",
    ]);
    // The group and sample-rate counts still come from a request with the point.
    expect(seen.facets.some((u) => u.searchParams.get("near") === "-33.9,151.2")).toBe(true);

    // A country replaces the point.
    await where.selectOption("AU");
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("country")).toBe("AU");
    expect(seen.recordings.at(-1)?.searchParams.has("near")).toBe(false);
    expect(seen.recordings.at(-1)?.searchParams.has("km")).toBe(false);
    await expect(where).toHaveValue("AU");
    await expect(within).toHaveCount(0);

    // Anywhere: neither.
    await where.selectOption("");
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.has("country")).toBe(false);
    expect(seen.recordings.at(-1)?.searchParams.has("near")).toBe(false);
    await expect(star).toHaveCount(0);
  });

  test("a starred country is listed first in the Where menu", async ({ page }) => {
    await stubSearch(page, { modern: true });
    await openDialog(page);
    const { where, star } = menus(page);
    await where.selectOption("GB");
    await expect(star).toHaveAttribute("title", "Add United Kingdom to favourites");
    await star.click();
    await expect(star).toHaveAttribute("title", "Remove United Kingdom from favourites");
    await expect(star).toHaveClass(/active/);
    const favs = where.locator('optgroup[label="Favourite countries"] option');
    await expect(favs).toHaveText(["United Kingdom (5,000)"]);
    // The full list stays as it was.
    await expect(where.locator('optgroup[label="All countries"] option')).toHaveText([
      "Australia (41,200)",
      "United Kingdom (5,000)",
    ]);
    await expect(where).toHaveValue("GB");
    const stored = await page.evaluate(() => localStorage.getItem("oversample_find_saved"));
    expect(JSON.parse(stored!).countries).toEqual(["GB"]);
    await star.click();
    await expect(where.locator('optgroup[label="Favourite countries"]')).toHaveCount(0);
    await expect(star).not.toHaveClass(/active/);
  });

  test("an older saved search with a country and a point keeps the point", async ({
    page,
    context,
  }) => {
    await context.grantPermissions(["geolocation"]);
    await context.setGeolocation({ latitude: 51.5, longitude: -0.12 });
    await page.addInitScript(() => {
      if (sessionStorage.getItem("seeded")) return;
      sessionStorage.setItem("seeded", "1");
      localStorage.setItem(
        "oversample_find_saved",
        JSON.stringify({
          v: 1,
          searches: [{ country: "AU", near: { mode: "me" }, km: 50, pick: { show: "all" } }],
        }),
      );
    });
    const seen = await stubSearch(page, { modern: true });
    await openDialog(page);
    const { where, within, star } = menus(page);
    const row = page.locator(".find-saved-row");
    await expect(row).toHaveText("Within 50 km of me");
    await row.click();
    await expect(where).toHaveValue("me");
    await expect(within).toHaveValue("50");
    await expect(star).toHaveCount(0);
    await expect
      .poll(() => {
        const u = seen.recordings.at(-1)?.searchParams;
        return [u?.get("near"), u?.get("km"), u?.has("country")];
      })
      .toEqual(["51.5,-0.1", "50", false]);
    await expect(row).toHaveClass(/selected/);
  });

  test("save a search, apply it, remove it", async ({ page }) => {
    const seen = await stubSearch(page, { modern: true });
    await openDialog(page);
    const rate = page.locator("label", { hasText: "Sample rate" }).locator("select");
    const group = page.locator("label", { hasText: "Group" }).locator("select");
    await group.selectOption("bats");
    await rate.selectOption("96000");
    const save = page.locator(".find-save-search");
    await expect(save).toHaveText("Save search");
    await save.click();
    await expect(save).toHaveText("Search saved");
    await expect(save).toBeDisabled();
    const saved = page.locator(".find-saved-item");
    await expect(saved).toHaveCount(1);
    await expect(saved.locator(".find-saved-row")).toHaveText("Bats \u00B7 96 kHz or more");
    await expect(saved.locator(".find-saved-row")).toHaveClass(/selected/);

    // Another search: the button saves again; the saved row applies the old one.
    await rate.selectOption("");
    await group.selectOption("");
    await expect(save).toBeEnabled();
    await expect(saved.locator(".find-saved-row")).not.toHaveClass(/selected/);
    await saved.locator(".find-saved-row").click();
    await expect(rate).toHaveValue("96000");
    await expect(group).toHaveValue("bats");
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("min_smp")).toBe("96000");
    expect(seen.recordings.at(-1)?.searchParams.get("group")).toBe("bats");
    await expect(save).toBeDisabled();

    await saved.locator(".find-saved-remove").click();
    await expect(saved).toHaveCount(0);
    await expect(page.locator(".find-list-subhead", { hasText: "Saved searches" })).toHaveCount(0);
    await expect(save).toBeEnabled();
  });

  test("saved searches with a point set the point, the distance or country, and the order", async ({
    page,
    context,
  }) => {
    await context.grantPermissions(["geolocation"]);
    // Sydney.
    await context.setGeolocation({ latitude: -33.87, longitude: 151.21 });
    await page.addInitScript(() => {
      if (sessionStorage.getItem("seeded")) return;
      sessionStorage.setItem("seeded", "1");
      localStorage.setItem(
        "oversample_find_saved",
        JSON.stringify({
          v: 1,
          searches: [
            { near: { mode: "map", lat: -33.9, lon: 151.2 }, whole_country: true, pick: { show: "all" } },
            { near: { mode: "me" }, km: 50, rec_sort: "newest", pick: { show: "all" } },
          ],
        }),
      );
    });
    const seen = await stubSearch(page, { modern: true });
    await openDialog(page);
    const { where: near, within, star } = menus(page);
    const rows = page.locator(".find-saved-row");
    await expect(rows).toHaveText(["Within Australia", "Within 50 km of me \u00B7 Newest first"]);

    // Menus changed by hand first, so their own choice has to give way.
    await near.selectOption("me");
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("near")).toBe("-33.9,151.2");
    await within.selectOption("250");

    await rows.nth(0).click();
    await expect(near).toHaveValue("map");
    await expect(within).toHaveValue("country");
    await expect(star).toHaveCount(0);
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("country")).toBe("AU");
    expect(seen.recordings.at(-1)?.searchParams.has("near")).toBe(false);
    await expect(rows.nth(0)).toHaveClass(/selected/);

    // The map opened and cancelled with a map point set: Where stays on the point.
    await near.selectOption("choose");
    await expect(page.locator(".map-pick-dialog")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.locator(".map-pick-dialog")).toHaveCount(0);
    await expect(near).toHaveValue("map");

    await rows.nth(1).click();
    await expect(near).toHaveValue("me");
    await expect(within).toHaveValue("50");
    await expect
      .poll(() => {
        const u = seen.recordings.at(-1)?.searchParams;
        return [u?.get("near"), u?.get("km"), u?.get("sort"), u?.has("country")];
      })
      .toEqual(["-33.9,151.2", "50", "newest", false]);
    await expect(rows.nth(1)).toHaveClass(/selected/);
  });

  test("a saved Near me search keeps no position", async ({ page, context }) => {
    await context.grantPermissions(["geolocation"]);
    await context.setGeolocation({ latitude: 51.5, longitude: -0.12 });
    const seen = await stubSearch(page, { modern: true });
    await openDialog(page);
    await menus(page).where.selectOption("me");
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("near")).toBe("51.5,-0.1");
    await page.locator(".find-save-search").click();
    await expect(page.locator(".find-saved-row")).toHaveText("Within 100 km of me");
    const stored = await page.evaluate(() => localStorage.getItem("oversample_find_saved"));
    const search = JSON.parse(stored!).searches[0];
    expect(search.near).toEqual({ mode: "me" });
    expect(stored).not.toContain("51.5");
    expect(stored).not.toContain("-0.1");
    expect(stored).not.toContain("GB");
  });

  test("an older server gets no sort or sample-rate parameters", async ({ page }) => {
    const seen = await stubSearch(page, { modern: false });
    await openDialog(page);
    await expect(page.locator(".find-species-row:not(.find-fixed-row)")).toHaveCount(100);
    await page.locator(".find-fixed-row", { hasText: "All recordings" }).click();
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    await expect(page.locator("label", { hasText: "Sample rate" })).toHaveCount(0);
    await expect(page.locator(".find-sort")).toHaveCount(0);
    await scrollToEnd(page, ".find-detail");
    await expect(page.locator(".find-rec-row")).toHaveCount(100);
    for (const u of [...seen.species, ...seen.recordings, ...seen.facets]) {
      expect(u.searchParams.has("sort")).toBe(false);
      expect(u.searchParams.has("min_smp")).toBe(false);
    }
    await expect(page.locator(".xc-error")).toHaveCount(0);
  });

  test("the Quality heading offers two quality orders", async ({ page }) => {
    const seen = await stubSearch(page, { modern: true, sources: true });
    await openDialog(page);
    await page.locator(".find-fixed-row", { hasText: "All recordings" }).click();
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    const quality = page.locator(".find-rec-head .find-quality-btn");
    await expect(quality).toHaveClass(/active/);

    await quality.click();
    const menu = page.locator(".find-quality-menu");
    await expect(menu.locator("[role=menuitemradio]")).toHaveText([
      "Adjusted gradesChecked for common issues",
      "By source, then grade",
    ]);
    await expect(menu.locator("[aria-checked=true]")).toHaveText(/Adjusted grades/);
    // The menu is drawn above the dialog: the point at its middle is in the menu.
    const onTop = await menu.evaluate((el) => {
      const r = el.getBoundingClientRect();
      const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      return !!hit && el.contains(hit);
    });
    expect(onTop).toBe(true);
    await menu.locator("[role=menuitemradio]", { hasText: "By source, then grade" }).click();
    await expect(menu).toHaveCount(0);
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("sort")).toBe("source_grade");
    await expect(quality).toHaveClass(/active/);
    // The Source heading is lit too, so the closed headings show this order.
    await expect(page.locator(".find-rec-head .find-head-sorted")).toHaveText(/Source/);

    // Another column, then the default order again (sent without `sort`).
    await page.locator(".find-rec-head .find-sort", { hasText: "Date" }).click();
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("sort")).toBe("newest");
    await expect(quality).not.toHaveClass(/active/);
    await expect(page.locator(".find-rec-head .find-head-sorted")).toHaveCount(0);
    await quality.click();
    await page.keyboard.press("Escape");
    await expect(menu).toHaveCount(0);
    await expect(page.locator(".find-modal")).toBeVisible();
    await quality.click();
    await menu.locator("[role=menuitemradio]", { hasText: "Adjusted grades" }).click();
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.has("sort")).toBe(false);
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
  });

  test("the Source filter is sent with every request and kept in a saved search", async ({
    page,
  }) => {
    const seen = await stubSearch(page, { modern: true, sources: true });
    await openDialog(page);
    await page.locator(".find-fixed-row", { hasText: "All recordings" }).click();
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    const button = page.locator(".find-source-select");
    await expect(button).toHaveText(/All sources/);

    await button.click();
    const menu = page.locator(".find-source-menu");
    await expect(menu.locator(".find-source-opt")).toHaveText([
      "All sources6,240",
      "Xeno-canto5,000",
      "iNaturalist1,200",
      "RBINS40",
      "Synths",
    ]);
    await expect(menu.locator("input:checked")).toHaveCount(5);
    await menu.locator(".find-source-opt", { hasText: "iNaturalist" }).click();
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("sources")).toBe("xc,rbins");
    await expect.poll(() => seen.species.at(-1)?.searchParams.get("sources")).toBe("xc,rbins");
    await expect.poll(() => seen.facets.at(-1)?.searchParams.get("sources")).toBe("xc,rbins");
    await expect(button).toHaveText(/3 of 4 sources/);
    await expect(page.locator(".find-detail-head")).toContainText("from Xeno-canto and RBINS");
    await expect(menu.locator("input:checked")).toHaveCount(3);
    await menu.locator(".find-source-opt", { hasText: "RBINS" }).click();
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("sources")).toBe("xc");
    await expect(button).toHaveText(/2 of 4 sources/);
    await menu.locator(".find-source-opt", { hasText: "Synths" }).click();
    await expect(button).toHaveText(/Xeno-canto/);
    await expect(page.locator(".find-detail-head")).toContainText("from Xeno-canto");
    // A press outside closes the list.
    await page.locator(".find-modal .modal-title").click();
    await expect(menu).toHaveCount(0);

    // Saved, set back to every source, applied again.
    await page.locator(".find-save-search").click();
    const saved = page.locator(".find-saved-row");
    await expect(saved).toHaveText("Xeno-canto");
    await button.click();
    await menu.locator(".find-source-opt", { hasText: "All sources" }).click();
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.has("sources")).toBe(false);
    await expect(button).toHaveText(/All sources/);
    await page.keyboard.press("Escape");
    await expect(menu).toHaveCount(0);
    await expect(page.locator(".find-modal")).toBeVisible();
    await saved.click();
    await expect.poll(() => seen.recordings.at(-1)?.searchParams.get("sources")).toBe("xc");
    // Xeno-canto and Synths, which All sources ticked and a saved search does not have.
    await expect(button).toHaveText(/2 of 4 sources/);
  });

  test("a server without the source-grade order gets no sources", async ({ page }) => {
    const seen = await stubSearch(page, { modern: true });
    await openDialog(page);
    await page.locator(".find-fixed-row", { hasText: "All recordings" }).click();
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    await expect(page.locator(".find-source-select")).toHaveCount(0);
    await expect(page.locator(".find-quality-btn")).toHaveCount(0);
    await expect(page.locator(".find-rec-head .find-sort", { hasText: "Quality" })).toHaveClass(
      /active/,
    );
    for (const u of [...seen.species, ...seen.recordings, ...seen.facets]) {
      expect(u.searchParams.has("sources")).toBe(false);
    }
    await expect(page.locator(".xc-error")).toHaveCount(0);
  });

  test("no recordings under a filter: Clear filters lists them again", async ({ page }) => {
    await stubSearch(page, { modern: true });
    // Registered after stubSearch, so it answers first: nothing at a set sample rate.
    await page.route("**/search/recordings**", (route) => {
      if (!new URL(route.request().url()).searchParams.has("min_smp")) return route.fallback();
      return json(route, {
        total: 0,
        total_exact: true,
        by_source: {},
        cursor: null,
        truncated: false,
        items: [],
        status: { xc: "ready" },
      });
    });
    await openDialog(page);
    const rate = page.locator("label", { hasText: "Sample rate" }).locator("select");
    await page.locator(".find-fixed-row", { hasText: "All recordings" }).click();
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    await rate.selectOption("96000");
    await expect(page.locator(".find-empty")).toContainText("No recordings match the filters above.");
    await page.locator(".find-empty button", { hasText: "Clear filters" }).click();
    await expect(rate).toHaveValue("");
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    await expect(page.locator(".find-empty")).toHaveCount(0);
  });

  test("preview streams audible recordings", async ({ page }) => {
    await stubSearch(page, { modern: true });
    const items = [
      { ...recording(0), id: "xc:200001", smp: 48000 },
      { ...recording(1), id: "xc:200002", smp: 384000 },
      {
        ...recording(2),
        id: "inat:5/0",
        source: "inat",
        smp: null,
        audio_via: "proxy",
        audio_url: "https://static.inaturalist.org/sounds/5.m4a",
      },
    ];
    // Registered after stubSearch, so it answers first.
    await page.route("**/search/recordings**", (route) =>
      json(route, {
        total: items.length,
        total_exact: true,
        by_source: { xc: 2, inat: 1 },
        cursor: null,
        truncated: false,
        items,
        status: { xc: "ready" },
      }),
    );
    const audio: string[] = [];
    await page.route("**/xc/audio/**", (route) => {
      audio.push(route.request().url());
      return route.fulfill({
        status: 200,
        contentType: "audio/wav",
        headers: { "Access-Control-Allow-Origin": "*" },
        body: silentWav(5),
      });
    });
    // The relay's "/search/audio/inat%3A5%2F0" falls through to stubSearch's 404.

    await openDialog(page);
    await page.locator(".find-fixed-row", { hasText: "All recordings" }).click();
    const rows = page.locator(".find-rec-row");
    await expect(rows).toHaveCount(3);
    // 384 kHz: a preview too (downloaded; see the next tests).
    await expect(rows.nth(1).locator(".find-rec-preview")).toHaveCount(1);

    const play = rows.nth(0).locator(".find-rec-preview");
    await expect(play).toHaveAttribute("aria-label", "Play preview");
    // The audio is held back at first: the button shows the turning ring, with the
    // pointer still on it, and a click there stops the preview.
    let releaseAudio!: () => void;
    const audioReleased = new Promise<void>((r) => (releaseAudio = r));
    await page.route("**/xc/audio/**", async (route) => {
      await audioReleased;
      return route.fallback();
    });
    await play.click();
    await expect(play).toHaveClass(/loading/);
    await expect(play.locator(".find-spinner")).toBeVisible();
    await expect(play).toHaveAttribute("title", "Loading preview. Click to stop.");
    releaseAudio();
    await expect(play).toHaveClass(/playing/);
    await expect(play).toHaveAttribute("aria-label", "Stop preview");
    expect(audio[0]).toMatch(/\/xc\/audio\/200001$/);
    await play.click();
    await expect(play).toHaveAttribute("aria-label", "Play preview");
    await expect(play).not.toHaveClass(/playing/);

    // Starting another preview stops the first; this one's file is missing.
    await play.click();
    await expect(play).toHaveClass(/playing/);
    const missing = rows.nth(2).locator(".find-rec-preview");
    await missing.click();
    await expect(play).toHaveAttribute("aria-label", "Play preview");
    await expect(missing).toHaveClass(/failed/);
    await expect(page.locator(".xc-error")).toContainText("Could not play preview: Daubenton's Bat");

    // The player bar: the row that was played last, with Play and Load.
    const bar = page.locator(".find-player");
    await expect(bar).toHaveAttribute("data-state", "failed");
    await expect(bar.locator(".find-player-name")).toContainText("Daubenton's Bat");

    // Closing the dialog removes the player.
    await play.click();
    await expect(play).toHaveClass(/playing/);
    await page.locator(".find-modal .modal-close").click();
    await expect(page.locator("audio")).toHaveCount(0);
  });

  test("the player bar plays, stops, moves the playhead, and Space plays and stops", async ({
    page,
  }) => {
    await stubSearch(page, { modern: true });
    const item = { ...recording(0), id: "xc:200001", smp: 8000, len_s: 5 };
    await page.route("**/search/recordings**", (route) =>
      json(route, {
        total: 1,
        total_exact: true,
        by_source: { xc: 1 },
        cursor: null,
        truncated: false,
        items: [item],
        status: { xc: "ready" },
      }),
    );
    await page.route("**/xc/audio/**", (route) => serveAudio(route, silentWav(5)));
    await openDialog(page);
    const bar = page.locator(".find-player");
    await expect(bar).toHaveCount(0);
    const row = page.locator(".find-rec-row");
    await row.locator(".find-rec-preview").click();
    await expect(bar).toHaveAttribute("data-state", "playing");
    await expect(bar).toHaveAttribute("data-engine", "stream");
    await expect(bar.locator(".find-player-name")).toHaveText("XC200001, Daubenton's Bat");
    await expect(bar.locator(".find-player-time")).toContainText("/ 5s");

    // Stop keeps the recording in the bar; the row shows Play again.
    const barPlay = bar.locator(".find-player-play");
    await barPlay.click();
    await expect(bar).toHaveAttribute("data-state", "stopped");
    await expect(row.locator(".find-rec-preview")).toHaveAttribute("aria-label", "Play preview");

    // A click on the strip moves the playhead there.
    const strip = bar.locator(".find-strip");
    const box = (await strip.boundingBox())!;
    await page.mouse.click(box.x + box.width * 0.6, box.y + box.height / 2);
    const at = () => page.evaluate(() => document.querySelector("audio")!.currentTime);
    await expect.poll(at).toBeGreaterThan(2.5);
    expect(await at()).toBeLessThan(3.5);
    await expect(bar.locator(".find-player-time")).toHaveText(/^[23]s \/ 5s$/);

    // Space plays from there, and stops, when nothing that takes Space has the focus.
    await page.locator(".find-detail-head").click();
    await page.keyboard.press("Space");
    await expect(bar).toHaveAttribute("data-state", "playing");
    expect(await at()).toBeGreaterThan(2.5);
    await page.keyboard.press("Space");
    await expect(bar).toHaveAttribute("data-state", "stopped");
    // In the search box Space types a space.
    await page.locator(".find-search").fill("pip");
    await page.locator(".find-search").press("Space");
    await expect(page.locator(".find-search")).toHaveValue("pip ");
    await expect(bar).toHaveAttribute("data-state", "stopped");
    // The main player behind the dialog did not start.
    const playing = await page.evaluate(() => (window as any).__oversample_test().isPlaying);
    expect(playing).toBe(false);

    // Load from the bar takes the bar for its progress. The recording's details are
    // held back, so the load stays in progress.
    await page.route(/\/xc\/(?!audio)/, () => {});
    await bar.locator(".find-player-load").click();
    await expect(page.locator(".find-load-status")).toBeVisible();
  });

  test("an ultrasonic recording downloads, then plays pitch shifted or time expanded", async ({
    page,
  }) => {
    await stubSearch(page, { modern: true });
    const item = { ...recording(0), id: "xc:300001", smp: 384000, len_s: 2 };
    // Held back until the test has seen the download in progress.
    let release!: () => void;
    const released = new Promise<void>((r) => (release = r));
    const asked = await stubUltrasonic(page, [item], burstWav(2, 384000, 40000));
    await page.route("**/xc/audio/**", async (route) => {
      await released;
      return route.fallback();
    });
    await openDialog(page);
    const row = page.locator(".find-rec-row");
    await row.locator(".find-rec-preview").click();
    const bar = page.locator(".find-player");
    await expect(bar).toHaveAttribute("data-engine", "download");
    await expect(bar).toHaveAttribute("data-state", "loading");
    await expect(bar.locator(".find-player-note")).toContainText("Downloading whole file");
    // Pitch shift is the first mode; at 384 kHz the factor is 32.
    await expect(bar).toHaveAttribute("data-mode", "ps");
    await expect(bar.locator(".find-player-mode.active")).toHaveText("Pitch shift \u00F732");
    release();
    await expect(bar).toHaveAttribute("data-state", "playing");
    await expect(bar.locator(".find-strip")).toBeVisible();
    // The strip is a spectrogram of the whole file: the 40 kHz bursts are bright,
    // the band above them dark.
    await expect(bar.locator(".find-strip.with-image .find-strip-image")).toBeVisible();
    const rows = await bar.locator(".find-strip-image").evaluate((c: HTMLCanvasElement) => {
      const ctx = c.getContext("2d")!;
      const { data, width, height } = ctx.getImageData(0, 0, c.width, c.height);
      // 40 kHz in a 15 to 192 kHz band, from the top.
      const row = (hz: number) => Math.round(((192000 - hz) / (192000 - 15000)) * height);
      const level = (y: number) => {
        let sum = 0;
        for (let x = 0; x < width; x++) sum += data[(y * width + x) * 4] + data[(y * width + x) * 4 + 1];
        return sum / width;
      };
      return { width, call: level(row(40000)), above: level(row(150000)) };
    });
    expect(rows.width).toBe(800);
    expect(rows.call).toBeGreaterThan(rows.above + 40);
    await expect(bar.locator(".find-player-time")).toContainText("/ 2s");
    let info = await findPreview(page);
    expect(info).toMatchObject({ mode: "ps", factor: 32, startSecs: 0, ctxState: "running" });
    expect(asked).toHaveLength(1);

    // Time expansion from the mode buttons: it goes on from the playhead, and the
    // choice is kept for the next ultrasonic preview.
    // Once the playhead has moved (0.2 s of 2 s).
    await expect
      .poll(() => bar.locator(".find-playhead").evaluate((el) => parseFloat(el.style.left || "0")))
      .toBeGreaterThan(10);
    await bar.locator('.find-player-mode[data-mode="te"]').click();
    await expect(bar).toHaveAttribute("data-mode", "te");
    info = await findPreview(page);
    expect(info.mode).toBe("te");
    expect(info.factor).toBe(8);
    expect(info.startSecs).toBeGreaterThan(0.1);
    expect(await page.evaluate(() => localStorage.getItem("oversample_find_preview_mode"))).toBe("te");

    // A click on the strip plays from there.
    const strip = bar.locator(".find-strip");
    const box = (await strip.boundingBox())!;
    await page.mouse.click(box.x + box.width * 0.5, box.y + box.height / 2);
    await expect.poll(async () => (await findPreview(page)).startSecs).toBeGreaterThan(0.9);
    expect((await findPreview(page)).startSecs).toBeLessThan(1.1);
    await bar.locator(".find-player-play").click();
    await expect(bar).toHaveAttribute("data-state", "stopped");
    // The main player behind the dialog stayed stopped.
    expect(await page.evaluate(() => (window as any).__oversample_test().isPlaying)).toBe(false);
  });

  test("Load after an ultrasonic preview downloads nothing again; the main player plays", async ({
    page,
  }) => {
    await stubSearch(page, { modern: true });
    const item = { ...recording(0), id: "xc:300003", smp: 384000, len_s: 2 };
    const asked = await stubUltrasonic(page, [item], burstWav(2, 384000, 40000));
    await openDialog(page);
    await page.locator(".find-rec-row .find-rec-preview").click();
    const bar = page.locator(".find-player");
    await expect(bar).toHaveAttribute("data-state", "playing");
    expect(asked).toHaveLength(1);
    await bar.locator(".find-player-load").click();
    await expect(page.locator(".find-modal")).toHaveCount(0, { timeout: 30_000 });
    await expect(page.locator(".file-item", { hasText: "XC300003" })).toBeVisible();
    expect(asked).toHaveLength(1);

    // The main player has the audio again: Space plays the loaded file.
    await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
    await page.keyboard.press("Space");
    await expect
      .poll(() => page.evaluate(() => (window as any).__oversample_test().isPlaying))
      .toBe(true);
    const stream = await page.evaluate(() => (window as any).__oversample_test().lastStream);
    expect(stream).not.toBeNull();
    await page.keyboard.press("Space");
    await expect
      .poll(() => page.evaluate(() => (window as any).__oversample_test().isPlaying))
      .toBe(false);
  });

  test("a bat recording of unknown rate that is not ultrasonic plays 1:1", async ({ page }) => {
    await stubSearch(page, { modern: true });
    const item = { ...recording(0), id: "xc:300004", smp: null, len_s: 2 };
    await stubUltrasonic(page, [item], burstWav(2, 48000, 3000));
    await openDialog(page);
    // Bats, so a recording with no rate is downloaded.
    await page.locator("label", { hasText: "Group" }).locator("select").selectOption("bats");
    await page.locator(".find-rec-row .find-rec-preview").click();
    const bar = page.locator(".find-player");
    await expect(bar).toHaveAttribute("data-engine", "download");
    await expect(bar).toHaveAttribute("data-state", "playing");
    await expect(bar).toHaveAttribute("data-mode", "normal");
    await expect(bar.locator(".find-player-modes")).toHaveCount(0);
    expect(await findPreview(page)).toMatchObject({ mode: "normal", factor: 1 });
    // The mode for ultrasonic previews is left as it was.
    expect(await page.evaluate(() => localStorage.getItem("oversample_find_preview_mode"))).toBeNull();
  });

  test("a 96 kHz recording that is not bats previews 1:1; its mode is not kept for bats", async ({
    page,
  }) => {
    await stubSearch(page, { modern: true });
    // No group is chosen: the 96 kHz file does not count as bats, the 384 kHz one does.
    const other = {
      ...recording(0),
      id: "xc:300005",
      gen: "Turdus",
      sp: "merula",
      en: "Eurasian Blackbird",
      smp: 96000,
      len_s: 2,
    };
    const bat = { ...recording(1), id: "xc:300006", smp: 384000, len_s: 2 };
    await stubUltrasonic(page, [other, bat], burstWav(2, 96000, 3000));
    await page.addInitScript(() => localStorage.setItem("oversample_find_preview_mode", "te"));
    await openDialog(page);
    const rows = page.locator(".find-rec-row");
    await rows.nth(0).locator(".find-rec-preview").click();
    const bar = page.locator(".find-player");
    await expect(bar).toHaveAttribute("data-engine", "download");
    await expect(bar).toHaveAttribute("data-state", "playing");
    await expect(bar).toHaveAttribute("data-mode", "normal");
    expect(await findPreview(page)).toMatchObject({ mode: "normal", factor: 1 });
    // Pitch shift can still be chosen for it, and the mode kept for bats stays.
    await bar.locator('.find-player-mode[data-mode="ps"]').click();
    await expect(bar).toHaveAttribute("data-mode", "ps");
    expect(await page.evaluate(() => localStorage.getItem("oversample_find_preview_mode"))).toBe("te");
    // The bat file starts in the mode kept for bats.
    await rows.nth(1).locator(".find-rec-preview").click();
    await expect(bar).toHaveAttribute("data-mode", "te");
    await expect(bar).toHaveAttribute("data-state", "playing");
  });

  test("an ultrasonic recording too large to download says so; Load still works", async ({
    page,
  }) => {
    await stubSearch(page, { modern: true });
    // 400 s at 384 kHz: about 300 MB.
    const item = { ...recording(0), id: "xc:300002", smp: 384000, len_s: 400 };
    const asked = await stubUltrasonic(page, [item], burstWav(1, 384000, 40000));
    await openDialog(page);
    await page.locator(".find-rec-row .find-rec-preview").click();
    const bar = page.locator(".find-player");
    await expect(bar).toHaveAttribute("data-state", "too-long");
    await expect(bar.locator(".find-player-note")).toHaveText(
      "Too long to preview. Load opens the whole recording.",
    );
    await expect(bar.locator(".find-player-play")).toBeDisabled();
    await expect(bar.locator(".find-player-modes")).toHaveCount(0);
    await expect(bar.locator(".find-player-load")).toBeEnabled();
    expect(asked).toHaveLength(0);
  });

  test("Load shows its progress on the row and in the status line", async ({ page }) => {
    await stubSearch(page, { modern: true });
    const item = {
      ...recording(0),
      id: "gbif:77",
      source: "gbif",
      audio_via: "direct",
      audio_url: "https://audio.example/slow.wav",
    };
    // Registered after stubSearch, so it answers first.
    await page.route("**/search/recordings**", (route) =>
      json(route, {
        total: 1,
        total_exact: true,
        by_source: { gbif: 1 },
        cursor: null,
        truncated: false,
        items: [item],
        status: { xc: "ready" },
      }),
    );
    // The file is held back until the test has looked at the busy state. Playwright
    // sends a body in one piece, so the size is never partly received: the row shows
    // the spinner and the bar the moving block.
    let release!: () => void;
    const released = new Promise<void>((r) => (release = r));
    await page.route("https://audio.example/**", async (route) => {
      await released;
      return route.fulfill({
        status: 200,
        contentType: "audio/wav",
        headers: { "Access-Control-Allow-Origin": "*" },
        body: silentWav(1),
      });
    });

    await openDialog(page);
    const rows = page.locator(".find-rec-row");
    await expect(rows).toHaveCount(1);
    await expect(page.locator(".find-load-status")).toHaveCount(0);
    const load = rows.locator(".find-rec-load");
    await load.click();
    await expect(load).toHaveClass(/busy/);
    await expect(load).toHaveAttribute("aria-busy", "true");
    await expect(load.locator(".find-spinner")).toBeVisible();
    const status = page.locator(".find-load-status");
    await expect(status).toContainText("Downloading recording: Daubenton's Bat");
    await expect(status.locator(".find-load-bar")).toHaveClass(/indeterminate/);

    release();
    await expect(page.locator(".find-modal")).toHaveCount(0, { timeout: 30_000 });
    await expect(page.locator(".file-item", { hasText: "Daubenton's Bat" })).toBeVisible();
  });

  /** The routes of the random buttons, over `stubSearch`: `species` and `recordings` are
   *  the server's answers in order (the last one again after that). Returns the requests. */
  async function stubRandom(page: Page, species: unknown[], recordings: unknown[] = []) {
    await page.route("**/search/facets**", (route) =>
      json(route, {
        groups: [{ grp: "bats", n: 5000, species: SPECIES_TOTAL }],
        countries: [{ cc: "GB", name: "United Kingdom", n: 5000, species: SPECIES_TOTAL }],
        sources: [{ source: "xc", n: 5000 }],
        rates: [{ min_smp: 96000, n: 4000, species: 200 }],
        supports_random: true,
        status: { xc: "ready" },
      }),
    );
    const asked: URL[] = [];
    const next = (list: unknown[]) => (list.length > 1 ? list.shift() : list[0]);
    await page.route("**/search/random/**", (route) => {
      const url = new URL(route.request().url());
      asked.push(url);
      return json(route, next(url.pathname.endsWith("/species") ? species : recordings));
    });
    return asked;
  }

  const randomSpecies = (page: Page) => page.getByRole("button", { name: "Random species" });
  const randomRecording = (page: Page) => page.getByRole("button", { name: "Random recording" });

  test("a server without the random routes has no random buttons", async ({ page }) => {
    await stubSearch(page, { modern: true });
    await openDialog(page);
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    await expect(page.locator("select.find-rate-select")).toBeVisible();
    await expect(page.locator(".find-random")).toHaveCount(0);
  });

  test("Random species opens a species under the filters and clears the search text", async ({
    page,
  }) => {
    const seen = await stubSearch(page, { modern: true });
    const pick = (i: number) => ({ species: species(i), total: SPECIES_TOTAL });
    // The third answer is the species shown already.
    const asked = await stubRandom(page, [pick(3), pick(120), pick(120), pick(7)]);
    await openDialog(page);
    await page.locator("select.find-rate-select").selectOption("96000");
    const box = page.locator(".find-modal input").first();
    await box.fill("something else");
    await randomSpecies(page).click();
    const heading = page.locator(".find-detail-head h3");
    await expect(heading).toContainText("Test Bat 3");
    await expect(box).toHaveValue("");
    expect(asked[0].searchParams.get("min_smp")).toBe("96000");
    expect(asked[0].searchParams.has("q")).toBe(false);
    // It is the first row of the list, under a label. It is on the first page too, so that
    // row is marked as well, and stays so after the list without the search text has come.
    await expect(page.locator(".find-fixed-row")).toHaveCount(2);
    const first = page.locator(".find-species .find-random-species");
    await expect(first).toContainText("Random pick");
    await expect(first.locator(".find-species-row.selected")).toContainText("Test Bat 3");
    const selected = page.locator(".find-species-row.selected");
    await expect(selected).toHaveCount(2);
    await expect(selected.nth(1)).toContainText("Test Bat 3");
    expect(await first.evaluate((el) => el.parentElement!.firstElementChild === el)).toBe(true);
    await expect
      .poll(() => seen.recordings.at(-1)?.searchParams.get("species"))
      .toBe("b:Genus3 sp3");

    // Not on a page that is loaded: the list scrolls to the pick at its top.
    const pane = page.locator(".find-species");
    await pane.evaluate((el) => (el.scrollTop = 600));
    await randomSpecies(page).click();
    await expect(heading).toContainText("Test Bat 120");
    await expect(selected).toHaveCount(1);
    await expect(first.locator(".find-species-row.selected")).toContainText("Test Bat 120");
    await expect.poll(() => pane.evaluate((el) => el.scrollTop)).toBe(0);
    await expect(page.locator(".find-rec-row")).toHaveCount(50);

    // The same species again: the server is asked once more.
    await randomSpecies(page).click();
    await expect(heading).toContainText("Test Bat 7");
    expect(asked.length).toBe(4);
    await expect(first).toContainText("Test Bat 7");

    // It goes with the search text, a filter and another list, and does not come back.
    await box.fill("t");
    await expect(first).toHaveCount(0);
    await box.fill("");
    await expect(page.locator(".find-fixed-row")).toHaveCount(2);
    await expect(first).toHaveCount(0);
    await randomSpecies(page).click();
    await expect(first).toHaveCount(1);
    await page.locator("select.find-rate-select").selectOption("");
    await expect(first).toHaveCount(0);
    await randomSpecies(page).click();
    await expect(first).toHaveCount(1);
    await page.locator(".find-fixed-row", { hasText: "Soundscapes" }).click();
    await expect(first).toHaveCount(0);
  });

  test("Random species: an answer after another choice is dropped, none and errors are said", async ({
    page,
  }) => {
    await stubSearch(page, { modern: true });
    await stubRandom(page, [{ species: null, total: 0 }]);
    await openDialog(page);
    await randomSpecies(page).click();
    const error = page.locator(".find-modal .xc-error");
    await expect(error).toContainText("No species with recordings match the filters above.");

    let release!: () => void;
    const released = new Promise<void>((r) => (release = r));
    await page.route("**/search/random/species**", async (route) => {
      await released;
      return json(route, { species: species(9), total: 250 });
    });
    await randomSpecies(page).click();
    await expect(error).toHaveCount(0);
    await expect(randomSpecies(page)).toHaveAttribute("aria-busy", "true");
    await page.locator(".find-species-row", { hasText: "Test Bat 5" }).first().click();
    release();
    await expect(randomSpecies(page)).not.toHaveAttribute("aria-busy", "true");
    await expect(page.locator(".find-detail-head h3")).toContainText("Test Bat 5");

    await page.route("**/search/random/species**", (route) =>
      json(route, { error: "The server is busy." }, 500),
    );
    await randomSpecies(page).click();
    await expect(error).toContainText("Could not choose a random species: The server is busy.");
  });

  test("Random recording lists its pick as the table's first row and plays it", async ({ page }) => {
    await stubSearch(page, { modern: true });
    const item = (i: number, smp: number) => ({
      ...recording(i),
      id: `inat:${i}/0`,
      source: "inat",
      smp,
      len_s: 2,
      audio_via: "direct",
      audio_url: `https://sounds.example/${i}.wav`,
    });
    const asked = await stubRandom(
      page,
      [],
      [
        { item: item(900, 44100), total: 120 },
        { item: item(900, 44100), total: 120 },
        { item: item(901, 384000), total: 120 },
        { item: item(902, 44100), total: 120 },
      ],
    );
    await page.route("https://sounds.example/**", (route) =>
      serveAudio(
        route,
        route.request().url().includes("901") ? burstWav(2, 384000, 40000) : silentWav(20),
      ),
    );
    await openDialog(page);
    const pick = page.locator(".find-random-pick");
    const rows = page.locator(".find-rec-row");
    await expect(rows).toHaveCount(50);
    await expect(pick).toHaveCount(0);

    // All recordings: the row has its species.
    await randomRecording(page).click();
    await expect(pick).toContainText("Random pick");
    await expect(pick.locator(".find-rec-row")).toContainText("Pond 900");
    await expect(pick.locator(".find-rec-species")).toHaveText("Daubenton's Bat");
    await expect(rows).toHaveCount(51);
    // Under the column headings.
    expect(
      await pick.evaluate((el) => el.previousElementSibling!.classList.contains("find-rec-head")),
    ).toBe(true);
    const bar = page.locator(".find-player");
    await expect(bar).toHaveAttribute("data-engine", "stream");
    await expect(bar).toHaveAttribute("data-state", "playing");
    expect(asked[0].searchParams.has("species")).toBe(false);

    // The next press replaces it. The server gave the same one first.
    await randomRecording(page).click();
    await expect(pick.locator(".find-rec-row")).toContainText("Pond 901");
    await expect(rows).toHaveCount(51);
    expect(asked.length).toBe(3);
    await expect(bar).toHaveAttribute("data-engine", "download");
    await expect(bar).toHaveAttribute("data-state", "playing");
    expect((await findPreview(page)).ctxState).toBe("running");

    // It goes with a filter and with the list.
    await page.locator("select.find-rate-select").selectOption("96000");
    await expect(pick).toHaveCount(0);
    await page.locator(".find-species-row", { hasText: "Test Bat 5" }).first().click();
    await expect(page.locator(".find-detail-head h3")).toContainText("Test Bat 5");
    await randomRecording(page).click();
    await expect(pick.locator(".find-rec-row")).toContainText("Pond 902");
    await expect(pick.locator(".find-rec-species")).toHaveCount(0);
    expect(asked.at(-1)!.searchParams.get("species")).toBe("b:Genus5 sp5");
    expect(asked.at(-1)!.searchParams.get("min_smp")).toBe("96000");
    await page.locator(".find-fixed-row", { hasText: "Soundscapes" }).click();
    await expect(page.locator(".find-detail-head h3")).toHaveText("Soundscapes");
    await expect(pick).toHaveCount(0);
    await expect(randomRecording(page)).toBeVisible();
  });

  test("Random recording: another list ends the request, and its button works at once", async ({
    page,
  }) => {
    await stubSearch(page, { modern: true });
    await stubRandom(page, []);
    let release!: () => void;
    const held = new Promise<void>((r) => (release = r));
    const asked: (string | null)[] = [];
    await page.route("**/search/random/recording**", async (route) => {
      const n = asked.push(new URL(route.request().url()).searchParams.get("species"));
      if (n === 1) await held;
      const item = {
        ...recording(900 + n),
        id: `inat:${900 + n}/0`,
        source: "inat",
        smp: 44100,
        audio_via: "direct",
        audio_url: "https://sounds.example/a.wav",
      };
      return json(route, { item, total: 120 });
    });
    await page.route("https://sounds.example/**", (route) => serveAudio(route, silentWav(20)));
    await openDialog(page);
    const heading = page.locator(".find-detail-head h3");
    const pick = page.locator(".find-random-pick");
    await page.locator(".find-species-row", { hasText: "Test Bat 5" }).first().click();
    await expect(heading).toContainText("Test Bat 5");
    await randomRecording(page).click();
    await expect(randomRecording(page)).toHaveAttribute("aria-busy", "true");
    await page.locator(".find-species-row", { hasText: "Test Bat 6" }).first().click();
    await expect(heading).toContainText("Test Bat 6");
    await expect(randomRecording(page)).not.toHaveAttribute("aria-busy", "true");
    await randomRecording(page).click();
    await expect(pick).toContainText("Pond 902");
    expect(asked).toEqual(["b:Genus5 sp5", "b:Genus6 sp6"]);
    release();
    await page.waitForTimeout(300);
    await expect(pick).toContainText("Pond 902");
  });

  test("Random recording: the pick shows while the list has no rows yet", async ({ page }) => {
    await stubSearch(page, { modern: true });
    await stubRandom(page, [], [{ item: { ...recording(900), audio_via: "" }, total: 120 }]);
    await openDialog(page);
    let release!: () => void;
    const held = new Promise<void>((r) => (release = r));
    await page.route("**/search/recordings**", async (route) => {
      await held;
      return route.fallback();
    });
    await page.locator(".find-species-row", { hasText: "Test Bat 5" }).first().click();
    await randomRecording(page).click();
    const pick = page.locator(".find-random-pick");
    await expect(pick).toContainText("Pond 900");
    await expect(page.locator(".find-rec-head")).toHaveCount(0);
    release();
    await expect(page.locator(".find-rec-row")).toHaveCount(51);
    await expect(pick).toContainText("Pond 900");
    expect(
      await pick.evaluate((el) => el.previousElementSibling!.classList.contains("find-rec-head")),
    ).toBe(true);
  });

  test("Random recording stops the main player at the press", async ({ page }) => {
    await stubSearch(page, { modern: true });
    await stubRandom(page, []);
    await page.route("**/search/random/recording**", (route) =>
      json(route, { error: "The server is busy." }, 500),
    );
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    await page.locator('input[type="file"]').first().setInputFiles({
      name: "bursts.wav",
      mimeType: "audio/wav",
      buffer: burstWav(30, 256000, 40000),
    });
    await expect(page.locator(".band-gutter").first()).toBeVisible({ timeout: 30_000 });
    const isPlaying = () => page.evaluate(() => (window as any).__oversample_test().isPlaying);
    await page.locator(".play-main-btn").click();
    await expect.poll(isPlaying).toBe(true);
    await page.locator("button.add-files-btn", { hasText: "Recordings library" }).click();
    await expect(page.locator(".find-rec-row")).toHaveCount(50);
    expect(await isPlaying()).toBe(true);
    await randomRecording(page).click();
    await expect(page.locator(".find-modal .xc-error")).toContainText(
      "Could not choose a random recording: The server is busy.",
    );
    expect(await isPlaying()).toBe(false);
  });

  test("Random recording: a list with none has no button", async ({ page }) => {
    await stubSearch(page, { modern: true });
    await stubRandom(page, []);
    await page.route("**/search/recordings**", (route) =>
      json(route, { total: 0, total_exact: true, cursor: null, items: [], status: { xc: "ready" } }),
    );
    await openDialog(page);
    await expect(page.locator(".find-empty")).toBeVisible();
    await expect(randomRecording(page)).toHaveCount(0);
    await expect(randomSpecies(page)).toBeVisible();
  });

  test.describe("on a phone", () => {
    test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true });

    test("Random species shows the species' pane, from either pane", async ({ page }) => {
      await stubSearch(page, { modern: true });
      await stubRandom(page, [
        { species: species(3), total: 250 },
        { species: species(4), total: 250 },
      ]);
      await openDialog(page);
      const heading = page.locator(".find-detail-head h3");
      await randomSpecies(page).tap();
      await expect(heading).toBeVisible();
      await expect(heading).toContainText("Test Bat 3");
      await randomSpecies(page).tap();
      await expect(heading).toContainText("Test Bat 4");
      await expect(page.locator(".find-species")).toBeHidden();

      // Back in the list, the pick is at its top.
      await page.locator(".find-back").tap();
      const pick = page.locator(".find-random-species");
      await expect(pick).toContainText("Test Bat 4");
      await expect(pick).toBeInViewport();
    });
  });
});
