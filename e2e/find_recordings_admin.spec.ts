import { test, expect, Page, Route } from "@playwright/test";
import { MockDrive, mockServer } from "./drive_mock";
import { closeSettings, openSettings as openSettingsWindow } from "./settings";

/**
 * Find recordings, signed in as a site admin (the admin routes are stubbed): the
 * Likely talking and Silent or faint lists, Hide from search and Remove from list on their rows,
 * a server older than the lists or than Remove from list, a species' hidden
 * recordings listed under it, the measured quality tag on each row, and the votes.
 */

function json(route: Route, body: unknown, status = 200) {
  return route.fulfill({ status, contentType: "application/json", body: JSON.stringify(body) });
}

function rec(i: number, extra: object) {
  return {
    id: `xc:${200000 + i}`,
    source: "xc",
    gen: "Turdus",
    sp: "merula",
    en: "Common Blackbird",
    place: `Wood ${i}`,
    date: "2023-05-01",
    quality: "B",
    page_url: `https://xeno-canto.org/${200000 + i}`,
    audio_url: "",
    audio_via: "xc",
    ...extra,
  };
}

/** The path of every `/search/admin/*` request since the last `setup`. */
let adminAsked: string[] = [];

const blackbird = { key: "t:17", gen: "Turdus", sp: "merula", grp: "birds", en: "Common Blackbird", n: 2, sources: { xc: 2 } };

/** The measured quality of the two listed Blackbird recordings; the others have none. */
const qualityTags = [
  { id: "xc:200010", tier: "better", reasons: ["lossless", "high_snr"], format: "flac", lossless: true, sample_rate: 48000, kbps: 800.0, wsnr_db: 51.6, wind_share: 0.02, handling_share: 0.0, clipped: false },
  { id: "xc:200011", tier: "worse", reasons: ["wind", "clipped"], format: "mp3", lossless: false, sample_rate: 44100, kbps: 128.0, wsnr_db: 31.2, wind_share: 0.67, handling_share: 0.0, clipped: true },
];

/**
 * Signs in as an admin. `review` false answers the review lists with 404; `dismiss`
 * false answers Remove from list and Undo as a server without those routes (a 404 with
 * no JSON error); `quality` false answers the quality tags the same way, and `tags`
 * are the measurements it sends. xc:200050 starts hidden; it and the two listed
 * Blackbird recordings are Common Blackbird. Returns the ids asked for in each quality
 * request.
 */
