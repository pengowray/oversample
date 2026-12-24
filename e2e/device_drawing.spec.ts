import { readFileSync } from "node:fs";
import { test, expect, type Locator, type Page } from "@playwright/test";

/**
 * The pictures of recorders and microphones: small ones in the Info tab, and
 * larger ones in the dialog a click opens (src/components/device_drawing.rs,
 * js/device-view.js).
 */

const RATE = 256_000;

/** A short 16-bit mono WAV with a GUANO chunk holding `fields`. */
function guanoWav(fields: [string, string][]): Buffer {
  const audio = Buffer.alloc((RATE / 4) * 2);
  for (let i = 0; i < audio.length / 2; i++) {
    audio.writeInt16LE(Math.round(Math.sin(i * 0.9) * 600), i * 2);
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

const small = (page: Page) => page.locator(".right-sidebar").getByTestId("device-picture");
const dialog = (page: Page) => page.getByRole("dialog", { name: "Recording equipment" });
const large = (page: Page) => dialog(page).getByTestId("device-figure");

/** A canvas's picture, and how many of its pixels have something on them. */
const picture = (canvas: Locator) =>
  canvas.evaluate((c: HTMLCanvasElement) => {
    const { data } = c.getContext("2d")!.getImageData(0, 0, c.width, c.height);
    let drawn = 0;
    for (let i = 3; i < data.length; i += 4) if (data[i] > 0) drawn++;
    return { url: c.toDataURL(), share: drawn / (c.width * c.height) };
  });

/** Makes the Info panel build its contents again: to the Original view and back. */
async function rebuild(page: Page) {
  await page.evaluate(async () => {
    const other = () => document.querySelector<HTMLElement>(".metadata-view-toggle .psd-btn:not(.psd-btn-active)")!;
    const frame = () => new Promise((done) => requestAnimationFrame(done));
    other().click();
    await frame();
    other().click();
    await frame();
  });
}

const MINI_BAT: [string, string][] = [
  ["Make", "Wildlife Acoustics, Inc."],
  ["Model", "Song Meter Mini Bat"],
  ["Serial", "SMU00001"],
];
const PHONE_AND_MIC: [string, string][] = [
  ["Make", "Samsung"],
  ["Model", "Galaxy A52s"],
  ["Oversample|Mic|Name", "UltraMic384K_EVO 16bit r0"],
];

test.describe("Info panel device pictures", () => {
  test("the small picture is beside the Model row, turns, and comes back", async ({ page }) => {
    await open(page, "mini.wav", guanoWav(MINI_BAT));
    const button = small(page);
    await expect(button).toHaveCount(1);
    await expect(button).toHaveAttribute("data-device", "sm-mini-bat");
    const row = page.locator(".device-row", { has: page.getByTestId("device-picture") });
    await expect(row.locator(".metadata-value-block")).toHaveText("Song Meter Mini Bat");
    // No caption or size outside the dialog.
    await expect(button).toHaveText("");
    await expect(page.locator(".right-sidebar")).not.toContainText("135 ×");

    const canvas = button.locator("canvas");
    await button.scrollIntoViewIfNeeded();
    const rest = await picture(canvas);
    expect(rest.share).toBeGreaterThan(0.2);
    const box = (await button.boundingBox())!;
    expect(box.width).toBeLessThanOrEqual(84);
    expect(box.height).toBeLessThanOrEqual(60);

    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width / 2 + 60, box.y + box.height / 2, { steps: 4 });
    await expect.poll(async () => (await picture(canvas)).url === rest.url).toBe(false);
    // The panel is made again while a file loads. The drag goes on.
    await rebuild(page);
    await page.mouse.move(box.x + box.width / 2 + 90, box.y + box.height / 2);
    await page.waitForTimeout(600);
    expect((await picture(canvas)).url).not.toBe(rest.url);
    // The row stays as it is, whatever way the device is turned.
    expect(await button.boundingBox()).toEqual(box);
    await page.mouse.up();
    await expect.poll(async () => (await picture(canvas)).url === rest.url).toBe(true);
    // The end of a drag is not a click.
    await expect(dialog(page)).toHaveCount(0);

    await button.focus();
    await page.keyboard.press("ArrowRight");
    await expect.poll(async () => (await picture(canvas)).url === rest.url).toBe(false);
    await rebuild(page);
    await expect(button).toBeFocused();
    expect((await picture(canvas)).url).not.toBe(rest.url);
  });

  test("a click on either picture opens a dialog with both devices", async ({ page }) => {
    await open(page, "phone.wav", guanoWav(PHONE_AND_MIC));
    await expect(small(page)).toHaveCount(2);
    await expect(small(page).nth(0)).toHaveAttribute("data-device", "phone");
    await expect(small(page).nth(1)).toHaveAttribute("data-device", "ultramic-384k-evo");

    for (const n of [0, 1]) {
      await small(page).nth(n).click();
      await expect(large(page)).toHaveCount(2);
      await expect(large(page).nth(0).locator("figcaption > div")).toHaveText(["Samsung Galaxy A52s", "Typical smartphone"]);
      await expect(large(page).nth(1).locator(".device-name")).toHaveText("Dodotronic Ultramic 384K EVO");
      await page.keyboard.press("Escape");
      await expect(dialog(page)).toHaveCount(0);
      await expect(small(page).nth(n)).toBeFocused();
    }
    await page.keyboard.press("Enter");
    await expect(large(page)).toHaveCount(2);

    // Beside each other on a wide screen, and one above the other on a phone.
    const places = async () => [(await large(page).nth(0).boundingBox())!, (await large(page).nth(1).boundingBox())!];
    let [a, b] = await places();
    expect(b.x).toBeGreaterThanOrEqual(a.x + a.width);
    await page.setViewportSize({ width: 375, height: 667 });
    [a, b] = await places();
    expect(b.y).toBeGreaterThanOrEqual(a.y + a.height);
    const window = (await dialog(page).boundingBox())!;
    expect(b.y + b.height).toBeLessThanOrEqual(window.y + window.height);
    await page.mouse.click(5, 5);
    await expect(dialog(page)).toHaveCount(0);
  });

  test("a device keeps its size while it turns in the dialog", async ({ page }) => {
    await open(page, "mixpre.wav", guanoWav([["Model", "Sound Devices MixPre3-II"]]));
    await small(page).click();
    await expect(large(page).locator(".device-size")).toHaveText("144 × 36 × 110\u{a0}mm (W × H × D)");
    const view = large(page).locator(".device-view");
    const box = (await view.boundingBox())!;
    /** The device's height, in CSS pixels. */
    const tall = () =>
      view.locator("canvas").evaluate((c: HTMLCanvasElement) => {
        const { data } = c.getContext("2d")!.getImageData(0, 0, c.width, c.height);
        const rows = [];
        for (let i = 3; i < data.length; i += 4) if (data[i] > 0) rows.push(Math.floor(i / 4 / c.width));
        return ((rows[rows.length - 1] - rows[0]) * c.clientHeight) / c.height;
      });
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    const heights = [];
    for (const x of [30, 60, 90, 120, 150]) {
      await page.mouse.move(box.x + box.width / 2 + x, box.y + box.height / 2);
      await page.waitForTimeout(100);
      heights.push(await tall());
      expect(await view.boundingBox()).toEqual(box);
    }
    // Turned side on it is nearer the viewer, so it looks taller, never shorter.
    expect(Math.min(...heights)).toBeGreaterThan(0.85 * box.height);
    await page.mouse.up();
  });

  test("the Original view has no pictures", async ({ page }) => {
    await open(page, "mini.wav", guanoWav(MINI_BAT));
    await expect(small(page)).toHaveCount(1);
    await page.locator(".metadata-view-toggle").getByText("Original").click();
    await expect(small(page)).toHaveCount(0);
    await expect(page.locator(".right-sidebar")).toContainText("Song Meter Mini Bat");
  });

  test("every device is drawn as large as its stated size", async ({ page }) => {
    // Devices whose size leaves out a microphone or plug that is drawn.
    const rust = readFileSync("oversample-core/src/device_drawings.rs", "utf8");
    const caseOnly = new Set([
      ...rust.match(/SIZE_IS_CASE: &\[&str\] = &\[([^\]]*)\]/)![1].match(/[\w-]+/g)!,
      ...[...rust.matchAll(/model\(\s*"([\w-]+)"(?:(?!model\()[^])*?\.case_size\(/g)].map((m) => m[1]),
    ]);
    expect(caseOnly).toContain("sm3bat");
    expect(caseOnly).not.toContain("tascam-fr-av2");
    await page.goto("/");
    await page.waitForFunction(() => "oversampleDevices" in window);
    const devices = await page.evaluate(() => {
      const w = window as any;
      return Object.entries<any>(w.oversampleDeviceModels)
        .filter(([, m]) => m.size)
        .map(([id, m]) => {
          const [lo, hi] = w.oversampleDevices.info(id).bounds;
          return { id, size: m.size, ratio: m.size.map((v: number, k: number) => (hi[k] - lo[k]) / v) };
        });
    });
    expect(devices.length).toBeGreaterThan(50);
    // Knobs and microphones may stick out a little, or a lot when only the
    // case was measured.
    const wrong = devices.filter(
      ({ id, ratio }) => Math.min(...ratio) < 0.95 || Math.max(...ratio) > (caseOnly.has(id) ? 1.7 : 1.3),
    );
    expect(wrong).toEqual([]);
  });

  test("an unknown device has none", async ({ page }) => {
    await open(page, "unknown.wav", guanoWav([["Make", "Fostex"], ["Model", "FR-2LE"]]));
    await expect(page.locator(".right-sidebar")).toContainText("FR-2LE");
    await expect(small(page)).toHaveCount(0);
  });

  test("without WebGL there is no picture", async ({ page }) => {
    await page.addInitScript(() => {
      const real = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (this: HTMLCanvasElement, kind: string, ...rest: unknown[]) {
        return kind.startsWith("webgl") ? null : (real as Function).call(this, kind, ...rest);
      } as typeof real;
    });
    await open(page, "nogl.wav", guanoWav([["Make", "Zoom"], ["Model", "F3"]]));
    await expect(small(page)).toHaveCount(1);
    await expect(small(page)).toBeHidden();
  });
});
