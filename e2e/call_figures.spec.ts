import { test, expect, type Locator, type Page } from "@playwright/test";
import { spawnSync } from "child_process";
import fs from "fs";

/**
 * The calls in the Calls tab (src/components/file_sidebar/call_figures_panel.rs)
 * and their marks over the spectrogram, with calls whose figures are known.
 */

const RATE = 256_000;
const LENGTH_S = 0.006;
const FIRST_S = 0.1;
const EVERY_S = 0.09;

function wav(seconds: number, at: (t: number, i: number) => number): Buffer {
  noiseState = 1;
  const n = Math.round(RATE * seconds);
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
  for (let i = 0; i < n; i++) b.writeInt16LE(Math.round(at(i / RATE, i) * 32767), 44 + i * 2);
  return b;
}

/** Quiet white noise, the same in every recording: `wav` starts it again. */
let noiseState = 1;
const noise = () => {
  noiseState = (noiseState * 1103515245 + 12345) % 2147483648;
  return 0.001 * (noiseState / 1073741824 - 1);
};

/**
 * Pipistrelle-like calls: from 75 kHz steeply down, then nearly constant at
 * 46 kHz, 6 ms long, one every 90 ms.
 */
const calls = (seconds: number) => {
  const phase = (t: number) => {
    // The integral of 46 + 29 exp(-t / 0.7 ms) kHz.
    const fall = 0.0007;
    return 2 * Math.PI * (46_000 * t + 29_000 * fall * (1 - Math.exp(-t / fall)));
  };
  return wav(seconds, (t) => {
    const k = Math.round((t - FIRST_S - LENGTH_S / 2) / EVERY_S);
    const at = t - FIRST_S - k * EVERY_S;
    if (k < 0 || at < 0 || at >= LENGTH_S || t > seconds - 0.05) return noise();
    const edge = Math.min(1, at / 0.0004, (LENGTH_S - at) / 0.0004);
    return noise() + 0.4 * edge * Math.sin(phase(at));
  });
};

/** One sound of `ms` ms at `hz` that starts at `from` s, with soft ends. */
const tone = (t: number, from: number, ms: number, hz: (u: number) => number, level: number) => {
  const at = (t - from) * 1000;
  if (at < 0 || at >= ms) return 0;
  // The mean of `hz` up to here gives the phase of a linear sweep.
  const mean = (hz(0) + hz(at / ms)) / 2;
  const edge = Math.min(1, at / 0.4, (ms - at) / 0.4);
  return level * edge * Math.sin(2 * Math.PI * mean * (t - from));
};

/**
 * Four calls from 60 to 40 kHz, each with an echo that is 20 dB quieter, then a
 * sound at 9 kHz, which is no bat call.
 */
const mixed = () =>
  wav(1, (t) => {
    const down = (u: number) => 60_000 - 20_000 * u;
    let v = noise();
    for (let i = 0; i < 4; i++) {
      v += tone(t, 0.2 + 0.1 * i, 5, down, 0.3) + tone(t, 0.212 + 0.1 * i, 5, down, 0.03);
    }
    const low = Math.sin(Math.PI * Math.min(1, Math.max(0, (t - 0.8) / 0.03))) ** 2;
    return v + 0.3 * low * Math.sin(2 * Math.PI * 9_000 * t);
  });

const panel = (page: Page) => page.locator(".cf-panel");
const rows = (page: Page) => panel(page).locator(".cf-list tr.detection-row");
const openCall = (page: Page) => panel(page).locator(".cf-list tr.detection-row.selected");
/** A figure of the open call: from its row, or from the table under it. */
const figure = async (page: Page, name: string) => {
  const column = ["Peak", "Length"].indexOf(name);
  const cell =
    column >= 0
      ? openCall(page).locator("td").nth(3 + column)
      : panel(page).locator(".cf-open .cf-figures tr", { hasText: name }).locator("td");
  return parseFloat((await cell.innerText()).replace("\u2212", "-"));
};
const median = (page: Page, name: string) => panel(page).locator(".cf-medians tr", { hasText: name });
const count = (page: Page) => rows(page).count();

