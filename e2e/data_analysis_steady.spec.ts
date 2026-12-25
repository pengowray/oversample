import { test, expect, type Page } from "@playwright/test";

/**
 * The File tiles of the Data analysis tab stay where they are when the results
 * make the tab long enough to scroll. In a file of its own, because the
 * browser shows scrollbars that take room only when it is started without
 * `--hide-scrollbars`.
 */
test.use({ viewport: { width: 1280, height: 800 }, launchOptions: { ignoreDefaultArgs: ["--hide-scrollbars"] } });

/** 20 s of quiet noise, stereo, 32-bit float, 48 kHz. */
function wav(): Buffer {
  const [rate, frames] = [48_000, 20 * 48_000];
  const b = Buffer.alloc(44 + frames * 8);
  b.write("RIFF", 0);
  b.writeUInt32LE(b.length - 8, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(3, 20);
  b.writeUInt16LE(2, 22);
  b.writeUInt32LE(rate, 24);
  b.writeUInt32LE(rate * 8, 28);
  b.writeUInt16LE(8, 32);
  b.writeUInt16LE(32, 34);
  b.write("data", 36);
  b.writeUInt32LE(frames * 8, 40);
  let x = 1;
  for (let i = 0; i < frames * 2; i++) {
    x = (Math.imul(x, 1664525) + 1013904223) >>> 0;
    b.writeFloatLE((x / 0xffffffff - 0.5) * 0.02, 44 + i * 4);
  }
  return b;
}

type Frame = { tiles: string; scrolls: boolean };

const watch = (page: Page) =>
  page.evaluate(() => {
    const w = window as unknown as { __frames: Frame[] };
    w.__frames = [];
    const step = () => {
      const panel = document.querySelector(".data-analysis");
      const tiles = [...document.querySelectorAll(".data-analysis .analysis-stat")];
      if (panel && tiles.length) {
        w.__frames.push({
          // Their texts can change: what matters is which row they are in.
          tiles: tiles.map((t) => Math.round(t.getBoundingClientRect().top + panel.scrollTop)).join(" "),
          scrolls: panel.scrollHeight > panel.clientHeight,
        });
      }
      requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  });

test("the File tiles stay in their rows when the scrollbar appears", async ({ page }) => {
  test.setTimeout(90_000);
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  await tabs.click();
  await page.locator(".sidebar-tab-option", { hasText: "Data analysis" }).dispatchEvent("mousedown");
  await watch(page);
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles({ name: "tiles.wav", mimeType: "audio/wav", buffer: wav() });
  await expect(page.locator(".bit-charts .bit-grid").first()).toBeVisible({ timeout: 60_000 });
  await page.waitForTimeout(500);
  const all = await page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames);
  expect(all.some((f) => !f.scrolls)).toBe(true);
  expect(all.some((f) => f.scrolls)).toBe(true);
  expect([...new Set(all.map((f) => f.tiles))]).toHaveLength(1);
});