async function setup(page: Page, review: boolean, dismiss = true, quality = true, tags = qualityTags) {
  const qualityAsked: string[][] = [];
  await mockServer(page, new MockDrive());
  const hidden = new Map<string, object>([
    ["xc:200050", rec(50, { place: "Old quarry", hidden_by: "admin@example.com", hidden_at: 1764547200 })],
  ]);
  const dismissed = new Set<string>();
  const talking = [rec(0, { speech: 0.9 }), rec(1, { speech: 0.42 })];
  const silent = [rec(2, { level: "none" }), rec(3, { level: "quiet" })];
  const by = { recordist: "Stanislas Wroza", licence: "//creativecommons.org/licenses/by-nc-sa/4.0/" };
  const listed = [rec(10, { place: "Riverside", ...by }), rec(11, { place: "Garden", ...by })];
  // xc:200051 is another species, so it never shows under Common Blackbird.
  hidden.set("xc:200051", rec(51, { gen: "Erithacus", sp: "rubecula", en: "European Robin", hidden_at: 1764547200 }));
  const all = () => [...listed, ...talking, ...silent, rec(50, { place: "Old quarry" })];
  await page.route("**/search/**", (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path.endsWith("/search/facets"))
      return json(route, { groups: [], countries: [], sources: [{ source: "xc", n: 10 }], rates: [], status: { xc: "ready" } });
    if (path.endsWith("/search/species"))
      return json(route, { total: 1, cursor: null, species: [blackbird], status: { xc: "ready" }, approx: false });
    if (path.endsWith("/search/recordings")) {
      const items = [...listed, rec(50, { place: "Old quarry" })].filter((r) => !hidden.has(r.id));
      return json(route, { total: items.length, total_exact: true, cursor: null, truncated: false, items, status: { xc: "ready" } });
    }
    return json(route, { error: "not stubbed" }, 404);
  });
  // Registered last, so it is matched first.
  adminAsked = [];
  await page.route("**/search/admin/**", (route) => {
    const req = route.request();
    const url = new URL(req.url());
    adminAsked.push(url.pathname);
    if (url.pathname.endsWith("/admin/me")) return json(route, { admin: true });
    const id = () => JSON.parse(req.postData() ?? "{}").id as string;
    if (url.pathname.endsWith("/admin/hidden")) return json(route, { items: [...hidden.values()].reverse() });
    if (url.pathname.endsWith("/admin/hide")) {
      const r = all().find((x) => x.id === id())!;
      hidden.set(r.id, { ...r, hidden_by: "admin@example.com", hidden_at: 1764633600 });
      return json(route, { ok: true });
    }
    if (url.pathname.endsWith("/admin/unhide")) {
      hidden.delete(id());
      return json(route, { ok: true });
    }
    if (url.pathname.endsWith("/admin/review/dismiss") || url.pathname.endsWith("/admin/review/restore")) {
      if (!dismiss) return route.fulfill({ status: 404, body: "" });
      if (url.pathname.endsWith("/dismiss")) dismissed.add(id());
      else dismissed.delete(id());
      return json(route, { ok: true });
    }
    if (url.pathname.endsWith("/admin/quality")) {
      const ids = (url.searchParams.get("ids") ?? "").split(",");
      qualityAsked.push(ids);
      if (!quality) return route.fulfill({ status: 404, body: "" });
      return json(route, { items: tags.filter((t) => ids.includes(t.id)) });
    }
    if (url.pathname.endsWith("/admin/review")) {
      if (!review) return route.fulfill({ status: 404, body: "Not Found" });
      const list = url.searchParams.get("list") === "talking" ? talking : silent;
      return json(route, { items: list.filter((r) => !hidden.has(r.id) && !dismissed.has(r.id)) });
    }
    return json(route, { error: "not stubbed" }, 404);
  });
  await page.goto("/");
  await page.locator("button.add-files-btn", { hasText: "Recordings library" }).click({ timeout: 30_000 });
  await expect(page.locator(".find-modal")).toBeVisible();
  return qualityAsked;
}

const listRow = (page: Page, name: string) =>
  page.locator(".find-fixed-row", { has: page.locator(".find-sp-name", { hasText: new RegExp(`^${name}$`) }) });

const count = (page: Page, name: string) => listRow(page, name).locator(".find-sp-count");
const button = (row: ReturnType<Page["locator"]>, name: string) => row.getByRole("button", { name, exact: true });

test("admin review lists: measures, Hide from search, counts", async ({ page }) => {
  await setup(page, true);
  await expect(count(page, "Hidden recordings")).toHaveText("2");
  await expect(count(page, "Likely talking")).toHaveText("2");
  await expect(count(page, "Silent or faint")).toHaveText("2");

  await listRow(page, "Likely talking").click();
  await expect(page.locator(".find-detail-sub").first()).toHaveText("2 recordings, most speech first");
  const first = page.locator(".find-rec-row:not(.find-synth)").first();
  await expect(first).toContainText("Talking for 90% of the recording");
  // A bordered button, shown without hovering over the row.
  await page.mouse.move(1, 1);
  const hide = button(first, "Hide from search");
  await expect(hide).toHaveClass(/xc-btn/);
  await expect(hide).toBeVisible();
  await expect(hide).toHaveCSS("opacity", "1");
  await hide.click();
  await expect(page.locator(".find-rec-row:not(.find-synth)")).toHaveCount(1);
  await expect(page.locator(".find-rec-row:not(.find-synth)").first()).toContainText("Talking for 42% of the recording");
  await expect(count(page, "Likely talking")).toHaveText("1");
  await expect(count(page, "Hidden recordings")).toHaveText("3");

  await listRow(page, "Silent or faint").click();
  await expect(page.locator(".find-detail-sub").first()).toHaveText("2 recordings, lowest peak level first");
  await expect(page.locator(".find-rec-row:not(.find-synth)").nth(0)).toContainText("No sound");
  await expect(page.locator(".find-rec-row:not(.find-synth)").nth(1)).toContainText("Very quiet");
});

