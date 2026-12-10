import { test, expect, type Page } from "@playwright/test";
import { heard, openSettings, openTone, toneWav, typeInto } from "./tone";

/**
 * The settings of the HFR modes, in the sound they give: a pitch shift and a
 * time expansion added to a mode, PS with an offset, and the HET carrier.
 * HET's comb is in het_comb.spec.ts, the diagram in fine_output.spec.ts.
 */

test.use({
  viewport: { width: 1440, height: 900 },
  launchOptions: { args: ["--autoplay-policy=no-user-gesture-required"] },
});

const state = (page: Page) => page.evaluate(() => (window as any).__oversample_test());
const near = async (page: Page, hz: number) => {
  const got = await heard(page);
  expect(got.peak).toBeGreaterThan(0.02);
  expect(Math.abs(got.hz - hz), `heard at ${got.hz} Hz, not ${hz} Hz`).toBeLessThan(hz * 0.03);
};
const row = (page: Page, label: string) =>
  page.locator(".mode-settings .layer-panel-slider-row").filter({ hasText: label });

test("PS: an offset moves what is heard up and down", async ({ page }) => {
  await openTone(page, 40_000, "PS");
  await typeInto(page, "#ps-factor", "10");
  await near(page, 4_000);
  await openSettings(page, "PS");
  await typeInto(page, "#ps-offset", "2");
  await near(page, 6_000);
  await openSettings(page, "PS");
  await typeInto(page, "#ps-offset", "-1.5");
  await near(page, 2_500);
});

test("the offset's slider can be dragged up and down, and a double-click sets it to 0", async ({ page }) => {
  await openTone(page, 40_000, "PS");
  const slider = row(page, "Offset").locator('input[type="range"]');
  const box = (await slider.boundingBox())!;
  const at = (share: number) => page.mouse.move(box.x + box.width * share, box.y + box.height / 2);
  const offsets: number[] = [];
  await at(0.5);
  await page.mouse.down();
  for (const share of [0.6, 0.75, 0.9, 0.5, 0.02]) {
    await at(share);
    offsets.push((await state(page)).psOffset);
  }
  await page.mouse.up();
  expect(offsets[1]).toBeGreaterThan(offsets[0]);
  expect(offsets[2]).toBeGreaterThan(offsets[1]);
  expect(offsets[3]).toBeLessThan(offsets[2]);
  expect(offsets[4]).toBeLessThan(0);
  await slider.dblclick();
  expect((await state(page)).psOffset).toBe(0);
});

test("the highest offset puts the top of the HFR band at 20 kHz", async ({ page }) => {
  await openTone(page, 40_000, "PS");
  await typeInto(page, "#ps-factor", "10");
  await typeInto(page, "#ps-offset", "100");
  await expect(page.locator(".mode-settings")).toContainText(/is heard at [\d.]+–⁠?20\skHz/);
  await expect(page.locator(".mode-settings")).not.toContainText("too high to hear");
});

test("HET: a pitch shift and a time expansion each lower what is heard", async ({ page }) => {
  await openTone(page, 45_000, "HET");
  await page.locator(".het-carriers").getByRole("button", { name: "1", exact: true }).click();
  await typeInto(page, "#het-carrier", "41");
  await near(page, 4_000);
  await openSettings(page, "HET");
  await typeInto(page, "#after-pitch", "2");
  await near(page, 2_000);
  await openSettings(page, "HET");
  await typeInto(page, "#after-te", "2");
  await near(page, 1_000);
  await openSettings(page, "HET");
  // Below 1: faster and higher.
  await typeInto(page, "#after-pitch", "1");
  await typeInto(page, "#after-te", "0.5");
  await near(page, 8_000);
});

