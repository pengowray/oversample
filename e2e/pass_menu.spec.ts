import { test, expect, type Page } from "@playwright/test";

/** The PASS menu's list (src/pass_band.rs): Off, HFR band, Fixed band. The
 * fourth choice, Formants, is in formant_pass.spec.ts. */

const RATE = 192_000;

/** Two seconds of a 45 kHz tone, 16-bit mono. */
function toneWav(): Buffer {
  const n = RATE * 2;
  const b = Buffer.alloc(44 + n * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) b.writeInt16LE(Math.round(9000 * Math.sin((2 * Math.PI * 45_000 * i) / RATE)), 44 + i * 2);
  return b;
}

type Snap = { passBandLo: number; passBandHi: number; hfrBandLo: number; hfrBandHi: number; hfrOn: boolean };
const snap = (page: Page) =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());
const band = async (page: Page) => {
  const s = await snap(page);
  return [s.passBandLo, s.passBandHi];
};

const top = (page: Page) => page.locator(".pass-switch .switch-btn-top");
const value = (page: Page) => page.locator(".pass-switch .switch-btn-value");
const hfr = (page: Page) => page.locator(".hfr-switch .switch-btn-top");
const choice = (page: Page, name: string) => page.getByRole("radio", { name: new RegExp(`^${name}`) });
const level = (page: Page, name: string) => page.getByRole("slider", { name: `${name}, level in dB` });

async function open(page: Page) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "tone.wav", mimeType: "audio/wav", buffer: toneWav() });
  await expect(page.locator(".file-item", { hasText: "tone.wav" })).toBeVisible({ timeout: 30_000 });
  return errors;
}

async function type(page: Page, id: string, text: string) {
  await page.locator(id).fill(text);
  await page.keyboard.press("Enter");
}

test("a fixed band is typed, stays when the HFR band is chosen, and comes back", async ({ page }) => {
  const errors = await open(page);
  await value(page).click();
  await expect(choice(page, "Off")).toHaveAttribute("aria-checked", "true");
  await choice(page, "Fixed band").click();
  // HFR stays off.
  expect((await snap(page)).hfrOn).toBe(false);
  await type(page, "#pass-high", "70");
  await type(page, "#pass-low", "30.5 kHz");
  await expect.poll(() => band(page)).toEqual([30_500, 70_000]);
  await expect(value(page)).toContainText(/30\.5\D+70/);
  // An edge stays on its side of the other one, and in the file.
  await type(page, "#pass-high", "500");
  await expect(page.locator("#pass-high")).toHaveValue("96");
  await type(page, "#pass-low", "nothing");
  await expect(page.locator("#pass-low")).toHaveValue("30.5");
  await type(page, "#pass-high", "70");

  await choice(page, "HFR band").click();
  await expect(value(page)).toContainText("HFR band");
  await expect.poll(async () => (await snap(page)).hfrOn).toBe(true);
  const s = await snap(page);
  expect([s.passBandLo, s.passBandHi]).toEqual([s.hfrBandLo, s.hfrBandHi]);
  await expect(choice(page, "Fixed band")).toContainText(/30\.5\D+70/);
  await expect(page.locator("#pass-low")).toHaveCount(0);

  await choice(page, "Fixed band").click();
  await expect.poll(() => band(page)).toEqual([30_500, 70_000]);
  // The switch turns the same choice on again.
  await top(page).click();
  await expect(top(page)).toHaveAttribute("aria-checked", "false");
  await top(page).click();
  await expect(choice(page, "Fixed band")).toHaveAttribute("aria-checked", "true");
  await expect.poll(() => band(page)).toEqual([30_500, 70_000]);
  expect(errors).toEqual([]);
});

test("the HFR band is not used in HET until a level is changed", async ({ page }) => {
  const errors = await open(page);
  await hfr(page).click();
  await expect(value(page)).toContainText("HFR band");
  await page.locator(".mode-radio-btn", { hasText: "HET" }).first().click();
  await value(page).click();
  await expect(choice(page, "HFR band")).toContainText("not used in HET");
  const reset = page.getByRole("button", { name: "Reset", exact: true });
  await expect(reset).toHaveCount(0);

  await level(page, "Above").fill("-20");
  await expect(choice(page, "HFR band")).not.toContainText("not used in HET");
  await expect(choice(page, "HFR band")).toHaveAttribute("aria-checked", "true");
  // Another choice and back: the level stays.
  await choice(page, "Fixed band").click();
  await choice(page, "HFR band").click();
  await expect(level(page, "Above")).toHaveValue("-20");
  await reset.click();
  await expect(level(page, "Above")).toHaveValue("-60");
  await expect(choice(page, "HFR band")).toContainText("not used in HET");
  await expect(reset).toHaveCount(0);

  // With HFR off, the switch turns on a fixed band and leaves HFR off.
  await hfr(page).click();
  await expect(top(page)).toHaveAttribute("aria-checked", "false");
  await top(page).click();
  await expect(top(page)).toHaveAttribute("aria-checked", "true");
  expect((await snap(page)).hfrOn).toBe(false);
  expect(errors).toEqual([]);
});