test("a server without the review lists shows neither row", async ({ page }) => {
  await setup(page, false);
  await expect(listRow(page, "Hidden recordings")).toBeVisible();
  await page.waitForTimeout(1000);
  await expect(listRow(page, "Likely talking")).toHaveCount(0);
  await expect(listRow(page, "Silent or faint")).toHaveCount(0);
  await expect(page.locator(".find-modal")).not.toContainText("Could not");
});

test("Remove from list greys the row, Undo puts it back", async ({ page }) => {
  await setup(page, true);
  await listRow(page, "Likely talking").click();
  const rows = page.locator(".find-rec-row:not(.find-synth)");
  await expect(rows).toHaveCount(2);
  await button(rows.nth(0), "Remove from list").click();
  // The row stays in place, greyed, and the counts drop at once.
  await expect(rows).toHaveCount(2);
  await expect(rows.nth(0)).toHaveClass(/find-rec-off/);
  await expect(rows.nth(0)).toContainText("Removed from this list");
  await expect(button(rows.nth(0), "Hide from search")).toHaveCount(0);
  await expect(count(page, "Likely talking")).toHaveText("1");
  await expect(page.locator(".find-detail-sub").first()).toHaveText("1 recording, most speech first");
  await expect(count(page, "Hidden recordings")).toHaveText("2");

  await button(rows.nth(0), "Undo").click();
  await expect(rows.nth(0)).not.toHaveClass(/find-rec-off/);
  await expect(button(rows.nth(0), "Remove from list")).toBeVisible();
  await expect(count(page, "Likely talking")).toHaveText("2");

  // Removed again, then the list is opened again: the row is gone.
  await button(rows.nth(0), "Remove from list").click();
  await expect(rows.nth(0)).toContainText("Removed from this list");
  // Hiding another row asks for the list again in the background; the removed row
  // keeps its place and its Undo.
  await button(rows.nth(1), "Hide from search").click();
  await expect(rows).toHaveCount(1);
  await expect(rows.nth(0)).toContainText("Removed from this list");
  await listRow(page, "Silent or faint").click();
  await listRow(page, "Likely talking").click();
  await expect(page.locator(".find-empty")).toHaveText("No recordings in this list.");
  await expect(count(page, "Likely talking")).toHaveText("0");
});

test("Remove from list on a server without it shows an error", async ({ page }) => {
  await setup(page, true, false);
  await listRow(page, "Silent or faint").click();
  const row = page.locator(".find-rec-row:not(.find-synth)").first();
  await button(row, "Remove from list").click();
  await expect(row.locator(".find-more-error")).toHaveText("Could not remove from list: the search server needs an update");
  await expect(row).not.toHaveClass(/find-rec-off/);
  await expect(count(page, "Silent or faint")).toHaveText("2");
});

