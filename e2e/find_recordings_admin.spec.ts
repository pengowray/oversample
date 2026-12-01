import { test, expect, Page, Route } from "@playwright/test";
import { MockDrive, mockServer } from "./drive_mock";

/**
 * Find recordings, signed in as a site admin (the admin routes are stubbed): the
 * Likely talking and Silent lists, Hide from search on their rows, and a server older
 * than the lists.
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

/** Signs in as an admin; `review` false answers the review lists with 404. */
async function setup(page: Page, review: boolean) {
  await mockServer(page, new MockDrive());
  const hidden = new Set<string>();
  const talking = [rec(0, { speech: 0.9 }), rec(1, { speech: 0.42 })];
  const silent = [rec(2, { level: "none" }), rec(3, { level: "quiet" })];
  await page.route("**/search/**", (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path.endsWith("/search/facets"))
      return json(route, { groups: [], countries: [], sources: [{ source: "xc", n: 10 }], rates: [], status: { xc: "ready" } });
    if (path.endsWith("/search/species"))
      return json(route, { total: 0, cursor: null, species: [], status: { xc: "ready" }, approx: false });
    if (path.endsWith("/search/recordings"))
      return json(route, { total: 0, total_exact: true, cursor: null, truncated: false, items: [], status: { xc: "ready" } });
    return json(route, { error: "not stubbed" }, 404);
  });
  // Registered last, so it is matched first.
  await page.route("**/search/admin/**", (route) => {
    const req = route.request();
    const url = new URL(req.url());
    if (url.pathname.endsWith("/admin/me")) return json(route, { admin: true });
    if (url.pathname.endsWith("/admin/hidden")) return json(route, { items: [...hidden].map((id) => rec(9, { id })) });
    if (url.pathname.endsWith("/admin/hide")) {
      hidden.add(JSON.parse(req.postData() ?? "{}").id);
      return json(route, { ok: true });
    }
    if (url.pathname.endsWith("/admin/review")) {
      if (!review) return route.fulfill({ status: 404, body: "Not Found" });
      const list = url.searchParams.get("list") === "talking" ? talking : silent;
      return json(route, { items: list.filter((r) => !hidden.has(r.id)) });
    }
    return json(route, { error: "not stubbed" }, 404);
  });
  await page.goto("/");
  await page.locator("button.add-files-btn", { hasText: "Find recordings" }).click({ timeout: 30_000 });
  await expect(page.locator(".find-modal")).toBeVisible();
}

const listRow = (page: Page, name: string) =>
  page.locator(".find-fixed-row", { has: page.locator(".find-sp-name", { hasText: new RegExp(`^${name}$`) }) });

test("admin review lists: measures, Hide from search, counts", async ({ page }) => {
  await setup(page, true);
  await expect(listRow(page, "Hidden recordings").locator(".find-sp-count")).toHaveText("0");
  await expect(listRow(page, "Likely talking").locator(".find-sp-count")).toHaveText("2");
  await expect(listRow(page, "Silent").locator(".find-sp-count")).toHaveText("2");

  await listRow(page, "Likely talking").click();
  await expect(page.locator(".find-detail-sub").first()).toHaveText("2 recordings, most speech first");
  const first = page.locator(".find-rec-row").first();
  await expect(first).toContainText("Speech in 90% of the clip");
  // Shown without hovering over the row.
  await page.mouse.move(1, 1);
  await expect(first.locator(".find-admin-hide")).toHaveCSS("opacity", "1");
  await first.locator(".find-admin-hide").click();
  await expect(page.locator(".find-rec-row")).toHaveCount(1);
  await expect(page.locator(".find-rec-row").first()).toContainText("Speech in 42% of the clip");
  await expect(listRow(page, "Likely talking").locator(".find-sp-count")).toHaveText("1");
  await expect(listRow(page, "Hidden recordings").locator(".find-sp-count")).toHaveText("1");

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