async function load(page: Page, name: string, buffer: Buffer) {
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name, mimeType: "audio/wav", buffer });
  await expect
    .poll(() => page.evaluate(() => (window as any).__oversample_test().currentFile))
    .toBe(name);
}

async function open(page: Page, name: string, buffer: Buffer): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await load(page, name, buffer);
  if (!(await page.locator(".right-sidebar .sidebar-tab-dropdown").isVisible())) {
    await page.locator("button.toolbar-sidebar-tab-right").click();
  }
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: /^Calls$/ }).click();
  await page.locator(".cd-method-btn").click();
  await page
    .locator(".cd-method-opt .preset-main")
    .getByText("In-built bat call detection", { exact: true })
    .click();
  return errors;
}

/** The main view's picture, to see whether the marks changed it. */
const picture = (page: Page) =>
  page
    .locator(".main-view .chart-stage > canvas")
    .first()
    .evaluate((c: HTMLCanvasElement) => c.toDataURL());

test("a call has its name and figures, and the row of calls has its interval", async ({ page }) => {
  const errors = await open(page, "calls.wav", calls(0.6));
  await expect(openCall(page).locator(".cf-name")).toHaveText("FM-QCF", { timeout: 30_000 });
  await expect.poll(() => count(page)).toBe(5);
  await expect(panel(page).locator(".cf-count")).toHaveText("5 bat calls");

  expect(await figure(page, "Length")).toBeGreaterThan(5);
  expect(await figure(page, "Length")).toBeLessThan(7);
  expect(Math.abs((await figure(page, "Peak")) - 46)).toBeLessThan(1);
  expect(Math.abs((await figure(page, "Characteristic")) - 46)).toBeLessThan(0.7);
  expect(Math.abs((await figure(page, "End")) - 46)).toBeLessThan(0.7);
  expect(await figure(page, "Start")).toBeGreaterThan(60);

  await expect(median(page, "Interval")).toContainText("90");
  await expect(median(page, "Feeding buzz")).toHaveCount(0);
  await panel(page).getByRole("button", { name: "More medians" }).click();
  await expect(median(page, "Feeding buzz")).toContainText("not found");
  await expect(median(page, "Characteristic")).toContainText("46");

  // Another call from the buttons and from the list.
  const place = panel(page).locator(".cf-steps span");
  await rows(page).nth(1).click();
  await expect(panel(page).locator(".cf-open")).toHaveCount(1);
  await expect(place).toHaveText("2 of 5");
  await panel(page).getByLabel("Next call").click();
  await expect(place).toHaveText("3 of 5");
  await panel(page).getByLabel("Previous call").click();
  await expect(place).toHaveText("2 of 5");

  // And with a click on it in the picture.
  const view = (await page.locator(".main-view .chart-stage > canvas").first().boundingBox())!;
  const x = await page.evaluate((t) => {
    const s = (window as any).__oversample_test();
    return ((t - s.scrollOffset) * s.zoom) / s.timeRes;
  }, FIRST_S + 3 * EVERY_S + LENGTH_S / 2);
  await page.mouse.click(view.x + x, view.y + view.height * 0.4);
  await expect(place).toHaveText("4 of 5");
  await expect(rows(page).nth(3)).toHaveClass(/selected/);

  // "Select" makes the open call the selection.
  await panel(page).locator(".cf-open").getByRole("button", { name: "Select" }).click();
  await expect(page.locator(".part-button")).toContainText("Selection");
  await expect.poll(() => count(page)).toBe(1);
  expect(errors).toEqual([]);
});

/**
 * Two bats at once: 15 calls from 42 to 31 kHz, about 120 ms apart, and 20 from
 * 62 to 47 kHz, about 90 ms apart. Calls at an even pace are taken for a machine.
 */