test("a species' hidden recordings, shown on request", async ({ page }) => {
  await setup(page, true);
  await page.locator(".find-species-row", { hasText: "Common Blackbird" }).click();
  const rows = page.locator(".find-rec-row:not(.find-synth)");
  await expect(rows).toHaveCount(2);
  const box = page.getByLabel("Show hidden recordings (1)");
  await expect(box).not.toBeChecked();

  // Hiding a row by accident: the count goes up at once.
  await rows.nth(1).hover();
  await button(rows.nth(1), "Hide from search").click();
  await expect(rows).toHaveCount(1);
  await expect(page.getByLabel("Show hidden recordings (2)")).toBeVisible();

  await page.getByLabel("Show hidden recordings (2)").check();
  await expect(rows).toHaveCount(3);
  await expect(rows.nth(1)).toHaveClass(/find-rec-off/);
  await expect(rows.nth(1)).toContainText("Garden");
  await expect(rows.nth(2)).toContainText("Hidden 2025-12-01 by admin@example.com");
  await expect(rows.nth(0)).not.toHaveClass(/find-rec-off/);

  // Put back: it leaves the hidden part and the list above gets it again.
  await button(rows.nth(1), "Show in search again").click();
  await expect(page.getByLabel("Show hidden recordings (1)")).toBeChecked();
  await expect(page.locator(".find-rec-row:not(.find-synth):not(.find-rec-off)")).toHaveCount(2);
  await expect(page.locator(".find-rec-row:not(.find-synth).find-rec-off")).toHaveCount(1);
  await expect(page.locator(".find-rec-row:not(.find-synth):not(.find-rec-off)").nth(1)).toContainText("Garden");

  // The last hidden one put back: the checkbox goes, and the list has all three.
  await button(page.locator(".find-rec-row:not(.find-synth).find-rec-off"), "Show in search again").click();
  await expect(page.locator(".find-show-hidden")).toHaveCount(0);
  await expect(rows).toHaveCount(3);
});

test("measured quality tags on an admin's rows", async ({ page }) => {
  const asked = await setup(page, true);
  await page.locator(".find-species-row", { hasText: "Common Blackbird" }).click();
  const rows = page.locator(".find-rec-row:not(.find-synth)");
  await expect(rows).toHaveCount(2);
  const better = rows.nth(0).locator(".find-quality");
  await expect(better).toHaveText("Better: FLAC, wSNR\u00A052\u00A0dB");
  await expect(better.locator(".find-tier-better")).toHaveText("Better:");
  await expect(better).toHaveAttribute("title", /Sorted above other recordings of the same quality grade/);
  await expect(rows.nth(1).locator(".find-quality")).toHaveText("Worse: wind noise 67%, clipped");

  // The Likely talking rows were asked for too; they have no measurement, so no tag.
  await listRow(page, "Likely talking").click();
  await expect(page.locator(".find-rec-row:not(.find-synth)")).toHaveCount(2);
  await expect(page.locator(".find-quality")).toHaveCount(0);
  // Each id is asked for once, in requests of at most 200.
  const all = asked.flat();
  expect(new Set(all).size).toBe(all.length);
  expect(all).toEqual(expect.arrayContaining(["xc:200010", "xc:200011", "xc:200000", "xc:200001"]));
  expect(asked.every((ids) => ids.length <= 200)).toBe(true);
});

test("a server without quality tags shows none and no error", async ({ page }) => {
  const asked = await setup(page, true, true, false);
  await page.locator(".find-species-row", { hasText: "Common Blackbird" }).click();
  await expect(page.locator(".find-rec-row:not(.find-synth)")).toHaveCount(2);
  await expect.poll(() => asked.length).toBeGreaterThan(0);
  const before = asked.length;
  await listRow(page, "Likely talking").click();
  await expect(page.locator(".find-rec-row:not(.find-synth)")).toHaveCount(2);
  await page.waitForTimeout(500);
  await expect(page.locator(".find-quality")).toHaveCount(0);
  await expect(page.locator(".find-modal")).not.toContainText("Could not");
  // After the 404 nothing more is asked.
  expect(asked.length).toBe(before);
});

