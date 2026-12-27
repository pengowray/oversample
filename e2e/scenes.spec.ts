import { test, expect, type Page, type Route } from "@playwright/test";
import fs from "fs";
import path from "path";

/**
 * Scenes: named sets of display and listening settings kept in a recording's
 * annotation file (src/scenes/, src/components/scene_bar.rs).
 *
 * `window.__oversample_scenes(step)` (src/scenes/checks.rs) returns every
 * setting that a scene can change, as text, and the annotation file. Its
 * steps "samples" and "sample:<key>" change all settings or one.
 */

const RATE = 192_000;

test.use({
  launchOptions: {
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
      `--use-file-for-fake-audio-capture=${path.resolve(process.cwd(), "e2e", "fixtures", "fake-audio.wav")}`,
    ],
  },
});

interface State {
  settings: Record<string, string>;
  /** Settings whose Auto is on: the value kept beside the Auto is not used. */
  governed: string[];
  file: string | null;
  failures: string[];
}

async function hook(page: Page, step = "state"): Promise<State> {
  await page.waitForFunction(
    () => typeof (window as { __oversample_scenes?: unknown }).__oversample_scenes === "function",
    undefined,
    { timeout: 30_000 },
  );
  const json = await page.evaluate(
    (s) => (window as unknown as { __oversample_scenes: (s: string) => Promise<string> }).__oversample_scenes(s),
    step,
  );
  return JSON.parse(json) as State;
}

/** Longer than the rounds of write, wait and check in scenes/apply.rs. */
const settle = (page: Page) => page.waitForTimeout(500);

async function settings(page: Page) {
  await settle(page);
  return (await hook(page)).settings;
}

const stored = (page: Page) => page.evaluate(() => JSON.stringify(Object.entries(localStorage).sort()));

/** Settings by key that differ, each as "key: a -> b". */
function differences(a: Record<string, string>, b: Record<string, string>, except: string[] = []) {
  // A scene has its position in seconds, rounded, and not as a zoom.
  const same = (k: string) =>
    a[k] === b[k] ||
    (["view.zoom", "view.scroll_secs"].includes(k) &&
      Math.abs(Number(a[k]) - Number(b[k])) <= 1e-6 * Math.max(1, Math.abs(Number(a[k]))));
  return Object.keys({ ...a, ...b })
    .filter((k) => !same(k) && !except.includes(k))
    .map((k) => `${k}: ${a[k]} -> ${b[k]}`);
}

/**
 * The settings that a scene saved from `s` does not have: those of the
 * playback modes and call detection methods not in use, the gain for the
 * other HFR state, and those of PASS for formants while it follows none. They are at their defaults while the scene is open.
 */
function notInScene(s: Record<string, string>): string[] {
  const modes: Record<string, string> = {
    Heterodyne: "hear.het.",
    TimeExpansion: "hear.te.",
    PitchShift: "hear.ps.",
    ZeroCrossing: "hear.zc.",
  };
  const other = Object.keys(modes)
    .filter((m) => m !== s["hear.mode"])
    .map((m) => modes[m]);
  other.push(s["hear.hfr"] === "true" ? "hear.gain.db_hfr_off" : "hear.gain.db_hfr_on");
  if (s["hear.band_pass_follows"] !== "Formants") other.push("hear.formants.");
  other.push("hear.modes_extra", "hear.mode_saved", "overlays.detections.min_confidence_");
  return Object.keys(s).filter((k) => other.some((o) => k.startsWith(o)));
}

/** Two channels of bursts, 16-bit, `secs` long. */
function bursts(name: string, hz = 40_000, secs = 4) {
  const n = RATE * secs;
  const b = Buffer.alloc(44 + n * 4);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n * 4, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(2, 22);
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 4, 28);
  b.writeUInt16LE(4, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(n * 4, 40);
  for (let i = 0; i < n; i++) {
    const on = i % (RATE / 10) < RATE / 200;
    const v = on ? Math.round(9_000 * Math.sin((2 * Math.PI * hz * i) / RATE)) : 0;
    b.writeInt16LE(v, 44 + i * 4);
    b.writeInt16LE(v >> 1, 46 + i * 4);
  }
  return { name, mimeType: "audio/wav", buffer: b };
}

