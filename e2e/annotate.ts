import { expect, type Page } from "@playwright/test";
import { closeSettings } from "./settings";

type Snap = { regions: unknown[]; zoom: number; sampleRate: number; duration: number; scrollOffset: number };
const snap = (page: Page): Promise<Snap> =>
  page.evaluate(() => (window as unknown as { __oversample_test: () => Snap }).__oversample_test());

/** Annotates a region of the current file, from `t0` to `t1` of its shown part (0 to 1). */
export async function annotate(page: Page, t0: number, t1: number) {
  const before = (await snap(page)).regions.length;
  await startAnnotation(page, t0, t1);
  await page.keyboard.press("Enter");
  await expect.poll(async () => (await snap(page)).regions.length).toBe(before + 1);
}

/** The same, up to the field for its label, which has the focus. */
export async function startAnnotation(page: Page, t0: number, t1: number) {
  await closeSettings(page);
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  const canvas = page.locator(".main-view .chart-stage > canvas");
  const box = (await canvas.boundingBox())!;
  const s = await snap(page);
  const visible = (box.width / s.zoom) * (512 / s.sampleRate);
  const shown = Math.min(visible, s.duration - s.scrollOffset);
  const x = (f: number) => box.x + (box.width * f * shown) / visible;
  const y = (f: number) => box.y + box.height * f;
  await page.mouse.move(x(t0), y(0.3));
  await page.mouse.down();
  await page.mouse.move(x(t1), y(0.6), { steps: 5 });
  await page.mouse.up();
  await page.locator('.canvas-overflow-btn[title="Selection options"]').click();
  await page.locator(".canvas-overflow-item", { hasText: "Annotate Region" }).click();
  await expect(page.locator(".annotation-inline-label-editor")).toBeVisible();
}
