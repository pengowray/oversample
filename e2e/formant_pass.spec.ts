import { test, expect, type Page } from "@playwright/test";
import * as fs from "node:fs";

/**
 * "Formants" in the PASS menu (src/formant_pass.rs). A made-up voice
 * says two vowels, whose first formant is at 500 Hz and then at 900 Hz, with a
 * second of noise between them. What an export has of it shows what the filter
 * lets through.
 */

const RATE = 44_100;
const PITCH = 100;
const VOWELS = [
  { from: 0, to: 2, formants: [500, 1500, 2600] },
  { from: 3, to: 5, formants: [900, 2100, 2900] },
];
const SECS = 5;

function wav(samples: Float64Array): Buffer {
  const b = Buffer.alloc(44 + samples.length * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + samples.length * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(samples.length * 2, 40);
  samples.forEach((v, i) => b.writeInt16LE(Math.round(v * 32767), 44 + i * 2));
  return b;
}

/** Pulses at the pitch through three resonances in a row, and noise between
 * the vowels at a tenth of the voice's peak. */
function voice(): Buffer {
  const out = new Float64Array(RATE * SECS);
  let seed = 1;
  for (const v of VOWELS) {
    let x = new Float64Array((v.to - v.from) * RATE);
    for (let i = 0; i < x.length; i += RATE / PITCH) x[Math.round(i)] = 1;
    for (const f of v.formants) {
      const r = Math.exp((-Math.PI * 80) / RATE);
      const a = 2 * r * Math.cos((2 * Math.PI * f) / RATE);
      const y = new Float64Array(x.length);
      for (let i = 0; i < x.length; i++) y[i] = x[i] + a * (y[i - 1] ?? 0) - r * r * (y[i - 2] ?? 0);
      x = y;
    }
    const peak = x.reduce((p, s) => Math.max(p, Math.abs(s)), 0);
    x.forEach((s, i) => (out[v.from * RATE + i] = (0.5 * s) / peak));
  }
  for (let i = 2 * RATE; i < 3 * RATE; i++) {
    seed = (seed * 48271) % 2147483647;
    out[i] = 0.05 * ((2 * seed) / 2147483647 - 1);
  }
  return wav(out);
}

function read(buf: Buffer): Float64Array {
  let at = 12;
  while (buf.toString("latin1", at, at + 4) !== "data") at += 8 + buf.readUInt32LE(at + 4) + (buf.readUInt32LE(at + 4) % 2);
  const n = buf.readUInt32LE(at + 4) / 2;
  return Float64Array.from({ length: n }, (_, i) => buf.readInt16LE(at + 8 + i * 2) / 32768);
}

/** The amplitude at `hz` from `from` to `to` seconds. */
function amplitude(x: Float64Array, hz: number, from: number, to: number): number {
  let [re, im, n] = [0, 0, 0];
  for (let i = Math.round(from * RATE); i < to * RATE; i++, n++) {
    re += x[i] * Math.cos((2 * Math.PI * hz * i) / RATE);
    im += x[i] * Math.sin((2 * Math.PI * hz * i) / RATE);
  }
  return (2 * Math.hypot(re, im)) / n;
}

const rms = (x: Float64Array, from: number, to: number) => {
  const part = x.subarray(Math.round(from * RATE), Math.round(to * RATE));
  return Math.sqrt(part.reduce((s, v) => s + v * v, 0) / part.length);
};

async function open(page: Page, name = "voice.wav", buffer = voice()) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer });
  await expect(page.locator(".file-item", { hasText: name })).toBeVisible({ timeout: 30_000 });
  return errors;
}

async function openTab(page: Page, name: RegExp) {
  const showInfo = page.locator('button[title="Show info panel"]').first();
  if (await showInfo.count()) await showInfo.click();
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: name }).click();
}

