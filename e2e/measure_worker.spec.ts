import { test, expect, type Page } from "@playwright/test";
import * as fs from "node:fs";
import { openTab } from "./kept_util";

/**
 * The Pulse close-up's pulses and pictures, and the Voice tab's measures, are
 * made in a worker (src/measure/worker.rs, js/measure-worker.js). Without it,
 * and after it has crashed, the page measures them.
 */

const RATE = 192_000;

/** 16-bit mono: a sweep from 80 to 30 kHz, 8 ms long, every 0.4 s. */
function sweeps(seconds: number): Buffer {
  const n = RATE * seconds;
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
  let seed = 1;
  for (let i = 0; i < n; i++) {
    seed = (seed * 48271) % 2147483647;
    let v = 0.002 * (seed / 1073741824 - 1);
    const t = ((i / RATE) % 0.4) - 0.2;
    if (t >= 0 && t < 0.008) {
      const edge = Math.min(1, t / 0.001, (0.008 - t) / 0.001);
      v += 0.5 * edge * Math.sin(2 * Math.PI * (80_000 * t - (50_000 / 0.016) * t * t));
    }
    b.writeInt16LE(Math.round(v * 32767), 44 + i * 2);
  }
  return b;
}

/** What the page and the measuring worker told each other about a piece. */
type Told = { id: number; sent?: string; rank?: number; answered?: "piece" | "nothing" };

/** Counts the pieces that the measuring worker gives. `mode`: it can't be
 * started, its first piece crashes it, it never answers, or each pause in a
 * long piece takes 25 ms, so that the piece takes as long as on a slow device. */
async function watchWorker(page: Page, mode: "" | "none" | "crash" | "silent" | "slow" = "") {
  await page.addInitScript((mode) => {
    const w = window as any;
    w.measured = { started: 0, pieces: 0, failed: 0, told: [] };
    const Real = window.Worker;
    window.Worker = class extends Real {
      private measures: boolean;
      constructor(url: string | URL, options?: WorkerOptions) {
        const measures = String(url).startsWith("blob:");
        if (measures) w.measured.started++;
        if (measures && mode === "none") throw new Error("no worker");
        if (measures && mode === "slow") {
          const wait = `const post = MessagePort.prototype.postMessage;
            MessagePort.prototype.postMessage = function (m) { setTimeout(() => post.call(this, m), 25); };
            importScripts(${JSON.stringify(String(url))});`;
          url = URL.createObjectURL(new Blob([wait], { type: "text/javascript" }));
        }
        super(url, options);
        this.measures = measures;
        this.addEventListener("message", ({ data }) => {
          if (measures && data?.piece) w.measured.pieces++;
          if (measures && data?.id) w.measured.told.push({ id: data.id, answered: data.piece ? "piece" : "nothing" });
          if (measures && data?.ready === false) w.measured.failed++;
        });
      }
      postMessage(message: any, transfer?: any) {
        if (this.measures && mode === "silent" && message?.name) return;
        if (this.measures && message?.name) w.measured.told.push({ id: message.id, sent: message.name, rank: message.rank });
        if (this.measures && message?.change) w.measured.told.push({ id: message.change, rank: message.rank });
        // A piece without samples: the module panics.
        const broken = this.measures && mode === "crash" && message?.name;
        super.postMessage(broken ? { ...message, views: [] } : message, transfer);
      }
    };
  }, mode);
}

const measured = (page: Page) =>
  page.evaluate(
    () => (window as any).measured as { started: number; pieces: number; failed: number; told: Told[] },
  );