const startsOf = (from: number, every: number, n: number) =>
  Array.from({ length: n }, (_, i) => from + every * (i + 0.12 * Math.sin(i * 2.4)));
const LOW_BAT = startsOf(0.1, 0.12, 15);
const HIGH_BAT = startsOf(0.145, 0.09, 20);
const twoBats = () =>
  wav(2.2, (t) => {
    let v = noise();
    for (const s of LOW_BAT) v += tone(t, s, 6, (u) => 42_000 - 11_000 * u, 0.2);
    for (const s of HIGH_BAT) v += tone(t, s, 3, (u) => 62_000 - 15_000 * u, 0.2);
    return v;
  });

test("calls in two frequency groups have medians for each group", async ({ page }) => {
  const errors = await open(page, "two.wav", twoBats());
  await page.locator(".part-button").click();
  await page.locator(".part-menu .part-opt", { hasText: "Whole file" }).click();
  const headings = panel(page).locator(".cf-medians thead th");
  await expect(headings).toHaveCount(2, { timeout: 30_000 });
  await expect(headings.nth(0)).toContainText(/3\d|4[01]/);
  await expect(headings.nth(1)).toContainText(/5\d\s*kHz/);
  const medianOf = async (name: string) =>
    (await median(page, name).locator("td").allInnerTexts()).map(parseFloat);
  const [low, high] = await medianOf("Interval");
  expect(Math.abs(low - 120)).toBeLessThan(12);
  expect(Math.abs(high - 90)).toBeLessThan(9);
  const [long, short] = await medianOf("Length");
  expect(long).toBeGreaterThan(short + 1);

  // Each figure is shown on the calls of its own group.
  const still = async () => {
    let last = "";
    await expect
      .poll(async () => {
        const now = await picture(page);
        const same = now === last;
        last = now;
        return same;
      })
      .toBe(true);
    return last;
  };
  await page.mouse.move(700, 5);
  const seen = new Set([await still()]);
  for (const at of ["th", "td >> nth=0", "td >> nth=1"]) {
    await median(page, "Peak").locator(at).hover();
    await expect.poll(async () => seen.has(await picture(page))).toBe(false);
    seen.add(await still());
  }
  expect(seen.size).toBe(4);

  // All of the table fits in the sidebar, also with more rows.
  await panel(page).getByRole("button", { name: "More medians" }).click();
  await expect(median(page, "Duty cycle").locator("td")).toHaveCount(2);
  const sizes = await panel(page).evaluate((p) => [p.scrollWidth, p.clientWidth]);
  expect(sizes[0]).toBeLessThanOrEqual(sizes[1]);

  const download = page.waitForEvent("download");
  await panel(page).getByRole("button", { name: "Save CSV" }).click();
  const text = fs.readFileSync(await (await download).path(), "utf8");
  const [names, ...lines] = text.trim().split("\r\n").map((l) => l.split(","));
  const groups = new Set(lines.map((l) => l[names.indexOf("group_khz")]).filter(Boolean));
  expect(groups.size).toBe(2);
  expect(errors).toEqual([]);
});

test("a figure under the pointer is shown in the picture, also while the marks are off", async ({ page }) => {
  const errors = await open(page, "calls.wav", calls(0.6));
  await expect(openCall(page)).toBeVisible({ timeout: 30_000 });
  const away = () => page.mouse.move(700, 5);
  /** The picture when it has stopped changing. */
  const still = async () => {
    let last = "";
    await expect
      .poll(async () => {
        const now = await picture(page);
        const same = now === last;
        last = now;
        return same;
      })
      .toBe(true);
    return last;
  };
  const row = (name: string) => panel(page).locator(".cf-open .cf-figures tr", { hasText: name });
  const cells = openCall(page).locator("td");
  await panel(page).getByRole("button", { name: "More medians" }).click();
  const figures = [
    cells.nth(3),
    cells.nth(4),
    ...["Start", "Knee", "Characteristic", "End", "Sweep", "Above noise"].map(row),
    // Of all calls in view.
    ...["Length", "Peak", "Interval", "Start", "Sweep"].map((name) => median(page, name)),
  ];
  for (const marks of ["on", "off"]) {
    if (marks === "off") await panel(page).getByRole("switch").click();
    await away();
    const rest = await still();
    const seen = new Set([rest]);
    for (const figure of figures) {
      await figure.hover();
      await expect.poll(async () => seen.has(await picture(page))).toBe(false);
      seen.add(await picture(page));
      await away();
      await expect.poll(async () => (await picture(page)) === rest).toBe(true);
    }
  }
  expect(errors).toEqual([]);
});