test("TE, PS and ZC take the settings they do not have themselves", async ({ page }) => {
  await openTone(page, 40_000, "TE");
  await expect(page.locator("#after-te")).toHaveCount(0);
  await typeInto(page, "#te-factor", "10");
  await near(page, 4_000);
  await openSettings(page, "TE");
  await typeInto(page, "#after-pitch", "2");
  await near(page, 2_000);

  await openSettings(page, "PS");
  await expect(page.locator("#after-pitch")).toHaveCount(0);
  // Each mode has its own.
  await expect(page.locator("#after-te")).toHaveValue("1");
  await typeInto(page, "#ps-factor", "10");
  await typeInto(page, "#after-te", "2");
  await near(page, 2_000);

  await openSettings(page, "ZC");
  await expect(page.locator("#after-pitch")).toHaveValue("1");
  await expect(page.locator("#after-te")).toHaveValue("1");
});

test("dragging a factor's slider does not end at the first step", async ({ page }) => {
  await openTone(page, 40_000, "HET");
  for (const [label, key] of [["Pitch shift", "afterPitch"], ["Time expansion", "afterTe"]]) {
    const slider = row(page, label).locator('input[type="range"]');
    const box = (await slider.boundingBox())!;
    const at = (share: number) => page.mouse.move(box.x + box.width * share, box.y + box.height / 2);
    const values: number[] = [];
    await at(0.35);
    await page.mouse.down();
    for (const share of [0.5, 0.7, 0.9]) {
      await at(share);
      values.push((await state(page))[key]);
    }
    await page.mouse.up();
    expect(values[1]).toBeGreaterThan(values[0]);
    expect(values[2]).toBeGreaterThan(values[1]);
  }
});

test("a HET carrier can be dragged on the spectrogram while Auto is on", async ({ page }) => {
  await openTone(page, 45_000, "HET");
  await page.locator(".het-carriers").getByRole("button", { name: "1", exact: true }).click();
  const auto = row(page, "Carrier").filter({ has: page.locator("#het-carrier") }).getByRole("button", { name: "Auto" });
  await expect(auto).toHaveClass(/on/);
  const from = Number(await page.locator("#het-carrier").inputValue()) * 1000;
  await page.keyboard.press("Escape");

  const canvas = (await page.locator(".spectrogram-container .chart-stage canvas").first().boundingBox())!;
  const top = (await state(page)).fileMaxFreq;
  const y = (hz: number) => canvas.y + canvas.height * (1 - hz / top);
  const x = canvas.x + canvas.width - 30;
  await page.mouse.move(x, y(from) + 2);
  await page.mouse.move(x, y(from));
  await page.mouse.down();
  await page.mouse.move(x, y(from + 5_000));
  await page.mouse.move(x, y(from + 10_000));
  await page.mouse.up();

  await openSettings(page, "HET");
  const to = Number(await page.locator("#het-carrier").inputValue()) * 1000;
  expect(Math.abs(to - from - 10_000)).toBeLessThan(600);
  await expect(auto).not.toHaveClass(/on/);
});

test("Enter in a typed field sets it, and Escape leaves it as it was", async ({ page }) => {
  await openTone(page, 40_000, "PS");
  const field = page.locator("#ps-factor");
  await field.fill("7");
  await field.press("Enter");
  await expect(field).not.toBeFocused();
  await expect(field).toHaveValue("7");
  await field.fill("20");
  await field.press("Escape");
  await expect(field).not.toBeFocused();
  await expect(field).toHaveValue("7");
  // The popup closes on the next Escape.
  await expect(page.locator(".mode-settings")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.locator(".mode-settings")).toHaveCount(0);
});

test("the sliders and the typed fields of a mode line up", async ({ page }) => {
  await openTone(page, 40_000, "HET");
  const columns = () =>
    page.locator(".mode-settings").evaluate((el) =>
      ['input[type="range"]', ".typed-number", ".auto-toggle"].map((part) => {
        const boxes = [...el.querySelectorAll(part)].map((e) => e.getBoundingClientRect());
        return [...new Set(boxes.map((b) => `${Math.round(b.left)}-${Math.round(b.right)}`))];
      }),
    );
  const one = async (mode: string, autos = 1) => {
    const [sliders, fields, auto] = await columns();
    expect(sliders, `${mode} sliders`).toHaveLength(1);
    expect(fields, `${mode} fields`).toHaveLength(1);
    expect(auto, `${mode} Auto`).toHaveLength(autos);
  };
  await openSettings(page, "HET");
  await page.getByRole("button", { name: "Comb", exact: true }).click();
  await page.getByRole("checkbox", { name: "By pitch" }).click();
  await one("HET comb");
  await page.locator(".het-carriers").getByRole("button", { name: "3", exact: true }).click();
  await one("HET with 3 carriers");
  await openSettings(page, "TE");
  await one("TE");
  await openSettings(page, "PS");
  await one("PS");
  await openSettings(page, "ZC");
  await one("ZC", 0);
});

