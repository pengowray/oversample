import { test, expect, type Page, type Locator } from "@playwright/test";

/**
 * Overlays (src/overlays.rs, src/components/overlay_row.rs): one switch per
 * kind of mark drawn over the spectrogram, shown in the View bar's Overlays
 * menu, in the Annotations tab and in the panel that makes the marks. Each
 * switch hides and shows its marks, two copies of a switch stay in step,
 * and the Annotations tab groups its rows by where they came from.
 */

test.use({ viewport: { width: 1440, height: 900 } });

const RATE = 48_000;

/** A 16-bit mono WAV of `seconds` of quiet noise, with `extra` chunks after the data. */
function wav(seconds: number, extra: Buffer[] = [], fill?: (i: number) => number): Buffer {
  const n = Math.floor(RATE * seconds);
  const data = Buffer.alloc(n * 2);
  let seed = 1234;
  for (let i = 0; i < n; i++) {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    const noise = (seed / 0xffffffff - 0.5) * 0.05;
    const v = noise + (fill ? fill(i) : 0);
    data.writeInt16LE(Math.max(-32768, Math.min(32767, Math.round(v * 32767))), i * 2);
  }
  const chunks = Buffer.concat(extra);
  const header = Buffer.alloc(44);
  header.write("RIFF", 0);
  header.writeUInt32LE(36 + data.length + chunks.length, 4);
  header.write("WAVEfmt ", 8);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(RATE, 24);
  header.writeUInt32LE(RATE * 2, 28);
  header.writeUInt16LE(2, 32);
  header.writeUInt16LE(16, 34);
  header.write("data", 36);
  header.writeUInt32LE(data.length, 40);
  return Buffer.concat([header, data, chunks]);
}

function chunk(id: string, body: Buffer): Buffer {
  const head = Buffer.alloc(8);
  head.write(id, 0);
  head.writeUInt32LE(body.length, 4);
  return Buffer.concat([head, body, body.length % 2 ? Buffer.alloc(1) : Buffer.alloc(0)]);
}

/** Cue points at 1 s ("Start") and 2.5 s ("Bat pass"). */
function cueWav(): Buffer {
  const points = [
    [1, RATE * 1],
    [2, RATE * 2.5],
  ];
  const cue = Buffer.alloc(4 + 24 * points.length);
  cue.writeUInt32LE(points.length, 0);
  points.forEach(([id, at], i) => {
    const o = 4 + 24 * i;
    cue.writeUInt32LE(id, o);
    cue.writeUInt32LE(at, o + 4);
    cue.write("data", o + 8);
    cue.writeUInt32LE(at, o + 20);
  });
  const labl = (id: number, text: string) => {
    const t = Buffer.from(text + "\0");
    const b = Buffer.alloc(4 + t.length);
    b.writeUInt32LE(id, 0);
    t.copy(b, 4);
    return chunk("labl", b);
  };
  const adtl = Buffer.concat([Buffer.from("adtl"), labl(1, "Start"), labl(2, "Bat pass")]);
  return wav(4, [chunk("cue ", cue), chunk("LIST", adtl)]);
}

/** Ten 5 ms bursts at 18 kHz from 2 s: the in-built detector finds them. */
function burstWav(): Buffer {
  return wav(6, [], (i) => {
    const t = i / RATE;
    const b = Math.floor((t - 2) / 0.1);
    const into = t - 2 - b * 0.1;
    return b >= 0 && b < 10 && into < 0.005 ? 0.5 * Math.sin(2 * Math.PI * 18_000 * t) : 0;
  });
}

async function open(page: Page, name: string, buffer: Buffer) {
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles({ name, mimeType: "audio/wav", buffer });
  await expect(page.locator(".main-view .chart-stage > canvas").first()).toBeVisible({ timeout: 30_000 });
}

async function openTab(page: Page, name: string) {
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  if (!((await tabs.textContent()) ?? "").includes(name)) {
    await tabs.click();
    await page.locator(".sidebar-tab-option", { hasText: name }).dispatchEvent("mousedown");
  }
}

const menuButton = (page: Page) => page.locator(".overlays-btn");
const menu = (page: Page) => page.locator(".layer-panel .overlay-list").first();
const row = (scope: Locator | Page, overlay: string) => scope.locator(`.overlay-row[data-overlay="${overlay}"]`);
const rowSwitch = (scope: Locator | Page, overlay: string) => row(scope, overlay).locator(".overlay-row-switch");