async function noDemos(page: Page) {
  const h = (route: Route) =>
    route.request().url().endsWith("/index.json")
      ? route.fulfill({ contentType: "application/json", body: JSON.stringify({ version: 1, sounds: [] }) })
      : route.fulfill({ status: 404, body: "" });
  await page.route("https://archive.oversample.com/**", h);
  await page.route("https://cdn.jsdelivr.net/gh/pengowray/bat-demo-sounds@main/**", h);
}

async function load(page: Page, ...files: ReturnType<typeof bursts>[]) {
  await page.locator('input[type="file"][accept*=".wav"]').first().setInputFiles(files);
  await expect(page.locator(".file-item:not(.loading)")).toHaveCount(files.length, { timeout: 60_000 });
  await expect(page.locator(".main-view .chart-stage > canvas").first()).toBeVisible({ timeout: 30_000 });
  // The file's saved annotations are read, and its first tiles are drawn.
  await page.waitForTimeout(1500);
}

async function open(page: Page, ...files: ReturnType<typeof bursts>[]) {
  await noDemos(page);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await load(page, ...(files.length ? files : [bursts("first.wav")]));
}

const scenesButton = (page: Page) => page.locator(".scenes-btn");
const bar = (page: Page) => page.locator(".scene-bar");
const name = (page: Page) => page.locator(".scene-name-btn");
const field = (page: Page) => page.locator(".scene-name-field");
const row = (page: Page, text: string) => page.locator(".scene-menu").getByRole("button", { name: text, exact: true });
const inBar = (page: Page, text: string) => bar(page).getByRole("button", { name: text, exact: true });
const notice = (page: Page) => page.locator(".scene-notice");
const outlined = (page: Page) => page.locator(".main").getAttribute("data-scene-changed");

/** Saves what is on screen, from either menu, and keeps the name given. */
async function save(page: Page, called?: string) {
  if (await scenesButton(page).isVisible()) {
    await scenesButton(page).click();
    await row(page, "Save these settings as a scene").click();
  } else {
    await name(page).click();
    await row(page, "Save as a new scene").click();
  }
  await expect(field(page)).toBeFocused();
  if (called) await page.keyboard.type(called);
  await page.keyboard.press("Enter");
  await expect(name(page)).toBeVisible();
  await settle(page);
}

async function openScene(page: Page, called: string) {
  await ((await scenesButton(page).isVisible()) ? scenesButton(page) : name(page)).click();
  await row(page, called).click();
  await expect(name(page)).toHaveText(called);
  await settle(page);
}

async function close(page: Page) {
  await inBar(page, "Close scene").click();
  await expect(bar(page)).toHaveCount(0);
  await settle(page);
}

const gainSwitch = (page: Page) => page.locator(".gain-switch .switch-btn-top");

