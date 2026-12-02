import { test, expect, Page, Route } from "@playwright/test";
import { MockDrive, mockServer } from "./drive_mock";

/**
 * Find recordings, signed in as a site admin (the admin routes are stubbed): the
 * Likely talking and Silent lists, Hide from search and Remove from list on their rows,
 * a server older than the lists or than Remove from list, and a species' hidden
 * recordings listed under it.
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

const blackbird = { key: "t:17", gen: "Turdus", sp: "merula", grp: "birds", en: "Common Blackbird", n: 2, sources: { xc: 2 } };

/**
 * Signs in as an admin. `review` false answers the review lists with 404; `dismiss`
 * false answers Remove from list and Undo as a server without those routes (a 404 with
 * no JSON error). xc:200050 starts hidden; it and the two listed Blackbird recordings
 * are Common Blackbird.
 */
async function setup(page: Page, review: boolean, dismiss = true) {
  await mockServer(page, new MockDrive());
  const hidden = new Map<string, object>([
    ["xc:200050", rec(50, { place: "Old quarry", hidden_by: "admin@example.com", hidden_at: 1764547200 })],
  ]);
  const dismissed = new Set<string>();
  const talking = [rec(0, { speech: 0.9 }), rec(1, { speech: 0.42 })];
  const silent = [rec(2, { level: "none" }), rec(3, { level: "quiet" })];
  const listed = [rec(10, { place: "Riverside" }), rec(11, { place: "Garden" })];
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
  await page.route("**/search/admin/**", (route) => {
    const req = route.request();
    const url = new URL(req.url());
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
    if (url.pathname.endsWith("/admin/review")) {
      if (!review) return route.fulfill({ status: 404, body: "Not Found" });
      const list = url.searchParams.get("list") === "talking" ? talking : silent;
      return json(route, { items: list.filter((r) => !hidden.has(r.id) && !dismissed.has(r.id)) });
    }
    return json(route, { error: "not stubbed" }, 404);
  });
  await page.goto("/");
  await page.locator("button.add-files-btn", { hasText: "Find recordings" }).click({ timeout: 30_000 });
  await expect(page.locator(".find-modal")).toBeVisible();
}

const listRow = (page: Page, name: string) =>
  page.locator(".find-fixed-row", { has: page.locator(".find-sp-name", { hasText: new RegExp(`^${name}$`) }) });

const count = (page: Page, name: string) => listRow(page, name).locator(".find-sp-count");
const button = (row: ReturnType<Page["locator"]>, name: string) => row.getByRole("button", { name, exact: true });

test("admin review lists: measures, Hide from search, counts", async ({ page }) => {
  await setup(page, true);
  await expect(count(page, "Hidden recordings")).toHaveText("2");
  await expect(count(page, "Likely talking")).toHaveText("2");
  await expect(count(page, "Silent")).toHaveText("2");

  await listRow(page, "Likely talking").click();
  await expect(page.locator(".find-detail-sub").first()).toHaveText("2 recordings, most speech first");
  const first = page.locator(".find-rec-row").first();
  await expect(first).toContainText("Talking for 90% of the recording");
  // A bordered button, shown without hovering over the row.
  await page.mouse.move(1, 1);
  const hide = button(first, "Hide from search");
  await expect(hide).toHaveClass(/xc-btn/);
  await expect(hide).toBeVisible();
  await expect(hide).toHaveCSS("opacity", "1");
  await hide.click();
  await expect(page.locator(".find-rec-row")).toHaveCount(1);
  await expect(page.locator(".find-rec-row").first()).toContainText("Talking for 42% of the recording");
  await expect(count(page, "Likely talking")).toHaveText("1");
  await expect(count(page, "Hidden recordings")).toHaveText("3");

  await listRow(page, "Silent").click();
  await expect(page.locator(".find-detail-sub").first()).toHaveText("2 recordings, quietest first");
  await expect(page.locator(".find-rec-row").nth(0)).toContainText("No sound");
  await expect(page.locator(".find-rec-row").nth(1)).toContainText("Very quiet");
});

test("a server without the review lists shows neither row", async ({ page }) => {
  await setup(page, false);
  await expect(listRow(page, "Hidden recordings")).toBeVisible();
  await page.waitForTimeout(1000);
  await expect(listRow(page, "Likely talking")).toHaveCount(0);
  await expect(listRow(page, "Silent")).toHaveCount(0);
  await expect(page.locator(".find-modal")).not.toContainText("Could not");
});

test("Remove from list greys the row, Undo puts it back", async ({ page }) => {
  await setup(page, true);
  await listRow(page, "Likely talking").click();
  const rows = page.locator(".find-rec-row");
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
  await listRow(page, "Silent").click();
  await listRow(page, "Likely talking").click();
  await expect(page.locator(".find-empty")).toHaveText("No recordings in this list.");
  await expect(count(page, "Likely talking")).toHaveText("0");
});

test("Remove from list on a server without it shows an error", async ({ page }) => {
  await setup(page, true, false);
  await listRow(page, "Silent").click();
  const row = page.locator(".find-rec-row").first();
  await button(row, "Remove from list").click();
  await expect(row.locator(".find-more-error")).toHaveText("Could not remove from list: the search server needs an update");
  await expect(row).not.toHaveClass(/find-rec-off/);
  await expect(count(page, "Silent")).toHaveText("2");
});

test("a species' hidden recordings, shown on request", async ({ page }) => {
  await setup(page, true);
  await page.locator(".find-species-row", { hasText: "Common Blackbird" }).click();
  const rows = page.locator(".find-rec-row");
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
  await expect(page.locator(".find-rec-row:not(.find-rec-off)")).toHaveCount(2);
  await expect(page.locator(".find-rec-row.find-rec-off")).toHaveCount(1);
  await expect(page.locator(".find-rec-row:not(.find-rec-off)").nth(1)).toContainText("Garden");

  // The last hidden one put back: the checkbox goes, and the list has all three.
  await button(page.locator(".find-rec-row.find-rec-off"), "Show in search again").click();
  await expect(page.locator(".find-show-hidden")).toHaveCount(0);
  await expect(rows).toHaveCount(3);
});