async function openMenu(page: Page) {
  if (!(await menu(page).isVisible())) await menuButton(page).click();
  await expect(menu(page)).toBeVisible();
}

/** The main spectrogram's pixels, every 4th in each direction. */
async function pixels(page: Page): Promise<number[]> {
  return page.evaluate(() => {
    const c = document.querySelector(".main-view .chart-stage > canvas") as HTMLCanvasElement;
    const d = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
    const out: number[] = [];
    for (let y = 0; y < c.height; y += 4) {
      for (let x = 0; x < c.width; x += 4) {
        const i = (y * c.width + x) * 4;
        out.push(d[i], d[i + 1], d[i + 2]);
      }
    }
    return out;
  });
}

function differing(a: number[], b: number[]): number {
  let n = 0;
  for (let i = 0; i < Math.min(a.length, b.length); i += 3) {
    if (Math.abs(a[i] - b[i]) + Math.abs(a[i + 1] - b[i + 1]) + Math.abs(a[i + 2] - b[i + 2]) > 30) n++;
  }
  return n + Math.abs(a.length - b.length);
}

/** Press `sw` and wait until the spectrogram's pixels change from `before`. */
async function pressAndExpectChange(page: Page, sw: Locator, before: number[]) {
  await sw.click();
  await expect.poll(async () => differing(before, await pixels(page)), { timeout: 10_000 }).toBeGreaterThan(0);
}

/** Wait for the picture to stop changing (tiles finish), and return it. */
async function settled(page: Page): Promise<number[]> {
  let last = await pixels(page);
  for (let i = 0; i < 20; i++) {
    await page.waitForTimeout(250);
    const now = await pixels(page);
    if (differing(last, now) === 0) return now;
    last = now;
  }
  return last;
}

test("cue points: their switch hides and shows the lines, and copies stay in step", async ({ page }) => {
  await open(page, "cues.wav", cueWav());
  await openMenu(page);
  // Only overlays with something to show: cue points and the Bat book here.
  await expect(row(menu(page), "CuePoints")).toBeVisible();
  await expect(row(menu(page), "CuePoints")).toContainText("2 cue points");
  await expect(row(menu(page), "Annotations")).toHaveCount(0);
  // A subject that also has a box keeps its row. Its overlay is off.
  await expect(rowSwitch(menu(page), "Detections")).toHaveAttribute("aria-disabled", "true");
  await expect(row(menu(page), "BatBook")).toBeVisible();
  const menuSwitch = rowSwitch(menu(page), "CuePoints");
  await expect(menuSwitch).toHaveAttribute("aria-checked", "true");

  const on = await settled(page);
  await pressAndExpectChange(page, menuSwitch, on);
  await expect(menuSwitch).toHaveAttribute("aria-checked", "false");

  // The Annotations tab: the cue point group, with the same switch, off.
  await page.keyboard.press("Escape");
  await openTab(page, "Annotations");
  const group = page.locator(".cue-points-group");
  await expect(group.locator(".setting-group-title")).toHaveText("Cue points in the audio file");
  await expect(group.locator(".wav-marker-item")).toHaveCount(2);
  const tabSwitch = rowSwitch(group, "CuePoints");
  await expect(tabSwitch).toHaveAttribute("aria-checked", "false");
  // The sidebar narrowed the spectrogram: compare within this layout.
  const offHere = await settled(page);
  await pressAndExpectChange(page, tabSwitch, offHere);
  await expect(tabSwitch).toHaveAttribute("aria-checked", "true");
  await openMenu(page);
  await expect(menuSwitch).toHaveAttribute("aria-checked", "true");
});