test.describe("scenes", () => {
  test("save, name, change, save the change, undo and close", async ({ page }) => {
    await open(page);
    await expect(scenesButton(page)).toHaveText("Scenes");
    await scenesButton(page).click();
    await expect(page.locator(".scene-menu button")).toHaveText(["Save these settings as a scene"]);
    await row(page, "Save these settings as a scene").click();
    await expect(field(page)).toHaveValue("Scene 1");
    await expect(field(page)).toBeFocused();
    expect(
      await field(page).evaluate((f: HTMLInputElement) => f.value.slice(f.selectionStart!, f.selectionEnd!)),
    ).toBe("Scene 1");
    await page.keyboard.type("First calls");
    await inBar(page, "Done").click();
    await expect(name(page)).toHaveText("First calls");
    await settle(page);
    await expect(inBar(page, "Save changes")).toHaveCount(0);
    expect(await outlined(page)).toBeNull();

    const before = await settings(page);
    await gainSwitch(page).click();
    await expect(inBar(page, "Save changes")).toBeVisible();
    expect(await outlined(page)).toBe("gain");
    await inBar(page, "Undo").click();
    await expect(inBar(page, "Save changes")).toHaveCount(0);
    expect(differences(before, await settings(page))).toEqual([]);

    await gainSwitch(page).click();
    await inBar(page, "Save changes").click();
    await expect(inBar(page, "Save changes")).toHaveCount(0);
    const changed = await settings(page);
    await close(page);
    await expect(notice(page)).toHaveCount(0);
    expect(differences(before, await settings(page))).toEqual([]);
    await expect(scenesButton(page)).toHaveText("Scenes (1)");

    await openScene(page, "First calls");
    expect(differences(changed, await settings(page))).toEqual([]);
  });

  test("the name: Escape and an empty name keep the old one, leaving the field keeps the new one", async ({ page }) => {
    await open(page);
    await scenesButton(page).click();
    await row(page, "Save these settings as a scene").click();
    await expect(field(page)).toBeFocused();
    await page.keyboard.type("Not this");
    await page.keyboard.press("Escape");
    await expect(name(page)).toHaveText("Scene 1");
    await expect(name(page)).toBeFocused();

    const rename = async (text: string) => {
      await name(page).click();
      await row(page, "Rename scene").click();
      await expect(field(page)).toBeFocused();
      await field(page).fill(text);
    };
    await rename("  ");
    await page.keyboard.press("Enter");
    await expect(name(page)).toHaveText("Scene 1");
    await rename("Long calls");
    await page.locator(".view-bar .bar-label").click();
    await expect(name(page)).toHaveText("Long calls");
    // Closing with the field open keeps the name too.
    await rename("Short calls");
    await inBar(page, "Close scene").click();
    await expect(bar(page)).toHaveCount(0);
    await scenesButton(page).click();
    await expect(row(page, "Short calls")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.locator(".scene-menu")).toHaveCount(0);
  });

  for (const hfr of [false, true]) {
    test(`every setting is back after closing, HFR ${hfr ? "on" : "off"}`, async ({ page }) => {
      test.setTimeout(240_000);
      await open(page);
      const isOn = (await page.locator(".hfr-switch .switch-btn-top").getAttribute("aria-checked")) === "true";
      if (isOn !== hfr) await page.locator(".hfr-switch .switch-btn-top").click();
      const plain = await settings(page);
      await save(page, "Plain");
      expect(differences(plain, await settings(page)), "saving changes nothing").toEqual([]);
      await close(page);
      expect(differences(plain, await settings(page)), "after the first close").toEqual([]);

      // Every setting at another value, also those behind an Auto.
      const failures = (await hook(page, "samples")).failures;
      expect(failures).toEqual([]);
      const own = await settings(page);
      await save(page, "Samples");
      expect(differences(own, await settings(page), notInScene(own)), "saving the samples").toEqual([]);
      await close(page);
      expect(differences(own, await settings(page)), "after closing the samples").toEqual([]);

      await openScene(page, "Plain");
      await settle(page);
      const opened = await hook(page);
      expect(differences(plain, opened.settings, opened.governed), "the scene as it was saved").toEqual([]);
      await expect(inBar(page, "Save changes")).toHaveCount(0);
      // From one scene to another, and back out to the user's own.
      await openScene(page, "Samples");
      // A scene's range has the selection's times, not its frequencies.
      const inScene = {
        ...own,
        "play.selection": own["play.selection"].replace(/freq_(low|high): Some\([^)]*\)/g, "freq_$1: None"),
      };
      expect(differences(inScene, await settings(page), notInScene(own)), "the samples again").toEqual([]);
      await openScene(page, "Plain");
      await close(page);
      expect(differences(own, await settings(page)), "the user's own").toEqual([]);
      await expect(notice(page)).toHaveCount(0);
    });
  }

  test("a scene changes nothing that is stored, until its settings are kept", async ({ page }) => {
    test.setTimeout(120_000);
    await open(page);
    await save(page, "Plain");
    await close(page);
    await hook(page, "samples");
    await save(page, "Samples");
    await close(page);
    const before = await stored(page);
    await openScene(page, "Plain");
    // The control's own handler stores its setting.
    await page.locator(".view-3d-switch .switch-btn-top").click();
    await expect.poll(() => outlined(page)).toContain("three-d");
    expect(await stored(page)).toBe(before);
    const kept = await settings(page);
    await name(page).click();
    await row(page, "Close scene and keep these settings").click();
    await expect(bar(page)).toHaveCount(0);
    expect(differences(kept, await settings(page))).toEqual([]);
    expect(await stored(page)).not.toBe(before);
    await expect(notice(page)).toHaveCount(0);
  });

  test("a scene is in the file after a reload, and can open with it", async ({ page }) => {
    test.setTimeout(120_000);
    await open(page);
    await save(page, "First calls");
    await gainSwitch(page).click();
    await inBar(page, "Save changes").click();
    const changed = await settings(page);
    await name(page).click();
    await row(page, "Open the file with this scene").click();
    await name(page).click();
    await expect(row(page, "Open the file with this scene")).toHaveAttribute("aria-pressed", "true");
    await page.keyboard.press("Escape");
    // Longer than the wait before annotations are saved.
    await page.waitForTimeout(3000);
    expect((await hook(page)).file).toMatch(/version: 4[\s\S]*scenes:\n- id: '?\w{8}'?\n {2}name: First calls[\s\S]*open_with:/);

    await page.reload();
    await load(page, bursts("first.wav"), bursts("second.wav", 30_000));
    await page.locator(".file-item", { hasText: "first.wav" }).click();
    await expect(name(page)).toHaveText("First calls", { timeout: 20_000 });
    expect(differences(changed, await settings(page), ["view.zoom", "view.scroll_secs"])).toEqual([]);
    await close(page);
    // Only once per load of the file.
    await page.locator(".file-item", { hasText: "second.wav" }).click();
    await expect(scenesButton(page)).toHaveText("Scenes");
    await page.locator(".file-item", { hasText: "first.wav" }).click();
    await expect(scenesButton(page)).toHaveText("Scenes (1)");
    await page.waitForTimeout(1000);
    await expect(bar(page)).toHaveCount(0);
  });

  test("an imported .batm opens the scene its author chose", async ({ page, browser }) => {
    test.setTimeout(120_000);
    const files = async (p: Page) => {
      await p.locator(".toolbar-sidebar-tab-right").click();
      await p.locator(".sidebar-tab-dropdown").last().click();
      await p.locator(".sidebar-tab-option", { hasText: "Annotations" }).dispatchEvent("mousedown");
      await p.locator(".export-section-header", { hasText: "Annotation files" }).click();
    };
    const importButton = (p: Page) => p.locator("button", { hasText: "Import .batm/.json" });
    await open(page);
    await gainSwitch(page).click();
    await save(page, "Louder");
    const louder = await settings(page);
    await name(page).click();
    await row(page, "Open the file with this scene").click();
    await files(page);
    // It has a scene and no annotations.
    await expect(page.locator("button", { hasText: "Export for XC" })).toHaveAttribute("aria-disabled", "true");
    const [exported] = await Promise.all([
      page.waitForEvent("download"),
      page.locator("button", { hasText: "Export .batm" }).click(),
    ]);
    const batm = fs.readFileSync((await exported.path())!);

    const other = await (await browser.newContext()).newPage();
    await open(other);
    const own = await settings(other);
    await files(other);
    const [chooser] = await Promise.all([other.waitForEvent("filechooser"), importButton(other).click()]);
    await chooser.setFiles({ name: "first.batm", mimeType: "text/yaml", buffer: batm });
    await expect(name(other)).toHaveText("Louder");
    await expect(other.getByText("1 scene imported")).toBeVisible();
    expect(differences(louder, await settings(other), ["view.zoom", "view.scroll_secs"])).toEqual([]);
    await close(other);
    expect(differences(own, await settings(other))).toEqual([]);
    await other.context().close();
  });

  // Up to v0.5.599 "Pitch and formants" was on for everybody and showed nothing
  // before the Voice tab was opened, and a scene did not say it.
  test("a scene that says nothing of the pitch strip does not turn it on", async ({ page }) => {
    test.setTimeout(120_000);
    await open(page);
    await gainSwitch(page).click();
    await save(page, "Louder");
    const { file } = await hook(page);
    expect(file).toMatch(/voice: false/);
    const old = file!
      .replace(/\n +voice: false/, "")
      .replace("Louder", "Old")
      .replace(/(- id: )\S+/, "$1" + "feed5ce9");
    await close(page);
    await page.locator(".toolbar-sidebar-tab-right").click();
    await page.locator(".sidebar-tab-dropdown").last().click();
    await page.locator(".sidebar-tab-option", { hasText: "Annotations" }).dispatchEvent("mousedown");
    await page.locator(".export-section-header", { hasText: "Annotation files" }).click();
    const [chooser] = await Promise.all([
      page.waitForEvent("filechooser"),
      page.locator("button", { hasText: "Import .batm/.json" }).click(),
    ]);
    await chooser.setFiles({ name: "old.batm", mimeType: "text/yaml", buffer: Buffer.from(old) });
    await openScene(page, "Old");
    expect((await settings(page))["overlays.voice"]).toBe("false");
    await expect(page.locator(".pitch-strip-row")).toBeHidden();
  });

  test("another file: the scene closes, and both files keep their own settings", async ({ page }) => {
    test.setTimeout(120_000);
    await open(page, bursts("first.wav"), bursts("second.wav", 30_000));
    const show = (n: string) => page.locator(".file-item", { hasText: n }).click();
    await show("second.wav");
    const second = await settings(page);
    await show("first.wav");
    await save(page, "Plain");
    await close(page);
    await hook(page, "sample:hear.gain.db");
    await hook(page, "sample:view.gain_db");
    const first = await settings(page);
    await openScene(page, "Plain");
    await gainSwitch(page).click();
    await expect.poll(() => outlined(page)).toBe("gain");
    await show("second.wav");
    await expect(bar(page)).toHaveCount(0);
    await expect(notice(page)).toContainText("Scene closed. Gain change not saved.");
    await show("first.wav");
    expect(differences(first, await settings(page))).toEqual([]);
    await show("second.wav");
    const shared = ["hear.gain.db", "view.gain_db"];
    expect(differences(second, await settings(page), shared)).toEqual([]);
  });

  test("the file is removed while its scene is open: the other file has the user's own settings", async ({ page }) => {
    test.setTimeout(120_000);
    await open(page, bursts("first.wav"), bursts("second.wav", 30_000));
    const file = (n: string) => page.locator(".file-item", { hasText: n });
    await file("second.wav").click();
    const second = await settings(page);
    await file("first.wav").click();
    // The scene's settings differ from the user's own.
    await save(page, "Calls in 3D");
    await page.locator(".view-3d-switch .switch-btn-top").click();
    await page.locator(".hfr-switch .switch-btn-top").click();
    await gainSwitch(page).click();
    await inBar(page, "Save changes").click();
    await close(page);
    const before = await stored(page);
    await openScene(page, "Calls in 3D");
    const inScene = await settings(page);
    expect([inScene["view.three_d"], inScene["hear.hfr"]]).toEqual(["true", "true"]);
    await file("first.wav").locator(".file-item-close").click();
    await expect(file("first.wav")).toHaveCount(0);
    await expect(bar(page)).toHaveCount(0);
    await expect(notice(page)).toHaveCount(0);
    expect(differences(second, await settings(page))).toEqual([]);
    expect(await stored(page)).toBe(before);
  });

  test("closing with a change that is not saved: the notice, and Reopen scene", async ({ page }) => {
    await open(page);
    await save(page, "First calls");
    await gainSwitch(page).click();
    await expect(inBar(page, "Save changes")).toBeVisible();
    const changed = await settings(page);
    await close(page);
    await expect(notice(page).locator("span")).toHaveText("Scene closed. Gain change not saved.");
    await notice(page).getByRole("button", { name: "Reopen scene" }).click();
    await expect(name(page)).toHaveText("First calls");
    await expect(notice(page)).toHaveCount(0);
    await expect(inBar(page, "Save changes")).toBeVisible();
    expect(differences(changed, await settings(page))).toEqual([]);

    await page.locator(".noise-switch .switch-btn-top").click();
    await page.locator(".view-3d-switch .switch-btn-top").click();
    await expect.poll(() => outlined(page)).toBe("three-d gain noise");
    await close(page);
    await expect(notice(page).locator("span")).toHaveText("Scene closed. 3 changes not saved.");
    await expect(notice(page)).toHaveCount(0, { timeout: 10_000 });
  });

  test("a scene does not turn on a box that starts a model, and what the user turns on is kept", async ({ page }) => {
    await open(page);
    const key = "view.pip.drawing";
    const toggle = async () => {
      await page.locator(".overlays-btn").click();
      await page.locator('[data-pip-row="drawing"] [role="switch"]').click();
      await page.keyboard.press("Escape");
      await settle(page);
    };
    const shown = async () => (await settings(page))[key];
    await save(page, "Without");
    await toggle();
    expect(await shown()).toBe("true");
    await expect(inBar(page, "Save changes")).toBeVisible();

    // The user turned the box on, so it comes back with the scene.
    await close(page);
    expect(await shown()).toBe("false");
    await notice(page).getByRole("button", { name: "Reopen scene" }).click();
    await expect(inBar(page, "Save changes")).toBeVisible();
    expect(await shown()).toBe("true");

    // The scene has the box, and the user's own settings do not.
    await inBar(page, "Save changes").click();
    await close(page);
    await expect(notice(page)).toHaveCount(0);
    await openScene(page, "Without");
    expect(await shown()).toBe("false");
    await expect(inBar(page, "Save changes")).toHaveCount(0);
    // Turning it on makes the screen the same as the scene: nothing to save.
    await toggle();
    expect(await shown()).toBe("true");
    await expect(inBar(page, "Save changes")).toHaveCount(0);
    await close(page);
    await expect(notice(page)).toHaveCount(0);
    expect(await shown()).toBe("false");
  });

  test("delete and its Undo, and Ctrl+Z", async ({ page }) => {
    await open(page);
    await save(page, "One");
    await save(page, "Two");
    await openScene(page, "One");
    await name(page).click();
    await row(page, "Delete scene").click();
    await expect(bar(page)).toHaveCount(0);
    await expect(notice(page).locator("span")).toHaveText("Scene deleted.");
    await expect(scenesButton(page)).toHaveText("Scenes (1)");
    await notice(page).getByRole("button", { name: "Undo" }).click();
    await expect(name(page)).toHaveText("One");
    await name(page).click();
    await expect(page.locator(".scene-menu-name")).toHaveText(["One", "Two"]);
    await page.keyboard.press("Escape");

    // Undo of a rename: the bar follows. Undo of saving the scene: it closes.
    await openScene(page, "Two");
    await save(page);
    // The first free number.
    await expect(name(page)).toHaveText("Scene 1");
    await page.keyboard.press("Control+z");
    await expect(bar(page)).toHaveCount(0);
    await expect(scenesButton(page)).toHaveText("Scenes (2)");
    await expect(notice(page)).toHaveCount(0);
  });

  test("the position: the menu row is there only after a move, and a scene brings it back", async ({ page }) => {
    await open(page);
    await hook(page, "sample:play.selection");
    await save(page, "First calls");
    const at = await settings(page);
    await name(page).click();
    await expect(row(page, "Open the file with this scene")).toBeVisible();
    await expect(row(page, "Save this position in the scene")).toHaveCount(0);
    await page.keyboard.press("Escape");
    await hook(page, "sample:view.zoom");
    await settle(page);
    await expect(inBar(page, "Save changes")).toHaveCount(0);
    const moved = await settings(page);
    await name(page).click();
    await row(page, "Save this position in the scene").click();
    await close(page);
    expect(differences(at, await settings(page))).toEqual([]);
    await openScene(page, "First calls");
    const again = await settings(page);
    const zoom = (s: Record<string, string>) => Number.parseFloat(s["view.zoom"]);
    expect(zoom(again) / zoom(moved)).toBeCloseTo(1, 2);
    // The times of the selection, without its frequencies.
    const times = (s: Record<string, string>) => s["play.selection"].match(/time_\w+: [\d.]+/g);
    expect(times(at)).toHaveLength(2);
    expect(times(again)).toEqual(times(at));
  });

  test("a scene closes when a timeline opens, and the button is not there", async ({ page }) => {
    await open(page, bursts("first.wav"), bursts("second.wav", 30_000));
    await page.getByRole("button", { name: /^Project/ }).first().click();
    await page.getByRole("button", { name: "Create project" }).click();
    const row = (n: string) => page.locator(".project-file-item", { hasText: n });
    await expect(row("second.wav")).toBeVisible({ timeout: 30_000 });
    await row("first.wav").click();
    await row("second.wav").click({ modifiers: ["Control"] });
    await expect(scenesButton(page)).toBeVisible();
    await save(page, "First calls");
    await page.getByRole("button", { name: "Create Timeline" }).click();
    await expect(bar(page)).toHaveCount(0);
    await expect(scenesButton(page)).toHaveCount(0);
    await expect(page.locator(".overview-toolbar-label")).toHaveText("OVERVIEW");
  });

  test("a scene closes when the mic starts", async ({ page }) => {
    await open(page);
    const before = await settings(page);
    await save(page, "First calls");
    await gainSwitch(page).click();
    await expect(inBar(page, "Save changes")).toBeVisible();
    await page.keyboard.press("l");
    await expect(bar(page)).toHaveCount(0, { timeout: 20_000 });
    await expect(scenesButton(page)).toHaveCount(0);
    await page.keyboard.press("l");
    await page.locator(".file-item", { hasText: "first.wav" }).click();
    await expect(scenesButton(page)).toHaveText("Scenes (1)");
    expect(differences(before, await settings(page))).toEqual([]);
  });
});

