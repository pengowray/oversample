import { test, expect, Page, Route } from "@playwright/test";
import { MockDrive, mockServer } from "./drive_mock";

/**
 * Find recordings: the recording method of bat recordings on their rows (heterodyne,
 * time-expanded, frequency division, a detector's loudspeaker), shown to everyone; a
 * guess ends with "?"; the evidence is for site admins only, in the quality tag; a
 * server without the fields shows nothing.
 */

function json(route: Route, body: unknown, status = 200) {
  return route.fulfill({ status, contentType: "application/json", body: JSON.stringify(body) });
}

function rec(i: number, extra: object) {
  return {
    id: `inat:${300 + i}/0`,
    source: "inat",
    gen: "Pipistrellus",
    sp: "pipistrellus",
    en: "Common Pipistrelle",
    place: `Pond ${i}`,
    date: "2023-05-01",
    quality: "research",
    smp: 44100,
    recordist: "Jane Smith",
    licence: "http://creativecommons.org/licenses/by-nc/4.0/",
    page_url: `https://www.inaturalist.org/observations/${300 + i}`,
    audio_url: "",
    audio_via: "proxy",
    ...extra,
  };
}

const pipistrelle = {
  key: "t:1",
  gen: "Pipistrellus",
  sp: "pipistrellus",
  grp: "bats",
  en: "Common Pipistrelle",
  n: 8,
  sources: { inat: 8 },
};

/** One row per case, in this order. */
const items = [
  rec(0, { smp: 384000, voice: true }),
  rec(1, { method: "heterodyne", voice: true }),
  // A server before 2026-12-04: the file's own rate, which the row multiplies.
  rec(2, { smp: 38400, method: "time_expansion", te_factor: 10 }),
  rec(3, { method: "frequency_division", method_confidence: "low" }),
  rec(4, { smp: 48000, method: "detector_speaker" }),
  rec(5, { method: "real_time_audible" }),
  // A server from before the method: no fields.
  rec(6, {}),
  // The header gave the factor: the server's rate is the real one.
  rec(7, { smp: 384000, time_expansion: 10, method: "time_expansion", te_factor: 10 }),
];

const tags = [
  {
    id: "inat:301/0", tier: "worse", reasons: ["heterodyne"], format: null, lossless: null,
    sample_rate: null, kbps: null, wsnr_db: null, wind_share: null, handling_share: null,
    clipped: null, method: "heterodyne", te_factor: null, method_confidence: "high",
    method_evidence: ["remarks", "het_tuned"],
  },
  {
    id: "inat:305/0", tier: "lower", reasons: ["voice_over_calls"], format: "wav", lossless: true,
    sample_rate: 44100, method: "real_time_audible", method_confidence: "high",
    method_evidence: ["species_range"], voice_over_calls: true,
  },
  {
    id: "inat:300/0", tier: "normal", reasons: [], format: null, lossless: null,
    sample_rate: null, kbps: null, wsnr_db: null, wind_share: null, handling_share: null,
    clipped: null, method: "full_spectrum", te_factor: null, method_confidence: "high",
    method_evidence: ["rate_te_detector"],
  },
];

/** Stubs the search. With `admin`, signs in as a site admin whose quality tags are
 * `tags`. Returns the paths of the admin requests. */
async function setup(page: Page, admin: boolean): Promise<string[]> {
  const asked: string[] = [];
  if (admin) await mockServer(page, new MockDrive());
  await page.route("**/search/**", (route) => {
    const url = new URL(route.request().url());
    const path = url.pathname;
    if (path.includes("/search/admin/")) {
      asked.push(path);
      if (!admin) return json(route, { error: "not stubbed" }, 404);
      if (path.endsWith("/admin/me")) return json(route, { admin: true });
      if (path.endsWith("/admin/quality")) {
        const ids = (url.searchParams.get("ids") ?? "").split(",");
        return json(route, { items: tags.filter((t) => ids.includes(t.id)) });
      }
      if (path.endsWith("/admin/hidden")) return json(route, { items: [] });
      if (path.endsWith("/admin/review")) {
        const silent = url.searchParams.get("list") === "silent";
        return json(route, { items: silent ? [{ ...rec(9, { place: "Quiet wood" }), speech: 0, peak_db: -46.4, p95_db: -55, level: "faint" }] : [] });
      }
      return json(route, { error: "not stubbed" }, 404);
    }
    if (path.endsWith("/search/facets"))
      return json(route, { groups: [{ grp: "bats", n: 7, species: 1 }], countries: [], sources: [{ source: "inat", n: 7 }], rates: [], status: { inat: "ready" } });
    if (path.endsWith("/search/species"))
      return json(route, { total: 1, cursor: null, species: [pipistrelle], status: { inat: "ready" }, approx: false });
    if (path.endsWith("/search/recordings"))
      return json(route, { total: items.length, total_exact: true, cursor: null, truncated: false, items, status: { inat: "ready" } });
    return json(route, { error: "not stubbed" }, 404);
  });
  await page.goto("/");
  await page.locator("button.add-files-btn", { hasText: "Recordings library" }).click({ timeout: 30_000 });
  await expect(page.locator(".find-modal")).toBeVisible();
  await page.locator(".find-species-row", { hasText: "Common Pipistrelle" }).click();
  await expect(page.locator(".find-rec-row:not(.find-synth)")).toHaveCount(items.length);
  return asked;
}