test("Copy as markers adds the cue points to your annotations once", async ({ page }) => {
  await open(page, "cues.wav", cueWav());
  await openTab(page, "Annotations");
  await expect(page.locator(".origin-yours")).toHaveCount(0);
  await page.locator(".cue-copy-btn").click();
  const yours = page.locator(".origin-yours");
  await expect(yours.locator(".setting-group-title")).toHaveText("Your annotations");
  await expect(yours.locator(".annotation-tree-item")).toHaveCount(2);
  await expect(yours).toContainText("Start");
  await expect(yours).toContainText("Bat pass");
  // The annotations switch and storage line head the tab.
  await expect(row(page.locator(".annotations-head"), "Annotations")).toContainText("2 annotations");
  await page.locator(".cue-copy-btn").click();
  await expect(page.locator(".app-toast-container").filter({ hasText: "All cue points are already in your annotations" }).first()).toBeVisible();
  await expect(yours.locator(".annotation-tree-item")).toHaveCount(2);

  // The annotations switch hides the markers, and "Hide annotations" is in
  // the Layers menu's terms.
  const before = await settled(page);
  const sw = rowSwitch(page.locator(".annotations-head"), "Annotations");
  await pressAndExpectChange(page, sw, before);
  await openMenu(page);
  await expect(rowSwitch(menu(page), "Annotations")).toHaveAttribute("aria-checked", "false");
  await rowSwitch(menu(page), "Annotations").click();
  await expect(sw).toHaveAttribute("aria-checked", "true");
});

test("detector results: the switch in the menu and in the Calls tab agree, and its annotations are grouped", async ({ page }) => {
  test.setTimeout(90_000);
  await open(page, "bursts.wav", burstWav());
  await openTab(page, "Calls");
  await page.locator(".cd-method-btn").click();
  await page.locator(".cd-method-opt .preset-main").getByText("In-built bat call detection", { exact: true }).click();
  await expect(page.locator("tr.detection-row").first()).toBeVisible({ timeout: 30_000 });

  // Off by default for the in-built detector.
  await openMenu(page);
  const menuSwitch = rowSwitch(menu(page), "Detections");
  await expect(menuSwitch).toHaveAttribute("aria-checked", "false");
  await expect(row(menu(page), "Detections")).toContainText("In-built bat call detection");
  const off = await settled(page);
  await pressAndExpectChange(page, menuSwitch, off);
  await page.keyboard.press("Escape");
  await page.locator(".cd-gear").click();
  const tabSwitch = page.locator(".cd-settings").getByRole("switch", { name: /^Call detection results/ });
  await expect(tabSwitch).toHaveAttribute("aria-checked", "true");
  await tabSwitch.click();
  await expect.poll(async () => differing(off, await pixels(page))).toBe(0);
  await openMenu(page);
  await expect(menuSwitch).toHaveAttribute("aria-checked", "false");
  await page.keyboard.press("Escape");

  // Annotations from the detector are listed under Automatic annotations.
  await page.locator('.cd-fold[data-fold="trains"] .cd-fold-head').click();
  await page.locator(".cd-add-btn").click();
  await openTab(page, "Annotations");
  const generated = page.locator(".origin-generated");
  await expect(generated.locator(".setting-group-title")).toHaveText("Automatic annotations");
  await expect(generated.locator(".annotation-subgroup-title")).toHaveText("Call detection");
  await expect(page.locator(".origin-yours")).toHaveCount(0);
  await expect(page.locator(".cue-points-group")).toHaveCount(0);
  // The detector's row is under Other overlays.
  await expect(row(page.locator(".other-overlays"), "Detections")).toBeVisible();
});

/** 384 kHz mono, 3 s: 5 ms sweeps from 60 to 30 kHz every 100 ms (bat calls), and
 * from 1.5 s a 5 ms burst at 18 kHz every 200 ms between them. */
function batWav(): Buffer {
  const rate = 384_000;
  const n = rate * 3;
  const data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) {
    const t = i / rate;
    // A sweep from 60 to 30 kHz over 5 ms, as a bat's FM call.
    const u = t % 0.1;
    let v = u < 0.005 ? Math.sin(2 * Math.PI * (60_000 * u - (30_000 / 0.01) * u * u)) : 0;
    if (t > 1.5 && (t + 0.05) % 0.2 < 0.005) v += Math.sin(2 * Math.PI * 18_000 * t);
    data.writeInt16LE(Math.round(v * 8000), i * 2);
  }
  const h = Buffer.alloc(44);
  h.write("RIFF", 0);
  h.writeUInt32LE(36 + data.length, 4);
  h.write("WAVEfmt ", 8);
  h.writeUInt32LE(16, 16);
  h.writeUInt16LE(1, 20);
  h.writeUInt16LE(1, 22);
  h.writeUInt32LE(rate, 24);
  h.writeUInt32LE(rate * 2, 28);
  h.writeUInt16LE(2, 32);
  h.writeUInt16LE(16, 34);
  h.write("data", 36);
  h.writeUInt32LE(data.length, 40);
  return Buffer.concat([h, data]);
}