/** A bat recorded at 25.6 kHz, which gets the "Correct for ×10 time
 * expansion" button, as in setting_table.spec.ts. */
async function openExpanded(page: Page) {
  const rate = 25_600;
  const n = rate * 20;
  const b = Buffer.alloc(44 + n * 2);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + n * 2, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(1, 22);
  b.writeUInt32LE(rate, 24);
  b.writeUInt32LE(rate * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) b.writeInt16LE(Math.round(9_000 * Math.sin((2 * Math.PI * 4_000 * i) / rate)), 44 + i * 2);
  const sidecar = {
    id: "815138",
    en: "Test bat",
    gen: "Eptesicus",
    sp: "nilssonii",
    rec: "Test",
    cnt: "Sweden",
    method: "field recording",
    rmk: "",
    type: "echolocation",
    url: "https://xeno-canto.org/815138",
  };
  const sound = {
    en: "Test bat",
    filename: "XC815138 demo.wav",
    metadata: "XC815138 demo.xc.json",
    source: "xeno-canto",
    species: "Eptesicus nilssonii",
    xc_id: 815138,
  };
  const json = (body: unknown) => ({ contentType: "application/json", body: JSON.stringify(body) });
  const h = (route: Route) => {
    const url = route.request().url();
    if (url.endsWith("/index.json")) return route.fulfill(json({ version: 1, sounds: [sound] }));
    if (url.endsWith(".xc.json")) return route.fulfill(json(sidecar));
    if (url.endsWith(".wav")) return route.fulfill({ contentType: "audio/wav", body: b });
    return route.fulfill({ status: 404, body: "" });
  };
  await page.route("https://archive.oversample.com/**", h);
  await page.route("https://cdn.jsdelivr.net/gh/pengowray/bat-demo-sounds@main/**", h);
  await page.goto("/#XC815138");
  await expect(page.locator(".toolbar-badge-row .badge-sample-rate")).toBeVisible({ timeout: 60_000 });
  await page.waitForTimeout(1500);
}

