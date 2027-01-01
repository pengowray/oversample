import { test, expect, type Page } from "@playwright/test";
import { LEFT, stayLocal, wav } from "./fake_classifier";
import fs from "node:fs";
import path from "node:path";
import zlib from "zlib";

/**
 * The Garden box (src/components/pip/garden.rs, js/garden/) without its model: the picture
 * is there and changes with the sound, and the box fills the window with a play bar of its
 * own. The same for the sound of a microphone. What is drawn is checked by eye, on real
 * recordings.
 */

// The fake microphone plays 2 s of a piano and 2 s of speech, over and over.
test.use({
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${path.resolve("research/small-models/app/test.wav")}`,
    ],
  },
});

const RATE = 32_000;
// Long, because a second of the picture takes several seconds to draw here.
const SECS = 180;

/**
 * Notes of 0.4 s, two a second, over a little noise. `side`: in stereo, and the notes are this
 * far to the left and the right, in turn.
 */
function notes(side?: number, secs = SECS): Buffer {
  const channels = side === undefined ? 1 : 2;
  const n = RATE * secs;
  const b = Buffer.alloc(44 + n * 2 * channels);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n * 2 * channels, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(channels, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 2 * channels, 28);
  b.writeUInt16LE(2 * channels, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(n * 2 * channels, 40);
  let seed = 7;
  for (let i = 0; i < n; i++) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    const t = i / RATE;
    const k = Math.floor(t * 2);
    const u = t * 2 - k;
    const hz = 400 * 2 ** (((k * 5) % 12) / 12);
    const loud = u < 0.8 ? Math.min(1, u * 40) * (1 - u) : 0;
    const v = 0.4 * loud * (Math.sin(2 * Math.PI * hz * t) + 0.4 * Math.sin(4 * Math.PI * hz * t));
    for (let c = 0; c < channels; c++) {
      const loud = 1 + (c ? 1 : -1) * (k % 2 ? 1 : -1) * (side ?? 0);
      const at = 44 + (i * channels + c) * 2;
      b.writeInt16LE(Math.round(32767 * (v * loud + (seed / 0xffffffff - 0.5) * 0.004)), at);
    }
  }
  return b;
}

const box = (page: Page) => page.locator('.pip-box[data-pip="garden"]');
const show = (page: Page) => box(page).getByRole("button", { name: "Show", exact: true });
const option = (page: Page, name: string) => page.getByRole("menuitemcheckbox", { name });
const snap = (page: Page) => page.evaluate(() => (window as any).__oversample_test());

async function open(page: Page, name = "notes.wav", buffer = notes()): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await stayLocal(page);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer });
  await expect.poll(async () => (await snap(page)).currentFile).toBe(name);
  await page.locator(".overlays-btn").click();
  await page.locator('[data-pip-row="garden"] [role="switch"]').click();
  await page.keyboard.press("Escape");
  // The garden is drawn: nothing is written over it.
  await expect(box(page).locator(".pip-garden-host canvas")).toBeVisible({ timeout: 30_000 });
  await expect(box(page).locator(".pip-empty")).toHaveCount(0, { timeout: 60_000 });
  return errors;
}

/** The bytes of a picture of the box, packed: a picture of one colour is a few hundred. */
const picture = async (page: Page) => {
  const png = await box(page).locator(".pip-garden").screenshot();
  return { size: zlib.deflateSync(png).length, png: png.toString("base64") };
};

test("the garden starts over after a jump back to a time that it has forgotten", async ({ page }) => {
  await page.goto("/");
  // The box's own rules, with a garden that draws nothing.
  const began = await page.evaluate(async () => {
    const { Box } = await import(new URL("garden/app.js", document.baseURI).href);
    const began: number[] = [];
    const garden = { base: 0, ready: 0, kept: 0, scene: {}, reset: (at: number) => began.push((garden.base = at)) };
    const box = new Box(garden, "");
    box.sound(180, 1);
    box.at(0);
    // It has played on for a minute since then, and has the last 40 s.
    garden.base = 25;
    box.listen.i = 65 * 25;
    box.at(60);
    const playing = began.length;
    box.at(0);
    box.at(0.1);
    return { playing, began };
  });
  expect(began).toEqual({ playing: 1, began: [0, 0] });
});

test("the garden has its first quality level again after a rest of two minutes", async ({ page }) => {
  await page.goto("/");
  const levels = await page.evaluate(async () => {
    const { Stage } = await import(new URL("garden/stage.js", document.baseURI).href);
    // A phone's stage that draws nothing, and that got too hot for its first level.
    const stage = Object.assign(Object.create(Stage.prototype), {
      first: 1,
      level: 1,
      gaps: [],
      tried: new Set<number>(),
      box: { clientWidth: 400, clientHeight: 900 },
      size() {},
    });
    const levels: number[] = [];
    for (let i = 0; i < 90; i++) stage.time(50);
    levels.push(stage.level);
    stage.tried.add(1);
    stage.played -= 60_000;
    stage.time(60_000);
    levels.push(stage.level);
    stage.played -= 121_000;
    stage.time(121_000);
    levels.push(stage.level);
    return { levels, tried: stage.tried.size };
  });
  expect(levels).toEqual({ levels: [2, 2, 1], tried: 0 });
});

test("a phone goes back up to its first quality level once, and to the best one only in a small box", async ({ page }) => {
  await page.goto("/");
  const levels = await page.evaluate(async () => {
    const { Stage } = await import(new URL("garden/stage.js", document.baseURI).href);
    const run = (clientHeight: number) => {
      const stage = Object.assign(Object.create(Stage.prototype), {
        first: 1,
        level: 1,
        gaps: [],
        tried: new Set<number>(),
        box: { clientWidth: 400, clientHeight },
        size() {},
      });
      const levels: number[] = [];
      // 20 s without trouble, then slow, then without trouble again at level 2, twice.
      for (const [gap, secs] of [[16, 20], [60, 15], [33, 20], [60, 10], [33, 40]]) {
        for (let t = 0; t < secs * 1000; t += gap) stage.time(gap);
        levels.push(stage.level);
      }
      return levels;
    };
    return { large: run(900), small: run(100) };
  });
  expect(levels.large).toEqual([1, 2, 1, 2, 2]);
  expect(levels.small[0]).toBe(0);
});

test("the garden starts over after going back to a moment that lacks plants, once the play bar rests", async ({ page }) => {
  await page.goto("/");
  const began = await page.evaluate(async () => {
    const { Box } = await import(new URL("garden/app.js", document.baseURI).href);
    const wait = () => new Promise((done) => setTimeout(done, 250));
    const began: number[] = [];
    const garden = {
      base: 0,
      ready: 0,
      kept: -Infinity,
      scene: {},
      reset: (at: number) => {
        began.push((garden.base = at));
        garden.kept = -Infinity;
      },
    };
    const box = new Box(garden, "");
    const count = () => began.length;
    box.sound(180, 1);
    box.at(0);
    box.listen.i = 31 * 25;
    box.at(26);
    // A plant that left at 12 s has been dropped.
    garden.kept = 12;
    box.at(20);
    await wait();
    box.at(20);
    const after = count();
    // The play bar is dragged back.
    for (const s of [16, 10, 6, 4]) box.at(s);
    const dragged = count();
    await wait();
    box.at(4);
    const rested = count();
    // The play position of a recording that plays goes back by a little.
    garden.kept = 4.05;
    box.at(4.06);
    box.at(4);
    await wait();
    box.at(4);
    return { after, dragged, rested, jitter: count() };
  });
  expect(began).toEqual({ after: 1, dragged: 1, rested: 2, jitter: 2 });
});

test.describe("garden", () => {
  // Drawn without a graphics card here.
  test.slow();

  test("the garden is drawn and changes while the sound plays", async ({ page }) => {
    const errors = await open(page);
    const before = await picture(page);
    expect(before.size).toBeGreaterThan(20_000);
    await page.keyboard.press("Space");
    await expect.poll(async () => (await snap(page)).playheadTime, { timeout: 30_000 }).toBeGreaterThan(0.5);
    const after = await picture(page);
    expect(after.png).not.toBe(before.png);
    await page.keyboard.press("Space");
    await box(page).getByRole("button", { name: "Close Garden" }).click();
    await expect(box(page)).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("a phone has the garden in its strip, and Back leaves the full screen", async ({ page }) => {
    await page.setViewportSize({ width: 375, height: 812 });
    const errors = await open(page);
    await expect(page.locator(".pip-layer")).toHaveClass(/strip/);
    expect((await picture(page)).size).toBeGreaterThan(8_000);
    // One button makes it large, and there is no debug view.
    await expect(box(page).getByRole("button", { name: "Fill the window" })).toBeHidden();
    await box(page).getByRole("button", { name: "Full screen" }).click();
    await expect.poll(async () => (await box(page).boundingBox())!.width).toBe(375);
    await show(page).click();
    await expect(option(page, "Labels")).toBeInViewport({ ratio: 1 });
    await expect(option(page, "Debug view")).toHaveCount(0);
    await show(page).click();
    await expect(option(page, "Labels")).toHaveCount(0);
    // The spectrogram under it is not drawn, and is there again after Back.
    await page.goBack();
    await expect(box(page)).not.toHaveClass(/large/);
    await expect(page.locator(".pip-layer")).toHaveClass(/strip/);
    expect(errors).toEqual([]);
  });

  test("the box fills the window, with a play bar, and goes back", async ({ page }) => {
    const errors = await open(page);
    const small = (await box(page).boundingBox())!;
    await box(page).getByRole("button", { name: "Fill the window" }).click();
    const view = page.viewportSize()!;
    await expect.poll(async () => await box(page).boundingBox()).toEqual({ x: 0, y: 0, width: view.width, height: view.height });
    // It is over everything: the play bar takes a press.
    const play = box(page).getByRole("button", { name: "Play (Space)" });
    await play.click();
    const pause = box(page).getByRole("button", { name: "Pause (Space)" });
    await expect(pause).toBeVisible();
    await page.waitForTimeout(1500);
    // Space pauses at the play position, and goes on from there.
    await page.keyboard.press("Space");
    await expect(play).toBeAttached();
    const slider = box(page).getByRole("slider", { name: "Play position" });
    const at = Number(await slider.inputValue());
    expect(at).toBeGreaterThan(0.3);
    await page.keyboard.press("Space");
    await expect(pause).toBeAttached();
    await page.waitForTimeout(700);
    await page.keyboard.press("Space");
    expect(Number(await slider.inputValue())).toBeGreaterThan(at);
    await slider.fill("170");
    await expect(box(page).locator(".pip-play-time").first()).toHaveText("2m50s");
    await page.screenshot({ path: "test-results/garden-window.png" });
    // A clicked slider doesn't keep the bars on the screen while the sound plays.
    const at2 = (await slider.boundingBox())!;
    await page.mouse.click(at2.x + at2.width * 0.2, at2.y + at2.height / 2);
    await page.keyboard.press("Space");
    await expect(box(page).locator(".pip-play-bar")).toHaveCSS("opacity", "0", { timeout: 20_000 });
    await page.keyboard.press("Escape");
    await expect.poll(async () => await box(page).boundingBox()).toEqual(small);
    await expect(box(page).locator(".pip-play-bar")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("a piano and a person are told apart, and the debug view shows both", async ({ page }) => {
    // 2 s of a piano, then 2 s of speech.
    const errors = await open(page, "test.wav", fs.readFileSync("research/small-models/app/test.wav"));
    await box(page).getByRole("button", { name: "Fill the window" }).click();
    await show(page).click();
    await option(page, "Debug view").click();
    await page.keyboard.press("Escape");
    await expect(option(page, "Debug view")).toHaveCount(0);
    await expect(box(page)).toHaveClass(/large/);
    const rows = box(page).locator(".garden-debug-row");
    await expect(rows).toHaveCount(49);
    const names = await rows.locator("b").allTextContents();
    const lit = () => box(page).locator(".garden-debug-row.on b").allTextContents();
    const slider = box(page).getByRole("slider", { name: "Play position" });
    await slider.fill("1.2");
    await expect.poll(lit, { timeout: 60_000 }).toContain("Piano");
    expect(await lit()).not.toContain("People");
    // The notes of the music, in the strip and beside it.
    await expect(rows.filter({ hasText: "Notes" }).locator("span")).toHaveText(/[A-G]♯?\d/, { timeout: 60_000 });
    await slider.fill("3.56");
    await expect.poll(lit, { timeout: 60_000 }).toContain("People");
    await expect.poll(lit, { timeout: 60_000 }).not.toContain("Singing");
    // The voice: its pitch, its formants and the speech sound.
    const said = (name: string) => rows.filter({ hasText: name }).locator("span");
    await expect(said("Pitch")).toHaveText(/^\d{2,3} Hz$/, { timeout: 60_000 });
    await expect(said("Formants")).toHaveText(/^\d\.\d \d\.\d/);
    await expect(said("Syllables")).toHaveText(/a second$/);
    await expect.poll(lit, { timeout: 60_000 }).toContain("Speech sounds");
    await page.screenshot({ path: "test-results/garden-debug.png" });
    // Without labels only the picture is there, and the choice is stored.
    await show(page).click();
    const labels = option(page, "Labels");
    await expect(labels).toHaveAttribute("aria-checked", "true");
    await labels.click();
    await expect(box(page).locator(".garden-names")).toBeHidden();
    expect(await page.evaluate(() => localStorage.getItem("oversample_pip_garden_labels"))).toBe("false");
    await labels.click();
    await expect(box(page).locator(".garden-name").first()).toBeVisible();
    // Without the reed at the left its frequencies are not there either.
    const hz = box(page).locator(".garden-height").first();
    await expect(hz).toHaveCSS("opacity", "1");
    const reed = option(page, "Frequency scale");
    await expect(reed).toHaveAttribute("aria-checked", "true");
    await reed.click();
    await expect(hz).toHaveCSS("opacity", "0");
    expect(await page.evaluate(() => localStorage.getItem("oversample_pip_garden_scale"))).toBe("false");
    await reed.click();
    await expect(hz).toHaveCSS("opacity", "1");
    // The first Escape closes the menu, the next one makes the box small.
    await page.keyboard.press("Escape");
    await expect(reed).toHaveCount(0);
    // No row has moved.
    expect(await rows.locator("b").allTextContents()).toEqual(names);
    await page.keyboard.press("Escape");
    await expect(rows).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  // Chrome gives no press to a menu that is outside the full-screen element.
  test("the Show menu takes presses in full screen", async ({ page }) => {
    const errors = await open(page);
    await box(page).getByRole("button", { name: "Full screen" }).click();
    await expect.poll(() => page.evaluate(() => !!document.fullscreenElement)).toBe(true);
    await show(page).click();
    await option(page, "Labels").click();
    await expect(option(page, "Labels")).toHaveAttribute("aria-checked", "false");
    await option(page, "Debug view").click();
    await expect(option(page, "Debug view")).toHaveAttribute("aria-checked", "true");
    await expect(box(page).locator(".garden-debug-row").first()).toBeVisible();
    // The menu keeps the keyboard focus after a press, so its keys work.
    await page.keyboard.press("ArrowUp");
    await expect(option(page, "Frequency scale")).toBeFocused();
    await page.screenshot({ path: "test-results/garden-full-screen-menu.png" });
    // A press outside closes the menu, and the box stays large.
    await page.mouse.click(300, 300);
    await expect(option(page, "Labels")).toHaveCount(0);
    await expect(box(page)).toHaveClass(/large/);
    expect(errors).toEqual([]);
  });

  test("the notes of a stereo sound are at their own sides, and the glints on the water too", async ({ page }) => {
    const errors = await open(page, "sides.wav", notes(0.6, 20));
    await box(page).getByRole("button", { name: "Fill the window" }).click();
    await show(page).click();
    await option(page, "Debug view").click();
    await page.keyboard.press("Escape");
    const row = box(page).locator(".garden-debug-row", { hasText: "Left / right" });
    const slider = box(page).getByRole("slider", { name: "Play position" });
    // The notes at 6 and 7 s are at the left, the one at 6.5 s at the right.
    for (const [at, side] of [["6.2", "Left"], ["6.7", "Right"], ["7.2", "Left"]]) {
      await slider.fill(at);
      await expect(row.locator("span")).toHaveText(side, { timeout: 60_000 });
    }
    const { sides, glints } = await page.evaluate(() => {
      const { scene } = (window as any).__oversample_garden.g;
      const { D, events } = scene.sound;
      return {
        // Where the notes begin. The click at the end of a note can count as a start too.
        sides: events
          .map((e: any) => [e[0] + D.base, e[2].side])
          .filter(([t]: number[]) => t > 1 && Math.abs(t - Math.round(t * 2) / 2) < 0.03),
        glints: scene.glints.o.count,
      };
    });
    expect(glints).toBeGreaterThan(0);
    expect(sides.length).toBeGreaterThan(6);
    for (const [t, side] of sides) {
      const left = Math.round(t * 2) % 2 === 0;
      expect(left ? -side : side, `the note at ${t} s`).toBeGreaterThan(0.6);
    }
    await page.screenshot({ path: "test-results/garden-stereo.png" });
    // Heard in mono, it has no sides.
    await page.keyboard.press("Escape");
    await page.locator(".ch-btn").click();
    await page.locator(".layer-panel button", { hasText: "Mono (L+R)" }).click();
    const mono = () =>
      page.evaluate(() => {
        const events: any[] = (window as any).__oversample_garden.g.scene.sound.events;
        return events.length > 0 && events.every((e) => e[2].side === null);
      });
    await expect.poll(mono, { timeout: 60_000 }).toBe(true);
    expect(errors).toEqual([]);
  });

  test("a plant's name is there while the pointer is on it, also without labels", async ({ page }) => {
    const errors = await open(page, "test.wav", fs.readFileSync("research/small-models/app/test.wav"));
    await box(page).getByRole("button", { name: "Fill the window" }).click();
    await show(page).click();
    await option(page, "Labels").click();
    await page.keyboard.press("Escape");
    await box(page).getByRole("slider", { name: "Play position" }).fill("1.4");
    const canvas = box(page).locator(".pip-garden-host canvas");
    // Where the plant of the piano is, on the page. It moves while the notes play.
    const piano = () =>
      canvas.evaluate((c) => {
        const { scene, stage } = (window as any).__oversample_garden.g;
        const b = scene.sound.all.find((b: any) => b.s.name === "Piano" && b.tag);
        if (!b) return null;
        const q = stage.camera.position.clone().set(b.x, 1.2, b.z).project(stage.camera), r = c.getBoundingClientRect();
        return { x: r.x + ((q.x + 1) / 2) * r.width, y: r.y + ((1 - q.y) / 2) * r.height };
      });
    await expect.poll(piano, { timeout: 60_000 }).not.toBeNull();
    const name = box(page).locator(".garden-name", { hasText: "Piano" });
    await expect(name).toBeHidden();
    const at = (await piano())!;
    await page.mouse.move(at.x, at.y);
    await expect(name).toBeVisible();
    await expect(name).toHaveCSS("opacity", "1");
    await page.screenshot({ path: "test-results/garden-pointed.png" });
    // Over the sky there is none.
    const r = (await canvas.boundingBox())!;
    await page.mouse.move(r.x + r.width / 2, r.y + 60);
    await expect(name).toBeHidden();
    expect(errors).toEqual([]);
  });

  test("the picture comes back after the browser took the graphics memory away, also while paused", async ({ page }) => {
    const errors = await open(page);
    const before = (await picture(page)).size;
    expect(before).toBeGreaterThan(20_000);
    await page.evaluate(() => {
      const gl = (window as any).__oversample_garden.g.stage.r.getContext();
      (window as any).__gl = gl.getExtension("WEBGL_lose_context");
      (window as any).__gl.loseContext();
    });
    await expect.poll(async () => (await picture(page)).size, { timeout: 15_000 }).toBeLessThan(before / 2);
    await page.evaluate(() => (window as any).__gl.restoreContext());
    await expect.poll(async () => (await picture(page)).size, { timeout: 30_000 }).toBeGreaterThan(before * 0.8);
    expect(errors).toEqual([]);
  });

  test("nothing is drawn while another box fills the window, and the same moment after it", async ({ page }) => {
    await page.addInitScript(() => {
      for (const k of ["spectrum", "drawing"]) localStorage.setItem(`oversample_pip_${k}`, "true");
    });
    await open(page);
    // How often each of the two asks for a picture in half a second.
    const asked = () =>
      page.evaluate(async () => {
        const w = window as any;
        const count = { garden: 0, drawing: 0 };
        const [garden, drawing] = [w.__oversample_garden, w.oversampleLineDrawing];
        const [of_garden, of_drawing] = [garden.frame, drawing.frame];
        garden.frame = (...a: unknown[]) => (count.garden++, (w.moments[0] = a[0]), of_garden.apply(garden, a));
        drawing.frame = (...a: unknown[]) => (count.drawing++, (w.moments[1] = a[1]), of_drawing.apply(drawing, a));
        await new Promise((done) => setTimeout(done, 500));
        garden.frame = of_garden;
        drawing.frame = of_drawing;
        return count;
      });
    await page.evaluate(() => ((window as any).moments = []));
    // The moment of a pointer that has left again stays.
    const view = (await page.locator(".chart-stage > canvas").first().boundingBox())!;
    await page.mouse.move(view.x + view.width * 0.2, view.y + 20);
    await page.waitForTimeout(500);
    await page.mouse.move(view.x + view.width * 0.2, 5);
    const seen = await asked();
    expect(seen.garden).toBeGreaterThan(0);
    expect(seen.drawing).toBeGreaterThan(0);
    const moments = () => page.evaluate(() => (window as any).moments as number[]);
    const before = await moments();
    const spectrum = page.locator('.pip-box[data-pip="spectrum"]');
    await spectrum.getByRole("button", { name: "Fill the window" }).click();
    await expect.poll(asked).toEqual({ garden: 0, drawing: 0 });
    await page.keyboard.press("Escape");
    await expect.poll(async () => Math.min(...Object.values(await asked()))).toBeGreaterThan(0);
    await expect(box(page).locator(".pip-empty")).toHaveCount(0);
    expect(await moments()).toEqual(before);
  });

  test("the name of a tapped plant goes after 3 s, also while the sound plays", async ({ page }) => {
    const errors = await open(page);
    await page.keyboard.press("Space");
    await expect.poll(async () => (await snap(page)).playheadTime, { timeout: 30_000 }).toBeGreaterThan(0.5);
    const tapped = () => page.evaluate(() => !!(window as any).__oversample_garden.g.stage.point);
    await box(page)
      .locator(".pip-garden-host canvas")
      .evaluate((c) => {
        const r = c.getBoundingClientRect();
        c.dispatchEvent(new PointerEvent("click", { pointerType: "touch", clientX: r.x + r.width / 2, clientY: r.y + r.height / 2 }));
      });
    expect(await tapped()).toBe(true);
    await expect.poll(tapped, { timeout: 10_000 }).toBe(false);
    expect((await snap(page)).isPlaying).toBe(true);
    expect(errors).toEqual([]);
  });

  test("with HFR on a bat's band the sound is drawn 10 times slower", async ({ page }) => {
    // Calls of 50 to 34 kHz.
    const errors = await open(page, "bat.wav", wav([LEFT], 0x4, 2));
    await page.locator(".hearing-bar .hfr-switch .switch-btn-top").click();
    const made = () =>
      page.evaluate(() => {
        const g = (window as any).__oversample_garden;
        return g.slower === 10 && g.first !== null ? (g.g.ready as number) : 0;
      });
    await expect.poll(made, { timeout: 60_000 }).toBeGreaterThan(1);
    await expect(box(page).locator(".pip-empty")).toHaveCount(0, { timeout: 30_000 });
    expect((await picture(page)).size).toBeGreaterThan(20_000);
    expect(errors).toEqual([]);
  });

  test("live sound is drawn as it comes in, and its recording after it", async ({ page }) => {
    // Without a graphics card, each picture can take 40 s while the sound goes on.
    test.setTimeout(480_000);
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(String(e)));
    await stayLocal(page);
    await page.addInitScript(() => localStorage.setItem("oversample_pip_garden", "true"));
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    const drawn = async () => {
      await expect(box(page).locator(".pip-garden-host canvas")).toBeVisible({ timeout: 30_000 });
      await expect(box(page).locator(".pip-empty")).toHaveCount(0, { timeout: 60_000 });
    };
    const shown = () => page.evaluate(() => (window as any).__oversample_garden.shown as number);

    await page.keyboard.press("l");
    await drawn();
    const [first, before] = [await shown(), await picture(page)];
    expect(before.size).toBeGreaterThan(20_000);
    await expect.poll(shown, { timeout: 30_000 }).toBeGreaterThan(first + 1);
    expect((await picture(page)).png).not.toBe(before.png);
    // The newest sound is shown, not older sound that was waiting.
    const late = () =>
      page.evaluate(() => {
        const g = (window as any).__oversample_garden;
        return (g.listen.cols / 100 - g.shown) as number;
      });
    await expect.poll(late, { timeout: 30_000 }).toBeLessThan(0.6);

    // In place of the play bar there is a button that stops the microphone.
    await box(page).getByRole("button", { name: "Fill the window" }).click();
    await expect(box(page).locator(".pip-play-bar")).toHaveText("Monitoring live mic");
    await expect(box(page).getByRole("slider")).toHaveCount(0);
    await box(page).getByRole("button", { name: "Stop monitoring (Space)" }).click();
    await expect(box(page).locator(".pip-empty")).toHaveText("No sound", { timeout: 30_000 });

    await page.keyboard.press("r");
    await expect
      .poll(async () => (await snap(page)).recording, { timeout: 25_000 })
      .toBe(true);
    await drawn();
    await page.waitForTimeout(3000);
    await page.keyboard.press("Space");
    await expect.poll(async () => (await snap(page)).recording, { timeout: 25_000 }).toBe(false);
    // The box goes on with the recording.
    await expect
      .poll(() => page.evaluate(() => (window as any).__oversample_garden.live as boolean), { timeout: 60_000 })
      .toBe(false);
    await drawn();
    await expect.poll(async () => (await picture(page)).size, { timeout: 120_000 }).toBeGreaterThan(20_000);
    expect(errors).toEqual([]);
  });
});

test.describe("garden on a phone", () => {
  test.slow();
  test.use({ viewport: { width: 393, height: 727 }, hasTouch: true, isMobile: true });

  test("a finger scrolls the strip of boxes, and in the full screen one turns the view and two zoom it", async ({ page }) => {
    await stayLocal(page);
    await page.addInitScript(() => {
      for (const k of ["spectrum", "drawing", "formants", "garden"]) localStorage.setItem(`oversample_pip_${k}`, "true");
    });
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles({ name: "notes.wav", mimeType: "audio/wav", buffer: notes() });
    await expect(box(page).locator(".pip-garden-host canvas")).toBeAttached({ timeout: 30_000 });
    // The canvas is there before the Garden has loaded.
    await page.waitForFunction(() => !!(window as any).__oversample_garden);
    const strip = page.locator(".pip-layer.strip");
    const scrolled = () => strip.evaluate((e) => e.scrollLeft);
    const asked = () =>
      page.evaluate(async () => {
        const garden = (window as any).__oversample_garden;
        const frame = garden.frame;
        let n = 0;
        garden.frame = (...a: unknown[]) => (n++, frame.apply(garden, a));
        await new Promise((done) => setTimeout(done, 500));
        garden.frame = frame;
        return n;
      });
    await strip.evaluate((e) => (e.scrollLeft = 0));
    const at = async () => (await box(page).boundingBox())!;
    expect((await at()).x).toBeGreaterThan(393);
    // Off the screen: no pictures.
    await expect.poll(asked).toBe(0);
    await strip.evaluate((e) => (e.scrollLeft = e.scrollWidth));
    await expect.poll(asked).toBeGreaterThan(0);
    await expect(box(page).locator(".pip-empty")).toHaveCount(0, { timeout: 60_000 });

    const cdp = await page.context().newCDPSession(page);
    const touch = (type: string, points: number[][]) =>
      cdp.send("Input.dispatchTouchEvent", { type: type as "touchStart", touchPoints: points.map(([x, y], id) => ({ x, y, id })) });
    const view = () =>
      page.evaluate(() => {
        const s = (window as any).__oversample_garden.g.stage;
        return { turn: s.turn as number, zoom: s.zoomTo as number };
      });
    const start = await scrolled();
    const b = await at();
    const [x, y] = [b.x + b.width / 2, b.y + b.height * 0.65];
    const drag = async (from: number[][], to: number[][]) => {
      for (let i = 1; i <= from.length; i++) await touch("touchStart", from.slice(0, i));
      for (let i = 1; i <= 10; i++) {
        await touch("touchMove", from.map(([x, y], k) => [x + ((to[k][0] - x) * i) / 10, y + ((to[k][1] - y) * i) / 10]));
        await page.waitForTimeout(16);
      }
      await touch("touchEnd", []);
    };
    await drag([[x, y]], [[x + 130, y]]);
    await expect.poll(scrolled).toBeLessThan(start - 60);
    expect(await view()).toEqual({ turn: 0, zoom: 1 });

    await strip.evaluate((e) => (e.scrollLeft = e.scrollWidth));
    await box(page).getByRole("button", { name: "Full screen" }).click();
    await expect(box(page)).toHaveClass(/large/);
    await drag([[196, 350]], [[136, 350]]);
    const turned = await view();
    expect(turned.turn).toBeCloseTo(0.2, 1);
    expect(turned.zoom).toBe(1);
    // Two fingers go apart: nearer, and no turn.
    await drag([[156, 350], [236, 350]], [[116, 350], [276, 350]]);
    const near = await view();
    expect(near.zoom).toBeCloseTo(0.5, 1);
    expect(near.turn).toBeCloseTo(turned.turn, 2);
  });
});