test("a median stays shown in the picture when the open call is drawn again", async ({ page }) => {
  // All of the tab is in view: a press on a call doesn't scroll the medians away.
  await page.setViewportSize({ width: 1280, height: 1800 });
  await open(page, "calls.wav", calls(2));
  await expect(openCall(page)).toBeVisible({ timeout: 30_000 });
  /** Pixels of the picture in the colour of the figure under the pointer. */
  const yellow = () =>
    page.evaluate(() => {
      const c = document.querySelector<HTMLCanvasElement>(".main-view .chart-stage > canvas")!;
      const d = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
      let n = 0;
      for (let i = 0; i < d.length; i += 4) if (d[i] > 240 && d[i + 1] > 210 && d[i + 2] < 110) n++;
      return n;
    });
  const rest = await yellow();
  await median(page, "Interval").hover();
  await expect.poll(yellow).toBeGreaterThan(rest + 100);
  const was = await openCall(page).innerText();
  await page.evaluate(() => document.querySelector<HTMLElement>(".cf-list tr.detection-row:not(.selected)")!.click());
  await expect.poll(async () => (await openCall(page).innerText()) === was).toBe(false);
  await page.waitForTimeout(500);
  expect(await yellow()).toBeGreaterThan(rest + 100);
  await page.mouse.move(700, 5);
  await expect.poll(yellow).toBeLessThan(rest + 20);
});

test("the switch draws and removes the marks", async ({ page }) => {
  await open(page, "calls.wav", calls(0.6));
  await expect(rows(page).first()).toBeVisible({ timeout: 30_000 });
  const on = panel(page).getByRole("switch");
  await expect(on).toHaveAttribute("aria-checked", "true");
  let last = "";
  await expect
    .poll(async () => {
      const now = await picture(page);
      const same = now === last;
      last = now;
      return same;
    })
    .toBe(true);
  await on.click();
  await expect.poll(async () => (await picture(page)) === last).toBe(false);
  await on.click();
  await expect.poll(async () => (await picture(page)) === last).toBe(true);
});

test("a species is compared, and only for the recording it was chosen in", async ({ page }) => {
  await open(page, "calls.wav", calls(0.6));
  const species = panel(page).locator(".cf-species");
  // The three closest, with their place in the list.
  await expect(species).toHaveCount(3, { timeout: 30_000 });
  await expect(species.locator(".cf-place")).toHaveText(["1", "2", "3"]);
  await expect(species.first().locator(".cf-fitting")).toHaveText(/^\d of \d$/);
  await expect(panel(page)).toContainText("Species identification may be inaccurate");
  await expect(panel(page).locator(".cf-compare")).toHaveCount(0);
  await species.nth(1).click();
  await expect(species.nth(1)).toHaveAttribute("aria-expanded", "true");
  await expect(panel(page).locator(".cf-compare")).toContainText("Typical");
  await expect(panel(page).locator(".cf-compare")).toContainText(/Call \d/);
  await species.nth(1).click();
  await expect(panel(page).locator(".cf-compare")).toHaveCount(0);
  await species.first().click();
  await expect(panel(page).locator(".cf-compare")).toHaveCount(1);

  await load(page, "other.wav", calls(0.4));
  await expect.poll(() => count(page)).toBe(3);
  await expect(panel(page).locator(".cf-compare")).toHaveCount(0);
});