const method = (page: Page, i: number) => page.locator(".find-rec-row:not(.find-synth)").nth(i).locator(".find-rec-method");

test("the recording method on bat rows, for a signed-out user", async ({ page }) => {
  const asked = await setup(page, false);
  // Full spectrum, real-time recordings and an older server's rows have no label.
  for (const i of [0, 5, 6]) await expect(method(page, i)).toHaveCount(0);
  await expect(method(page, 1)).toHaveText("Heterodyne recording");
  await expect(method(page, 1)).toHaveClass(/detector/);
  await expect(method(page, 1)).toHaveAttribute("title", /not the bat's/);
  await expect(method(page, 2)).toHaveText("Time-expanded ×10");
  await expect(method(page, 2)).not.toHaveClass(/detector/);
  await expect(method(page, 2)).toHaveAttribute("title", /^This file is slowed down by a factor of 10 \(time expansion\) and stored at 38\.4\u00A0kHz\. The sample rate shown is the real one, and Load opens the file at real speed\./);
  // A guess ends with "?", in italics.
  await expect(method(page, 3)).toHaveText("Frequency division?");
  await expect(method(page, 3)).toHaveClass(/guess/);
  await expect(method(page, 3)).toHaveAttribute("title", /This label is a guess/);
  await expect(method(page, 4)).toHaveText("Detector loudspeaker");
  await expect(method(page, 7)).toHaveText("Time-expanded \u00D710");
  await expect(method(page, 7)).toHaveAttribute("title", /factor is in the file's header, so the sample rate shown is the real one/);
  // It is first on the row's second line, before the recordist.
  await expect(page.locator(".find-rec-row:not(.find-synth)").nth(1).locator(".find-rec-detail")).toHaveText(/^Heterodyne recording\s*Jane Smith/);
  // A speech bubble after the sample rate when a person talks in the recording.
  const voice = page.locator(".find-rec-voice");
  await expect(voice).toHaveCount(2);
  await expect(page.locator(".find-rec-row:not(.find-synth)").nth(0).locator(".find-rec-rate .find-rec-voice svg")).toHaveCount(1);
  await expect(voice.first()).toHaveAttribute("title", "Speech detected for at least half of the recording.");
  await expect(voice.first()).toHaveAttribute("aria-label", "Contains speech");
  // The sample rate of a labelled row has the label's colour and tooltip.
  const rate = (i: number) => page.locator(".find-rec-row:not(.find-synth)").nth(i).locator(".find-rec-rate");
  await expect(rate(1)).toHaveClass(/detector/);
  await expect(rate(1)).toHaveAttribute("title", /not the bat's/);
  await expect(rate(2)).toHaveClass(/method/);
  // A time-expanded row shows the rate the bat was recorded at.
  await expect(rate(2)).toHaveText("384 kHz");
  await expect(rate(2)).toHaveAttribute("title", /stored at 38\.4\u00A0kHz/);
  await expect(rate(2)).not.toHaveClass(/detector/);
  await expect(rate(0)).not.toHaveClass(/method/);
  // No evidence and no admin request for anyone else.
  await expect(page.locator(".find-quality, .find-quality-short")).toHaveCount(0);
  await expect(page.locator(".find-modal")).not.toContainText("From:");
  expect(asked.filter((p) => p.endsWith("/admin/quality"))).toEqual([]);
});

test("the method's evidence in an admin's quality tag", async ({ page }) => {
  await setup(page, true);
  const row = (i: number) => page.locator(".find-rec-row:not(.find-synth)").nth(i);
  // Not measured, so the tag has the method alone.
  const het = row(1).locator(".find-quality");
  await expect(het).toHaveText("Worse: heterodyne recording");
  await expect(het).toHaveAttribute("title", /Method: heterodyne, high confidence\. From: the recording's text, a detector tuned to a frequency\./);
  // A detector's time expansion at the real rate is full spectrum for everyone; the
  // admin's tag says so.
  await expect(method(page, 0)).toHaveCount(0);
  await expect(row(0).locator(".find-quality")).toHaveText("time expansion detector");
  await expect(row(0).locator(".find-quality")).toHaveAttribute("title", /From: time expansion detector \(sample rate already ×10\)\./);
  // The public label stays as it is.
  await expect(method(page, 1)).toHaveText("Heterodyne recording");
  // A voice over bat calls comes before the tier word, and is not under Worse.
  await expect(row(5).locator(".find-quality")).toHaveText("voice over bat calls \u00B7 WAV, 44.1\u00A0kHz");
  await expect(row(5).locator(".find-quality")).toHaveAttribute("title", /Sorted a little below other recordings of the same quality grade/);
  // The Silent list's new level.
  await page.locator(".find-fixed-row", { has: page.locator(".find-sp-name", { hasText: /^Silent or faint$/ }) }).click();
  const fact = page.locator(".find-rec-row:not(.find-synth) .find-admin-fact");
  await expect(fact).toHaveText("Faint noise only");
  await expect(fact).toHaveAttribute("title", /Loudest point below/);
});

/** A row at 38.4 kHz, slowed down 10 times, was recorded at 384 kHz: the server lists it
 * under "96 kHz or more" (as the stub does below, by `smp`) and the row shows 384 kHz. A
 * guess has its own tooltip. */
test("a time-expanded row is listed and shown at its real rate", async ({ page }) => {
  const plain = rec(10, { smp: 48000 });
  const te = rec(11, { smp: 384000, smp_stored: 38400, method: "time_expansion", te_factor: 10 });
  const guess = rec(12, {
    smp: 441000, smp_stored: 44100, method: "time_expansion", te_factor: 10, method_confidence: "low",
  });
  const all = [plain, te, guess];
  const asked: string[] = [];
  await page.route("**/search/**", (route) => {
    const url = new URL(route.request().url());
    const path = url.pathname;
    if (path.endsWith("/search/facets"))
      return json(route, {
        groups: [{ grp: "bats", n: 3, species: 1 }], countries: [], sources: [{ source: "inat", n: 3 }],
        rates: [{ min_smp: 96000, n: 2, species: 1 }, { min_smp: 192000, n: 2, species: 1 }],
        sorts: ["best", "newest", "oldest", "longest", "shortest", "rate_high", "rate_low"],
        status: { inat: "ready" },
      });
    if (path.endsWith("/search/species"))
      return json(route, { total: 1, cursor: null, species: [pipistrelle], status: { inat: "ready" }, approx: false });
    if (path.endsWith("/search/recordings")) {
      const min = Number(url.searchParams.get("min_smp") ?? 0);
      asked.push(url.searchParams.get("min_smp") ?? "");
      const items = all.filter((r) => (r.smp as number) >= min);
      return json(route, { total: items.length, total_exact: true, cursor: null, truncated: false, items, status: { inat: "ready" } });
    }
    return json(route, { error: "not stubbed" }, 404);
  });
  await page.goto("/");
  await page.locator("button.add-files-btn", { hasText: "Recordings library" }).click({ timeout: 30_000 });
  await page.locator(".find-species-row", { hasText: "Common Pipistrelle" }).click();
  await expect(page.locator(".find-rec-row:not(.find-synth)")).toHaveCount(3);
  await page.locator("label", { hasText: "Sample rate" }).locator("select").selectOption("96000");
  await expect.poll(() => asked.at(-1)).toBe("96000");
  await expect(page.locator(".find-rec-row:not(.find-synth)")).toHaveCount(2);
  const rate = (i: number) => page.locator(".find-rec-row:not(.find-synth)").nth(i).locator(".find-rec-rate");
  await expect(rate(0)).toHaveText("384 kHz");
  await expect(method(page, 0)).toHaveText("Time-expanded \u00D710");
  await expect(rate(0)).toHaveAttribute("title", /stored at 38\.4\u00A0kHz\. The sample rate shown is the real one/);
  await expect(rate(1)).toHaveText("441 kHz?");
  await expect(method(page, 1)).toHaveText("Time-expanded \u00D710?");
  await expect(rate(1)).toHaveAttribute("title", /^This file may be slowed down by a factor of 10 \(time expansion\): it was recorded with a detector that has a time-expansion mode\..*Load opens the file at 44\.1\u00A0kHz/);
});