test("Correct for ×10 time expansion closes the scene and converts it", async ({ page }) => {
  test.setTimeout(120_000);
  await openExpanded(page);
  const own = await settings(page);
  await hook(page, "sample:view.freq_range_hz");
  await hook(page, "sample:play.selection");
  const saved = await settings(page);
  await save(page, "First calls");
  const show = page.locator('button[title="Show info panel"]');
  if (await show.count()) await show.first().click();
  await page.locator('button.rate-note-action[data-action="correct-tenfold"]').click();
  await expect(page.locator(".toolbar-badge-row .file-badge-corrected")).toBeVisible();
  await expect(bar(page)).toHaveCount(0);
  await settle(page);
  await openScene(page, "First calls");
  const numbers = (s: Record<string, string>, key: string) => s[key].match(/\d+(\.\d+)?/g)!.map(Number);
  const at = await settings(page);
  const by = (key: string, factor: number) =>
    numbers(at, key).forEach((x, i) => expect(x, key).toBeCloseTo(numbers(saved, key)[i] * factor, 4));
  by("view.freq_range_hz", 10);
  expect(at["play.selection"]).toMatch(/time_start: 0\.05, time_end: 0\.1,/);
  expect(own["view.freq_range_hz"]).not.toBe(saved["view.freq_range_hz"]);
});

