import { test, expect, Page, Route, FrameLocator } from "@playwright/test";

/**
 * The synthesizers in the Recordings library, against a stubbed `/search/*` server: a
 * species' lines (src/components/find_recordings/synth.rs), their preview, Load and
 * Options, and Synths in the Source filter. The sounds and the Options pages are the
 * real ones (js/bat-voice-worker.js, synths/), except where a test says otherwise.
 */

const SPECIES = {
  bat: { gen: "Pipistrellus", sp: "pipistrellus", grp: "bats", en: "Common Pipistrelle", n: 2 },
  // No recordings, and another name on the server than in Batsune.
  serotine: { gen: "Cnephaeus", sp: "serotinus", grp: "bats", en: "Common Serotine", n: 0 },
  bird: { gen: "Turdus", sp: "merula", grp: "birds", en: "Common Blackbird", n: 2 },
  // An English name that BirdNET's list does not have.
  robin: { gen: "Erithacus", sp: "rubecula", grp: "birds", en: "Robin: the test/one", n: 0 },
  none: { gen: "Genus", sp: "nullus", grp: "bats", en: "Test Bat", n: 2 },
};

const BATSUNE_FILE = "pipistrellus-pipistrellus_search-flight_1m_synthetic.wav";

function json(route: Route, body: unknown) {
  return route.fulfill({
    status: 200,
    contentType: "application/json",
    headers: { "Access-Control-Allow-Origin": "*" },
    body: JSON.stringify(body),
  });
}

/** Serves the species, and two recordings for each that has some. Returns the
 *  addresses asked for. */
async function stubSearch(page: Page): Promise<string[]> {
  const asked: string[] = [];
  await page.route("**/search/**", (route) => {
    const url = new URL(route.request().url());
    asked.push(url.href);
    if (url.pathname.endsWith("/search/facets")) {
      return json(route, {
        groups: [{ grp: "bats", n: 40, species: 3 }],
        countries: [{ cc: "GB", name: "United Kingdom", n: 40, species: 4 }],
        sources: [
          { source: "xc", n: 30 },
          { source: "inat", n: 10 },
        ],
        sorts: ["best", "source_grade", "newest"],
        rates: [{ min_smp: 192000, n: 10, species: 3 }],
        status: { xc: "ready" },
      });
    }
    if (url.pathname.endsWith("/search/species")) {
      return json(route, {
        total: Object.keys(SPECIES).length,
        cursor: null,
        approx: false,
        status: { xc: "ready" },
        species: Object.values(SPECIES).map((s) => ({
          key: `b:${s.gen} ${s.sp}`,
          rank: 0,
          sources: { xc: s.n },
          ...s,
        })),
      });
    }
    const wanted = url.searchParams.get("species");
    const s = Object.values(SPECIES).find((s) => `b:${s.gen} ${s.sp}` === wanted) ?? SPECIES.bat;
    const items = Array.from({ length: s.n }, (_, i) => ({
      id: `xc:${100 + i}`,
      source: "xc",
      gen: s.gen,
      sp: s.sp,
      en: s.en,
      country: "United Kingdom",
      place: `Pond ${i}`,
      smp: 384000,
      len_s: 10,
      audio_url: "",
      audio_via: "xc",
    }));
    return json(route, {
      total: items.length,
      total_exact: true,
      by_source: { xc: items.length },
      cursor: null,
      truncated: false,
      items,
      status: { xc: "ready" },
    });
  });
  return asked;
}

async function openLibrary(page: Page) {
  const button = page.locator("button.add-files-btn", { hasText: "Recordings library" });
  await expect(button).toBeVisible({ timeout: 30_000 });
  await button.click();
  await expect(page.locator(".find-modal")).toBeVisible();
}

async function openSpecies(page: Page, name: string) {
  await page.locator(".find-species").getByText(name, { exact: true }).click();
  await expect(page.locator(".find-detail-head h3")).toContainText(name);
}

const line = (page: Page, synth: string) => page.locator(".find-synth", { hasText: synth });
const files = (page: Page, name: string | RegExp) => page.locator(".file-item", { hasText: name });

/** Opens a line's Options and waits for the page in it. */
async function openOptions(page: Page, synth: string): Promise<FrameLocator> {
  await line(page, synth).getByRole("button", { name: `${synth} options` }).click();
  await expect(page.locator(".synth-options")).toBeVisible();
  await expect(page.locator(".synth-options-note")).toHaveCount(0, { timeout: 30_000 });
  return page.frameLocator(".synth-options iframe");
}

