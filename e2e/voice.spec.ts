import { test, expect, type Page } from "@playwright/test";
import * as fs from "node:fs";
import { madeBy, openTab, recordOf, regeneratesTheSame } from "./kept_util";
import { xformSwitch } from "./xform_util";

/**
 * The Voice tab. Opens a generated vowel (harmonics of 120 Hz shaped by three
 * resonances near 700, 1200 and 2600 Hz) and checks the pitch, that F1 is
 * found, and the rows for jitter, shimmer, syllables and pauses.
 */

/** A steady vowel-like sound: 44.1 kHz, 16-bit, mono, `secs` long. Its
 * loudness at a time in seconds is `envelope`, 0 to 1. `noise` is the peak of
 * white noise added to it, where the vowel's peak is 0.5, and `f0` its pitch
 * in Hz. */
function vowelWav(secs: number, envelope: (t: number) => number = () => 1, noise = 0, f0 = 120): Buffer {
  const sr = 44_100;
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
  let seed = 1;
  for (let i = 0; i < frames; i++) {
    let v = 0;
    seed = (seed * 48271) % 2147483647;
    const hiss = noise * ((2 * seed) / 2147483647 - 1);
    for (const h of harmonics) v += h.a * Math.sin((2 * Math.PI * h.f * i) / sr);
    b.writeInt16LE(Math.round(32767 * ((0.5 * v * envelope(i / sr)) / peak + hiss)), 44 + i * 2);
  }
  return b;
}

async function openVoice(page: Page, wav = vowelWav(2)) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "vowel.wav", mimeType: "audio/wav", buffer: wav });
  await expect(page.locator(".file-item", { hasText: "vowel.wav" })).toBeVisible({ timeout: 30_000 });
  const showInfo = page.locator('button[title="Show info panel"]').first();
  await expect(showInfo).toBeVisible({ timeout: 30_000 });
  await showInfo.click();
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: /^Voice \(beta\)$/ }).click();
}

/** The table row named `name`. */
function row(page: Page, name: string) {
  return page.locator(".voice-table tr", { has: page.locator(`.voice-name:text-is("${name}")`) });
}

/** The value cell of the table row named `name`. */
function value(page: Page, name: string) {
  return row(page, name).locator("td").first();
}

test("voice: pitch and F1 of a steady vowel", async ({ page }) => {
  await openVoice(page);
  await expect(page.locator(".part-name")).toHaveText("In view", { timeout: 30_000 });
  const pitch = value(page, "Pitch");
  await expect(pitch).toHaveText(/^\d+ Hz$/, { timeout: 30_000 });
  const hz = Number((await pitch.textContent())!.replace(/\D/g, ""));
  expect(hz).toBeGreaterThanOrEqual(117);
  expect(hz).toBeLessThanOrEqual(123);
  await expect(value(page, "F1")).toHaveText(/^\d[\d,]* Hz$/);
  await expect(page.locator(".voice-message")).toHaveText("");
  // Every cycle is the same, and there is one long syllable.
  await expect(value(page, "Jitter (RAP)")).toHaveText("under 0.1%");
  await expect(value(page, "Shimmer (APQ3)")).toHaveText("under 0.1%");
  // The pitch and the loudness never change.
  await expect(value(page, "Pitch variation")).toHaveText("0.0 semitones");
  await expect(value(page, "Pitch rise speed")).toHaveText("no rises");
  await expect(value(page, "Pitch fall speed")).toHaveText("no falls");
  await expect(value(page, "Loudness variation")).toHaveText(/^0\.\d\sdB$/);
  // The vowel's harmonics fall by 12 dB per octave (see vowelWav).
  await expect(value(page, "Harmonics H1\u2212H2")).toHaveText(/^\+1[0-3]\sdB$/);
  await expect(value(page, "Syllables")).toHaveText("1");
  await expect(value(page, "Syllable rate")).toHaveText("too few syllables");
  await expect(value(page, "Time per syllable")).toHaveText("too few syllables");
  await expect(value(page, "Pauses")).toHaveText("none");
  await expect(value(page, "Median pause")).toHaveText("no pauses");
  // A press on a row, its name or its value, shows the row's tooltip, for touch
  // screens.
  const bubble = page.locator(".off-bubble.shown");
  await value(page, "Syllable rate").click();
  await expect(bubble).toHaveText(/^Syllable rate: The number of syllables .* At least 3 syllables are needed\.$/);
  await page.locator('.voice-name:text-is("Pitch")').click();
  await expect(bubble).toHaveText(/^Pitch: The median pitch\./);
  await expect(bubble).toHaveText(`Pitch: ${await row(page, "Pitch").getAttribute("title")}`);
  // With the keyboard, Enter on the name does the same.
  await page.locator('.voice-name:text-is("F1")').focus();
  await page.keyboard.press("Enter");
  await expect(bubble).toHaveText(/^F1: The lowest formant/);
  // A held vowel is not speech to the speech network.
  await expect(row(page, "Pauses")).toHaveAttribute("title", /because less than half of the voiced sound was detected as speech\.$/);

  // The pitch strip under the spectrogram, with the pitch range of the
  // settings as its scale, shown only while "Pitch and formants" is on.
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
  // Under XForm the picture is the transformed audio, and pitch is measured
  // on the recording: the strip stays where it is and says so.
  await page.getByRole("switch", { name: /^Pitch and formants/ }).check();
  await expect(strip).toBeVisible();
  const says = strip.locator(".pitch-strip-text");
  await expect(says).toHaveCount(0);
  await xformSwitch(page).click();
  await expect(says).toHaveText("Pitch is not shown while XForm is on");
  await xformSwitch(page).click();
  await expect(says).toHaveCount(0);
});

