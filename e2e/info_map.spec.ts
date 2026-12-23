import { test, expect, type Page, type Locator } from "@playwright/test";

/**
 * The Info panel draws a map of the country round a position from the file's
 * own metadata: the app's country outlines with a marker, and no request to
 * any server (gps_block in
 * src/components/file_sidebar/metadata_panel/position.rs, src/recording_place/map.rs).
 */

const RATE = 256_000;

/** A short 16-bit mono WAV with a GUANO chunk holding `fields`. */
function guanoWav(fields: [string, string][]): Buffer {
  const samples = RATE / 4;
  const audio = Buffer.alloc(samples * 2);
  let seed = 99;
  for (let i = 0; i < samples; i++) {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    audio.writeInt16LE(Math.round((seed / 0xffffffff - 0.5) * 0.05 * 32767), i * 2);
  }
  let text = Buffer.from(
    ["GUANO|Version:1.0", ...fields.map(([k, v]) => `${k}:${v}`)].join("\n") + "\n",
    "utf8",
  );
  if (text.length % 2) text = Buffer.concat([text, Buffer.from(" ")]);
  const fmt = Buffer.alloc(24);
  fmt.write("fmt ", 0);
  fmt.writeUInt32LE(16, 4);
  fmt.writeUInt16LE(1, 8);
  fmt.writeUInt16LE(1, 10);
  fmt.writeUInt32LE(RATE, 12);
  fmt.writeUInt32LE(RATE * 2, 16);
  fmt.writeUInt16LE(2, 20);
  fmt.writeUInt16LE(16, 22);
  const chunk = (id: string, body: Buffer) => {
    const h = Buffer.alloc(8);
    h.write(id, 0);
    h.writeUInt32LE(body.length, 4);
    return Buffer.concat([h, body]);
  };
  const body = Buffer.concat([fmt, chunk("data", audio), chunk("guan", text)]);
  const riff = Buffer.alloc(12);
  riff.write("RIFF", 0);
  riff.writeUInt32LE(4 + body.length, 4);
  riff.write("WAVE", 8);
  return Buffer.concat([riff, body]);
}

async function open(page: Page, name: string, buffer: Buffer) {
  await page.goto("/");
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer });
  await expect(page.locator(".file-item", { hasText: name })).toBeVisible({ timeout: 30_000 });
  const btn = page.locator('button[title="Show info panel"]');
  if (await btn.count()) await btn.first().click();
  await expect(page.locator(".right-sidebar")).not.toHaveClass(/collapsed/);
}

/** A row of the Info panel, by its label. */
const row = (page: Page, label: string) =>
  page.locator(".right-sidebar .metadata-row-spacious", {
    has: page.locator(".metadata-key", { hasText: new RegExp(`^${label}$`, "i") }),
  });

/** The row's map has its marker at `lat`, `lon`, inside the map. */
async function expectMarker(r: Locator, lat: number, lon: number) {
  const map = r.getByTestId("info-map");
  await expect(map).toBeVisible();
  const marker = map.locator("circle.metadata-map-marker");
  await expect(marker).toHaveCount(1);
  expect(Number(await marker.getAttribute("data-lat"))).toBeCloseTo(lat, 6);
  expect(Number(await marker.getAttribute("data-lon"))).toBeCloseTo(lon, 6);
  const m = (await map.boundingBox())!;
  const p = (await marker.boundingBox())!;
  const [cx, cy] = [p.x + p.width / 2, p.y + p.height / 2];
  expect(cx).toBeGreaterThan(m.x);
  expect(cx).toBeLessThan(m.x + m.width);
  expect(cy).toBeGreaterThan(m.y);
  expect(cy).toBeLessThan(m.y + m.height);
  // The country is drawn: its outline path has points.
  expect((await map.locator("path.metadata-map-home").getAttribute("d"))!.length).toBeGreaterThan(50);
}

test.describe("Info panel map", () => {
  test("a GUANO Loc Position gets a map of the country with a marker", async ({ page }) => {
    const requests: string[] = [];
    page.on("request", (r) => requests.push(r.url()));
    await open(page, "melbourne.wav", guanoWav([["Loc Position", "-37.81 144.96"]]));
    const r = row(page, "GPS Position");
    await expect(r).toContainText("-37.81000, 144.96000");
    await expect(r).toContainText("Australia");
    await expectMarker(r, -37.81, 144.96);
    await expect(r.getByTestId("info-map")).toHaveAttribute(
      "title",
      "-37.81000, 144.96000 (Australia)",
    );
    // No map tiles or other requests to a map server. (The app's own
    // oversample.com requests at start-up, such as the demo list, are not the
    // map's.)
    const own = new URL(page.url()).host;
    const other = requests.filter((u) => {
      if (!u.startsWith("http")) return false;
      const host = new URL(u).host;
      return host !== own && !host.endsWith("oversample.com");
    });
    expect(other).toEqual([]);
  });

  test("an Anabat Scout's last known position gets the map", async ({ page }) => {
    await open(
      page,
      "scout.wav",
      guanoWav([
        ["Make", "Titley Scientific"],
        ["Model", "Scout"],
        ["Anabat|Last Known Loc Position", "59.007432 27.243728"],
        ["Anabat|Last Known Loc Elevation", "39.1"],
      ]),
    );
    const r = row(page, "Last Known Loc Position");
    await expect(r).toContainText("59.00743, 27.24373");
    await expect(r).toContainText("Estonia");
    await expectMarker(r, 59.007432, 27.243728);
    await expect(page.getByTestId("info-map")).toHaveCount(1);
  });

  test("Loc|Lat and Loc|Lon get a Position row with the map after them", async ({ page }) => {
    await open(page, "latlon.wav", guanoWav([["Loc|Lat", "48.85"], ["Loc|Lon", "2.35"]]));
    const r = row(page, "Position");
    await expect(r).toContainText("48.85000, 2.35000");
    await expect(r).toContainText("France");
    await expectMarker(r, 48.85, 2.35);
    const labels = await page.locator(".right-sidebar .metadata-key").allInnerTexts();
    const lon = labels.findIndex((l) => /^longitude$/i.test(l));
    expect(labels[lon + 1]).toMatch(/^position$/i);
  });
});