async function open(page: Page, name: string, buffer: Buffer): Promise<string[]> {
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

async function openPulse(page: Page): Promise<string[]> {
  const errors = await open(page, "sweeps.wav", sweeps(8));
  await showPulse(page);
  return errors;
}

async function showPulse(page: Page) {
  await page.locator(".overlays-btn").click();
  await page.locator('[data-pip-row="pulse"] [role="switch"]').click();
  await page.keyboard.press("Escape");
  await page.mouse.move(2, 2);
}

const picture = (page: Page) => page.locator('.pip-box[data-pip="pulse"] canvas');
const pixels = (page: Page) => picture(page).evaluate((c: HTMLCanvasElement) => c.toDataURL());

/** Plays 3 s, and gives the picture of the pulse at the place it stops. */
async function playAndStop(page: Page) {
  const time = page.locator('.pip-box[data-pip="pulse"] .pip-detail');
  const before = await time.innerText();
  await page.keyboard.press("Space");
  await expect.poll(async () => parseFloat(await time.innerText()), { timeout: 20_000 }).toBeGreaterThan(3);
  expect(await time.innerText()).not.toBe(before);
  await page.keyboard.press("Space");
  await expect(picture(page)).toHaveAttribute("data-detail", "full", { timeout: 20_000 });
}

test("the worker measures the pulses and their pictures, the same as the page", async ({ page, browser }) => {
  await watchWorker(page);
  const errors = await openPulse(page);
  await expect(picture(page)).toHaveAttribute("data-detail", "full", { timeout: 20_000 });
  await playAndStop(page);
  const m = await measured(page);
  expect(m.started).toBe(1);
  expect(m.pieces).toBeGreaterThan(5);
  expect(m.failed).toBe(0);
  expect(errors).toEqual([]);

  // Pointing at a pulse gives the same picture in a page without the worker.
  const other = await (await browser.newContext()).newPage();
  await watchWorker(other, "none");
  const others = await openPulse(other);
  const shown: string[] = [];
  for (const p of [page, other]) {
    const r = (await p.locator(".main-view .chart-stage > canvas").first().boundingBox())!;
    await p.keyboard.press("Home");
    await p.mouse.move(r.x + r.width * 0.4, r.y + r.height * 0.5);
    await p.mouse.move(r.x + r.width * 0.4 + 1, r.y + r.height * 0.5);
    await expect(picture(p)).toHaveAttribute("data-detail", "full", { timeout: 20_000 });
    await p.waitForTimeout(500);
    shown.push(await pixels(p));
  }
  expect(shown[0] === shown[1]).toBe(true);
  expect((await measured(other)).pieces).toBe(0);
  expect(others).toEqual([]);
  await other.context().close();
});

for (const [mode, what] of [["none", "can't start"], ["crash", "has crashed"], ["silent", "never answers"]] as const) {
  test(`when the worker ${what}, the page measures the pulses`, async ({ page }) => {
    await watchWorker(page, mode);
    const errors = await openPulse(page);
    // A worker that doesn't answer is given 10 s.
    await expect(picture(page)).toHaveAttribute("data-detail", "full", { timeout: 40_000 });
    await playAndStop(page);
    const m = await measured(page);
    // Not tried again at each piece.
    expect(m.started).toBe(1);
    expect(m.pieces).toBe(0);
    expect(m.failed).toBe(mode === "crash" ? 1 : 0);
    expect(errors).toEqual([]);
  });
}

/** Opens the Voice tab for the whole recording. */
async function openVoice(page: Page) {
  await openTab(page, "Voice (beta)");
  await page.locator(".part-name").click();
  await page.locator(".part-menu .part-opt", { hasText: "Whole file" }).last().click();
}

/** The Voice tab's numbers, once all of the recording is measured. */
async function voiceNumbers(page: Page): Promise<string[]> {
  const keep = page.locator(".voice-actions button").first();
  await expect(keep).not.toHaveAttribute("title", /Wait until/, { timeout: 60_000 });
  // The table follows within a moment.
  await page.waitForTimeout(500);
  return page.locator(".voice-table tr").allInnerTexts();
}

test("the worker measures the voice, the same as the page", async ({ page, browser }) => {
  const speech = fs.readFileSync("research/small-models/app/test.wav");
  const other = await (await browser.newContext()).newPage();
  const numbers: string[][] = [];
  for (const p of [page, other]) {
    await watchWorker(p, p === other ? "none" : "");
    const errors = await open(p, "speech.wav", speech);
    await openVoice(p);
    numbers.push(await voiceNumbers(p));
    expect(errors).toEqual([]);
  }
  expect(numbers[0].join()).toMatch(/Pitch\s+\d+\sHz/);
  expect(numbers[0]).toEqual(numbers[1]);
  const m = await measured(page);
  // Not only sent: without an answer the page measures the piece itself.
  const made = m.told.filter((t) => t.answered === "piece").map((t) => t.id);
  const sent = m.told.filter((t) => t.sent && made.includes(t.id)).map((t) => t.sent);
  expect(sent).toContain("voice");
  expect(sent).toContain("speech");
  expect(m.failed).toBe(0);
  expect((await measured(other)).pieces).toBe(0);
  await other.context().close();
});

test("pulses and their pictures do not wait for a long piece", async ({ page }) => {
  await watchWorker(page);
  await open(page, "sweeps.wav", sweeps(60));
  // The voice first: its long pieces are under way when the box needs its pulses.
  await openVoice(page);
  await showPulse(page);
  const between = async () => {
    const { told } = await measured(page);
    const long = new Set<number>();
    const short = new Map<number, number[]>();
    let n = 0;
    for (const t of told) {
      if (t.sent?.startsWith("voice") || t.sent === "speech") long.add(t.id);
      else if (t.sent) short.set(t.id, [...long]);
      if (!t.answered) continue;
      long.delete(t.id);
      // A long piece was there before the short one, and still is.
      if (short.get(t.id)?.some((id) => long.has(id))) n++;
    }
    return n;
  };
  await expect.poll(between, { timeout: 15_000 }).toBeGreaterThan(3);
});

test("the worker stops a piece that is not needed any more", async ({ page }) => {
  await watchWorker(page, "slow");
  const errors = await open(page, "sweeps.wav", sweeps(60));
  await openVoice(page);
  const ended = async () => {
    const { told } = await measured(page);
    const stopped = told.filter((t) => t.rank === -1).map((t) => t.id);
    return told.some((t) => t.answered === "nothing" && stopped.includes(t.id));
  };
  // A change can come just as a piece is finished, so there are several.
  const voices = ["Bird", "Adult speech", "Deep adult voice"];
  await expect
    .poll(async () => {
      voices.push(voices.shift()!);
      await page.locator("#voice-of").click();
      await page.locator(".voice-of-menu").getByText(voices[0], { exact: true }).click();
      await page.waitForTimeout(150);
      return ended();
    }, { timeout: 20_000, intervals: [50] })
    .toBe(true);
  await voiceNumbers(page);
  expect((await measured(page)).failed).toBe(0);
  expect(errors).toEqual([]);
});