test("a species' usual interval is beside the median, in both tabs", async ({ page }) => {
  const fields: [string, string][] = [
    ["Loc Position", "51.5 -0.12"],
    ["Species Manual ID", "Pipistrellus pipistrellus"],
  ];
  await open(page, "london.wav", withGuano(calls(0.6), fields));
  const own = panel(page).locator(".cf-species").filter({ hasText: "metadata" });
  await own.click({ timeout: 30_000 });
  const rows = (tab: Locator) => tab.locator(".cf-together tr");
  const heading = await rows(panel(page)).first().locator("th").allInnerTexts();
  expect(heading).toEqual(["Typical", "Median"]);
  const interval = rows(panel(page)).filter({ hasText: "Interval, ms" });
  await expect(interval.locator("td").last()).toHaveText(/^\d+(\.\d)?$/);
  const median = await interval.locator("td").last().innerText();

  await panel(page).getByRole("button", { name: "Open in Bat book" }).click();
  const book = page.locator(".bat-book-panel");
  const there = rows(book).filter({ hasText: "Interval, ms" });
  await expect(there.locator("td").last()).toHaveText(median);
  // The table has it, so the text below doesn't.
  await expect(book).not.toContainText("Call interval");
});

test("the Calls tab and the Bat book tab have the same species", async ({ page }) => {
  // The species in the metadata, as the GUANO standard has it.
  const fields: [string, string][] = [
    ["Loc Position", "51.5 -0.12"],
    ["Species Manual ID", "Pipistrellus pipistrellus"],
  ];
  const errors = await open(page, "london.wav", withGuano(calls(0.6), fields));
  const species = panel(page).locator(".cf-species");
  const own = species.filter({ hasText: "metadata" });
  const book = page.locator(".bat-book-panel");
  const typical = () => page.evaluate(() => (window as any).__oversample_test().typicalCalls.map((t: any) => t.name));
  await expect(own).toHaveCount(1, { timeout: 30_000 });
  await expect.poll(typical).toEqual(["Common Pipistrelle (metadata)"]);

  await species.first().click();
  const chosen = (await species.first().locator(".cf-species-name").innerText()).split("\n")[0];
  await expect.poll(typical).toEqual([expect.stringContaining(chosen)]);
  await panel(page).getByRole("button", { name: "Open in Bat book" }).click();
  await expect(book.locator(".species-name")).toContainText(chosen);
  await expect(book.locator(".cf-compare")).toContainText(/Call \d/);
  const place = book.locator(".species-call");
  await expect(place).toHaveText(/^Closest of \d+ to call \dShow call \d$/);
  // The call stays marked while the Bat book is shown.
  await expect.poll(typical).toEqual([expect.stringContaining(chosen)]);

  // Another species there is the chosen one in the Calls tab.
  await book.getByLabel("Next species").click();
  await expect(place).not.toHaveText(/^Closest/);
  const next = (await typical())[0].replace(" (metadata)", "");
  expect(next).not.toBe(chosen);
  await place.getByRole("button").click();
  const open_ = panel(page).locator('.cf-species[aria-expanded="true"]');
  await expect(open_).toContainText(next);
  await expect(own).toHaveCount(1);
  expect(errors).toEqual([]);
});

