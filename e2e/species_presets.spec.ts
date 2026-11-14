import { test, expect, type Page, type Locator } from "@playwright/test";

/**
 * Species bands on a recording whose highest frequency (half its sample
 * rate) is below some or all of the species' call range.
 *
 * The species rows in the Band presets menu and the bat book's automatic
 * band ("Auto-band: Bat Book", on by default) use one rule
 * (FocusRange::usable_in in src/focus_stack.rs, used by src/bat_book/band.rs):
 * a range is cut at the recording's highest frequency, and a cut range is
 * used only if at least 2 kHz of it is left.
 *
 * - A species row that the recording can't use is disabled, and says why on
 *   the row (phones show no tooltips). Rows show the species' own range.
 * - A row whose range is cut still works, and names the band it sets.
 * - The bat book sets no band for such a species, removes any band it set
 *   for the species selected before, and says why in one toast.
 *
 * Each test opens demo XC815138 with a generated WAV and a Xeno-canto sidecar
 * naming the species. The recording's country is Brazil, so the bat book
 * shows its South America page, and the recording's species comes from
 * another book.
 */

test.use({ viewport: { width: 1440, height: 900 } });

/** Mono 16-bit WAV of a quiet 4 kHz tone. */
function wav(rate: number, seconds: number): Buffer {
  const n = Math.round(rate * seconds);
  const data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) {
    data.writeInt16LE(Math.round(Math.sin((2 * Math.PI * 4000 * i) / rate) * 8000), i * 2);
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

/** Xeno-canto name fields, with the bat book's call range for each. */
const SPECIES = {
  // Bat book: 35-80 kHz.
  fimbriatus: { en: "Fringed Long-footed Myotis", gen: "Myotis", sp: "fimbriatus" },
  // Bat book: 22-55 kHz.
  serotinus: { en: "Serotine", gen: "Eptesicus", sp: "serotinus" },
  none: { en: "", gen: "", sp: "" },
};

async function openCase(page: Page, rate: number, species: keyof typeof SPECIES) {
  const s = SPECIES[species];
  const sidecar = {
    id: "815138",
    en: s.en,
    gen: s.gen,
    sp: s.sp,
    rec: "Test",
    cnt: "Brazil",
    method: "field recording",
    rmk: "",
    url: "https://xeno-canto.org/815138",
  };
  const audio = wav(rate, 1);
  const handler = async (route: any) => {
    const url: string = route.request().url();
    if (url.endsWith("/index.json")) {
      return route.fulfill({
        contentType: "application/json",
        body: JSON.stringify({
          version: 1,
          sounds: [
            {
              en: s.en,
              filename: "XC815138 demo.wav",
              metadata: "XC815138 demo.xc.json",
              source: "xeno-canto",
              species: s.gen ? `${s.gen} ${s.sp}` : "",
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
    timeout: 60_000,
  });
}

type Snapshot = { hfrOn: boolean; hfrBandLo: number; hfrBandHi: number; playbackMode: string };

function snapshot(page: Page): Promise<Snapshot> {
  return page.evaluate(
    () => (window as unknown as { __oversample_test: () => Snapshot }).__oversample_test(),
  );
}

/** `s` as the app writes it: a no-break space before each "kHz", and a word
 * joiner after each range's en dash. */
function spaced(s: string): string {
  return s.replaceAll(" kHz", " kHz").replaceAll("–", "–⁠");
}

const presetsButton = (page: Page) =>
  page.locator('button[title="Band range / presets"]').filter({ visible: true });

async function openPresets(page: Page) {
  await presetsButton(page).click();
  await expect(page.locator(".layer-panel-title", { hasText: "Band presets" })).toBeVisible();
}

/** Closes Band presets with its button, which toggles it. */
async function closePresets(page: Page) {
  await presetsButton(page).click();
  await expect(page.locator(".layer-panel-title", { hasText: "Band presets" })).toHaveCount(0);
}

/** The Band presets row for the recording's own species (its sub-line names
 * the Xeno-canto species field). */
function fileSpeciesRow(page: Page): Locator {
  return page.locator(".layer-panel button", { hasText: "Xeno-canto: species" });
}

function batBookRow(page: Page): Locator {
  return page.locator(".layer-panel button", { hasText: "Bat book: current page" });
}

/** The row's lines: species and range, where the species came from, and the
 * note about the recording's highest frequency when there is one. */
async function rowLines(row: Locator) {
  return row.locator(":scope > span").allTextContents();
}

async function openBatBook(page: Page, chip: string) {
  await page.getByText("Bat book", { exact: true }).first().click();
  await expect(page.locator(".bat-book-chip.selected")).toContainText(chip);
}

const toast = (page: Page) => page.locator(".app-toast-container .status-toast");

test.describe("Band presets: species rows", () => {
  test("44.1 kHz, Myotis fimbriatus (35-80 kHz): the row is off and says why", async ({
    page,
  }) => {
    await openCase(page, 44_100, "fimbriatus");
    await openPresets(page);
    const row = fileSpeciesRow(page);
    await expect(row).toBeDisabled();
    expect(await rowLines(row)).toEqual([
      spaced("Fringed Long-footed Myotis (35–80 kHz)"),
      "Xeno-canto: species",
      spaced("This recording only goes up to 22.05 kHz"),
    ]);
    // The reason is readable: the row's name is dimmed, its reason is not.
    const opacity = await row.evaluate((e) => getComputedStyle(e).opacity);
    expect(Number(opacity)).toBe(1);
    await row.click({ force: true });
    expect((await snapshot(page)).hfrOn).toBe(false);
  });

  test("44.1 kHz, Eptesicus serotinus (22-55 kHz): 50 Hz left, the row is off", async ({
    page,
  }) => {
    await openCase(page, 44_100, "serotinus");
    await openPresets(page);
    const row = fileSpeciesRow(page);
    await expect(row).toBeDisabled();
    expect(await rowLines(row)).toEqual([
      spaced("Serotine (22–55 kHz)"),
      "Xeno-canto: species",
      spaced("Only 22–22.05 kHz of this range is in this recording"),
    ]);
    await row.click({ force: true });
    expect((await snapshot(page)).hfrOn).toBe(false);
  });

  test("96 kHz, Myotis fimbriatus: the row sets the band cut to 35-48 kHz", async ({ page }) => {
    await openCase(page, 96_000, "fimbriatus");
    await openPresets(page);
    const row = fileSpeciesRow(page);
    await expect(row).toBeEnabled();
    expect(await rowLines(row)).toEqual([
      spaced("Fringed Long-footed Myotis (35–80 kHz)"),
      "Xeno-canto: species",
      spaced("Band 35–48 kHz: this recording only goes up to 48 kHz"),
    ]);
    await row.click();
    const s = await snapshot(page);
    expect(s.hfrOn).toBe(true);
    expect(s.hfrBandLo).toBeCloseTo(35_000, 0);
    expect(s.hfrBandHi).toBeCloseTo(48_000, 0);
    // The row is ticked as the band's source.
    await openPresets(page);
    await expect(fileSpeciesRow(page)).toHaveClass(/\bsel\b/);
  });

  test("384 kHz, Myotis fimbriatus: the row sets the whole range", async ({ page }) => {
    await openCase(page, 384_000, "fimbriatus");
    await openPresets(page);
    const row = fileSpeciesRow(page);
    await expect(row).toBeEnabled();
    expect(await rowLines(row)).toEqual([
      spaced("Fringed Long-footed Myotis (35–80 kHz)"),
      "Xeno-canto: species",
    ]);
    await row.click();
    const s = await snapshot(page);
    expect(s.hfrOn).toBe(true);
    expect(s.hfrBandLo).toBeCloseTo(35_000, 0);
    expect(s.hfrBandHi).toBeCloseTo(80_000, 0);
  });
});

test.describe("Band presets: lowest bat frequency row", () => {
  test("16 kHz, no species: the row is off and says why", async ({ page }) => {
    await openCase(page, 16_000, "none");
    await openPresets(page);
    const row = page.locator(".layer-panel button", { hasText: "From lowest bat frequency" });
    await expect(row).toBeDisabled();
    expect(await rowLines(row)).toEqual([
      "From lowest bat frequency (≥16 kHz)",
      spaced("This recording only goes up to 8 kHz"),
    ]);
    // With no species, both species rows are off with their plain labels.
    await expect(fileSpeciesRow(page)).toHaveCount(0);
    await expect(
      page.locator(".layer-panel button", { hasText: "Bat book: file species" }),
    ).toBeDisabled();
  });

  test("44.1 kHz: the row sets 16-22.05 kHz", async ({ page }) => {
    await openCase(page, 44_100, "serotinus");
    await openPresets(page);
    const row = page.locator(".layer-panel button", { hasText: "From lowest bat frequency" });
    await expect(row).toBeEnabled();
    expect(await rowLines(row)).toEqual(["From lowest bat frequency (≥16 kHz)"]);
    await row.click();
    const s = await snapshot(page);
    expect(s.hfrOn).toBe(true);
    expect(s.hfrBandLo).toBeCloseTo(16_000, 0);
    expect(s.hfrBandHi).toBeCloseTo(22_050, 0);
  });
});

test.describe("Bat book automatic band", () => {
  test("44.1 kHz, Serotine: no band, one toast, and the bat book row is off", async ({
    page,
  }) => {
    await openCase(page, 44_100, "serotinus");
    // Opening the bat book selects the recording's species.
    await openBatBook(page, "Serotine");
    const msg = spaced(
      "Band not set for 22–55 kHz: only 22–22.05 kHz of this range is in this recording",
    );
    await expect(toast(page)).toHaveText(msg);
    expect((await snapshot(page)).hfrOn).toBe(false);

    // The bat book's row in Band presets agrees.
    await openPresets(page);
    const row = batBookRow(page);
    await expect(row).toBeDisabled();
    expect(await rowLines(row)).toEqual([
      spaced("Serotine (22–55 kHz)"),
      "Bat book: current page",
      spaced("Only 22–22.05 kHz of this range is in this recording"),
    ]);
    await closePresets(page);

    // Selecting the species again doesn't show the toast again.
    await expect(toast(page)).toHaveCount(0, { timeout: 5_000 });
    const chip = page.locator(".bat-book-chip", { hasText: "Serotine" }).first();
    await chip.click(); // deselects
    await chip.click(); // selects
    await expect(page.locator(".bat-book-chip.selected")).toContainText("Serotine");
    await page.waitForTimeout(500);
    await expect(toast(page)).toHaveCount(0);
  });

  test("44.1 kHz: a species the recording can't use removes the band set before", async ({
    page,
  }) => {
    await openCase(page, 44_100, "serotinus");
    await openBatBook(page, "Serotine");
    expect((await snapshot(page)).hfrOn).toBe(false);

    // Mexican Free-tailed Bat (18-75 kHz) is cut to 18-22.05 kHz.
    await page.locator(".bat-book-chip", { hasText: "Mexican Free-tailed Bat" }).click();
    await expect(toast(page)).toHaveText(
      spaced("Band cut to 18–22.05 kHz: this recording only goes up to 22.05 kHz"),
    );
    let s = await snapshot(page);
    expect(s.hfrOn).toBe(true);
    expect(s.hfrBandLo).toBeCloseTo(18_000, 0);
    expect(s.hfrBandHi).toBeCloseTo(22_050, 0);

    // Back to Serotine: the bat book's band is removed, and HFR, which the
    // bat book turned on, is off again.
    await page.locator(".bat-book-chip", { hasText: "Serotine" }).first().click();
    await expect(page.locator(".bat-book-chip.selected")).toContainText("Serotine");
    s = await snapshot(page);
    expect(s.hfrOn).toBe(false);
    expect(s.playbackMode).toBe("Normal");

    // The species panel's step buttons go through the same code. From
    // Mexican Free-tailed Bat, the previous species in the South America
    // book is Common Vampire Bat (25-110 kHz), above the recording.
    await page.locator(".bat-book-chip", { hasText: "Mexican Free-tailed Bat" }).click();
    expect((await snapshot(page)).hfrOn).toBe(true);
    await page.locator('button[title="Previous species"]').filter({ visible: true }).first().click();
    await expect(page.locator(".bat-book-chip.selected")).toContainText("Common Vampire Bat");
    s = await snapshot(page);
    expect(s.hfrOn).toBe(false);
    await expect(toast(page)).toHaveText(
      spaced("Band not set for 25–110 kHz: this recording only goes up to 22.05 kHz"),
    );
  });

  test("96 kHz, Myotis fimbriatus: the bat book sets 35-48 kHz", async ({ page }) => {
    await openCase(page, 96_000, "fimbriatus");
    await openBatBook(page, "Fringed Long-footed Myotis");
    await expect(toast(page)).toHaveText(
      spaced("Band cut to 35–48 kHz: this recording only goes up to 48 kHz"),
    );
    const s = await snapshot(page);
    expect(s.hfrOn).toBe(true);
    expect(s.hfrBandLo).toBeCloseTo(35_000, 0);
    expect(s.hfrBandHi).toBeCloseTo(48_000, 0);
  });

  test("384 kHz, Myotis fimbriatus: the bat book sets 35-80 kHz with no toast", async ({
    page,
  }) => {
    await openCase(page, 384_000, "fimbriatus");
    await openBatBook(page, "Fringed Long-footed Myotis");
    const s = await snapshot(page);
    expect(s.hfrOn).toBe(true);
    expect(s.hfrBandLo).toBeCloseTo(35_000, 0);
    expect(s.hfrBandHi).toBeCloseTo(80_000, 0);
    await page.waitForTimeout(300);
    await expect(toast(page)).toHaveCount(0);
  });
});

test.describe("On a phone", () => {
  test.use({ viewport: { width: 375, height: 812 }, isMobile: true, hasTouch: true });

  test("44.1 kHz, Serotine: the toast and the menu notes fit the screen", async ({ page }) => {
    await openCase(page, 44_100, "serotinus");
    await openBatBook(page, "Serotine");
    const box = await toast(page).boundingBox();
    expect(box, "toast shown").not.toBeNull();
    expect(box!.x).toBeGreaterThanOrEqual(0);
    expect(box!.x + box!.width).toBeLessThanOrEqual(375);

    await openPresets(page);
    const panel = await page.locator(".layer-panel").boundingBox();
    expect(panel!.x).toBeGreaterThanOrEqual(0);
    expect(panel!.x + panel!.width).toBeLessThanOrEqual(375);
    for (const note of await page.locator(".layer-panel .preset-note").all()) {
      const b = (await note.boundingBox())!;
      expect(b.x + b.width).toBeLessThanOrEqual(panel!.x + panel!.width);
    }
    // No horizontal page scroll.
    const scrollW = await page.evaluate(() => document.documentElement.scrollWidth);
    expect(scrollW).toBeLessThanOrEqual(375);
  });
});