async function exported(page: Page): Promise<Float64Array> {
  await openTab(page, /^Export$/);
  await page.locator(".export-radio", { hasText: "WAV" }).locator("input").check();
  const started = page.waitForEvent("download", { timeout: 60_000 });
  await page.locator(".export-panel button", { hasText: /^Export .*\(\./ }).first().click();
  return read(fs.readFileSync(await (await started).path()));
}

const pass = (page: Page) => page.locator(".pass-switch");
const passMenu = async (page: Page) => {
  if ((await pass(page).locator(".switch-btn-value").getAttribute("aria-expanded")) !== "true")
    await pass(page).locator(".switch-btn-value").click();
};
const choice = (page: Page, name: string) => page.locator(".pass-opt", { hasText: name });
const formant = (page: Page, name: string) => page.locator(".formant-pick", { hasText: name });

test("PASS follows the chosen formants, and Gaps says what is heard between them", async ({ page }) => {
  const errors = await open(page);
  // Not in the menu before formants are on screen.
  await passMenu(page);
  await expect(choice(page, "Off")).toBeVisible();
  await expect(choice(page, "Formants")).toHaveCount(0);
  await openTab(page, /^Voice \(beta\)$/);
  await passMenu(page);
  await choice(page, "Formants").click();
  await formant(page, "F2").click();
  await expect(pass(page).locator(".switch-btn-top")).toHaveAttribute("aria-checked", "true");
  await expect(pass(page).locator(".switch-btn-value")).toContainText("F1");
  const before = read(voice());

  let x = await exported(page);
  expect(x.length).toBe(before.length);
  // F1 is heard in both vowels, and the band has moved from one to the other.
  for (const [hz, from] of [[500, 0.3], [900, 3.3]] as const) {
    const share = amplitude(x, hz, from, from + 1.4) / amplitude(before, hz, from, from + 1.4);
    expect(share).toBeGreaterThan(0.9);
  }
  for (const [hz, from] of [[1500, 0.3], [900, 0.3], [500, 3.3], [2100, 3.3]] as const) {
    const share = amplitude(x, hz, from, from + 1.4) / amplitude(before, hz, from, from + 1.4);
    expect(share, `${hz} Hz at ${from} s`).toBeLessThan(0.02);
  }
  // The gap has the noise in the last band only: 400 Hz of 22 kHz.
  const noise = rms(before, 2.2, 2.8);
  expect(rms(x, 2.2, 2.8) / noise).toBeGreaterThan(0.08);
  expect(rms(x, 2.2, 2.8) / noise).toBeLessThan(0.25);

  await passMenu(page);
  await page.locator(".formant-gaps button", { hasText: "Silence" }).click();
  x = await exported(page);
  expect(rms(x, 2.2, 2.8) / noise).toBeLessThan(0.01);

  await passMenu(page);
  await page.locator(".formant-gaps button", { hasText: "All sound" }).click();
  x = await exported(page);
  expect(rms(x, 2.2, 2.8) / noise).toBeCloseTo(1, 1);
  expect(amplitude(x, 1500, 0.3, 1.7) / amplitude(before, 1500, 0.3, 1.7)).toBeLessThan(0.02);
  expect(errors).toEqual([]);
});

test("the PASS switch and its other choices", async ({ page }) => {
  const errors = await open(page);
  await openTab(page, /^Voice \(beta\)$/);
  await passMenu(page);
  await choice(page, "Formants").click();
  const value = pass(page).locator(".switch-btn-value");
  const top = pass(page).locator(".switch-btn-top");
  await expect(value).toContainText("F1 F2");
  // Off and on again: the same formants.
  await top.click();
  await expect(top).toHaveAttribute("aria-checked", "false");
  await top.click();
  await expect(value).toContainText("F1 F2");
  await expect(top).toHaveAttribute("aria-checked", "true");
  // Without the last formant, PASS is off.
  await passMenu(page);
  await formant(page, "F1").click();
  await expect(value).toContainText("F2");
  await formant(page, "F2").click();
  await expect(top).toHaveAttribute("aria-checked", "false");
  // It plays.
  await choice(page, "Formants").click();
  await formant(page, "F3").click();
  await expect(value).toContainText("F2 F3");
  await page.keyboard.press("Escape");
  await page.keyboard.press("Space");
  await expect
    .poll(() =>
      page.evaluate(() => {
        const w = window as unknown as { __oversample_test: () => { isPlaying: boolean; playheadTime: number } };
        const s = w.__oversample_test();
        return s.isPlaying && s.playheadTime > 0.5;
      }),
    )
    .toBe(true);
  // A bird has no formants to follow, and the menu says why.
  await page.keyboard.press("Space");
  await page.locator("#voice-of").click();
  await page.locator(".voice-of-menu [role=option]", { hasText: "Bird" }).click();
  await expect(value).toHaveAttribute("title", /The sound is not filtered/);
  await passMenu(page);
  await expect(formant(page, "F1")).toHaveAttribute("aria-disabled", "true");
  expect(errors).toEqual([]);
});