test("two bats at once: each keeps the species chosen for its calls", async ({ page }) => {
  const [HIGH, LOW] = ["Little Forest Bat", "Gould's Wattled Bat"];
  const errors = await open(page, "two.wav", twoBats());
  const typical = () =>
    page.evaluate(() => (window as any).__oversample_test().typicalCalls as { name: string; start: number }[]);
  const names = async () => (await typical()).map((t) => t.name);
  const isOf = (bat: number[], start: number) => bat.some((s) => Math.abs(s - start) < 0.002);
  const all = panel(page).locator(".cf-section-head .cf-link").first();
  const species = (name: string) => panel(page).locator(".cf-species", { hasText: name });
  /** Opens the first call whose peak is in the range. */
  const openNear = async (lo: number, hi: number) => {
    const khz = (await rows(page).locator("td:nth-child(4)").allInnerTexts()).map(parseFloat);
    await rows(page).nth(khz.findIndex((k) => k > lo && k < hi)).click();
    await expect.poll(() => figure(page, "Peak")).toBeGreaterThan(lo);
    await expect.poll(() => figure(page, "Peak")).toBeLessThan(hi);
  };
  await expect(rows(page).first()).toBeVisible({ timeout: 30_000 });
  await openNear(45, 65);
  await all.click();
  await species(HIGH).first().click();
  await expect.poll(names).toEqual([HIGH]);

  // The species stays on the first bat's calls when the other bat gets its own.
  await openNear(30, 42);
  await species(LOW).first().click();
  await expect.poll(names).toEqual([LOW, HIGH]);
  const [low, high] = await typical();
  expect(isOf(LOW_BAT, low.start)).toBe(true);
  expect(isOf(HIGH_BAT, high.start)).toBe(true);

  // The tab names the other bat's species, and the names stay without the sidebar.
  const other = panel(page).locator(".cf-other-bat");
  await expect(other).toHaveText(/^Calls near [45]\d\skHz: Little Forest Bat×$/);
  const sidebar = page.locator("button.toolbar-sidebar-tab-right");
  await sidebar.click();
  await page.waitForTimeout(500);
  expect(await names()).toEqual([LOW, HIGH]);
  await sidebar.click();

  // A call of the first bat is compared with the first bat's species again.
  await openNear(45, 65);
  await expect(species(HIGH).first()).toHaveAttribute("aria-expanded", "true");
  await expect.poll(names).toEqual([HIGH, LOW]);
  // The call of the other bat that was open.
  expect((await typical())[1].start).toBeCloseTo(low.start, 3);

  // Closing one leaves the other.
  await species(HIGH).first().click();
  await expect.poll(names).toEqual([LOW]);
  await species(HIGH).first().click();
  await expect.poll(names).toEqual([HIGH, LOW]);

  // Without the other bat's species, all calls are compared with this one.
  await other.getByRole("button", { name: "Remove Gould's Wattled Bat" }).click();
  await expect.poll(names).toEqual([HIGH]);
  await expect(other).toHaveCount(0);
  await openNear(30, 42);
  await expect(species(HIGH).first()).toHaveAttribute("aria-expanded", "true");
  expect(errors).toEqual([]);
});

/** `file` with a GUANO chunk. */
function withGuano(file: Buffer, fields: [string, string][]): Buffer {
  let text = Buffer.from(["GUANO|Version:1.0", ...fields.map(([k, v]) => `${k}:${v}`)].join("\n") + "\n", "utf8");
  if (text.length % 2) text = Buffer.concat([text, Buffer.from(" ")]);
  const head = Buffer.alloc(8);
  head.write("guan", 0);
  head.writeUInt32LE(text.length, 4);
  const all = Buffer.concat([file, head, text]);
  all.writeUInt32LE(all.length - 8, 4);
  return all;
}