/** Replaces the Options pages with `body`, whose script can call `tell(message)`. */
async function fakePage(page: Page, script: string) {
  await page.route("**/synths/*/index.html?**", (route) =>
    route.fulfill({
      contentType: "text/html",
      body: `<!DOCTYPE html><button>In the page</button><script>
        const tell = (m) => parent.postMessage({ app: "oversample-synth", ...m }, "*");
        ${script}
      </script>`,
    }),
  );
}

test.beforeEach(async ({ page }) => {
  await stubSearch(page);
  await page.goto("/");
  await openLibrary(page);
});

test("species have the synthesizers that can make them", async ({ page }) => {
  // The lists of many species have none.
  await expect(page.locator(".find-rec-row")).toHaveCount(2);
  await expect(page.locator(".find-synth")).toHaveCount(0);
  await page.locator(".find-fixed-row", { hasText: "Soundscapes" }).click();
  await expect(page.locator(".find-synth")).toHaveCount(0);

  await openSpecies(page, "Common Pipistrelle");
  await expect(line(page, "Batsune")).toContainText("Synth: Batsune");
  await expect(line(page, "Batsune")).toContainText("Physical model of the bat\u2019s voice");

  // The other name, and no recordings.
  await openSpecies(page, "Common Serotine");
  await expect(line(page, "Batsune")).toBeVisible();
  await expect(page.locator(".find-rec-row")).toHaveCount(0);

  await openSpecies(page, "Common Blackbird");
  const dream = line(page, "BirdNET dream");
  await expect(dream).toContainText(/Made from what BirdNET listens for \u00B7 (\d+% match|weak match \(\d+%\))/);
  await expect(dream.locator(".find-synth-note")).toHaveAttribute(
    "title",
    /^BirdNET\+ V3\.0\u2019s confidence that this sound is the species: \d+%$/,
  );
  await expect(line(page, "Batsune")).toHaveCount(0);

  await openSpecies(page, "Test Bat");
  await expect(page.locator(".find-rec-row")).toHaveCount(2);
  await expect(page.locator(".find-synth")).toHaveCount(0);
});

test("a species with a weak dream still has its line, in grey", async ({ page }) => {
  // names.bin with one entry: the blackbird at 38%.
  const hash = [..."turdus merula"].reduce(
    (h, c) => Math.imul(h ^ c.charCodeAt(0), 0x01000193) >>> 0,
    0x811c9dc5,
  );
  const bin = Buffer.alloc(15);
  bin.write("DRN1", 0);
  bin.writeUInt32LE(1, 4);
  bin.writeUInt32LE(hash, 8);
  bin.writeUInt16LE(7, 12);
  bin.writeUInt8(38, 14);
  await page.route("**/names.bin?**", (route) => route.fulfill({ body: bin }));
  await openSpecies(page, "Common Blackbird");
  await expect(line(page, "BirdNET dream")).toContainText("weak match (38%)");
  await expect(line(page, "BirdNET dream")).toHaveClass(/weak/);
});

test("preview makes the sound and plays it, and Load opens the same sound", async ({ page }) => {
  await openSpecies(page, "Common Pipistrelle");
  const batsune = line(page, "Batsune");
  await batsune.locator(".find-rec-preview").click();
  const player = page.locator(".find-player");
  await expect(player).toContainText("Batsune: Common Pipistrelle");
  // 500 kHz, so it plays in one of the bat modes.
  await expect(player.locator(".find-player-mode").first()).toBeVisible();
  const played = () =>
    page.evaluate(() => (window as any).__oversample_test().findPreview?.mode ?? null);
  await expect.poll(played, { timeout: 30_000 }).not.toBeNull();
  await expect(player).not.toContainText("Making the sound");

  await batsune.locator(".find-rec-load").click();
  await expect(page.locator(".find-modal")).toBeHidden({ timeout: 30_000 });
  await expect(files(page, BATSUNE_FILE)).toHaveCount(1);

  // The same sound again: the open file is selected.
  await openLibrary(page);
  await openSpecies(page, "Common Pipistrelle");
  await line(page, "Batsune").locator(".find-rec-load").click();
  await expect(page.locator(".find-modal")).toBeHidden({ timeout: 30_000 });
  await expect(files(page, "_synthetic.wav")).toHaveCount(1);
});

