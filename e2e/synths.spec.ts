import { readFileSync } from "node:fs";
import { test, expect, Page, Route, FrameLocator, Locator } from "@playwright/test";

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
  // The song has another scientific name: BirdNET's list has Nannus troglodytes.
  wren: { gen: "Troglodytes", sp: "troglodytes", grp: "birds", en: "Eurasian Wren", n: 0 },
  // Two species with one English name.
  treeFrog: { gen: "Hyla", sp: "arborea", grp: "frogs", en: "Common Tree Frog", n: 0 },
  whipFrog: { gen: "Polypedates", sp: "leucomystax", grp: "frogs", en: "Common Tree Frog", n: 0 },
  none: { gen: "Genus", sp: "nullus", grp: "bats", en: "Test Bat", n: 2 },
};

/** A recording's row. A synth's row has .find-synth too. */
const RECORDING = ".find-rec-row:not(.find-synth)";
const BATSUNE_FILE = "common-pipistrelle_search-flight_1m_synthetic.wav";
/** The start of a line in the Info panel, and what follows in grey. */
const SYNTHETIC = "Synthetic sound (not a recording)";

function json(route: Route, body: unknown) {
  return route.fulfill({
    status: 200,
    contentType: "application/json",
    headers: { "Access-Control-Allow-Origin": "*" },
    body: JSON.stringify(body),
  });
}

