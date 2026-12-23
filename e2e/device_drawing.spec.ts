import { readFileSync } from "node:fs";
import { test, expect, type Page } from "@playwright/test";

/**
 * The Info panel's drawings of recorders and microphones
 * (src/components/device_drawing.rs, js/device-view.js).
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

const drawing = (page: Page) => page.locator(".right-sidebar").getByTestId("device-drawing");

/** The canvas's picture, and how many of its pixels have something on them. */
const picture = (page: Page) =>
  drawing(page)
    .locator("canvas")
    .evaluate((c: HTMLCanvasElement) => {
      const { data } = c.getContext("2d")!.getImageData(0, 0, c.width, c.height);
      let drawn = 0;
      for (let i = 3; i < data.length; i += 4) if (data[i] > 0) drawn++;
      return { url: c.toDataURL(), share: drawn / (c.width * c.height) };
    });

/** Makes the Info panel build its contents again, without the mouse. */
async function rebuild(page: Page) {
  await page.evaluate(
    () =>
      new Promise<void>((done) => {
        const devices = (window as any).oversampleDevices;
        const mount = devices.mount;
        devices.mount = (...args: unknown[]) => {
          devices.mount = mount;
          requestAnimationFrame(() => done());
          return mount(...args);
        };
        document.querySelector<HTMLElement>(".metadata-view-toggle .psd-btn:not(.psd-btn-active)")!.click();
      }),
  );
}

test.describe("Info panel device drawing", () => {
  test("is under the Model row, and turns and comes back", async ({ page }) => {
    await open(
      page,
      "mini.wav",
      guanoWav([
        ["Make", "Wildlife Acoustics, Inc."],
        ["Model", "Song Meter Mini Bat"],
        ["Serial", "SMU00001"],
      ]),
    );
    await expect(drawing(page)).toHaveCount(1);
    await expect(drawing(page)).toHaveAttribute("data-device", "sm-mini-bat");
    await expect(drawing(page).locator("figcaption")).toHaveText("135 × 124 × 36\u{a0}mm");
    const above = drawing(page).locator("xpath=preceding-sibling::*[1]");
    await expect(above).toContainText("Song Meter Mini Bat");

    const canvas = drawing(page).locator("canvas");
    await canvas.scrollIntoViewIfNeeded();
    const rest = await picture(page);
    expect(rest.share).toBeGreaterThan(0.2);

    const box = (await canvas.boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width / 2 + 60, box.y + box.height / 2, { steps: 4 });
    await expect.poll(async () => (await picture(page)).url === rest.url).toBe(false);
    // The panel is made again while a file loads. The drag goes on.
    await rebuild(page);
    await page.mouse.move(box.x + box.width / 2 + 90, box.y + box.height / 2);
    await page.waitForTimeout(600);
    expect((await picture(page)).url).not.toBe(rest.url);
    await page.mouse.up();
    await expect.poll(async () => (await picture(page)).url === rest.url).toBe(true);

    await canvas.focus();
    await page.keyboard.press("ArrowRight");
    await expect.poll(async () => (await picture(page)).url === rest.url).toBe(false);
    await rebuild(page);
    await expect(canvas).toBeFocused();
    expect((await picture(page)).url).not.toBe(rest.url);
  });

  test("a phone and the microphone plugged into it are both drawn", async ({ page }) => {
    await open(
      page,
      "phone.wav",
      guanoWav([
        ["Make", "Samsung"],
        ["Model", "Galaxy A52s"],
        ["Oversample|Mic|Name", "UltraMic384K_EVO 16bit r0"],
      ]),
    );
    await expect(drawing(page)).toHaveCount(2);
    await expect(drawing(page).nth(0)).toHaveAttribute("data-device", "phone");
    await expect(drawing(page).nth(0).locator("figcaption")).toHaveText("Typical smartphone");
    await expect(drawing(page).nth(1)).toHaveAttribute("data-device", "ultramic-384k-evo");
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
    await expect(drawing(page)).toHaveCount(0);
  });

  test("without WebGL there is no drawing and no caption", async ({ page }) => {
    await page.addInitScript(() => {
      const real = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (this: HTMLCanvasElement, kind: string, ...rest: unknown[]) {
        return kind.startsWith("webgl") ? null : (real as Function).call(this, kind, ...rest);
      } as typeof real;
    });
    await open(page, "nogl.wav", guanoWav([["Make", "Zoom"], ["Model", "F3"]]));
    await expect(drawing(page)).toHaveCount(1);
    await expect(drawing(page)).toBeHidden();
  });
});