test("Load takes over the preview's render, and Stop ends it", async ({ page }) => {
  // A worker that answers when the test says so, and counts how often it starts.
  await page.evaluate(() => {
    const w = window as any;
    w.made = [];
    w.ended = 0;
    w.Worker = class extends EventTarget {
      onmessage: ((e: unknown) => void) | null = null;
      onerror = null;
      constructor(readonly url: string) {
        super();
      }
      postMessage(job: unknown) {
        w.made.push({ worker: this, job });
      }
      terminate() {
        w.ended++;
      }
    };
  });
  const counts = () => page.evaluate(() => [(window as any).made.length, (window as any).ended]);
  await openSpecies(page, "Common Pipistrelle");
  const preview = line(page, "Batsune").locator(".find-rec-preview");
  await preview.click();
  await expect(page.locator(".find-player")).toContainText("Making the sound");
  expect(await counts()).toEqual([1, 0]);
  // Stop.
  await preview.click();
  await expect(page.locator(".find-player")).toHaveCount(0);
  expect(await counts()).toEqual([1, 1]);

  // Another species' preview ends the first.
  await preview.click();
  await openSpecies(page, "Common Serotine");
  await line(page, "Batsune").locator(".find-rec-preview").click();
  await expect.poll(counts).toEqual([3, 2]);

  // Load goes on with the render of the preview.
  await line(page, "Batsune").locator(".find-rec-load").click();
  await expect(page.locator(".find-load-status")).toContainText(
    "Making the sound: Batsune: Common Serotine",
  );
  expect(await counts()).toEqual([3, 2]);
  await page.evaluate(() => {
    const { worker, job } = (window as any).made.at(-1);
    worker.onmessage({ data: { kind: "error", id: job.id, message: "no such species" } });
  });
  await expect(page.locator(".find-modal .xc-error")).toContainText(
    "Could not make the sound: Batsune: Common Serotine (no such species)",
  );
  await expect.poll(counts).toEqual([3, 3]);

  // Closing the library ends a preview's render.
  await line(page, "Batsune").locator(".find-rec-preview").click();
  await expect.poll(counts).toEqual([4, 3]);
  await page.keyboard.press("Escape");
  await expect(page.locator(".find-modal")).toBeHidden();
  await expect.poll(counts).toEqual([4, 4]);
});

test("a dream loads as a synthetic sound, not a recording", async ({ page }) => {
  await openSpecies(page, "Common Blackbird");
  await line(page, "BirdNET dream").locator(".find-rec-preview").click();
  const player = page.locator(".find-player");
  await expect(player).toContainText("BirdNET dream: Common Blackbird");
  await expect(player).not.toContainText("Making the sound", { timeout: 30_000 });
  await line(page, "BirdNET dream").locator(".find-rec-load").click();
  await expect(page.locator(".find-modal")).toBeHidden({ timeout: 30_000 });
  await expect(files(page, /BirdNET dream\.wav/)).toHaveCount(1);
  const info = page.locator(".right-sidebar");
  await expect(info).toContainText("Synthetic sound, not a recording");
  await expect(info).toContainText("Turdus merula");
});

test("Synths in the Source filter", async ({ page }) => {
  await openSpecies(page, "Common Pipistrelle");
  await expect(line(page, "Batsune")).toBeVisible();
  const button = page.locator(".find-source-select");
  await button.click();
  const menu = page.locator(".find-source-menu");
  const synths = menu.locator(".find-source-opt", { hasText: "Synths" });
  const all = menu.locator(".find-source-opt", { hasText: "All sources" });
  await expect(menu.locator(".find-source-opt").last()).toHaveText("Synths");
  await synths.click();
  await expect(button).toHaveText(/2 of 3 sources/);
  await expect(all.locator("input")).not.toBeChecked();
  await expect(page.locator(".find-synth")).toHaveCount(0);
  await all.click();
  await expect(button).toHaveText(/All sources/);
  await expect(all.locator("input")).toBeChecked();
  await expect(synths.locator("input")).toBeChecked();
  // All sources can't be unticked by itself.
  await all.click();
  await expect(all.locator("input")).toBeChecked();
  await synths.click();

  // Kept over a reload, and the server is not told.
  const asked = await stubSearch(page);
  await page.reload();
  await openLibrary(page);
  await expect(button).toHaveText(/2 of 3 sources/);
  await openSpecies(page, "Common Pipistrelle");
  await expect(page.locator(".find-rec-row")).toHaveCount(2);
  await expect(page.locator(".find-synth")).toHaveCount(0);
  expect(asked.filter((u) => /synth|sources=/.test(u))).toEqual([]);
});

test("the Sample rate filter leaves out synths below it", async ({ page }) => {
  await openSpecies(page, "Common Blackbird");
  await expect(line(page, "BirdNET dream")).toBeVisible();
  await page.locator("select.find-rate-select").selectOption("192000");
  await expect(page.locator(".find-synth")).toHaveCount(0);
  await openSpecies(page, "Common Pipistrelle");
  await expect(page.locator(".find-synth")).toHaveCount(1);
  await expect(line(page, "Batsune")).toBeVisible();
});