test("only the species of the recording's region are compared, and the tab says so", async ({ page }) => {
  await open(page, "nowhere.wav", calls(0.6));
  const region = panel(page).locator(".cf-region");
  const order = panel(page).locator(".cf-order");
  const species = async () => parseInt((await order.innerText()).match(/Closest of (\d+) bats/)?.[1] ?? "0");
  await expect(order).toContainText("bats worldwide. Choose a region", { timeout: 30_000 });
  const worldwide = await species();
  await load(page, "london.wav", withGuano(calls(0.6), [["Loc Position", "51.5 -0.12"]]));
  await expect.poll(species, { timeout: 30_000 }).toBeLessThan(worldwide / 4);
  await expect(region).toHaveText("United Kingdom");
  await expect(region).toHaveAttribute("title", /^From GPS position 51\.5/);
  // Commonness is said where the region's book has it, and all are listed on request.
  await panel(page).getByRole("button", { name: "Show all" }).first().click();
  await expect(panel(page).locator(".cf-species")).toHaveCount(await species());
  await expect(panel(page).locator(".cf-known").first()).toHaveText(/common|rare/);
  await expect(panel(page)).toContainText("From GPS position 51.5");
  await region.click();
  await expect(page.locator(".bb-menu, .bat-book-region-menu").first()).toBeVisible();
});

test("the calls are saved as a table", async ({ page }) => {
  await open(page, "calls.wav", calls(0.6));
  await expect.poll(() => count(page), { timeout: 30_000 }).toBe(5);
  const waiting = page.waitForEvent("download");
  await panel(page).getByRole("button", { name: "Save CSV" }).click();
  const file = await waiting;
  expect(file.suggestedFilename()).toBe("calls_calls.csv");
  const lines = fs.readFileSync(await file.path(), "utf8").trim().split("\r\n");
  expect(lines).toHaveLength(6);
  const [names, second] = [lines[0].split(","), lines[2].split(",")];
  const of = (name: string) => second[names.indexOf(name)];
  expect(of("name")).toBe("FM-QCF");
  expect(Math.abs(Number(of("start_s")) - FIRST_S - EVERY_S)).toBeLessThan(0.001);
  expect(Math.abs(Number(of("interval_ms")) - 90)).toBeLessThan(0.5);
});

test("kept calls are annotations with their name and figures", async ({ page }) => {
  await open(page, "calls.wav", calls(0.6));
  await expect.poll(() => count(page), { timeout: 30_000 }).toBe(5);
  await panel(page).getByRole("button", { name: "Keep as annotations" }).click();
  await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
  await page.locator(".sidebar-tab-option", { hasText: /^Annotations/ }).click();
  const list = page.locator(".right-sidebar");
  await expect(list).toContainText("5 calls");
  await expect(list).toContainText(/FM-QCF, 4[56]\.\d\u00a0kHz, [56]\.\d\u00a0ms/);
});

const names = (page: Page) =>
  panel(page).locator(".cf-list tr.detection-row .detection-col-kind").allInnerTexts();

test("echoes are grey and not counted, and other sounds are listed on request", async ({ page }) => {
  await open(page, "mixed.wav", mixed());
  await expect.poll(() => count(page), { timeout: 30_000 }).toBe(8);
  expect(await names(page)).toEqual(["FM", "Echo", "FM", "Echo", "FM", "Echo", "FM", "Echo"]);
  await expect(panel(page).locator(".cf-list .cf-quiet")).toHaveCount(4);
  await expect(panel(page).locator(".cf-count")).toHaveText("4 bat calls");
  await expect(panel(page).locator(".cf-echoes")).toHaveText("4 echoes");
  await expect(panel(page).getByTitle("The median of 4 calls")).toBeVisible();
  await expect(median(page, "Interval")).toContainText("100");

  // An echo says what it is.
  await rows(page).nth(1).click();
  await expect(openCall(page).locator(".cf-name")).toHaveText("Echo");
  await expect(panel(page).locator(".cf-open")).toContainText("Left out of the medians.");

  const others = panel(page).locator(".cf-others");
  await expect(others).toContainText("1 other sound left out");
  await others.getByRole("button", { name: "Show" }).click();
  await expect.poll(() => count(page)).toBe(9);
  await expect(panel(page).locator(".cf-list .cf-quiet")).toHaveCount(5);
  await expect(panel(page).getByTitle("The median of 4 calls")).toBeVisible();
  await expect(others).toContainText("1 other sound included");
});