const PHONE =
  "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36";

test.describe("scenes on a phone", () => {
  test.use({ viewport: { width: 375, height: 812 }, hasTouch: true, isMobile: true, userAgent: PHONE });

  test("the bar fits, its buttons are big enough, and it stays when the phone is turned", async ({ page }) => {
    await open(page);
    await scenesButton(page).tap();
    await row(page, "Save these settings as a scene").tap();
    await expect(field(page)).toHaveValue("Scene 1");
    await inBar(page, "Done").tap();
    await expect(name(page)).toHaveText("Scene 1");
    await expect(page.locator(".scene-bar-label")).toBeHidden();
    await settle(page);
    await gainSwitch(page).tap();
    await expect(inBar(page, "Save changes")).toBeVisible();
    for (const button of await bar(page).getByRole("button").all()) {
      const r = (await button.boundingBox())!;
      expect(r.height, await button.innerText()).toBeGreaterThanOrEqual(32);
      expect(r.width).toBeGreaterThanOrEqual(32);
      expect(r.x + r.width).toBeLessThanOrEqual(375);
    }
    await page.setViewportSize({ width: 812, height: 375 });
    await expect(page.locator(".app.sideways")).toBeVisible();
    await expect(bar(page)).toBeVisible();
    await inBar(page, "Close scene").tap();
    await expect(notice(page).getByRole("button", { name: "Reopen", exact: true })).toBeVisible();
    await expect(bar(page)).toHaveCount(0);
    await expect(scenesButton(page)).toBeHidden();
  });

  test("the last row of a menu longer than a sideways phone can be reached", async ({ page }) => {
    await open(page);
    for (const called of ["One", "Two", "Three"]) await save(page, called);
    await page.setViewportSize({ width: 812, height: 375 });
    await expect(page.locator(".app.sideways")).toBeVisible();
    await name(page).tap();
    const last = row(page, "Close scene and keep these settings");
    await page.locator(".scene-menu").evaluate((e) => e.scrollTo(0, e.scrollHeight));
    const r = (await last.boundingBox())!;
    expect(r.y + r.height).toBeLessThanOrEqual(375);
    await last.tap();
    await expect(bar(page)).toHaveCount(0);
  });
});
