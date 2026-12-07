/** A test tone, the settings popup, and a record of the audio the app plays. */
import { expect, type Page } from "@playwright/test";

export const RATE = 192_000;

/** Mono 16-bit WAV of one tone, 2 s, so playback has several chunks. */
export function toneWav(hz: number): Buffer {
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
  for (let i = 0; i < n; i++) {
    b.writeInt16LE(Math.round(Math.sin((2 * Math.PI * hz * i) / RATE) * 8000), 44 + i * 2);
  }
  return b;
}

/**
 * Keeps the samples of every buffer the app plays, as [rate, samples of each
 * channel]. For `page.addInitScript`.
 */
export function installAudioTap() {
  const played: [number, number[][]][] = [];
  (window as any).__played = played;
  const start = AudioBufferSourceNode.prototype.start;
  AudioBufferSourceNode.prototype.start = function (...args: any[]) {
    const b = this.buffer;
    if (b) {
      const channels = Array.from({ length: b.numberOfChannels }, (_, c) => [...b.getChannelData(c)]);
      played.push([b.sampleRate * this.playbackRate.value, channels]);
    }
    return start.apply(this, args as any);
  };
}

/** Opens a recording of one tone and the settings popup of `mode`. */
export async function openTone(page: Page, hz: number, mode = "HET") {
  await page.addInitScript(installAudioTap);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('input[type="file"]').first().setInputFiles({
    name: "tone.wav",
    mimeType: "audio/wav",
    buffer: toneWav(hz),
  });
  await expect(page.locator(".band-gutter").first()).toBeVisible({ timeout: 30_000 });
  await openSettings(page, mode);
}

/** Opens the settings popup of `mode`. */
export async function openSettings(page: Page, mode: string) {
  const button = page.locator(".mode-radio-btn", { hasText: mode }).first();
  const settings = page.locator(".mode-settings");
  // The first click on a mode that is off only selects it.
  await expect(async () => {
    await button.click();
    await expect(settings).toBeVisible({ timeout: 1_000 });
  }).toPass();
}

/**
 * Plays and returns the pitch and peak level of the second buffer played, for
 * each channel, without its mean: a constant offset (0 Hz) is not heard.
 */
export async function heardChannels(page: Page): Promise<{ hz: number; peak: number }[]> {
  await page.evaluate(() => ((window as any).__played.length = 0));
  await page.keyboard.press("Escape");
  await page.keyboard.press("Space");
  await page.waitForFunction(() => (window as any).__played.length >= 2);
  const result = await page.evaluate(() => {
    const [rate, channels] = (window as any).__played[1] as [number, number[][]];
    return channels.map((raw) => {
      const mean = raw.reduce((a, b) => a + b, 0) / raw.length;
      const x = raw.map((v) => v - mean);
      let peak = 0;
      let crossings = 0;
      for (let i = 1; i < x.length; i++) {
        peak = Math.max(peak, Math.abs(x[i]));
        if (x[i - 1] < 0 !== x[i] < 0) crossings++;
      }
      return { hz: (crossings / 2) * (rate / x.length), peak };
    });
  });
  await page.keyboard.press("Space");
  return result;
}

/** The same for the left channel, or the only one. */
export const heard = async (page: Page) => (await heardChannels(page))[0];

/** Types `value` into the field `id` of the settings popup. */
export async function typeInto(page: Page, id: string, value: string) {
  await page.locator(id).fill(value);
  await page.locator(id).press("Enter");
}