/** Two groups of three 0.1 s syllables 0.1 s apart, with 0.5 s between the
 * groups. The first starts at 0.25 s and the last ends at 1.75 s. */
function syllables(t: number): number {
  const inGroup = t < 1 ? t - 0.25 : t - 1.25;
  if (inGroup < 0 || inGroup > 0.5) return 0;
  const x = inGroup % 0.2;
  const ramp = Math.max(0, Math.min(1, x / 0.02, (0.1 - x) / 0.02));
  return 0.5 - 0.5 * Math.cos(Math.PI * ramp);
}

test("voice: the formant dots are green over coloured lines, and the table's swatches too", async ({ page }) => {
  await openVoice(page);
  await expect(value(page, "F1")).toHaveText(/^\d[\d,]*\sHz$/, { timeout: 30_000 });
  const swatches = () =>
    page.locator(".voice-swatch").evaluateAll((all) => all.map((e) => getComputedStyle(e).backgroundColor));
  /** The pixels of the main view that have the colour of a dot. */
  const pixels = (rgb: number[]) =>
    page.locator(".main-view .chart-stage canvas").evaluateAll((all, [r, g, b]) => {
      let n = 0;
      for (const c of all as HTMLCanvasElement[]) {
        const d = c.width && c.getContext("2d")?.getImageData(0, 0, c.width, c.height).data;
        if (!d) continue;
        for (let i = 0; i < d.length; i += 4) if (d[i] === r && d[i + 1] === g && d[i + 2] === b) n++;
      }
      return n;
    }, rgb);
  const [MAGENTA, GREEN] = [[255, 92, 225], [53, 217, 95]];
  const four = ["rgb(255, 255, 255)", "rgb(255, 92, 225)", "rgb(255, 150, 64)", "rgb(255, 225, 77)"];
  const greens = ["rgb(217, 255, 158)", "rgb(53, 217, 95)", "rgb(217, 255, 158)", "rgb(53, 217, 95)"];
  await expect.poll(() => pixels(MAGENTA)).toBeGreaterThan(20);
  expect(await pixels(GREEN)).toBe(0);
  expect(await swatches()).toEqual(four);

  // The Abstract view, also before its model is on the device.
  const view = page.locator(".view-radio-group button").first();
  await view.click();
  await page.getByRole("tab", { name: "Abstract" }).click();
  await expect.poll(() => pixels(GREEN)).toBeGreaterThan(20);
  expect(await pixels(MAGENTA)).toBe(0);
  expect(await swatches()).toEqual(greens);

  await page.getByRole("tab", { name: "Spectrogram" }).click();
  await expect.poll(swatches).toEqual(four);
  await page.keyboard.press("Escape");
  await page.locator(".overlays-btn").first().click();
  await page.getByRole("switch", { name: "Tones, clicks and echo" }).click();
  await expect.poll(() => pixels(GREEN)).toBeGreaterThan(20);
  expect(await swatches()).toEqual(greens);
});