for (const [width, height] of [[1440, 900], [375, 812]]) {
  test(`long numbers fit in the typed fields, ${width} px wide`, async ({ page }) => {
    await openTone(page, 40_000, "HET");
    await openSettings(page, "HET");
    await page.locator(".het-carriers").getByRole("button", { name: "3", exact: true }).click();
    await page.setViewportSize({ width, height });
    for (const [id, text] of [
      ["het-carrier", "62.25"],
      ["het-cutoff", "12.25"],
      ["after-pitch", "0.0312"],
    ]) {
      const field = page.locator(`#${id}`);
      await field.evaluate((el, text) => ((el as HTMLInputElement).value = text), text);
      const [needs, has] = await field.evaluate((el) => [el.scrollWidth, el.clientWidth]);
      expect(needs, `${id} "${text}"`).toBeLessThanOrEqual(has);
    }
  });
}

test("on a phone, the sliders are long, and a tap on a label does not select its field", async ({ browser }, testInfo) => {
  const context = await browser.newContext({ viewport: { width: 375, height: 812 }, isMobile: true, hasTouch: true });
  const page = await context.newPage();
  await page.goto("/");
  await page.locator('input[type="file"]').first().setInputFiles({
    name: "tone.wav",
    mimeType: "audio/wav",
    buffer: toneWav(40_000),
  });
  await expect(page.locator(".band-gutter").first()).toBeVisible({ timeout: 30_000 });
  const settings = page.locator(".mode-settings");
  for (const mode of ["Heterodyne", "Time expansion", "Pitch shift", "Zero crossing"]) {
    await expect(async () => {
      if (!(await page.locator(".hear-sheet.open").count())) await page.locator(".hear-chip").tap();
      await page.locator(".hear-sheet").getByText(mode, { exact: true }).last().tap();
      await expect(settings.locator(".layer-panel-title")).toHaveText(mode, { ignoreCase: true, timeout: 1_000 });
    }).toPass();
    const rows = await settings.locator(".layer-panel-slider-row:has(> input)").evaluateAll((els) =>
      els.map((el) => {
        const [label, slider, field] = ["label", "input", ".typed-number"].map((part) =>
          el.querySelector(`:scope > ${part}`)!.getBoundingClientRect(),
        );
        return { name: el.textContent, slider: slider.width, right: slider.right, label: label.right, field: field.left };
      }),
    );
    expect(rows.length, mode).toBeGreaterThan(1);
    for (const r of rows) {
      expect(r.slider, `${mode}: ${r.name}`).toBeGreaterThan(150);
      expect(Math.max(r.right, r.label), `${mode}: ${r.name}`).toBeLessThan(r.field);
    }
    await page.screenshot({ path: testInfo.outputPath(`${mode}.png`) });
  }
  const label = (await settings.locator(".layer-panel-slider-row > label").first().boundingBox())!;
  await page.touchscreen.tap(label.x + 10, label.y + 4);
  await expect(settings.locator(".factor-input:focus")).toHaveCount(0);
  await expect(settings).toBeVisible();
  await context.close();
});

test("ZC: the division can be typed, as a whole number from 2 to 32", async ({ page }) => {
  await openTone(page, 40_000, "ZC");
  await openSettings(page, "ZC");
  const field = page.locator("#zc-division");
  for (const [typed, used] of [["20", "20"], ["7.4", "7"], ["100", "32"], ["1", "2"], ["fast", "2"]]) {
    await field.fill(typed);
    await field.press("Enter");
    await expect(field).toHaveValue(used);
  }
  await field.fill("10");
  await field.press("Enter");
  await near(page, 4_000);
});