test("the menu's note for detector results has the Calls tab's counts, in its words", async ({ page }) => {
  test.setTimeout(90_000);
  await open(page, "bats.wav", batWav());
  await openTab(page, "Calls");
  await page.locator(".cd-method-btn").click();
  await page.locator(".cd-method-opt .preset-main").getByText("In-built bat call detection", { exact: true }).click();
  await expect(page.locator("tr.detection-row").first()).toBeVisible({ timeout: 30_000 });
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: "Whole file" }).click();
  const trains = page.locator('.cd-fold[data-fold="trains"] .cd-fold-head');
  await expect(trains).toHaveText(/^\d+ call trains? in this recording$/, { timeout: 30_000 });
  await openMenu(page);
  const note = row(menu(page), "Detections").locator(".overlay-row-note");
  await expect(note).toHaveText(/^[1-9]\d* bat calls?, .* · In-built bat call detection$/);
  // The list's count grows while the calls are measured.
  const counts = async () =>
    [await page.locator(".cf-count").innerText(), (await trains.innerText()).replace(" in this recording", "")].join(", ");
  const [bats, found] = (await note.innerText()).split(" · ")[0].split(", ");
  await expect.poll(counts, { timeout: 30_000 }).toBe(`${bats}, ${found}`);
});

test("BattyBirdNET without results: the menu hides the call boxes that the in-built detector found", async ({ page }) => {
  test.setTimeout(90_000);
  await open(page, "bats.wav", batWav());
  await openTab(page, "Calls");
  const pick = async (method: string) => {
    await page.locator(".cd-method-btn").click();
    await page.locator(".cd-method-opt .preset-main").getByText(method, { exact: true }).click();
  };
  await pick("In-built bat call detection");
  await expect(page.locator("tr.detection-row").first()).toBeVisible({ timeout: 30_000 });
  // The names and figures of the calls are an overlay of their own.
  await page.locator(".cf-panel").getByRole("switch", { name: /^Show on spectrogram/ }).click();
  // The boxes of the in-built detector are off at the start, BattyBirdNET's are on.
  const plain = await settled(page);
  await pick("BattyBirdNET");
  await expect.poll(async () => differing(plain, await pixels(page))).toBeGreaterThan(0);
  await openMenu(page);
  const sw = rowSwitch(menu(page), "Detections");
  await expect(sw).toHaveAttribute("aria-checked", "true");
  await expect(sw).not.toHaveAttribute("aria-disabled", "true");
  await sw.click();
  await expect(sw).toHaveAttribute("aria-checked", "false");
  await expect.poll(async () => differing(plain, await pixels(page))).toBe(0);
});

test("notch filter bands switch on and off from the menu, and the Noise menu has the same switch", async ({ page }) => {
  // A steady 10 kHz tone for the notch filter to find.
  await open(page, "tone.wav", wav(4, [], (i) => 0.3 * Math.sin((2 * Math.PI * 10_000 * i) / RATE)));
  await openMenu(page);
  const line = rowSwitch(menu(page), "LoudestLine");
  await expect(line).toHaveAttribute("aria-checked", "false");
  await expect(row(menu(page), "NotchBands")).toHaveCount(0);
  // The notch filter: turning it on with no bands finds them.
  await page.keyboard.press("Escape");
  await page.locator(".switch-btn", { hasText: "Noise" }).locator(".switch-btn-value").click();
  await page.locator(".layer-panel .switch-row", { hasText: "Notch filter" }).click();
  const noiseRow = rowSwitch(page.locator(".layer-panel"), "NotchBands");
  await expect(noiseRow).toBeVisible({ timeout: 15_000 });
  await expect(noiseRow).toHaveAttribute("aria-checked", "true");
  await page.keyboard.press("Escape");
  await openMenu(page);
  const notch = rowSwitch(menu(page), "NotchBands");
  await expect(row(menu(page), "NotchBands")).toContainText(/bands? on|1 band, on/);
  const shown = await settled(page);
  await pressAndExpectChange(page, notch, shown);
  await expect(notch).toHaveAttribute("aria-checked", "false");
  await notch.click();
  await expect.poll(async () => differing(shown, await pixels(page))).toBe(0);
});