test("no quality request for a signed-out user", async ({ page }) => {
  const asked: string[] = [];
  await page.route("**/search/**", (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path.includes("/search/admin/")) {
      asked.push(path);
      return json(route, { error: "not stubbed" }, 404);
    }
    if (path.endsWith("/search/facets"))
      return json(route, { groups: [], countries: [], sources: [{ source: "xc", n: 2 }], rates: [], status: { xc: "ready" } });
    if (path.endsWith("/search/species"))
      return json(route, { total: 1, cursor: null, species: [blackbird], status: { xc: "ready" }, approx: false });
    if (path.endsWith("/search/recordings")) {
      const items = [rec(10, { place: "Riverside" }), rec(11, { place: "Garden" })];
      return json(route, { total: 2, total_exact: true, cursor: null, truncated: false, items, status: { xc: "ready" } });
    }
    return json(route, { error: "not stubbed" }, 404);
  });
  await page.goto("/");
  await page.locator("button.add-files-btn", { hasText: "Recordings library" }).click({ timeout: 30_000 });
  await page.locator(".find-species-row", { hasText: "Common Blackbird" }).click();
  await expect(page.locator(".find-rec-row:not(.find-synth)")).toHaveCount(2);
  await page.waitForTimeout(1000);
  await expect(page.locator(".find-quality")).toHaveCount(0);
  expect(asked.filter((p) => p.endsWith("/admin/quality"))).toEqual([]);
});

/** Votes: `/search/admin/votes` answers `start`, and `/search/admin/vote` saves what it
 *  gets, or fails while `fail` is set. Returns the votes sent. */
async function stubVotes(page: Page, start: Record<string, number>, opts: { fail?: boolean } = {}) {
  const sent: { id: string; vote: number }[] = [];
  await page.route("**/search/admin/vote**", (route) => {
    const req = route.request();
    if (new URL(req.url()).pathname.endsWith("/votes"))
      return json(route, { items: Object.entries(start).map(([id, vote]) => ({ id, vote })) });
    const body = JSON.parse(req.postData()!);
    sent.push(body);
    if (opts.fail) return json(route, { error: "database locked" }, 500);
    return json(route, { ok: true, vote: body.vote });
  });
  return sent;
}

const up = (row: ReturnType<Page["locator"]>) => row.getByRole("button", { name: "Move up in search" });
const down = (row: ReturnType<Page["locator"]>) => row.getByRole("button", { name: "Move down in search" });

/** Opens Common Blackbird with votes; `setup` must come before `stubVotes`' routes, so
 *  the page is loaded again. */
async function votedRows(page: Page, start: Record<string, number>, opts: { fail?: boolean } = {}) {
  await setup(page, true);
  const sent = await stubVotes(page, start, opts);
  await page.reload();
  await page.locator("button.add-files-btn", { hasText: "Recordings library" }).click({ timeout: 30_000 });
  await page.locator(".find-species-row", { hasText: "Common Blackbird" }).click();
  const rows = page.locator(".find-rec-row:not(.find-synth)");
  await expect(rows).toHaveCount(2);
  return { rows, sent };
}

test("votes: the number changes at the press, and the row keeps its place", async ({ page }) => {
  const { rows, sent } = await votedRows(page, { "xc:200011": -2 });
  const [first, second] = [rows.nth(0), rows.nth(1)];
  const vote = (row: typeof first) => row.locator(".find-vote-n");
  await expect(vote(first)).toHaveText("0");
  await expect(vote(second)).toHaveText("\u22122");

  // A vote always shows; 0 shows on the row under the pointer, with no change in height.
  await page.mouse.move(1, 1);
  await expect(first.locator(".find-votes")).toHaveCSS("opacity", "0");
  await expect(second.locator(".find-votes")).toHaveCSS("opacity", "1");
  const height = (await first.boundingBox())!.height;
  await first.hover();
  await expect(first.locator(".find-votes")).toHaveCSS("opacity", "1");
  expect((await first.boundingBox())!.height).toBe(height);
  for (const b of [up(first), down(first)]) {
    const box = (await b.boundingBox())!;
    expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(24);
  }

  const lists: string[] = [];
  page.on("request", (r) => r.url().includes("/search/recordings") && lists.push(r.url()));
  await up(first).click();
  await expect(vote(first)).toHaveText("+1");
  await expect.poll(() => sent).toEqual([{ id: "xc:200010", vote: 1 }]);
  await down(second).click();
  await expect(vote(second)).toHaveText("\u22123");
  await expect.poll(() => sent.at(-1)).toEqual({ id: "xc:200011", vote: -3 });
  await expect(first).toContainText("Riverside");
  await expect(second).toContainText("Garden");
  expect(lists).toEqual([]);

  // The next list skips the browser's cache.
  // (The headers of a request that a test answers do not say so.)
  await page.evaluate(() => {
    const w = window as unknown as { listCache: (string | undefined)[] };
    w.listCache = [];
    const real = window.fetch;
    window.fetch = (url, init) => {
      if (String(url).includes("/search/recordings")) w.listCache.push(init?.cache);
      return real(url, init);
    };
  });
  await listRow(page, "All recordings").click();
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { listCache: unknown[] }).listCache))
    .toEqual(["reload"]);
});

