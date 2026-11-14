import { test, expect, type Page, type Locator } from "@playwright/test";

/**
 * Species bands on a recording whose highest frequency (half its sample
 * rate) is below some or all of the species' call range.
 *
 * The species rows in the Band presets menu, the bat book's automatic band
 * ("Auto-band: Bat Book", on by default) and the species panel's note use one
 * rule (FocusRange::usable_in in src/focus_stack.rs, used by
 * src/bat_book/band.rs): a range is cut at the recording's highest
 * frequency, and a cut range is used only if at least 2 kHz of it is left.
 *
 * - A species row that the recording can't use is disabled, and says why on
 *   the row (phones show no tooltips). Rows show the species' own range, and
 *   the All row shows the recording's.
 * - A row whose range is cut still works, and names the band it sets.
 * - The bat book sets no band for such a species, and removes any band it set
 *   for the species selected before. The species panel says why. There is no
 *   toast: a toast describes the moment it was shown, and was wrong as soon
 *   as the selection or the file changed.
 *
 * Most tests open demo XC815138 with a generated WAV and a Xeno-canto sidecar
 * naming the species. The recording's country is Brazil, so the bat book
 * shows its South America page, and the recording's species comes from
 * another book.
 */

test.use({ viewport: { width: 1440, height: 900 } });

/** Mono 16-bit WAV of a quiet 4 kHz tone, with a GUANO chunk when
 * `guanoSpecies` is given. */
function wav(rate: number, seconds: number, guanoSpecies?: string): Buffer {
  const n = Math.round(rate * seconds);
  const data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) {
    data.writeInt16LE(Math.round(Math.sin((2 * Math.PI * 4000 * i) / rate) * 8000), i * 2);
  }
  let guano = Buffer.alloc(0);
  if (guanoSpecies) {
    const text = Buffer.from(`GUANO|Version:1.0\nSpecies|Manual:${guanoSpecies}\n`, "utf8");
    const head = Buffer.alloc(8);
    head.write("guan", 0);
    head.writeUInt32LE(text.length, 4);
    guano = Buffer.concat([head, text, Buffer.alloc(text.length % 2)]);
  }
  const h = Buffer.alloc(44);
  h.write("RIFF", 0);
  h.writeUInt32LE(36 + data.length + guano.length, 4);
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
  return Buffer.concat([h, data, guano]);
}