for (const [species, synth, file] of [
  ["Common Pipistrelle", "Batsune", BATSUNE_FILE],
  ["Common Blackbird", "BirdNET dream", "BirdNET dream.wav"],
]) {
  test(`${synth} options: the page's Load opens a file, Escape closes the dialog`, async ({ page }) => {
    await openSpecies(page, species);
    await openOptions(page, synth);
    await expect(page.locator(".synth-options .modal-title")).toHaveText(`${synth}: ${species}`);
    // The page has the keyboard from the start.
    await expect(page.locator(".synth-options iframe")).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(page.locator(".synth-options")).toHaveCount(0);
    await expect(page.locator(".find-modal")).toBeVisible();

    const frame = await openOptions(page, synth);
    await frame.getByRole("button", { name: "Load", exact: true }).click();
    await expect(page.locator(".synth-options")).toHaveCount(0, { timeout: 60_000 });
    await expect(page.locator(".find-modal")).toBeHidden();
    await expect(files(page, file)).toHaveCount(1);

    // The unchanged sound is the one that the line's Load opens.
    await openLibrary(page);
    await openSpecies(page, species);
    await line(page, synth).locator(".find-rec-load").click();
    await expect(page.locator(".find-modal")).toBeHidden({ timeout: 60_000 });
    await expect(page.locator(".file-item")).toHaveCount(1);
  });
}

test("an unchanged dream is one file from the line and from Options, under the library's name", async ({
  page,
}) => {
  await openSpecies(page, SPECIES.robin.en);
  await line(page, "BirdNET dream").locator(".find-rec-load").click();
  await expect(page.locator(".find-modal")).toBeHidden({ timeout: 60_000 });
  await expect(files(page, "Robin the testone BirdNET dream.wav")).toHaveCount(1);

  await openLibrary(page);
  await openSpecies(page, SPECIES.robin.en);
  const frame = await openOptions(page, "BirdNET dream");
  await frame.getByRole("button", { name: "Load", exact: true }).click();
  await expect(page.locator(".synth-options")).toHaveCount(0, { timeout: 60_000 });
  await expect(page.locator(".find-modal")).toBeHidden();
  await expect(page.locator(".file-item")).toHaveCount(1);
});

test("options: only messages of the page in the dialog count", async ({ page }) => {
  await fakePage(page, `addEventListener("click", () => tell({ type: "ready" }));`);
  await openSpecies(page, "Common Pipistrelle");
  await line(page, "Batsune").locator(".find-synth-options").click();
  await expect(page.locator(".synth-options-note")).toHaveText("Loading options\u2026");
  await page.evaluate(() => {
    for (const type of ["ready", "close"]) {
      window.postMessage({ app: "oversample-synth", type }, "*");
    }
  });
  await page.waitForTimeout(300);
  await expect(page.locator(".synth-options-note")).toHaveText("Loading options\u2026");
  // The app's own Back and close button.
  await page.goBack();
  await expect(page.locator(".synth-options")).toHaveCount(0);
  await expect(page.locator(".find-modal")).toBeVisible();
});

test("options: a page that never gets ready can be tried again", async ({ page }) => {
  let answers = false;
  await page.route("**/synths/*/index.html?**", (route) =>
    route.fulfill({
      contentType: "text/html",
      body: answers
        ? `<script>parent.postMessage({ app: "oversample-synth", type: "ready" }, "*")</script>`
        : "<p>Nothing</p>",
    }),
  );
  await openSpecies(page, "Common Pipistrelle");
  await line(page, "Batsune").locator(".find-synth-options").click();
  await expect(page.locator(".synth-options-note")).toHaveText("Loading options\u2026");
  await expect(page.locator(".synth-options-note")).toContainText("Could not load the options.", {
    timeout: 30_000,
  });
  answers = true;
  await page.locator(".synth-options-note button").click();
  await expect(page.locator(".synth-options-note")).toHaveCount(0);
});

test("options: a file that does not open is an error in the dialog", async ({ page }) => {
  await fakePage(
    page,
    `tell({ type: "ready" });
     document.querySelector("button").onclick = () =>
       tell({ type: "load", name: "broken_synthetic.wav", wav: new ArrayBuffer(8) });`,
  );
  await openSpecies(page, "Common Pipistrelle");
  const frame = await openOptions(page, "Batsune");
  await frame.getByRole("button").click();
  await expect(page.locator(".synth-options .xc-error")).toContainText(
    "Could not open broken_synthetic.wav",
  );
  await expect(page.locator(".find-modal")).toBeVisible();
  await expect(page.locator(".file-item")).toHaveCount(0);
});
