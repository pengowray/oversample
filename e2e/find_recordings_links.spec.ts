import { test, expect, Page, Route } from "@playwright/test";

/**
 * Find recordings against a stubbed search server: the Favourite species section lists
 * only favourites with recordings under the filters (one counts request for all) and
 * folds; pasted iNaturalist, observation.org and GBIF links list the observation's
 * recordings; and a refusal for now (HTTP 429) on a preview or a Load says when to try
 * again, the same for every source. A 429 that is Oversample's server's download limit
 * for a source names the source.
 */

function json(route: Route, body: unknown, status = 200, headers: Record<string, string> = {}) {
  return route.fulfill({
    status,
    contentType: "application/json",
    headers: { "Access-Control-Allow-Origin": "*", ...headers },
    body: JSON.stringify(body),
  });
}

function recording(id: string, extra: object = {}) {
  return {
    id,
    source: id.split(":")[0],
    gen: "Rana",
    sp: "temporaria",
    en: "Common Frog",
    cc: "LV",
    country: "Latvia",
    place: "Pond",
    smp: 44100,
    len_s: 10,
    date: "2024-06-01",
    recordist: "A Recordist",
    licence: "http://creativecommons.org/licenses/by/4.0/",
    quality: "research",
    page_url: "https://www.inaturalist.org/observations/250168981",
    audio_url: "https://static.inaturalist.org/sounds/1.m4a",
    audio_via: "proxy",
    ...extra,
  };
}

const FAVOURITES = [
  { key: "b:Rana temporaria", gen: "Rana", sp: "temporaria", grp: "frogs", en: "Common Frog" },
  {
    key: "b:Leptonychotes weddellii",
    gen: "Leptonychotes",
    sp: "weddellii",
    grp: "marine mammals",
    en: "Weddell Seal",
  },
  {
    key: "b:Erignathus barbatus",
    gen: "Erignathus",
    sp: "barbatus",
    grp: "marine mammals",
    en: "Bearded Seal",
  },
];

/** The search server: facets, an empty species list, `items` as every recordings
 *  list, and (`counts`) the counts of the favourites: the frog has 12 recordings, the
 *  seals 3 each, and under the Frogs group only the frog has any. Returns the counts
 *  requests. */
async function stubServer(
  page: Page,
  opts: { counts: boolean; items?: object[] } = { counts: true },
): Promise<URL[]> {
  const countsAsked: URL[] = [];
  await page.route("**/search/**", (route) => {
    const url = new URL(route.request().url());
    const path = url.pathname;
    if (path.endsWith("/search/facets")) {
      return json(route, {
        groups: [
          { grp: "frogs", n: 12, species: 1 },
          { grp: "marine mammals", n: 6, species: 2 },
          { grp: "birds", n: 5, species: 1 },
        ],
        countries: [{ cc: "LV", name: "Latvia", n: 12, species: 1 }],
        sources: [{ source: "inat", n: 18 }],
        rates: [],
        sorts: ["best", "source_grade"],
        status: { inat: "ready" },
      });
    }
    if (path.endsWith("/search/species/counts") && opts.counts) {
      countsAsked.push(url);
      const keys = (url.searchParams.get("keys") ?? "").split(",");
      const frogsOnly = url.searchParams.get("group") === "frogs";
      const none = url.searchParams.get("group") === "birds";
      const counts: Record<string, number> = {};
      for (const k of keys) {
        const frog = k === "b:Rana temporaria";
        counts[k] = none ? 0 : frog ? 12 : frogsOnly ? 0 : 3;
      }
      return json(route, { counts, status: { inat: "ready" }, approx: false });
    }
    if (path.endsWith("/search/species")) {
      return json(route, {
        total: 0,
        cursor: null,
        species: [],
        status: { inat: "ready" },
        approx: false,
      });
    }
    if (path.endsWith("/search/recordings")) {
      const items = opts.items ?? [];
      return json(route, {
        total: items.length,
        total_exact: true,
        by_source: { inat: items.length },
        cursor: null,
        truncated: false,
        items,
        status: { inat: "ready" },
      });
    }
    return json(route, { error: "Not found." }, 404);
  });
  return countsAsked;
}

