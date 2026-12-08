import { test, expect, type Page } from "@playwright/test";
import { xformSwitch } from "./xform_util";

/**
 * The Voice tab. Opens a generated vowel (harmonics of 120 Hz shaped by three
 * resonances near 700, 1200 and 2600 Hz) and checks the pitch and that F1 is
 * found.
 */

/** A steady vowel-like sound: 44.1 kHz, 16-bit, mono, `secs` long. */
function vowelWav(secs: number): Buffer {
  const sr = 44_100;
  const f0 = 120;
  const frames = Math.round(sr * secs);
  const formants = [
    { f: 700, bw: 90 },
    { f: 1200, bw: 110 },
    { f: 2600, bw: 160 },
  ];
  // Each harmonic's amplitude: a source falling 12 dB per octave times the
  // response of the resonances at its frequency.
  const harmonics: { f: number; a: number }[] = [];
  for (let k = 1; k * f0 < 5000; k++) {
    const f = k * f0;
    let gain = 1 / (k * k);
    for (const r of formants) {
      const x = (f - r.f) / (r.bw / 2);
      gain *= 1 + 30 / (1 + x * x);
    }
    harmonics.push({ f, a: gain });
  }
  const peak = harmonics.reduce((s, h) => s + h.a, 0);
  const b = Buffer.alloc(44 + frames * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + frames * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(sr, 24);
  b.writeUInt32LE(sr * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(frames * 2, 40);
  for (let i = 0; i < frames; i++) {
    let v = 0;
    for (const h of harmonics) v += h.a * Math.sin((2 * Math.PI * h.f * i) / sr);
    b.writeInt16LE(Math.round((0.5 * 32767 * v) / peak), 44 + i * 2);
  }
  return b;
}

async function openVoice(page: Page) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "vowel.wav", mimeType: "audio/wav", buffer: vowelWav(2) });
  await expect(page.locator(".file-item", { hasText: "vowel.wav" })).toBeVisible({ timeout: 30_000 });
  const showInfo = page.locator('button[title="Show info panel"]').first();
  await expect(showInfo).toBeVisible({ timeout: 30_000 });
  await showInfo.click();
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: /^Voice \(beta\)$/ }).click();
}

/** The value cell of the table row named `name`. */
function value(page: Page, name: string) {
  return page.locator(".voice-table tr", { has: page.locator(`th:text-is("${name}")`) }).locator("td").first();
}

test("voice: pitch and F1 of a steady vowel", async ({ page }) => {
  await openVoice(page);
  await expect(page.locator(".voice-caption")).toHaveText(/^In view, [1-9]/, { timeout: 30_000 });
  const pitch = value(page, "Pitch");
  await expect(pitch).toHaveText(/^\d+ Hz$/);
  const hz = Number((await pitch.textContent())!.replace(/\D/g, ""));
  expect(hz).toBeGreaterThanOrEqual(117);
  expect(hz).toBeLessThanOrEqual(123);
  await expect(value(page, "F1")).toHaveText(/^\d[\d,]* Hz$/);
  await expect(page.locator(".voice-message")).toHaveText("");

  // The pitch strip under the spectrogram, with its own Hz scale round the
  // 120 Hz pitch, shown only while "Pitch and formants" is on.
  const strip = page.locator(".pitch-strip-row");
  await expect(strip).toBeVisible();
  const ticks = (await strip.locator(".pitch-strip-tick").allTextContents()).map(Number);
  expect(ticks.length).toBeGreaterThanOrEqual(2);
  expect(Math.min(...ticks)).toBeLessThanOrEqual(120);
  expect(Math.max(...ticks)).toBeGreaterThanOrEqual(120);
  const spectrogramHeight = async () =>
    (await page.locator(".main-view .chart-stage > canvas").boundingBox())!.height;
  const withStrip = await spectrogramHeight();
  await page.getByRole("switch", { name: /^Pitch and formants/ }).uncheck();
  await expect(strip).toBeHidden();
  // The spectrogram takes the strip's height back.
  await expect.poll(spectrogramHeight).toBeGreaterThan(withStrip + 40);
  // Under XForm the picture is the transformed audio, and the strip (measured
  // on the recording) is hidden even with "Pitch and formants" on.
  await page.getByRole("switch", { name: /^Pitch and formants/ }).check();
  await expect(strip).toBeVisible();
  await xformSwitch(page).click();
  await expect(strip).toBeHidden();
  await xformSwitch(page).click();
  await expect(strip).toBeVisible();
});