/** Xeno-canto name fields, with the bat book's call range for each. */
const SPECIES = {
  // Bat book: 35-80 kHz. No call sketch.
  fimbriatus: { en: "Fringed Long-footed Myotis", gen: "Myotis", sp: "fimbriatus" },
  // Bat book: 22-55 kHz. Call sketch: 28-57 kHz.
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

/** Adds local WAV files with GUANO species, as "Open files" does. */
async function addFiles(page: Page, files: { name: string; buffer: Buffer }[]) {
  const tab = page.locator("button.toolbar-sidebar-tab-left");
  if (!(await tab.evaluate((e) => e.classList.contains("active")))) await tab.click();
  const before = await page.locator(".file-item").count();
  await page
    .locator('input[type="file"]')
    .first()
    .setInputFiles(files.map((f) => ({ name: f.name, mimeType: "audio/wav", buffer: f.buffer })));
  await expect(page.locator(".file-item")).toHaveCount(before + files.length, { timeout: 30_000 });
}

function fileItem(page: Page, name: string): Locator {
  return page.locator(".file-item", { has: page.locator(".file-item-name", { hasText: name }) });
}

type Snapshot = {
  hfrOn: boolean;
  hfrBandLo: number;
  hfrBandHi: number;
  playbackMode: string;
  sampleRate: number;
};

function snapshot(page: Page): Promise<Snapshot> {
  return page.evaluate(
    () => (window as unknown as { __oversample_test: () => Snapshot }).__oversample_test(),
  );
}

/** `s` as the app writes it: a no-break space before each "kHz", and a word
 * joiner after each range's en dash. */
function spaced(s: string): string {
  return s.replaceAll(" kHz", "\u00a0kHz").replaceAll("\u2013", "\u2013\u2060");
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

function allRow(page: Page): Locator {
  return page.locator(".layer-panel button", { hasText: /^All/ });
}

function lowestRow(page: Page): Locator {
  return page.locator(".layer-panel button", { hasText: "From lowest bat frequency" });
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

function chip(page: Page, name: string): Locator {
  return page.locator(".bat-book-chip", { hasText: name }).first();
}

const toast = (page: Page) => page.locator(".app-toast-container .status-toast");

/** The species panel's warning, in the column over the spectrogram or the
 * panel under it. */
const panelNote = (page: Page) => page.locator(".species-warn").filter({ visible: true });

/** Fails if a toast appears while `during` runs. */
async function noToastDuring(page: Page, during: () => Promise<void>) {
  await page.evaluate(() => {
    const w = window as unknown as { __toasts: string[] };
    w.__toasts = [];
    const seen = () => {
      for (const t of document.querySelectorAll(".app-toast-container .status-toast")) {
        const text = t.textContent ?? "";
        if (!text.startsWith("Buffering") && !w.__toasts.includes(text)) w.__toasts.push(text);
      }
    };
    new MutationObserver(seen).observe(document.body, { childList: true, subtree: true });
    seen();
  });
  await during();
  await page.waitForTimeout(300);
  const toasts = await page.evaluate(() => (window as unknown as { __toasts: string[] }).__toasts);
  expect(toasts, "toasts shown").toEqual([]);
}

test.describe("Band presets: species rows", () => {
  test("44.1 kHz, Myotis fimbriatus (35-80 kHz): the row is off and says why", async ({
    page,
  }) => {
    await openCase(page, 44_100, "fimbriatus");
    await openPresets(page);
    // The All row gives the recording's range, which the notes compare with.
    expect(await allRow(page).textContent()).toBe(spaced("All (0–22.05 kHz)"));
    const row = fileSpeciesRow(page);
    await expect(row).toBeDisabled();
    expect(await rowLines(row)).toEqual([
      spaced("Fringed Long-footed Myotis (35–80 kHz)"),
      "Xeno-canto: species",
      "Above the highest frequency in this recording",
    ]);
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
      spaced("Under 2 kHz of this range is in this recording, too little for a band"),
    ]);
    await row.click({ force: true });
    expect((await snapshot(page)).hfrOn).toBe(false);
  });

  test("a disabled row's name stays readable and its note is no brighter than an option", async ({
    page,
  }) => {
    await openCase(page, 44_100, "serotinus");
    await openPresets(page);
    const row = fileSpeciesRow(page);
    await expect(row).toBeDisabled();
    const style = await row.evaluate((r) => {
      const lum = (el: Element) => {
        const [red, green, blue] = getComputedStyle(el)
          .color.match(/[\d.]+/g)!
          .slice(0, 3)
          .map(Number);
        return 0.2126 * red + 0.7152 * green + 0.0722 * blue;
      };
      // The opacity the reader sees: the row's and its parts' multiplied.
      const seen = (el: Element) => {
        let o = 1;
        for (let e: Element | null = el; e && e !== r.parentElement; e = e.parentElement) {
          o *= Number(getComputedStyle(e).opacity);
        }
        return o;
      };
      const main = r.querySelector(".preset-main")!;
      const note = r.querySelector(".preset-note")!;
      const option = [...r.parentElement!.querySelectorAll(".layer-panel-opt")].find(
        (b) => !b.classList.contains("disabled") && !b.classList.contains("sel"),
      )!;
      return {
        mainOpacity: seen(main),
        noteLight: lum(note) * seen(note),
        optionLight: lum(option),
      };
    });
    expect(style.mainOpacity).toBeGreaterThanOrEqual(0.6);
    expect(style.noteLight).toBeLessThanOrEqual(style.optionLight);
  });

  test("96 kHz, Myotis fimbriatus: the row sets the band cut to 35-48 kHz", async ({ page }) => {
    await openCase(page, 96_000, "fimbriatus");
    await openPresets(page);
    const row = fileSpeciesRow(page);
    await expect(row).toBeEnabled();
    expect(await rowLines(row)).toEqual([
      spaced("Fringed Long-footed Myotis (35–80 kHz)"),
      "Xeno-canto: species",
      spaced("Sets the band to 35–48 kHz"),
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
    expect(await allRow(page).textContent()).toBe(spaced("All (0–192 kHz)"));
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

  test("22.05 kHz: the recording's highest frequency is written once, exactly", async ({
    page,
  }) => {
    await openCase(page, 22_050, "serotinus");
    await openPresets(page);
    expect(await allRow(page).textContent()).toBe(spaced("All (0–11.025 kHz)"));
    expect(await rowLines(fileSpeciesRow(page))).toEqual([
      spaced("Serotine (22–55 kHz)"),
      "Xeno-canto: species",
      "Above the highest frequency in this recording",
    ]);
    expect(await rowLines(lowestRow(page))).toEqual([
      "From lowest bat frequency (≥16 kHz)",
      "Above the highest frequency in this recording",
    ]);
  });
});

test.describe("Band presets: lowest bat frequency row", () => {
  test("16 kHz, no species: the row is off and says why", async ({ page }) => {
    await openCase(page, 16_000, "none");
    await openPresets(page);
    const row = lowestRow(page);
    await expect(row).toBeDisabled();
    expect(await rowLines(row)).toEqual([
      "From lowest bat frequency (≥16 kHz)",
      "Above the highest frequency in this recording",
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
    const row = lowestRow(page);
    await expect(row).toBeEnabled();
    expect(await rowLines(row)).toEqual(["From lowest bat frequency (≥16 kHz)"]);
    await row.click();
    const s = await snapshot(page);
    expect(s.hfrOn).toBe(true);
    expect(s.hfrBandLo).toBeCloseTo(16_000, 0);
    expect(s.hfrBandHi).toBeCloseTo(22_050, 0);
    // The Range button ends the band where the All row ends the recording.
    await expect(presetsButton(page).locator(".range-btn-label")).toHaveText("16–22.05 kHz");
  });

  test("33 kHz with the lowest bat frequency at 16.5 kHz: the label keeps the half", async ({
    page,
  }) => {
    await page.addInitScript(() => {
      try {
        localStorage.setItem("oversample_lowest_bat_hz", "16500");
      } catch {}
    });
    await openCase(page, 33_000, "none");
    await openPresets(page);
    // The range starts at the recording's highest frequency, 16.5 kHz. With
    // whole kHz the label said 16 kHz, which read as below it.
    expect(await allRow(page).textContent()).toBe(spaced("All (0–16.5 kHz)"));
    const row = lowestRow(page);
    await expect(row).toBeDisabled();
    expect(await rowLines(row)).toEqual([
      "From lowest bat frequency (≥16.5 kHz)",
      "Above the highest frequency in this recording",
    ]);
  });
});

test.describe("Bat book automatic band", () => {
  test("44.1 kHz, Serotine: no band and no toast; the species panel says why", async ({
    page,
  }) => {
    await openCase(page, 44_100, "serotinus");
    await noToastDuring(page, async () => {
      // Opening the bat book selects the recording's species.
      await openBatBook(page, "Serotine");
    });
    expect((await snapshot(page)).hfrOn).toBe(false);
    await expect(panelNote(page)).toHaveText(
      spaced("Calls are at 22 to 55 kHz. Only 22 to 22.05 kHz of that range is in this recording."),
    );

    // The bat book's selection is the recording's species, so Band presets
    // shows one row for it, not two.
    await openPresets(page);
    await expect(fileSpeciesRow(page)).toBeDisabled();
    await expect(batBookRow(page)).toHaveCount(0);
    await expect(
      page.locator(".layer-panel button", { hasText: "Bat book: selected species" }),
    ).toHaveCount(0);
  });

  test("44.1 kHz: a species the recording can't use removes the band set before", async ({
    page,
  }) => {
    await openCase(page, 44_100, "serotinus");
    await openBatBook(page, "Serotine");
    expect((await snapshot(page)).hfrOn).toBe(false);

    await noToastDuring(page, async () => {
      // Mexican Free-tailed Bat (18-75 kHz) is cut to 18-22.05 kHz. Its
      // drawn calls (24-33 kHz) are above the recording.
      await chip(page, "Mexican Free-tailed Bat").click();
      let s = await snapshot(page);
      expect(s.hfrOn).toBe(true);
      expect(s.hfrBandLo).toBeCloseTo(18_000, 0);
      expect(s.hfrBandHi).toBeCloseTo(22_050, 0);
      await expect(panelNote(page)).toHaveText(
        spaced(
          "The drawn calls are at 24 to 33 kHz, above the highest frequency in this recording " +
            "(22.05 kHz). Zooming will not show them.",
        ),
      );

      // Back to Serotine within a second: the bat book's band is removed,
      // and HFR, which the bat book turned on, is off again.
      await chip(page, "Serotine").click();
      await expect(page.locator(".bat-book-chip.selected")).toContainText("Serotine");
      s = await snapshot(page);
      expect(s.hfrOn).toBe(false);
      expect(s.playbackMode).toBe("Normal");
      await expect(panelNote(page)).toHaveText(
        spaced(
          "Calls are at 22 to 55 kHz. Only 22 to 22.05 kHz of that range is in this recording.",
        ),
      );

      // The species panel's step buttons go through the same code. From
      // Mexican Free-tailed Bat, the previous species in the South America
      // book is Common Vampire Bat (25-110 kHz), above the recording.
      await chip(page, "Mexican Free-tailed Bat").click();
      expect((await snapshot(page)).hfrOn).toBe(true);
      await page
        .locator('button[title="Previous species"]')
        .filter({ visible: true })
        .first()
        .click();
      await expect(page.locator(".bat-book-chip.selected")).toContainText("Common Vampire Bat");
      s = await snapshot(page);
      expect(s.hfrOn).toBe(false);
      await expect(panelNote(page)).toHaveText(
        spaced(
          "Calls are at 25 to 110 kHz, above the highest frequency in this recording " +
            "(22.05 kHz). Zooming will not show them.",
        ),
      );
    });
  });

  test("Band presets follows the bat book while it is open", async ({ page }) => {
    await openCase(page, 44_100, "serotinus");
    await openBatBook(page, "Serotine");
    await openPresets(page);
    await expect(batBookRow(page)).toHaveCount(0);

    await chip(page, "Mexican Free-tailed Bat").click();
    await expect(page.locator(".layer-panel-title", { hasText: "Band presets" })).toBeVisible();
    const row = batBookRow(page);
    await expect(row).toBeEnabled();
    expect(await rowLines(row)).toEqual([
      spaced("Mexican Free-tailed Bat (18–75 kHz)"),
      "Bat book: current page",
      spaced("Sets the band to 18–22.05 kHz"),
    ]);
    await expect(row).toHaveClass(/\bsel\b/);

    // Two species, Serotine and Common Vampire Bat (25-110 kHz): their
    // covering range is 22-110 kHz, and 50 Hz of it is in the recording.
    await chip(page, "Serotine").click();
    await chip(page, "Common Vampire Bat").click({ modifiers: ["Control"] });
    await expect(row).toBeDisabled();
    expect(await rowLines(row)).toEqual([
      spaced("2 species (22–110 kHz)"),
      "Bat book: current page",
      spaced("Under 2 kHz of this range is in this recording, too little for a band"),
    ]);
    expect((await snapshot(page)).hfrOn).toBe(false);

    // A third, Mexican Free-tailed Bat (18-75 kHz): 18-110 kHz, cut to
    // 18-22.05 kHz.
    await chip(page, "Mexican Free-tailed Bat").click({ modifiers: ["Control"] });
    await expect(row).toBeEnabled();
    expect(await rowLines(row)).toEqual([
      spaced("3 species (18–110 kHz)"),
      "Bat book: current page",
      spaced("Sets the band to 18–22.05 kHz"),
    ]);
    const s = await snapshot(page);
    expect(s.hfrOn).toBe(true);
    expect(s.hfrBandLo).toBeCloseTo(18_000, 0);
    expect(s.hfrBandHi).toBeCloseTo(22_050, 0);
  });

  test("48 kHz, Serotine: the band is 22-24 kHz and the panel says the drawn calls are above", async ({
    page,
  }) => {
    await openCase(page, 48_000, "serotinus");
    await noToastDuring(page, async () => {
      await openBatBook(page, "Serotine");
    });
    const s = await snapshot(page);
    expect(s.hfrOn).toBe(true);
    expect(s.hfrBandLo).toBeCloseTo(22_000, 0);
    expect(s.hfrBandHi).toBeCloseTo(24_000, 0);
    // The book's range (22-55 kHz) reaches into the recording; the drawing
    // of typical calls (28-57 kHz) doesn't.
    await expect(panelNote(page)).toHaveText(
      spaced(
        "The drawn calls are at 28 to 57 kHz, above the highest frequency in this recording " +
          "(24 kHz). Zooming will not show them.",
      ),
    );
  });

  test("96 kHz, Myotis fimbriatus: the bat book sets 35-48 kHz", async ({ page }) => {
    await openCase(page, 96_000, "fimbriatus");
    await noToastDuring(page, async () => {
      await openBatBook(page, "Fringed Long-footed Myotis");
    });
    const s = await snapshot(page);
    expect(s.hfrOn).toBe(true);
    expect(s.hfrBandLo).toBeCloseTo(35_000, 0);
    expect(s.hfrBandHi).toBeCloseTo(48_000, 0);
    await expect(panelNote(page)).toHaveCount(0);
  });

  test("384 kHz, Myotis fimbriatus: the bat book sets 35-80 kHz", async ({ page }) => {
    await openCase(page, 384_000, "fimbriatus");
    await noToastDuring(page, async () => {
      await openBatBook(page, "Fringed Long-footed Myotis");
    });
    const s = await snapshot(page);
    expect(s.hfrOn).toBe(true);
    expect(s.hfrBandLo).toBeCloseTo(35_000, 0);
    expect(s.hfrBandHi).toBeCloseTo(80_000, 0);
    await expect(panelNote(page)).toHaveCount(0);
  });

  test("switching files gives the same band as selecting the species on that file", async ({
    page,
  }) => {
    // Myotis fimbriatus at 384 kHz: the bat book turns HFR on at 35-80 kHz.
    await openCase(page, 384_000, "fimbriatus");
    await openBatBook(page, "Fringed Long-footed Myotis");
    expect((await snapshot(page)).hfrOn).toBe(true);

    await noToastDuring(page, async () => {
      await addFiles(page, [
        { name: "sero-44k.wav", buffer: wav(44_100, 1, "Eptesicus serotinus") },
        { name: "fimb-96k.wav", buffer: wav(96_000, 1, "Myotis fimbriatus") },
        { name: "plain-44k.wav", buffer: wav(44_100, 1) },
      ]);

      // Serotine on a 44.1 kHz file: no band, so HFR, which the bat book
      // turned on, is off, as when Serotine is selected on that file.
      await fileItem(page, "sero-44k").click();
      await expect.poll(async () => (await snapshot(page)).sampleRate).toBe(44_100);
      await expect(page.locator(".bat-book-chip.selected").first()).toContainText("Serotine");
      let s = await snapshot(page);
      expect(s.hfrOn).toBe(false);
      expect(s.playbackMode).toBe("Normal");

      // Myotis fimbriatus on a 96 kHz file: cut to 35-48 kHz.
      await fileItem(page, "fimb-96k").click();
      await expect.poll(async () => (await snapshot(page)).sampleRate).toBe(96_000);
      await expect
        .poll(async () => {
          const s = await snapshot(page);
          return [s.hfrOn, Math.round(s.hfrBandLo), Math.round(s.hfrBandHi)];
        })
        .toEqual([true, 35_000, 48_000]);

      // A 44.1 kHz file with no species: the bat book keeps Myotis
      // fimbriatus selected (the species panel shows it), and the recording
      // can't use its range.
      await fileItem(page, "plain-44k").click();
      await expect.poll(async () => (await snapshot(page)).sampleRate).toBe(44_100);
      await expect(page.locator(".species-name").filter({ visible: true })).toHaveText(
        "Fringed Long-footed Myotis",
      );
      await expect(panelNote(page)).toHaveText(
        spaced(
          "Calls are at 35 to 80 kHz, above the highest frequency in this recording " +
            "(22.05 kHz). Zooming will not show them.",
        ),
      );
      s = await snapshot(page);
      expect(s.hfrOn).toBe(false);
      expect(s.playbackMode).toBe("Normal");
    });
  });
});

test.describe("On a phone", () => {
  test.use({ viewport: { width: 375, height: 812 }, isMobile: true, hasTouch: true });

  test("44.1 kHz, Serotine: the panel note and the menu notes fit the screen", async ({
    page,
  }) => {
    await openCase(page, 44_100, "serotinus");
    await noToastDuring(page, async () => {
      await openBatBook(page, "Serotine");
    });
    await expect(panelNote(page)).toBeVisible();
    const note = (await panelNote(page).boundingBox())!;
    expect(note.x).toBeGreaterThanOrEqual(0);
    expect(note.x + note.width).toBeLessThanOrEqual(375);

    await openPresets(page);
    const panel = await page.locator(".layer-panel").boundingBox();
    expect(panel!.x).toBeGreaterThanOrEqual(0);
    expect(panel!.x + panel!.width).toBeLessThanOrEqual(375);
    for (const n of await page.locator(".layer-panel .preset-note").all()) {
      const b = (await n.boundingBox())!;
      expect(b.x + b.width).toBeLessThanOrEqual(panel!.x + panel!.width);
    }
    // No horizontal page scroll.
    const scrollW = await page.evaluate(() => document.documentElement.scrollWidth);
    expect(scrollW).toBeLessThanOrEqual(375);
  });
});