test("voice: a preset sets the fields, and a changed field makes it Custom", async ({ page }) => {
  // One 3 kHz harmonic: above the pitches of speech.
  await openVoice(page, vowelWav(2, undefined, 0, 3000));
  const preset = page.locator("#voice-of");
  const names = page.locator(".voice-of-menu [role=option] > span:first-child");
  await expect(preset).toHaveText("Adult speech");
  await expect(page.locator("#voice-pitch-max")).toHaveValue("600");
  await expect(page.locator("#voice-formants")).toHaveValue("5.5");
  await expect(value(page, "Voiced")).toHaveText("0%", { timeout: 30_000 });
  // Sound without a pitch leaves the strip empty, with no message. The readout
  // at the pointer shows that the strip has been measured.
  const strip = page.locator(".pitch-strip-stage canvas");
  await expect(async () => {
    await page.mouse.move(0, 0);
    await strip.hover({ position: { x: 60, y: 30 } });
    await expect(page.locator(".pitch-strip-tip")).toHaveText(/^Unvoiced at /, { timeout: 500 });
  }).toPass({ timeout: 30_000 });
  await expect(page.locator(".pitch-strip-text")).toHaveCount(0);
  await preset.click();
  await expect(names).toHaveText([
    "Deep adult voice",
    "Adult speech",
    "Child",
    "Large mammal (deer, cattle)",
    "Medium mammal (dog, monkey)",
    "Small mammal (squirrel, otter)",
    "Bird",
  ]);
  await names.last().click();
  await expect(page.locator(".voice-of-menu")).toHaveCount(0);
  await expect(preset).toHaveText("Bird");
  await expect(page.locator("#voice-pitch-min")).toHaveValue("500");
  await expect(page.locator("#voice-pitch-max")).toHaveValue("10,000");
  await expect(page.locator("#voice-pause")).toHaveValue("0.05");
  await expect(value(page, "Pitch")).toHaveText(/^3,0[01]0\sHz$/, { timeout: 30_000 });
  // Bird has no formants: their rows are gone.
  await expect(page.locator("#voice-formants")).toHaveValue("off");
  await expect(page.locator(".voice-formants")).toHaveCount(0);
  await expect(row(page, "Harmonics H1\u2212H2")).toHaveCount(0);
  await expect(row(page, "Jitter (RAP)")).toHaveCount(0);
  await expect(row(page, "Pauses")).toHaveAttribute("title", /^Gaps of 0\.05\ss or more/);

  // A typed value.
  await page.locator("#voice-pitch-max").fill("2000");
  await page.keyboard.press("Enter");
  await expect(preset).toHaveText("Custom");
  await expect(value(page, "Voiced")).toHaveText("0%", { timeout: 30_000 });
  // Out of range: the nearest allowed value. Not a number: no change.
  await page.locator("#voice-pitch-max").fill("99999");
  await page.keyboard.press("Enter");
  await expect(page.locator("#voice-pitch-max")).toHaveValue("20,000");
  await page.locator("#voice-pitch-max").fill("high");
  await page.keyboard.press("Enter");
  await expect(page.locator("#voice-pitch-max")).toHaveValue("20,000");

  // A number turns formants on, 0 turns them off.
  const formants = page.locator("#voice-formants");
  await formants.fill("22");
  await page.keyboard.press("Enter");
  await expect(formants).toHaveValue("22");
  await expect(page.locator(".voice-formants")).toHaveCount(1, { timeout: 30_000 });
  await formants.fill("0");
  await page.keyboard.press("Enter");
  await expect(formants).toHaveValue("off");
  await expect(page.locator(".voice-formants")).toHaveCount(0, { timeout: 30_000 });

  // With the keyboard: down from Custom opens the list, Escape closes it.
  await preset.focus();
  await page.keyboard.press("ArrowDown");
  await expect(names.first().locator("..")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.locator(".voice-of-menu")).toHaveCount(0);
  await expect(preset).toBeFocused();
  await expect(preset).toHaveText("Custom");
  await page.keyboard.press("ArrowDown");
  await expect(names.first().locator("..")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(preset).toHaveText("Adult speech");
  await expect(page.locator("#voice-formants")).toHaveValue("5.5");
});

test("voice: a preset that suits the part better is suggested, within people only", async ({ page }) => {
  // 110 Hz, with resonances as in a long vocal tract.
  await openVoice(page, vowelWav(3, undefined, 0, 110));
  const preset = page.locator("#voice-of");
  const line = page.locator(".voice-suggested");
  const top = () => page.locator("#voice-pitch-min").evaluate((e) => e.getBoundingClientRect().top);
  const choose = async (name: string) => {
    await preset.click();
    await page.locator(".voice-of-menu [role=option]", { hasText: name }).click();
    await expect(preset).toHaveText(name.replace(/ \(.*/, ""));
  };
  await expect(preset).toHaveText("Adult speech");
  const before = await top();
  await expect(line).toHaveText("Try Deep adult voice", { timeout: 60_000 });
  expect(await top()).toBe(before);
  // The menu marks the same one, and none of the animals.
  await preset.click();
  const marked = page.locator(".voice-of-menu [role=option]", { hasText: "suggested" });
  await expect(marked).toHaveCount(1);
  await expect(marked).toContainText("Deep adult voice");
  await page.keyboard.press("Escape");

  // Nothing changes before the press.
  await expect(preset).toHaveText("Adult speech");
  await line.click();
  await expect(preset).toHaveText("Deep adult voice");
  await expect(page.locator("#voice-formants")).toHaveValue("5");
  await expect(line).toHaveCount(0);
  expect(await top()).toBe(before);

  await choose("Child");
  await expect(line).toHaveText("Try Deep adult voice", { timeout: 60_000 });

  // Animals get no suggestion, and neither does Custom.
  await choose("Large mammal");
  await expect(value(page, "Pitch")).toHaveText(/^1[01]\d\sHz$/, { timeout: 30_000 });
  await expect(line).toHaveCount(0);
  await preset.click();
  await expect(page.locator(".voice-of-menu .voice-of-tag")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await choose("Adult speech");
  await expect(line).toHaveText("Try Deep adult voice", { timeout: 60_000 });
  await page.locator("#voice-pitch-max").fill("500");
  await page.keyboard.press("Enter");
  await expect(preset).toHaveText("Custom");
  await expect(line).toHaveCount(0);
});

test("voice: the suggestion stays while the view follows playback, and never for an animal", async ({ page }) => {
  await openVoice(page, vowelWav(12, undefined, 0, 110));
  const preset = page.locator("#voice-of");
  const line = page.locator(".voice-suggested");
  const choose = async (name: string) => {
    await preset.click();
    await page.locator(".voice-of-menu [role=option]", { hasText: name }).click();
    await expect(preset).toHaveText(name.replace(/ \(.*/, ""));
  };
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: "In view" }).last().click();
  await expect(line).toHaveText("Try Deep adult voice", { timeout: 60_000 });
  const playing = () => page.evaluate(() => (window as any).__oversample_test().isPlaying);
  await page.keyboard.press("Space");
  await expect.poll(playing).toBe(true);
  await page.waitForTimeout(500);
  await expect(line).toHaveText("Try Deep adult voice");
  await choose("Large mammal");
  await expect(line).toHaveCount(0);
  await choose("Bird");
  await expect(line).toHaveCount(0);
  expect(await playing()).toBe(true);
});

test("voice: the settings are remembered", async ({ page }) => {
  await openVoice(page, vowelWav(2));
  await page.locator("#voice-of").click();
  await page.locator(".voice-of-menu [role=option]", { hasText: "Bird" }).click();
  await openVoice(page, vowelWav(2));
  await expect(page.locator("#voice-of")).toHaveText("Bird");
  await page.locator("#voice-pause").fill("0.4");
  await page.keyboard.press("Enter");
  await openVoice(page, vowelWav(2));
  await expect(page.locator("#voice-of")).toHaveText("Custom");
  await expect(page.locator("#voice-pitch-min")).toHaveValue("500");
  await expect(page.locator("#voice-pitch-max")).toHaveValue("10,000");
  await expect(page.locator("#voice-formants")).toHaveValue("off");
  await expect(page.locator("#voice-pause")).toHaveValue("0.4");
});

test("voice: every row is one line high, also without values", async ({ page }) => {
  // The second harmonic of 320 Hz is close to F1, so H1−H2 can't be measured.
  await openVoice(page, vowelWav(2, undefined, 0, 320));
  await expect(value(page, "Harmonics H1\u2212H2")).toHaveText("F1 too low", { timeout: 30_000 });
  await expect(value(page, "Syllables")).toHaveText("1");
  const tall = await page.locator(".voice-table tr").evaluateAll((rows) =>
    rows.filter((r) => r.getBoundingClientRect().height > 30).map((r) => r.textContent),
  );
  expect(tall).toEqual([]);
});

test("voice: syllables and pauses are counted", async ({ page }) => {
  await openVoice(page, vowelWav(2, syllables));
  await expect(value(page, "Syllables")).toHaveText("about 6", { timeout: 30_000 });
  // 6 in 1.5 s; 1.0 s without the pause; 0.5 s of pause. The speech network
  // gives the times in steps of 32 ms.
  await expect(value(page, "Syllable rate")).toHaveText(/^(3\.[89]|4\.[0-3])\/s incl\. pauses$/);
  await expect(value(page, "Time per syllable")).toHaveText(/^0\.1[4-9]\ss excl\. pauses$/);
  await expect(value(page, "Pauses")).toHaveText(/^1 \(3\d% of time\)$/);
  await expect(value(page, "Median pause")).toHaveText(/^0\.(4[5-9]|5[0-5])\ss$/);
  await expect(page.locator(".voice-warning")).toHaveCount(0);
  // These syllables are speech to the speech network.
  await expect(row(page, "Pauses")).toHaveAttribute("title", /Found with the Silero speech detector\.$/);

  // The strip under the spectrogram marks them, and names the mark at the
  // pointer.
  const strip = page.locator(".pitch-strip-stage canvas");
  const box = (await strip.boundingBox())!;
  const tip = page.locator(".pitch-strip-tip");
  const seen = new Set<string>();
  let firstTick = 0;
  for (let x = 2; x < box.width; x += 3) {
    await page.mouse.move(box.x + x, box.y + box.height - 4);
    for (const t of await tip.allTextContents()) {
      seen.add(t);
      if (!firstTick && t.startsWith("Syllable 1: ")) firstTick = x;
    }
  }
  const named = (n: number) => [...seen].filter((t) => t.startsWith(`Syllable ${n}: `));
  for (let n = 1; n <= 6; n++) expect(named(n), `syllable ${n}`).toHaveLength(1);
  expect(named(7)).toHaveLength(0);
  expect(named(1)[0]).toMatch(/^Syllable 1: 1(19|2[01])\sHz at 0\.(2[89]|3[0-2])\ss$/);
  const pauses = [...seen].filter((t) => t.startsWith("Pause"));
  expect(pauses).toHaveLength(1);
  expect(pauses[0]).toMatch(/^Pause, 0\.(4[5-9]|5[0-5])\ss long$/);

  // A tap near a mark names it too, and the name stays after the finger is up.
  await page.mouse.move(0, 0);
  await expect(tip).toHaveCount(0);
  // 6 to 9 px left of the tick, too far for the mouse.
  const at = { clientX: box.x + firstTick - 5, clientY: box.y + 20, pointerType: "touch" };
  await strip.dispatchEvent("pointerdown", at);
  await strip.dispatchEvent("pointerleave", at);
  await expect(tip).toHaveText(/^Syllable 1: /);
});

test("voice: a noisy recording has a warning at the syllables", async ({ page }) => {
  await openVoice(page, vowelWav(2, syllables, 0.18));
  const warning = page.locator(".voice-warning");
  await expect(warning).toHaveText("Unreliable (noise)", { timeout: 30_000 });
  await expect(warning).toHaveAttribute("title", /noise is only (9|1[01])\sdB below the loud parts of the voice\./);
  // Touch screens show no tooltip, so a press shows the same text.
  await warning.click();
  await expect(page.locator(".off-bubble.shown")).toHaveText(/^The app may miss syllables or count extra pauses, because/);
});

test("voice: without the speech network's file the pauses come from the loudness", async ({ page }) => {
  await page.route("**/silero-vad-*.bin", (route) => route.abort());
  await openVoice(page, vowelWav(2, syllables));
  await expect(value(page, "Pauses")).toHaveText(/^1 \(3\d% of time\)$/, { timeout: 30_000 });
  await expect(row(page, "Pauses")).toHaveAttribute("title", /because the speech detector couldn't be loaded\.$/);
});

test("voice: the pauses are found again when the speech network's file arrives late", async ({ page }) => {
  let arrive = () => {};
  const arrived = new Promise<void>((resolve) => (arrive = resolve));
  await page.route("**/silero-vad-*.bin", async (route) => {
    await arrived;
    await route.continue();
  });
  await openVoice(page, vowelWav(2, syllables));
  // The app waits 10 s for the file.
  const pauses = row(page, "Pauses");
  await expect(pauses).toHaveAttribute("title", /because the speech detector couldn't be loaded\.$/, { timeout: 40_000 });
  arrive();
  await expect(pauses).toHaveAttribute("title", /Found with the Silero speech detector\.$/, { timeout: 30_000 });
});

test("voice: Keep saves the pitch, formants and pauses, and Regenerate gives the same again", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await openVoice(page, vowelWav(2, syllables));
  await expect(value(page, "Pauses")).toHaveText(/^1 /, { timeout: 30_000 });
  await page.locator(".part-name").click();
  await page.locator(".part-menu .part-opt", { hasText: "Whole file" }).last().click();
  const keep = page.getByRole("button", { name: "Keep as annotations" });
  await expect(keep).not.toHaveAttribute("aria-disabled", "true", { timeout: 30_000 });
  await keep.click();
  await expect.poll(() => madeBy(page, "voice-1"), { timeout: 10_000 }).not.toHaveLength(0);
  const kept = await madeBy(page, "voice-1");
  const named = (start: string) => kept.filter((a) => a.replace(/^['"]/, "").startsWith(start));
  expect(named("Pitch 1"), kept.join("\n")).toHaveLength(1);
  expect(named("F1 ")).toHaveLength(1);
  // The label has a unit after a no-break space: the times and band are last.
  const [from, to, low, high] = named("F1 ")[0].split(" ").slice(-4).map(Number);
  expect([from, to]).toEqual([0, 2]);
  expect((low + high) / 2).toBeGreaterThan(600);
  expect((low + high) / 2).toBeLessThan(800);
  const pause = named("Pause ");
  expect(pause).toHaveLength(1);
  expect(pause[0]).toMatch(/^.*Pause 0\.[45]\d\ss.? 0\.\d+ 1\.\d+ {2}$/);
  const record = await recordOf(page, "voice-1");
  expect(record).toContain("speech_detector: silero-vad-6.3");
  expect(record).toContain("shortest_pause_s: 0.3\n");
  await regeneratesTheSame(page, "voice-1");

  // Kept again, the set replaces the one before.
  await openTab(page, "Voice");
  await expect(keep).toHaveAttribute("title", /^Replaces? /);
  expect(errors).toEqual([]);
});

test("voice: Regenerate fetches the speech network again after a failed fetch", async ({ page }) => {
  await openVoice(page, vowelWav(2, syllables));
  const keep = page.getByRole("button", { name: "Keep as annotations" });
  await expect(keep).not.toHaveAttribute("aria-disabled", "true", { timeout: 30_000 });
  await keep.click();
  await expect.poll(() => madeBy(page, "voice-1"), { timeout: 10_000 }).not.toHaveLength(0);

  const file = "**/silero-vad-*.bin";
  await page.route(file, (route) => route.abort());
  await openVoice(page, vowelWav(2, syllables));
  await expect(row(page, "Pauses")).toHaveAttribute("title", /couldn't be loaded\.$/, { timeout: 30_000 });
  await page.unroute(file);
  await regeneratesTheSame(page, "voice-1");
});

test("voice: Keep names what it adds, and without a voice it says why not", async ({ page }) => {
  await openVoice(page, vowelWav(2, () => 0, 0.02));
  const keep = page.getByRole("button", { name: "Keep as annotations" });
  await expect(keep).toHaveAttribute("title", /No voiced sound was found in this part/, { timeout: 30_000 });
  await openVoice(page, vowelWav(2, syllables, 0, 600));
  await expect(keep).toHaveAttribute("title", /^Add annotations for .*, the bandwidth of each formant and each pause$/, { timeout: 30_000 });
  // A bird's voice has no formants.
  await page.locator("#voice-of").click();
  await page.locator(".voice-of-menu [role=option]", { hasText: "Bird" }).click();
  await expect(keep).toHaveAttribute("title", "Add annotations for the pitch range and each pause", { timeout: 30_000 });
});

/** The columns of the pitch strip's canvas that have the pitch line. */
function lineColumns(page: Page): Promise<number[]> {
  return page.locator(".pitch-strip-stage canvas").evaluate((c: HTMLCanvasElement) => {
    const { data, width, height } = c.getContext("2d")!.getImageData(0, 0, c.width, c.height);
    const has: number[] = [];
    for (let x = 0; x < width; x++) {
      for (let y = 0; y < height; y++) {
        const [r, g, b] = [0, 1, 2].map((i) => data[4 * (y * width + x) + i]);
        // #8fd8ff on dark.
        if (r > 120 && r < 170 && g > 190 && b > 230) {
          has.push(x);
          break;
        }
      }
    }
    return has;
  });
}

test("voice: the pitch strip has the pitch of what comes next, on a scale that stays", async ({ page }) => {
  test.setTimeout(150_000);
  // 40 s at 120 Hz: more than one screen at the zoom used here.
  await openVoice(page, vowelWav(40));
  const strip = page.locator(".pitch-strip-row");
  await expect(strip).toBeVisible();
  const scale = () => strip.locator(".pitch-strip-tick").allTextContents();
  const before = await scale();
  const canvas = page.locator(".main-view .chart-stage > canvas");
  const box = (await canvas.boundingBox())!;
  const snap = () => page.evaluate(() => (window as any).__oversample_test());
  await page.mouse.move(box.x + 5, box.y + box.height / 2);
  for (let i = 0; i < 60 && (await snap()).visibleTime > 4; i++) {
    await page.keyboard.down("Control");
    await page.mouse.wheel(0, -200);
    await page.keyboard.up("Control");
    await page.waitForTimeout(30);
  }
  expect((await snap()).visibleTime).toBeLessThan(5);
  const full = box.width * 0.9;
  await expect.poll(async () => (await lineColumns(page)).length, { timeout: 60_000 }).toBeGreaterThan(full);
  // What comes after the view is measured too: pieces of 6.4 s, to 30 s after
  // the view.
  const piece = 140_000;
  await expect.poll(async () => (await snap()).measureBytes, { timeout: 90_000 }).toBeGreaterThan(5 * piece);
  await page.keyboard.press("Space");
  await expect.poll(async () => (await snap()).scrollOffset, { timeout: 20_000 }).toBeGreaterThan(1);
  for (let i = 0; i < 10; i++) {
    expect((await lineColumns(page)).length).toBeGreaterThan(full);
    expect(await scale()).toEqual(before);
    await page.waitForTimeout(250);
  }
});

test("voice: the pitch strip names the speech sounds, only where there is speech", async ({ page }) => {
  // 2 s of a piano, then 2 s of speech.
  await openVoice(page, fs.readFileSync("research/small-models/app/test.wav"));
  await expect(page.locator(".pitch-strip-sounds")).toHaveText("Speech", { timeout: 30_000 });
  const stage = (await page.locator(".pitch-strip-stage").boundingBox())!;
  const snap = () => page.evaluate(() => (window as any).__oversample_test());
  const { visibleTime, scrollOffset } = await snap();
  const readouts = async (from: number, to: number) => {
    const out: string[] = [];
    for (let t = from; t < to; t += 0.05) {
      await page.mouse.move(stage.x + ((t - scrollOffset) / visibleTime) * stage.width, stage.y + 30);
      out.push((await page.locator(".pitch-strip-tip").textContent({ timeout: 2000 }).catch(() => "")) ?? "");
    }
    return out;
  };
  const kind = /^(Vowel|Hiss \(s, sh, f\)|Stop \(p, t, k\)|Nasal \(m, n, ng\)|Glide \(l, r, w, y\)): (\d+\u00a0Hz|unvoiced) at/;
  const speech = (await readouts(2.3, 3.7)).filter((t) => !t.startsWith("Syllable") && !t.startsWith("Pause"));
  expect(speech.filter((t) => kind.test(t)).length, speech.join(" | ")).toBeGreaterThan(speech.length / 2);
  const piano = await readouts(0.2, 1.7);
  expect(piano.filter((t) => kind.test(t)), piano.join(" | ")).toEqual([]);
});

test("voice: the part can be the whole file, and the strip stays with another tab open", async ({ page }) => {
  await openVoice(page, vowelWav(4, (t) => (t < 2 ? 1 : 0)));
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: "Whole file" }).last().click();
  await expect(page.locator(".part-name")).toHaveText("Whole file");
  // Pitch is found up to half a window past the vowel's end.
  await expect(value(page, "Voiced")).toHaveText(/^(49|5[0-2])%$/, { timeout: 30_000 });
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: /^Info$/ }).click();
  await expect(page.locator(".pitch-strip-row")).toBeVisible();
  await expect.poll(async () => (await lineColumns(page)).length).toBeGreaterThan(100);
});

test("voice: the strip gets what comes into view before the rest of the whole file", async ({ page }) => {
  test.setTimeout(180_000);
  await openVoice(page, vowelWav(90));
  const snap = () => page.evaluate(() => (window as any).__oversample_test());
  const box = (await page.locator(".main-view .chart-stage > canvas").boundingBox())!;
  const middle = [box.x + box.width / 2, box.y + box.height / 2] as const;
  await page.mouse.move(...middle);
  for (let i = 0; i < 80 && (await snap()).visibleTime > 6; i++) {
    await page.keyboard.down("Control");
    await page.mouse.wheel(0, -200);
    await page.keyboard.up("Control");
    await page.waitForTimeout(30);
  }
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: "Whole file" }).last().click();
  const full = box.width * 0.9;
  const { visibleTime } = await snap();
  // One screen at a time: the piece that was measured ahead comes into view.
  for (let screen = 0; screen < 3; screen++) {
    const from = (await snap()).scrollOffset;
    for (let i = 0; i < 60 && (await snap()).scrollOffset < from + 2 * visibleTime; i++) {
      await page.mouse.move(...middle);
      await page.mouse.wheel(200, 0);
      await page.waitForTimeout(20);
    }
    expect((await snap()).scrollOffset).toBeGreaterThan(from + visibleTime);
    await expect.poll(async () => (await lineColumns(page)).length, { timeout: 20_000 }).toBeGreaterThan(full);
  }
  // The tab was still at work: the strip did not wait for it.
  expect((await snap()).partWork).toMatch(/^Measuring/);
});
