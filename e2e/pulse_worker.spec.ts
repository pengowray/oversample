import { test, expect, type Page } from "@playwright/test";

/**
 * The Pulse close-up's pulses and pictures are measured in a worker
 * (src/measure/worker.rs, js/measure-worker.js). Without it, and after it has
 * crashed, the page measures them.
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

/** Counts the pieces that the measuring worker gives. `mode`: it can't be
 * started, its first piece crashes it, or it never answers. */
async function watchWorker(page: Page, mode: "" | "none" | "crash" | "silent" = "") {
  await page.addInitScript((mode) => {
    const w = window as any;
    w.measured = { started: 0, pieces: 0, failed: 0 };
    const Real = window.Worker;
    window.Worker = class extends Real {
      private measures: boolean;
      constructor(url: string | URL, options?: WorkerOptions) {
        const measures = String(url).startsWith("blob:");
        if (measures) w.measured.started++;
        if (measures && mode === "none") throw new Error("no worker");
        super(url, options);
        this.measures = measures;
        this.addEventListener("message", ({ data }) => {
          if (measures && data?.piece) w.measured.pieces++;
          if (measures && data?.ready === false) w.measured.failed++;
        });
      }
      postMessage(message: any, transfer?: any) {
        if (this.measures && mode === "silent" && message?.name) return;
        // A piece without samples: the module panics.
        const broken = this.measures && mode === "crash" && message?.name;
        super.postMessage(broken ? { ...message, views: [] } : message, transfer);
      }
    };
  }, mode);
}

const measured = (page: Page) =>
  page.evaluate(() => (window as any).measured as { started: number; pieces: number; failed: number });

async function openPulse(page: Page): Promise<string[]> {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "sweeps.wav", mimeType: "audio/wav", buffer: sweeps(8) });
  await expect(page.locator(".file-item", { hasText: "sweeps.wav" })).toBeVisible({ timeout: 30_000 });
  await page.locator(".overlays-btn").click();
  await page.locator('[data-pip-row="pulse"] [role="switch"]').click();
  await page.keyboard.press("Escape");
  await page.mouse.move(2, 2);
  return errors;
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