/** A mono 16-bit WAV of noise. */
function noiseWav(rate: number, seconds: number): Buffer {
  const n = rate * seconds;
  const b = Buffer.alloc(44 + n * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(rate, 24);
  b.writeUInt32LE(rate * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(n * 2, 40);
  let seed = 777;
  for (let i = 0; i < n; i++) {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    b.writeInt16LE(Math.round((seed / 0xffffffff - 0.5) * 8000), 44 + i * 2);
  }
  return b;
}

/** The fields of a WAV file's GUANO metadata. */
function guanoOf(wav: Buffer): Record<string, string> {
  const at = wav.lastIndexOf("guan");
  const text = wav.toString("utf8", at + 8, at + 8 + wav.readUInt32LE(at + 4));
  const lines = text.split("\n").filter((l) => l.includes(":"));
  return Object.fromEntries(
    lines.map((l) => [l.slice(0, l.indexOf(":")).trim(), l.slice(l.indexOf(":") + 1).trim()]),
  );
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
      file_type: "wav",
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

/** Opens a species by its scientific name. */
async function openScientific(page: Page, name: string) {
  await page.locator(".find-species-row", { hasText: name }).click();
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

const isPlaying = (page: Page): Promise<boolean> =>
  page.evaluate(() => (window as any).__oversample_test().isPlaying);

test.beforeEach(async ({ page }) => {
  await stubSearch(page);
  await page.goto("/");
  await openLibrary(page);
});

test("species have the synthesizers that can make them", async ({ page }) => {
  // The lists of many species have none.
  await expect(page.locator(RECORDING)).toHaveCount(2);
  await expect(page.locator(".find-synth")).toHaveCount(0);
  await page.locator(".find-fixed-row", { hasText: "Soundscapes" }).click();
  await expect(page.locator(".find-synth")).toHaveCount(0);

  await openSpecies(page, "Common Pipistrelle");
  await expect(line(page, "Batsune").locator(".find-rec-type")).toHaveAttribute(
    "aria-label",
    "Synthetic sound",
  );
  // Words, not the Play sign of a recording.
  await expect(line(page, "Batsune").locator(".find-rec-preview")).toHaveText("Play synth");
  await expect(page.locator(`${RECORDING} .find-rec-type`).first()).toHaveText(
    "WAV",
  );
  await expect(line(page, "Batsune")).toContainText("Physics-based model of the bat\u2019s voice");
  // Load looks like Options: only a recording's Load is filled.
  const fill = (el: Locator) => el.evaluate((e) => getComputedStyle(e).backgroundColor);
  const load = await fill(line(page, "Batsune").locator(".find-rec-load"));
  expect(load).toBe(await fill(line(page, "Batsune").locator(".find-synth-options")));
  expect(load).not.toBe(await fill(page.locator(`${RECORDING} .find-rec-load`).first()));

  // The other name, and no recordings.
  await openSpecies(page, "Common Serotine");
  await expect(line(page, "Batsune")).toBeVisible();
  await expect(page.locator(RECORDING)).toHaveCount(0);

  await openSpecies(page, "Common Blackbird");
  const dream = line(page, "BirdNET dream");
  await expect(dream.locator(".find-synth-note")).toHaveText(
    /^\d+% match$/,
  );
  await expect(dream.locator(".find-synth-note")).toHaveAttribute(
    "title",
    /^BirdNET\+ V3\.0\u2019s confidence that it hears this species: \d+%$/,
  );
  await expect(line(page, "Batsune")).toHaveCount(0);

  await openSpecies(page, "Test Bat");
  await expect(page.locator(RECORDING)).toHaveCount(2);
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
  await expect(line(page, "BirdNET dream")).toContainText("38% match");
  await expect(line(page, "BirdNET dream")).toHaveClass(/weak/);
});

test("preview makes the sound and plays it, and Load opens the same sound", async ({ page }) => {
  await openSpecies(page, "Common Pipistrelle");
  const batsune = line(page, "Batsune");
  await batsune.locator(".find-rec-preview").click();
  const player = page.locator(".find-player");
  await expect(player).toContainText("Batsune, Common Pipistrelle");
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
    "Making the sound: Batsune, Common Serotine",
  );
  expect(await counts()).toEqual([3, 2]);
  await page.evaluate(() => {
    const { worker, job } = (window as any).made.at(-1);
    worker.onmessage({ data: { kind: "error", id: job.id, message: "no such species" } });
  });
  await expect(page.locator(".find-modal .xc-error")).toContainText(
    "Could not make the sound: Batsune, Common Serotine (no such species)",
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
  await expect(player).toContainText("BirdNET dream, Common Blackbird");
  await expect(player).not.toContainText("Making the sound", { timeout: 30_000 });
  await line(page, "BirdNET dream").locator(".find-rec-load").click();
  await expect(page.locator(".find-modal")).toBeHidden({ timeout: 30_000 });
  const file = files(page, /Common Blackbird, BirdNET dream \d+ \(synthetic\)\.wav/);
  await expect(file).toHaveCount(1);
  await expect(file.locator(".file-item-info .badge-fact").last()).toHaveText("Synth");
  const info = page.locator(".right-sidebar");
  await expect(info).toContainText(SYNTHETIC);
  await expect(info).toContainText("Common Blackbird (Turdus merula)");
  await expect(info).not.toContainText("Scientific name");

  // An export says what the sound is, and has the scientific name in the synth's own
  // fields only.
  await page.locator(".toolbar").getByRole("button", { name: "Export\u2026" }).click();
  const [download] = await Promise.all([
    page.waitForEvent("download"),
    page.getByRole("button", { name: /Export whole file/ }).click(),
  ]);
  const wav = readFileSync(await download.path());
  const fields = guanoOf(wav);
  expect(fields.Note).toBe("Synthetic sound (not a recording).");
  expect(fields["Oversample|Synth|Name"]).toBe("BirdNET dream");
  expect(fields["Oversample|Synth|Imitates"]).toBe("Common Blackbird (Turdus merula)");
  const settings = JSON.parse(fields["Oversample|Synth|Settings"]);
  expect(settings.synth).toBe("birdnet-dream");
  expect(settings.settings).toHaveLength(80);
  expect(settings.oversample_version).toBe(fields["Oversample|App|Version"]);
  expect(download.suggestedFilename()).toContain("(synthetic)");
  for (const [key, value] of [...Object.entries(fields), ["name", download.suggestedFilename()]]) {
    if (!key.startsWith("Oversample|Synth|")) expect(`${key}: ${value}`).not.toContain("merula");
  }

  // Opened from disk, it is still a synth.
  await page
    .locator('input[type="file"]')
    .first()
    .setInputFiles({ name: "from-disk.wav", mimeType: "audio/wav", buffer: wav });
  await expect(files(page, "from-disk.wav").locator(".file-item-info")).toContainText("Synth");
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
  await expect(page.locator(RECORDING)).toHaveCount(2);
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
  ["Common Blackbird", "BirdNET dream", /BirdNET dream \d+ \(synthetic\)\.wav/],
]) {
  test(`${synth} options: the page's Load opens a file, Escape closes the dialog`, async ({ page }) => {
    await openSpecies(page, species);
    await openOptions(page, synth);
    await expect(page.locator(".synth-options .modal-title")).toHaveText(`${synth} options`);
    await expect(page.locator(".synth-options iframe")).toHaveAttribute("title", `${synth} options`);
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
  await expect(files(page, /Robin the testone, BirdNET dream \d+ \(synthetic\)\.wav/)).toHaveCount(1);

  await openLibrary(page);
  await openSpecies(page, SPECIES.robin.en);
  const frame = await openOptions(page, "BirdNET dream");
  await frame.getByRole("button", { name: "Load", exact: true }).click();
  await expect(page.locator(".synth-options")).toHaveCount(0, { timeout: 60_000 });
  await expect(page.locator(".find-modal")).toBeHidden();
  await expect(page.locator(".file-item")).toHaveCount(1);
});

test("two species with one English name each have their dream", async ({ page }) => {
  for (const name of ["Hyla arborea", "Polypedates leucomystax"]) {
    await openScientific(page, name);
    await line(page, "BirdNET dream").locator(".find-rec-load").click();
    await expect(page.locator(".find-modal")).toBeHidden({ timeout: 60_000 });
    await expect(files(page, /Common Tree Frog, BirdNET dream \d+/).last()).toHaveClass(/active/);
    await expect(page.locator(".right-sidebar")).toContainText(`Common Tree Frog (${name})`);
    await openLibrary(page);
  }
  await expect(page.locator(".file-item")).toHaveCount(2);
});

test("an unchanged dream from Options has the library's names of the species", async ({ page }) => {
  await openSpecies(page, SPECIES.wren.en);
  const frame = await openOptions(page, "BirdNET dream");
  await frame.getByRole("button", { name: "Load", exact: true }).click();
  await expect(page.locator(".find-modal")).toBeHidden({ timeout: 60_000 });
  await expect(
    files(page, /Eurasian Wren, BirdNET dream \d+ \(synthetic\)\.wav/),
  ).toHaveCount(1);
  const info = page.locator(".right-sidebar");
  await expect(info).toContainText(SYNTHETIC);
  await expect(info).toContainText("Eurasian Wren (Troglodytes troglodytes)");
});

test("Options go back to the species they were opened for", async ({ page }) => {
  await openSpecies(page, SPECIES.bird.en);
  const dream = await openOptions(page, "BirdNET dream");
  const back = dream.getByRole("button", { name: "Back to Common Blackbird" });
  await expect(dream.locator("#start")).toHaveValue("Common Blackbird");
  await expect(back).toBeHidden();
  await dream.locator("#dice").click();
  await expect(dream.locator("#start")).not.toHaveValue("Common Blackbird");
  await back.click();
  await expect(dream.locator("#start")).toHaveValue("Common Blackbird");
  await expect(back).toBeHidden();
  await page.locator(".synth-options .modal-close").click();

  await openSpecies(page, SPECIES.bat.en);
  const bat = await openOptions(page, "Batsune");
  const toBat = bat.getByRole("button", { name: "Back to Common pipistrelle" });
  await expect(toBat).toBeHidden();
  const first = await bat.locator("#species").inputValue();
  await bat.locator("#species").selectOption({ index: 3 });
  await toBat.click();
  await expect(bat.locator("#species")).toHaveValue(first);
  await expect(toBat).toBeHidden();
});

test("a changed dream has a name of its own and no species", async ({ page }) => {
  // The page names a changed song with a code.
  await fakePage(
    page,
    `tell({ type: "ready" });
     document.querySelector("button").onclick = () => {
       const b = new DataView(new ArrayBuffer(44 + 64000));
       const text = (at, s) => [...s].forEach((c, i) => b.setUint8(at + i, c.charCodeAt(0)));
       text(0, "RIFF"); b.setUint32(4, 36 + 64000, true); text(8, "WAVEfmt ");
       b.setUint32(16, 16, true); b.setUint16(20, 1, true); b.setUint16(22, 1, true);
       b.setUint32(24, 32000, true); b.setUint32(28, 64000, true);
       b.setUint16(32, 2, true); b.setUint16(34, 16, true);
       text(36, "data"); b.setUint32(40, 64000, true);
       for (let i = 0; i < 32000; i++) b.setInt16(44 + i * 2, 8000 * Math.sin(i / 3), true);
       tell({ type: "load", name: "Common Blackbird, BirdNET dream changed 3f2a1 (synthetic).wav", wav: b.buffer });
     };`,
  );
  await openSpecies(page, "Common Blackbird");
  const frame = await openOptions(page, "BirdNET dream");
  await frame.getByRole("button").click();
  await expect(page.locator(".find-modal")).toBeHidden({ timeout: 30_000 });
  await expect(files(page, "Common Blackbird, BirdNET dream changed 3f2a1 (synthetic).wav")).toHaveCount(1);
  const info = page.locator(".right-sidebar");
  await expect(info).toContainText(SYNTHETIC);
  await expect(info).not.toContainText("Turdus merula");
});

test("a sound that was made but does not open says so", async ({ page }) => {
  await page.evaluate(() => {
    (window as any).Worker = class extends EventTarget {
      onmessage: ((e: unknown) => void) | null = null;
      onerror = null;
      postMessage() {
        setTimeout(() => this.onmessage?.({ data: { wav: new ArrayBuffer(8), fileName: "a.wav" } }), 0);
      }
      terminate() {}
    };
  });
  await openSpecies(page, "Common Blackbird");
  await line(page, "BirdNET dream").locator(".find-rec-load").click();
  await expect(page.locator(".find-modal .xc-error")).toContainText(
    /Could not open BirdNET dream, Common Blackbird \(.+\)/,
  );
});

test("Options stop the main player", async ({ page }) => {
  await fakePage(page, `tell({ type: "ready" });`);
  await page.keyboard.press("Escape");
  await expect(page.locator(".find-modal")).toHaveCount(0);
  await page
    .locator('input[type="file"]')
    .first()
    .setInputFiles({ name: "long.wav", mimeType: "audio/wav", buffer: noiseWav(44100, 40) });
  await expect(page.locator(".band-gutter").first()).toBeVisible({ timeout: 30_000 });
  await page.locator(".play-main-btn").click();
  await expect.poll(() => isPlaying(page)).toBe(true);
  await openLibrary(page);
  await openSpecies(page, "Common Blackbird");
  expect(await isPlaying(page)).toBe(true);
  await openOptions(page, "BirdNET dream");
  await expect.poll(() => isPlaying(page)).toBe(false);
});

test("a random recording does not play behind Options", async ({ page }) => {
  await fakePage(page, `tell({ type: "ready" });`);
  await page.route("**/search/facets**", (route) =>
    json(route, {
      groups: [],
      countries: [],
      sources: [{ source: "xc", n: 30 }],
      sorts: ["best", "source_grade"],
      rates: [{ min_smp: 192000, n: 10, species: 3 }],
      supports_random: true,
      status: { xc: "ready" },
    }),
  );
  let answer!: () => void;
  const held = new Promise<void>((r) => (answer = r));
  await page.route("**/search/random/recording**", async (route) => {
    await held;
    return json(route, {
      item: {
        id: "inat:900/0",
        source: "inat",
        gen: "Turdus",
        sp: "merula",
        en: "Common Blackbird",
        place: "Pond 900",
        smp: 44100,
        len_s: 5,
        audio_via: "direct",
        audio_url: "https://sounds.example/900.wav",
      },
      total: 2,
    });
  });
  await page.route("https://sounds.example/**", (route) =>
    route.fulfill({
      contentType: "audio/wav",
      headers: { "Access-Control-Allow-Origin": "*" },
      body: noiseWav(44100, 5),
    }),
  );
  await page.reload();
  await openLibrary(page);
  await openSpecies(page, "Common Blackbird");
  await page.getByRole("button", { name: "Random recording" }).click();
  await openOptions(page, "BirdNET dream");
  answer();
  await expect(page.locator(".find-random-pick")).toContainText("Pond 900");
  await page.waitForTimeout(500);
  await expect(page.locator(".find-player")).toHaveCount(0);
  expect(await page.locator(".find-modal audio").evaluate((a: HTMLAudioElement) => a.paused)).toBe(
    true,
  );
  // It is in the list, and plays from there.
  await page.locator(".synth-options .modal-close").click();
  await page.locator(".find-random-pick .find-rec-preview").click();
  await expect(page.locator(".find-player")).toHaveAttribute("data-state", "playing");
});

test("options: a page that is still loading is seen, and gets the keyboard when ready", async ({
  page,
}) => {
  await fakePage(
    page,
    `tell({ type: "loading" });
     document.querySelector("button").onclick = () => tell({ type: "ready" });`,
  );
  await openSpecies(page, "Common Blackbird");
  const frame = await openOptions(page, "BirdNET dream");
  const iframe = page.locator(".synth-options iframe");
  await expect(iframe).not.toBeFocused();
  await frame.getByRole("button", { name: "In the page" }).click();
  await expect(iframe).toBeFocused();
});

test("options: BirdNET dream shows why its sounds did not load, with Retry", async ({ page }) => {
  await page.route("**/synths/dream/songs.bin?**", (route) => route.abort());
  await openSpecies(page, "Common Blackbird");
  const frame = await openOptions(page, "BirdNET dream");
  await expect(frame.getByRole("alert")).toContainText("load the sounds");
  await page.unroute("**/synths/dream/songs.bin?**");
  await frame.getByRole("button", { name: "Retry" }).click();
  await expect(frame.getByRole("button", { name: "Load", exact: true })).toBeVisible({
    timeout: 30_000,
  });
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

/** The settings in a WAV file's metadata. */
const settingsOf = (wav: Buffer) => JSON.parse(guanoOf(wav)["Oversample|Synth|Settings"]);

/** The file that the page in Options sends to the app with its next Load. */
async function loadedFile(page: Page, press: () => Promise<void>): Promise<Buffer> {
  await page.evaluate(() => {
    (window as any).__wav = new Promise<string>((done) =>
      addEventListener("message", (e) => {
        if (e.data?.type !== "load") return;
        const bytes = new Uint8Array(e.data.wav);
        let text = "";
        for (let i = 0; i < bytes.length; i += 8192) {
          text += String.fromCharCode(...bytes.subarray(i, i + 8192));
        }
        done(text);
      }),
    );
  });
  await press();
  return Buffer.from(await page.evaluate(() => (window as any).__wav), "latin1");
}

/** The file with `change` made to its settings, as another program or version would write it. */
function withSettings(wav: Buffer, change: (settings: any) => void): Buffer {
  const at = wav.lastIndexOf("guan");
  const settings = settingsOf(wav);
  change(settings);
  const text = wav
    .toString("utf8", at + 8, at + 8 + wav.readUInt32LE(at + 4))
    .replace(/(\nOversample\|Synth\|Settings:).*/, (_, key) => key + JSON.stringify(settings));
  const guano = Buffer.from(text);
  const out = Buffer.concat([
    wav.subarray(0, at + 8),
    guano,
    Buffer.alloc(guano.length & 1),
  ]);
  out.writeUInt32LE(guano.length, at + 4);
  out.writeUInt32LE(out.length - 8, 4);
  return out;
}

async function openFromDisk(page: Page, name: string, buffer: Buffer) {
  await page.keyboard.press("Escape");
  await expect(page.locator(".find-modal")).toHaveCount(0);
  await page.locator('input[type="file"]').first().setInputFiles({
    name,
    mimeType: "audio/wav",
    buffer,
  });
  await expect(files(page, name)).toBeVisible({ timeout: 30_000 });
  await files(page, name).click();
}

async function pressOpenIn(page: Page, synth: string) {
  const button = page.getByRole("button", { name: `Open in ${synth}` });
  if (!(await page.locator(".right-sidebar").isVisible())) {
    await page.locator(".toolbar").getByRole("button", { name: "Info", exact: true }).click();
  }
  await button.click();
}

/** Opens the synthesizer from the Info panel of the current file. */
async function openFromInfo(page: Page, synth: string): Promise<FrameLocator> {
  await pressOpenIn(page, synth);
  await expect(page.locator(".synth-options-note")).toHaveCount(0, { timeout: 30_000 });
  return page.frameLocator(".synth-options iframe");
}

test("a changed Batsune file opens Batsune with its settings", async ({ page }) => {
  await openSpecies(page, "Common Pipistrelle");
  const options = await openOptions(page, "Batsune");
  await options.locator("#phrase").selectOption({ index: 1 });
  await options.locator("#rate").selectOption("384000");
  const phrase = await options.locator("#phrase").inputValue();
  const wav = await loadedFile(page, () => options.locator("#download").click());
  await expect(page.locator(".synth-options")).toHaveCount(0, { timeout: 30_000 });
  const saved = settingsOf(wav);
  expect(saved.sequence).toBe(phrase);

  // The page's own saved choices are others by now.
  const again = await openFromInfo(page, "Batsune");
  await expect(again.locator("#species")).toHaveValue(saved.species.id);
  await expect(again.locator("#phrase")).toHaveValue(phrase);
  await expect(again.locator("#rate")).toHaveValue("384000");
  await expect(page.locator(".synth-options-changed")).toHaveCount(0);
  // Unchanged settings are the same sound, which is open already.
  await again.locator("#download").click();
  await expect(page.locator(".synth-options")).toHaveCount(0, { timeout: 30_000 });
  await expect(page.locator(".file-item")).toHaveCount(1);
});

test("a file's settings do not replace the ones Batsune has saved", async ({ page }) => {
  await openSpecies(page, "Common Pipistrelle");
  const options = await openOptions(page, "Batsune");
  const wav = await loadedFile(page, () => options.locator("#download").click());
  await expect(page.locator(".synth-options")).toHaveCount(0, { timeout: 30_000 });
  await openLibrary(page);
  await openSpecies(page, "Common Pipistrelle");
  const stored = () => page.evaluate(() => localStorage.getItem("bat-voice-synth.v1"));
  const before = await stored();
  const other = withSettings(wav, (s) => {
    s.listener.distance = 7;
    s.species.calls["Search call"].pressureKpa *= 1.1;
    s.synth_build = "older";
  });
  await openFromDisk(page, "other.wav", other);
  const again = await openFromInfo(page, "Batsune");
  await expect(page.locator(".synth-options-changed")).toHaveText(
    /^Batsune has changed since this file was made\. The sound may differ\./,
  );
  const now = await loadedFile(page, () => again.locator("#download").click());
  expect(settingsOf(now).listener.distance).toBe(7);
  expect(settingsOf(now).species).toEqual(settingsOf(other).species);
  expect(await stored()).toBe(before);
});

test("a changed BirdNET dream file opens the page with its settings", async ({ page }) => {
  await openSpecies(page, "Common Blackbird");
  const options = await openOptions(page, "BirdNET dream");
  const plain = await loadedFile(page, () => options.locator("#save").click());
  await expect(page.locator(".synth-options")).toHaveCount(0, { timeout: 30_000 });

  // The unchanged song: the same file, under the library's name of the species.
  let again = await openFromInfo(page, "BirdNET dream");
  await expect(again.locator("#start")).toHaveValue(/blackbird/i);
  await again.locator("#save").click();
  await expect(page.locator(".synth-options")).toHaveCount(0, { timeout: 30_000 });
  await expect(page.locator(".file-item")).toHaveCount(1);

  const changed = withSettings(plain, (s) => {
    s.settings[74] += 0.5;
    s.changed_from = "Blue Jay with 50% Snowy Owl";
    delete s.song;
  });
  await openLibrary(page);
  await openFromDisk(page, "changed.wav", changed);
  again = await openFromInfo(page, "BirdNET dream");
  await expect(again.locator("#start")).toHaveValue("Blue Jay");
  await expect(again.locator("#sure")).toContainText("Changed from Blue Jay with 50% Snowy Owl");
  await expect(again.locator("#reset")).toBeVisible();
  const now = await loadedFile(page, () => again.locator("#save").click());
  expect(settingsOf(now).settings).toEqual(settingsOf(changed).settings);
  expect(settingsOf(now).changed_from).toBe("Blue Jay with 50% Snowy Owl");
});

test("text of a file is not markup in the page, and bad settings are refused", async ({ page }) => {
  await openSpecies(page, "Common Blackbird");
  const options = await openOptions(page, "BirdNET dream");
  const plain = await loadedFile(page, () => options.locator("#save").click());
  await expect(page.locator(".synth-options")).toHaveCount(0, { timeout: 30_000 });
  await openLibrary(page);
  const hostile = withSettings(plain, (s) => {
    s.settings[74] += 0.5;
    s.changed_from = '<img src=x onerror="parent.hacked=1">';
  });
  await openFromDisk(page, "hostile.wav", hostile);
  const again = await openFromInfo(page, "BirdNET dream");
  await expect(again.locator("#sure")).toContainText("Changed from an unknown song");
  await expect(again.locator("#sure img")).toHaveCount(0);
  await again.locator("body").press("Escape");
  await expect(page.locator(".synth-options")).toHaveCount(0);

  await openLibrary(page);
  await openFromDisk(page, "short.wav", withSettings(plain, (s) => s.settings.pop()));
  await pressOpenIn(page, "BirdNET dream");
  await expect(page.locator(".synth-options-note")).toHaveText(
    "Could not use the settings in this file (not the settings of a BirdNET dream).",
    { timeout: 30_000 },
  );
});