async function openDialog(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  const open = page.locator("button.add-files-btn", { hasText: "Recordings library" });
  await expect(open).toBeVisible({ timeout: 15_000 });
  await open.click();
  await expect(page.locator(".find-modal")).toBeVisible();
}

async function setFavourites(page: Page) {
  await page.addInitScript((species) => {
    if (!localStorage.getItem("oversample_find_saved")) {
      localStorage.setItem(
        "oversample_find_saved",
        JSON.stringify({ v: 1, species, countries: [], searches: [] }),
      );
    }
  }, FAVOURITES);
}

test.describe("Find recordings: favourites, observation links, too many requests", () => {
  test("favourite species: only those with recordings, with counts; the heading folds", async ({
    page,
  }) => {
    await setFavourites(page);
    const countsAsked = await stubServer(page);
    await openDialog(page);
    const pane = page.locator(".find-species");
    const head = pane.locator(".find-fav-head");
    const favRows = () =>
      head.locator("xpath=following-sibling::button[contains(@class,'find-species-row')]");

    // Every favourite has recordings: all three, with their counts, and no note.
    await expect(head).toHaveText(/^Favourite species$/);
    await expect(head).toHaveAttribute("aria-expanded", "true");
    await expect(favRows()).toHaveCount(3);
    await expect(favRows().first()).toContainText("Common Frog");
    await expect(favRows().first().locator(".find-sp-count")).toHaveText("12");
    // One request for all three.
    expect(countsAsked).toHaveLength(1);
    expect(countsAsked[0].searchParams.get("keys")).toBe(
      "b:Rana temporaria,b:Leptonychotes weddellii,b:Erignathus barbatus",
    );

    // Frogs: the seals have none, so they are filtered out.
    await page.locator("select.find-group-select").selectOption("frogs");
    await expect(head).toContainText("Favourite species · 2 of 3 filtered out");
    await expect(favRows()).toHaveCount(1);
    await expect(favRows().first()).toContainText("Common Frog");
    await expect.poll(() => countsAsked.length).toBe(2);
    expect(countsAsked[1].searchParams.get("group")).toBe("frogs");

    // Folded: the rows go, and stay folded after a reload (where the filters start
    // again from All species).
    await head.click();
    await expect(head).toHaveAttribute("aria-expanded", "false");
    await expect(favRows()).toHaveCount(0);
    await openDialog(page);
    await expect(head).toHaveAttribute("aria-expanded", "false");
    await expect(favRows()).toHaveCount(0);
    await head.click();
    await expect(favRows()).toHaveCount(3);

    // Birds: none has recordings. The heading alone, not a button.
    await page.locator("select.find-group-select").selectOption("birds");
    await expect(head).toContainText("3 of 3 filtered out");
    await expect(page.locator("button.find-fav-head")).toHaveCount(0);
    await expect(favRows()).toHaveCount(0);
  });

  test("favourite species on a server without counts: every favourite, no count", async ({
    page,
  }) => {
    await setFavourites(page);
    await stubServer(page, { counts: false });
    await openDialog(page);
    const head = page.locator(".find-species .find-fav-head");
    await expect(head).toHaveText(/^Favourite species$/);
    const rows = head.locator(
      "xpath=following-sibling::button[contains(@class,'find-species-row')]",
    );
    await expect(rows).toHaveCount(3);
    await expect(rows.locator(".find-sp-count")).toHaveCount(0);
  });

  test("an observation link lists the observation's recordings", async ({ page }) => {
    await stubServer(page);
    const asked: string[] = [];
    await page.route("**/search/observation/**", (route) => {
      const url = new URL(route.request().url());
      asked.push(url.pathname);
      const [site, id] = url.pathname.split("/").slice(-2);
      const items =
        site === "inat" && id === "250168981"
          ? [recording("inat:250168981/0"), recording("inat:250168981/1")]
          : [];
      return json(route, { site, id, items });
    });
    await openDialog(page);
    const box = page.locator("input.find-search");
    await box.fill("https://www.inaturalist.org/observations/250168981");

    const row = page.locator(".find-species .find-obs-row");
    await expect(row).toContainText("iNaturalist observation 250168981");
    await expect(row).toHaveClass(/selected/);
    await expect(row.locator(".find-sp-count")).toHaveText("2");
    const head = page.locator(".find-detail-head");
    await expect(head.locator("h3")).toHaveText("iNaturalist observation 250168981");
    const open = head.locator(".find-detail-sub a");
    await expect(open).toHaveText("Open on iNaturalist");
    await expect(open).toHaveAttribute("href", "https://www.inaturalist.org/observations/250168981");
    await expect(page.locator(".find-list-end")).toContainText("2 recordings");
    const rows = page.locator(".find-rec-row");
    await expect(rows).toHaveCount(2);
    await expect(rows.first().locator(".find-rec-load")).toBeVisible();
    await expect(rows.first().locator(".find-rec-preview")).toBeVisible();
    expect(asked).toContain("/search/observation/inat/250168981");

    // Not in the index: said plainly, with a link to it.
    await box.fill("https://www.gbif.org/occurrence/4046029173");
    await expect(head.locator("h3")).toHaveText("GBIF occurrence 4046029173");
    const empty = page.locator(".find-detail .find-empty");
    await expect(empty).toHaveText("The search server has no recordings from this occurrence.");
    await expect(open).toHaveText("Open on GBIF");
    await expect(open).toHaveAttribute("href", "https://www.gbif.org/occurrence/4046029173");
    await expect(rows).toHaveCount(0);

    // observation.org's country sites have the same numbers.
    await box.fill("https://waarneming.nl/observation/307297018/");
    await expect(head.locator("h3")).toHaveText("observation.org observation 307297018");
    await expect.poll(() => asked).toContain("/search/observation/obsorg/307297018");

    // Cleared: back to All recordings.
    await box.fill("");
    await expect(head.locator("h3")).toHaveText("All recordings");
    await expect(page.locator(".find-species .find-obs-row")).toHaveCount(0);
  });

  test("a typed observation link is looked up once; a failed lookup says why", async ({
    page,
  }) => {
    await stubServer(page);
    const asked: string[] = [];
    await page.route("**/search/observation/**", (route) => {
      asked.push(new URL(route.request().url()).pathname);
      return json(
        route,
        { error: "Could not look up GBIF occurrence 4046029173: GBIF did not answer." },
        502,
      );
    });
    await openDialog(page);
    await page
      .locator("input.find-search")
      .pressSequentially("https://www.gbif.org/occurrence/4046029173", { delay: 20 });
    const error = page.locator(".find-modal .xc-error");
    await expect(error).toContainText(
      "Could not look up GBIF occurrence 4046029173: GBIF did not answer.",
    );
    expect(asked).toEqual(["/search/observation/gbif/4046029173"]);
  });

  test("an observation link on a server without the lookup says so", async ({ page }) => {
    await stubServer(page);
    await openDialog(page);
    await page.locator("input.find-search").fill("https://observation.org/observation/307297018");
    const empty = page.locator(".find-detail .find-empty");
    await expect(empty).toContainText("Observation links are unavailable");
    await expect(page.locator(".find-detail-head .find-detail-sub a")).toHaveAttribute(
      "href",
      "https://observation.org/observation/307297018",
    );
    // The rest of the dialog still works.
    await expect(page.locator(".find-species .find-notice")).toHaveCount(0);
  });

  test("too many requests: preview and Load say when to try again", async ({ page }) => {
    const items = [
      recording("inat:1/0"),
      recording("xc:300001", {
        source: "xc",
        audio_via: "xc",
        audio_url: "https://xeno-canto.org/300001/download",
      }),
    ];
    await stubServer(page, { counts: true, items });
    const refuse = (route: Route, retry?: string) =>
      route.fulfill({
        status: 429,
        contentType: "application/json",
        headers: {
          "Access-Control-Allow-Origin": "*",
          "Access-Control-Expose-Headers": "Retry-After",
          ...(retry ? { "Retry-After": retry } : {}),
        },
        body: JSON.stringify({ error: `Too many requests. Try again in ${retry} seconds.` }),
      });
    await page.route("**/search/audio/**", (route) => refuse(route, "7"));
    await page.route("**/xc/recording/*", (route) =>
      json(route, {
        id: "300001",
        gen: "Rana",
        sp: "temporaria",
        en: "Common Frog",
        file: "https://xeno-canto.org/300001/download",
        "file-name": "XC300001.wav",
        smp: "44100",
        length: "0:10",
      }),
    );
    // No Retry-After from this one.
    await page.route("**/xc/audio/**", (route) => refuse(route));
    await openDialog(page);
    const rows = page.locator(".find-rec-row");
    await expect(rows).toHaveCount(2);
    const error = page.locator(".find-modal .xc-error");

    // A streamed preview: the audio element cannot say why, so the server is asked.
    await rows.nth(0).locator(".find-rec-preview").click();
    await expect(error).toContainText("Could not play preview: too many downloads. Try again in 7 seconds.");
    await error.locator(".xc-error-dismiss").click();

    await rows.nth(0).locator(".find-rec-load").click();
    await expect(error).toContainText("Could not load recording: too many downloads. Try again in 7 seconds.");
    await error.locator(".xc-error-dismiss").click();

    // A Xeno-canto row, through the same server: the same words.
    await rows.nth(1).locator(".find-rec-load").click();
    await expect(error).toContainText(
      "Could not load recording: too many downloads. Try again in a few seconds.",
    );
    await expect(page.locator(".find-modal")).toBeVisible();
  });

  test("the server's download limit for a source: preview and Load name the source", async ({
    page,
  }) => {
    const items = [
      recording("inat:1/0"),
      recording("xc:300001", {
        source: "xc",
        audio_via: "xc",
        audio_url: "https://xeno-canto.org/300001/download",
      }),
    ];
    await stubServer(page, { counts: true, items });
    const limit = (route: Route, retry: string, host: string, source: string) =>
      route.fulfill({
        status: 429,
        contentType: "application/json",
        headers: {
          "Access-Control-Allow-Origin": "*",
          "Access-Control-Expose-Headers": "Retry-After",
          "Retry-After": retry,
        },
        body: JSON.stringify({
          error: `Oversample's server has reached its download limit for ${source}.`,
          limit: "download",
          host,
          source,
          window: "day",
        }),
      });
    await page.route("**/search/audio/**", (route) =>
      limit(route, "10800", "inaturalist", "iNaturalist"),
    );
    await page.route("**/xc/recording/*", (route) =>
      json(route, {
        id: "300001",
        gen: "Rana",
        sp: "temporaria",
        en: "Common Frog",
        file: "https://xeno-canto.org/300001/download",
        "file-name": "XC300001.wav",
        smp: "44100",
        length: "0:10",
      }),
    );
    await page.route("**/xc/audio/**", (route) =>
      limit(route, "2400", "xeno-canto", "Xeno-canto"),
    );
    await openDialog(page);
    const rows = page.locator(".find-rec-row");
    await expect(rows).toHaveCount(2);
    const error = page.locator(".find-modal .xc-error");

    // A streamed preview: the server is asked why, and its body names the limit.
    await rows.nth(0).locator(".find-rec-preview").click();
    await expect(error).toContainText(
      "Could not play preview: Oversample's server has reached its download limit for iNaturalist. Try again in 3 hours.",
    );
    await error.locator(".xc-error-dismiss").click();

    await rows.nth(0).locator(".find-rec-load").click();
    await expect(error).toContainText(
      "Could not load recording: Oversample's server has reached its download limit for iNaturalist. Try again in 3 hours.",
    );
    await error.locator(".xc-error-dismiss").click();

    await rows.nth(1).locator(".find-rec-load").click();
    await expect(error).toContainText(
      "Could not load recording: Oversample's server has reached its download limit for Xeno-canto. Try again in 40 minutes.",
    );
    await expect(page.locator(".find-modal")).toBeVisible();
  });
});