test("votes: quick presses end at the limit, where the button is off", async ({ page }) => {
  const { rows, sent } = await votedRows(page, { "xc:200010": 3 });
  const row = rows.nth(0);
  await row.hover();
  await up(row).click();
  await up(row).click();
  await up(row).click();
  await expect(row.locator(".find-vote-n")).toHaveText("+6");
  await expect(up(row)).toHaveAttribute("aria-disabled", "true");
  await expect(up(row)).toHaveAttribute("title", /\+6 is the highest vote\./);
  await expect.poll(() => sent.at(-1)).toEqual({ id: "xc:200010", vote: 6 });
  const n = sent.length;
  await up(row).click({ force: true });
  await expect(row.locator(".find-vote-n")).toHaveText("+6");
  expect(sent.length).toBe(n);
  await expect(down(row)).not.toHaveAttribute("aria-disabled", "true");
});

test("votes: a failed one goes back, and the row says why", async ({ page }) => {
  const opts = { fail: true };
  const { rows } = await votedRows(page, { "xc:200010": 2 }, opts);
  const row = rows.nth(0);
  await up(row).click();
  await expect(row.locator(".find-more-error")).toHaveText("Could not save the vote: database locked");
  await expect(row.locator(".find-vote-n")).toHaveText("+2");
  opts.fail = false;
  await up(row).click();
  await expect(row.locator(".find-more-error")).toHaveCount(0);
  await expect(row.locator(".find-vote-n")).toHaveText("+3");
});

test("votes: none on the admin lists, or from a server without votes", async ({ page }) => {
  const { rows } = await votedRows(page, { "xc:200000": 2 });
  await expect(page.locator(".find-votes")).toHaveCount(2);
  await listRow(page, "Likely talking").click();
  await expect(rows).toHaveCount(2);
  await expect(rows.nth(0)).toContainText("Talking for");
  await expect(page.locator(".find-votes")).toHaveCount(0);

  await page.route("**/search/admin/votes", (route) => route.fulfill({ status: 404, body: "" }));
  await page.reload();
  await page.locator("button.add-files-btn", { hasText: "Recordings library" }).click({ timeout: 30_000 });
  await page.locator(".find-species-row", { hasText: "Common Blackbird" }).click();
  await expect(rows).toHaveCount(2);
  await rows.nth(0).hover();
  await expect(button(rows.nth(0), "Hide from search")).toBeVisible();
  await expect(page.locator(".find-votes")).toHaveCount(0);
  await expect(page.locator(".find-modal")).not.toContainText("Could not");
});