test("the loudest-frequency line's switch in the menu draws the line", async ({ page }) => {
  // A loud sweep from 2 to 20 kHz: not a steady tone, so the line follows it.
  let phase = 0;
  await open(page, "sweep.wav", wav(2, [], (i) => {
    phase += (2 * Math.PI * (2_000 + (18_000 * i) / (RATE * 2))) / RATE;
    return 0.5 * Math.sin(phase);
  }));
  await openMenu(page);
  const line = rowSwitch(menu(page), "LoudestLine");
  await expect(line).toHaveAttribute("aria-checked", "false");
  const off = await settled(page);
  await pressAndExpectChange(page, line, off);
  // The View menu's copy of the switch agrees.
  await page.keyboard.press("Escape");
  await page.locator(".view-radio-group button").first().click();
  await expect(rowSwitch(page.locator(".layer-panel"), "LoudestLine")).toHaveAttribute("aria-checked", "true");
});

test("the Bat book row is the Bat book control's switch", async ({ page }) => {
  await open(page, "cues.wav", cueWav());
  await openMenu(page);
  const sw = rowSwitch(menu(page), "BatBook");
  const control = page.locator(".bat-book-switch .switch-btn-top");
  const before = await control.getAttribute("aria-checked");
  expect(await sw.getAttribute("aria-checked")).toBe(before);
  await sw.click();
  await expect(control).not.toHaveAttribute("aria-checked", before!);
});

test.describe("on a phone", () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true });

  test("the Layers menu opens and works by touch, inside the screen", async ({ page }) => {
    await open(page, "cues.wav", cueWav());
    await menuButton(page).tap();
    await expect(menu(page)).toBeVisible();
    const box = (await page.locator(".layer-panel:has(.overlay-list)").boundingBox())!;
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(375);
    const sw = rowSwitch(menu(page), "CuePoints");
    const h = (await row(menu(page), "CuePoints").boundingBox())!.height;
    expect(h).toBeGreaterThanOrEqual(36);
    await sw.tap();
    await expect(sw).toHaveAttribute("aria-checked", "false");
    await sw.tap();
    await expect(sw).toHaveAttribute("aria-checked", "true");
    // The menu is on top where it is drawn.
    const onTop = await page.evaluate(() => {
      const el = document.querySelector('.layer-panel .overlay-row[data-overlay="CuePoints"]') as HTMLElement;
      const r = el.getBoundingClientRect();
      const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      return !!hit && el.contains(hit);
    });
    expect(onTop).toBe(true);
  });
});

for (const size of [
  { width: 1280, height: 800 },
  { width: 375, height: 812 },
]) {
  test(`the Layers menu has one row for each subject, at ${size.width} px`, async ({ page }, info) => {
    await page.setViewportSize(size);
    await open(page, "bursts.wav", burstWav());
    await openMenu(page);
    const rows = menu(page).locator(".layer-row");
    const names = await rows.locator(".overlay-row-name").allTextContents();
    expect(names).toEqual(
      ["Call detection", "Call measurements", "Pitch and formants", "Bat book", "Power spectrum", "Echo separation", "Latent space", "Line drawing", "Garden"],
    );
    // Overlay and box of one subject are separate switches.
    const bat = row(menu(page), "BatBook");
    const pulse = bat.locator('[data-pip-row="pulse"] [role="switch"]');
    await expect(bat).not.toHaveClass(/\bon\b/);
    await pulse.click();
    await expect(pulse).toHaveAttribute("aria-checked", "true");
    await expect(rowSwitch(menu(page), "BatBook")).toHaveAttribute("aria-checked", "false");
    await expect(bat).toHaveClass(/\bon\b/);
    await rowSwitch(menu(page), "Voice").click();
    await page.screenshot({ path: info.outputPath("menu.png") });
    // Everything is inside the window, and a finger can press it.
    for (const b of await menu(page).locator("button:visible").all()) {
      const r = (await b.boundingBox())!;
      expect(r.x).toBeGreaterThanOrEqual(0);
      expect(r.x + r.width).toBeLessThanOrEqual(size.width);
      if (!((await b.getAttribute("class")) ?? "").includes("keep")) expect(r.height).toBeGreaterThanOrEqual(32);
    }
    // The gear opens the subject's tab.
    await row(menu(page), "Map").getByRole("button", { name: "Open the Latent space (beta) tab" }).click();
    await expect(menu(page)).toBeHidden();
    await expect(page.locator(".sidebar-tab-dropdown").last()).toContainText("Latent space");
  });
}
