import { test, expect, type Page, type Route } from "@playwright/test";

/**
 * Checks that the setting table (src/setting_table/) agrees with the app.
 * Each step runs in the page through `window.__oversample_setting_table`
 * (src/test_hook.rs) and returns `{ failures, notes }`; the spec expects no
 * failures and prints the notes. The steps are described in
 * src/setting_table/checks.rs.
 */

interface Report {
  failures: string[];
  notes: string[];
}

async function step(page: Page, name: string): Promise<Report> {
  await page.waitForFunction(
    () =>
      typeof (window as { __oversample_setting_table?: unknown }).__oversample_setting_table ===
      "function",
    undefined,
    { timeout: 30_000 },
  );
  const report = await page.evaluate(
    (n) =>
      (
        window as unknown as { __oversample_setting_table: (s: string) => Promise<Report> }
      ).__oversample_setting_table(n),
    name,
  );
  console.log(`--- ${name}\n${[...report.notes, ...report.failures.map((f) => `FAIL ${f}`)].join("\n")}`);
  return report;
}

/** 16-bit PCM WAV with `channels` channels; `sample(i, ch)` in -1..1. */
function wav(rate: number, seconds: number, channels: number, sample: (i: number, ch: number) => number): Buffer {
  const n = Math.round(rate * seconds);
  const data = Buffer.alloc(n * 2 * channels);
  for (let i = 0; i < n; i++) {
    for (let ch = 0; ch < channels; ch++) {
      data.writeInt16LE(Math.round(sample(i, ch) * 12_000), (i * channels + ch) * 2);
    }
  }
  const h = Buffer.alloc(44);
  h.write("RIFF", 0);
  h.writeUInt32LE(36 + data.length, 4);
  h.write("WAVE", 8);
  h.write("fmt ", 12);
  h.writeUInt32LE(16, 16);
  h.writeUInt16LE(1, 20);
  h.writeUInt16LE(channels, 22);
  h.writeUInt32LE(rate, 24);
  h.writeUInt32LE(rate * 2 * channels, 28);
  h.writeUInt16LE(2 * channels, 32);
  h.writeUInt16LE(16, 34);
  h.write("data", 36);
  h.writeUInt32LE(data.length, 40);
  return Buffer.concat([h, data]);
}

/** Answers the demo index and every other demo request with nothing, so no
 * request leaves the machine. */
async function noDemos(page: Page) {
  const h = (route: Route) =>
    route.request().url().endsWith("/index.json")
      ? route.fulfill({ contentType: "application/json", body: JSON.stringify({ version: 1, sounds: [] }) })
      : route.fulfill({ status: 404, body: "" });
  await page.route("https://archive.oversample.com/**", h);
  await page.route("https://cdn.jsdelivr.net/gh/pengowray/bat-demo-sounds@main/**", h);
}

test.describe("setting table", () => {
  test("with no file open, every entry reads its default", async ({ page }) => {
    await noDemos(page);
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    expect((await step(page, "static")).failures).toEqual([]);
    expect((await step(page, "fresh")).failures).toEqual([]);
  });

  test.describe("with a file open", () => {
    test.beforeEach(async ({ page }) => {
      await noDemos(page);
      await page.goto("/");
      await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
      // Stereo 96 kHz, 10 s: bursts at 40 kHz on the left, 25 kHz on the right.
      const rate = 96_000;
      const audio = wav(rate, 10, 2, (i, ch) => {
        const t = i / rate;
        const into = t % 0.1;
        return into < 0.005 ? Math.sin(2 * Math.PI * (ch ? 25_000 : 40_000) * t) : 0;
      });
      await page
        .locator('input[type="file"][accept*=".wav"]')
        .first()
        .setInputFiles({ name: "table test.wav", mimeType: "audio/wav", buffer: audio });
      await expect(page.locator(".main-view .chart-stage > canvas").first()).toBeVisible({ timeout: 30_000 });
    });

    test("each entry takes its sample, and applying the first snapshot puts every value back", async ({ page }) => {
      test.setTimeout(120_000);
      const saved = () => page.evaluate(() => JSON.stringify({ ...localStorage }));
      const before = await saved();
      expect((await step(page, "round_trip")).failures).toEqual([]);
      // The entries write the app's memory only: nothing saved changes.
      expect(await saved()).toEqual(before);
    });

    test("applying in other orders (notes only)", async ({ page }) => {
      test.setTimeout(180_000);
      expect((await step(page, "order_probe")).failures).toEqual([]);
    });

    test("restoring a file's settings leaves the same values as the table's apply", async ({ page }) => {
      test.setTimeout(120_000);
      expect((await step(page, "reference")).failures).toEqual([]);
    });

    test("applying a file's own settings writes every field, also the values that are the same", async ({ page }) => {
      test.setTimeout(60_000);
      expect((await step(page, "writes")).failures).toEqual([]);
    });
  });

  test("Correct for ×10 time expansion converts the recording's Hz and seconds", async ({ page }) => {
    test.setTimeout(120_000);
    // As CASE_T in te_correction.spec.ts: Eptesicus nilssonii at 25.6 kHz,
    // which gets the "Correct for ×10 time expansion" button.
    const rate = 25_600;
    const audio = wav(rate, 20, 1, (i) => 0.6 * Math.sin((2 * Math.PI * 4000 * i) / rate));
    const sidecar = {
      id: "815138",
      en: "Test bat",
      gen: "Eptesicus",
      sp: "nilssonii",
      rec: "Test",
      cnt: "Sweden",
      method: "field recording",
      rmk: "",
      type: "echolocation",
      url: "https://xeno-canto.org/815138",
    };
    const h = (route: Route) => {
      const url = route.request().url();
      if (url.endsWith("/index.json")) {
        return route.fulfill({
          contentType: "application/json",
          body: JSON.stringify({
            version: 1,
            sounds: [
              {
                en: "Test bat",
                filename: "XC815138 demo.wav",
                metadata: "XC815138 demo.xc.json",
                source: "xeno-canto",
                species: "Eptesicus nilssonii",
                xc_id: 815138,
              },
            ],
          }),
        });
      }
      if (url.endsWith(".xc.json")) return route.fulfill({ contentType: "application/json", body: JSON.stringify(sidecar) });
      if (url.endsWith(".wav")) return route.fulfill({ contentType: "audio/wav", body: audio });
      return route.fulfill({ status: 404, body: "" });
    };
    await page.route("https://archive.oversample.com/**", h);
    await page.route("https://cdn.jsdelivr.net/gh/pengowray/bat-demo-sounds@main/**", h);
    await page.goto("/#XC815138");
    await expect(page.locator(".toolbar-badge-row .badge-sample-rate")).toBeVisible({ timeout: 60_000 });

    expect((await step(page, "te_prepare")).failures).toEqual([]);
    const show = page.locator('button[title="Show info panel"]');
    if (await show.count()) await show.first().click();
    await page.locator('button.rate-note-action[data-action="correct-tenfold"]').click();
    await expect(page.locator(".toolbar-badge-row .file-badge-corrected")).toBeVisible();
    expect((await step(page, "te_report")).failures).toEqual([]);
  });
});