test("a random pick can be voted on and hidden", async ({ page }) => {
  await setup(page, true);
  const sent = await stubVotes(page, { "xc:200000": 1 });
  await page.route("**/search/facets**", (route) =>
    json(route, { groups: [], countries: [], sources: [{ source: "xc", n: 10 }], rates: [], supports_random: true, status: { xc: "ready" } }),
  );
  await page.route("**/search/random/recording**", (route) =>
    json(route, { item: rec(0, { place: "Far page" }), total: 40 }),
  );
  await page.reload();
  await page.locator("button.add-files-btn", { hasText: "Recordings library" }).click({ timeout: 30_000 });
  await page.getByRole("button", { name: "Random recording" }).click();
  const pick = page.locator(".find-random-pick .find-rec-row");
  await expect(pick).toContainText("Far page");
  await expect(pick.locator(".find-vote-n")).toHaveText("+1");
  await up(pick).click();
  await expect(pick.locator(".find-vote-n")).toHaveText("+2");
  await expect.poll(() => sent).toEqual([{ id: "xc:200000", vote: 2 }]);
  await button(pick, "Hide from search").click();
  await expect(page.locator(".find-random-pick")).toHaveCount(0);
  await expect(count(page, "Hidden recordings")).toHaveText("3");
});

test.describe("the Admin tools setting", () => {
  const adminTools = (page: Page) => page.getByLabel("Admin tools", { exact: true });

  async function openSettings(page: Page) {
    await page.locator(".modal-close").click();
    await expect(page.locator(".find-modal")).toHaveCount(0);
    await openSettingsWindow(page);
  }

  async function openFind(page: Page) {
    await closeSettings(page);
    await page.locator(".sidebar-tabs .sidebar-header-label", { hasText: "Files" }).click();
    await page.locator("button.add-files-btn", { hasText: "Recordings library" }).click();
    await expect(page.locator(".find-modal")).toBeVisible();
  }

  test("off: no admin rows, buttons, tags or requests; on again: all back, no reload", async ({ page }) => {
    // Turned off earlier in this browser.
    await page.addInitScript(() => {
      if (localStorage.getItem("oversample_find_admin_tools") === null)
        localStorage.setItem("oversample_find_admin_tools", "false");
    });
    await setup(page, true);
    // The setting shows only once the server has said the account is an admin.
    await openSettings(page);
    await expect(adminTools(page)).toBeVisible();
    await expect(adminTools(page)).not.toBeChecked();

    await openFind(page);
    await expect(listRow(page, "All recordings")).toBeVisible();
    await page.locator(".find-species-row", { hasText: "Common Blackbird" }).click();
    const rows = page.locator(".find-rec-row:not(.find-synth)");
    await expect(rows).toHaveCount(2);
    await rows.nth(0).hover();
    await page.waitForTimeout(1000);
    for (const name of ["Hidden recordings", "Likely talking", "Silent or faint"]) await expect(listRow(page, name)).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Hide from search" })).toHaveCount(0);
    await expect(page.locator(".find-show-hidden")).toHaveCount(0);
    await expect(page.locator(".find-quality, .find-quality-short, .find-admin-btn, .find-admin-end, .find-votes")).toHaveCount(0);
    expect(adminAsked.length).toBeGreaterThan(0);
    expect(adminAsked.filter((p) => !p.endsWith("/admin/me"))).toEqual([]);

    await openSettings(page);
    await adminTools(page).check();
    expect(await page.evaluate(() => localStorage.getItem("oversample_find_admin_tools"))).toBe("true");
    await openFind(page);
    await expect(count(page, "Hidden recordings")).toHaveText("2");
    await expect(count(page, "Likely talking")).toHaveText("2");
    await page.locator(".find-species-row", { hasText: "Common Blackbird" }).click();
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(0).locator(".find-quality")).toHaveText("Better: FLAC, wSNR\u00A052\u00A0dB");
    await expect(page.getByLabel("Show hidden recordings (1)")).toBeVisible();
    await rows.nth(1).hover();
    await expect(button(rows.nth(1), "Hide from search")).toBeVisible();
    expect(adminAsked.some((p) => p.endsWith("/admin/quality"))).toBe(true);
    expect(adminAsked.some((p) => p.endsWith("/admin/hidden"))).toBe(true);
  });

  test("not shown to an account that is not an admin", async ({ page }) => {
    await mockServer(page, new MockDrive());
    let asked = false;
    await page.route("**/search/admin/**", (route) => {
      asked = true;
      return json(route, { admin: false });
    });
    await page.goto("/");
    await openSettingsWindow(page);
    await expect(page.locator(".drive-account")).toBeVisible();
    await expect.poll(() => asked).toBe(true);
    await page.waitForTimeout(500);
    await expect(adminTools(page)).toHaveCount(0);
    await expect(page.locator(".find-admin-settings")).toHaveCount(0);
  });
});