test("without a bat call the other sounds are listed, and the tab says so", async ({ page }) => {
  const low = (t: number) => {
    const at = (t - 0.3) / 0.03;
    return at > 0 && at < 1 ? 0.3 * Math.sin(Math.PI * at) ** 2 * Math.sin(2 * Math.PI * 9_000 * t) : 0;
  };
  await open(page, "low.wav", wav(0.6, (t) => noise() + low(t)));
  await expect.poll(() => count(page), { timeout: 30_000 }).toBe(1);
  await expect(panel(page)).toContainText("No bat calls found. Other sounds are listed.");
  await expect(panel(page).locator(".cf-others")).toHaveCount(0);
});

test("the boxes' search has the same calls, and the Layers menu opens the tab with them", async ({ page }) => {
  await open(page, "mixed.wav", mixed());
  await expect.poll(() => count(page), { timeout: 30_000 }).toBe(8);
  const detected = () =>
    page.evaluate(() => JSON.parse((window as any).__oversample_results())?.detected?.calls ?? 0);
  await expect.poll(detected, { timeout: 30_000 }).toBe(8);

  await page.locator(".cd-method-btn").click();
  await page.locator(".cd-method-opt .preset-main").getByText("BirdNET+ V3.0", { exact: true }).click();
  await expect(panel(page)).toHaveCount(0);
  await page.locator(".overlays-btn").click();
  await page.getByTitle("Open the Calls tab with the in-built method").click();
  await expect.poll(() => count(page), { timeout: 30_000 }).toBe(8);
});

test("calls in an MP3 are found, up to the encoder's cutoff", async ({ page }) => {
  const made = spawnSync(
    "ffmpeg",
    ["-loglevel", "error", "-i", "pipe:0", "-b:a", "192k", "-f", "mp3", "pipe:1"],
    { input: wav(2, (t) => noise() + [0, 1, 2, 3].reduce((v, i) => v + tone(t, 0.1 + 0.1 * i * (1 + i / 20), 12, (u) => 18_000 - 1_000 * u, 0.3), 0)) },
  );
  test.skip(made.status !== 0, "ffmpeg is not installed");
  await open(page, "calls.mp3", made.stdout);
  await expect.poll(() => count(page), { timeout: 30_000 }).toBeGreaterThanOrEqual(4);
});

test("noise alone has no calls, and the message says where they were looked for", async ({ page }) => {
  await open(page, "noise.wav", wav(0.5, noise));
  await expect(panel(page).locator(".voice-message")).toContainText("No calls or clicks found in", {
    timeout: 30_000,
  });
  await expect(panel(page).locator(".voice-message")).toContainText("kHz");
  // There is nothing to save.
  await expect(panel(page).getByRole("button", { name: "Save CSV" })).toHaveCount(0);
});

test("a selection without a call in it is measured as one sound", async ({ page }) => {
  // A tone that never stops: no part of it is a call.
  await open(page, "tone.wav", wav(0.6, (t) => noise() + 0.2 * Math.sin(2 * Math.PI * 40_000 * t)));
  await expect(panel(page).locator(".voice-message")).toBeVisible({ timeout: 30_000 });
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  const view = (await page.locator(".main-view .chart-stage > canvas").first().boundingBox())!;
  const x = (secs: number) =>
    page.evaluate((t) => {
      const s = (window as any).__oversample_test();
      return ((t - s.scrollOffset) * s.zoom) / s.timeRes;
    }, secs);
  const y = (khz: number) => view.y + view.height * (1 - khz / (RATE / 2000));
  await page.mouse.move(view.x + (await x(0.2)), y(60));
  await page.mouse.down();
  await page.mouse.move(view.x + (await x(0.26)), y(25), { steps: 5 });
  await page.mouse.up();
  await expect(panel(page)).toContainText("The whole selection is measured as one sound.");
  expect(Math.abs((await figure(page, "Peak")) - 40)).toBeLessThan(0.5);
  expect(await figure(page, "Length")).toBeGreaterThan(50);
});