test.describe("on a phone", () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true });

  /** A five-problem Worse tag and a one-problem one, on the two listed rows. */
  const phoneTags = [
    { id: "xc:200010", tier: "worse", reasons: ["wind", "handling", "clipped", "low_bit_rate", "low_sample_rate"], format: "mp3", lossless: false, sample_rate: 22050, kbps: 48.0, wsnr_db: 31.2, wind_share: 0.67, handling_share: 0.31, clipped: true },
    { id: "xc:200011", tier: "worse", reasons: ["clipped"], format: "mp3", lossless: false, sample_rate: 44100, kbps: 128.0, wsnr_db: 31.2, wind_share: 0.0, handling_share: 0.0, clipped: true },
  ];

  async function blackbirdRows(page: Page, quality: boolean) {
    await setup(page, true, true, quality, phoneTags);
    await page.locator(".find-species-row", { hasText: "Common Blackbird" }).click();
    const rows = page.locator(".find-rec-row:not(.find-synth)");
    await expect(rows).toHaveCount(2);
    if (quality) await expect(page.locator(".find-quality-short")).toHaveCount(2);
    return rows;
  }

  const heights = (rows: ReturnType<Page["locator"]>) =>
    rows.evaluateAll((els) => els.map((e) => Math.round(e.getBoundingClientRect().height)));

  /** The vertical middle of an element, to check two are on one line. */
  async function middle(el: ReturnType<Page["locator"]>) {
    const b = (await el.boundingBox())!;
    return b.y + b.height / 2;
  }

  test("a short tag adds one line at most, and a tap shows the whole tag", async ({ page, browser }) => {
    // The same rows with no tag, for their height.
    const plain = await browser.newPage({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true });
    const before = await heights(await blackbirdRows(plain, false));
    await plain.close();

    const rows = await blackbirdRows(page, true);
    // The recordist and licence stay whole, so a tagged row may be one line taller.
    const tagged = await heights(rows);
    tagged.forEach((h, i) => expect(h - before[i]).toBeLessThanOrEqual(20));
    for (const i of [0, 1]) {
      const who = rows.nth(i).locator(".find-rec-who");
      expect(await who.evaluate((e) => getComputedStyle(e).textOverflow)).not.toBe("ellipsis");
    }

    const five = rows.nth(0).locator(".find-quality-short");
    await expect(five).toHaveText("Worse: wind noise 67% +4");
    await expect(rows.nth(1).locator(".find-quality-short")).toHaveText("Worse: clipped");
    await expect(rows.nth(0).locator(".find-quality")).toBeHidden();
    // A tap shows every problem on a line under the row's second line; the tapped tag
    // and Hide from search stay where they were.
    const hideBox = await button(rows.nth(0), "Hide from search").boundingBox();
    await five.tap();
    const full = rows.nth(0).locator(".find-quality");
    await expect(full).toBeVisible();
    await expect(full).toHaveText("Worse: wind noise 67%, handling noise 31%, clipped, MP3 48 kbps, 22.1 kHz");
    await expect(five).toHaveAttribute("aria-expanded", "true");
    expect(await button(rows.nth(0), "Hide from search").boundingBox()).toEqual(hideBox);
    await five.tap();
    await expect(full).toBeHidden();
    expect(await heights(rows)).toEqual(tagged);
  });
});
