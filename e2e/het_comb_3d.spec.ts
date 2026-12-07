import { test, expect, type Page } from "@playwright/test";
import { openTone } from "./tone";

/**
 * The HET comb's lines in the 3D spectrogram. Headless Chromium has no GPU,
 * so WebGL runs on SwiftShader.
 */
test.use({
  viewport: { width: 1440, height: 900 },
  launchOptions: {
    args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--autoplay-policy=no-user-gesture-required"],
  },
});

const state = (page: Page) => page.evaluate(() => (window as any).__oversample_test());

/** `Floor::project` of src/view_3d.rs at the tilt the app starts with. */
function project(x: number, y: number, width: number, height: number) {
  const [sin, cos] = [Math.sin(Math.PI / 4), Math.cos(Math.PI / 4)];
  const distance = 3 * height;
  const up = height * (1 - 0.2 * sin);
  const depth = (up * distance) / (cos * distance - (up - height / 2) * sin);
  const along = (1 - y / height) * depth;
  const scale = distance / (distance + along * sin);
  return {
    x: width / 2 + (x - width / 2) * scale,
    y: height - (height / 2 + (along * cos - height / 2) * scale),
  };
}

test("the comb's lines can be dragged at the right edge of the 3D surface", async ({ page }, testInfo) => {
  await openTone(page, 61_000);
  await page.keyboard.press("Escape");
  await page.locator(".view-3d-switch .switch-btn-top").click();
  await expect(page.locator("canvas.view-3d-canvas")).toBeVisible();
  await page.waitForTimeout(1_000);
  const canvas = (await page.locator(".main-view .chart-stage > canvas").first().boundingBox())!;
  const top = (await state(page)).fileMaxFreq;
  const at = (hz: number) => {
    const p = project(canvas.width - 20, canvas.height * (1 - hz / top), canvas.width, canvas.height);
    return [canvas.x + p.x, canvas.y + p.y] as const;
  };
  await page.mouse.move(...at(57_500));
  await page.mouse.move(...at(56_500));
  await page.waitForTimeout(300);
  await page.screenshot({ path: testInfo.outputPath("comb-3d.png") });
  await page.mouse.down();
  await page.mouse.move(...at(61_000));
  await page.mouse.move(...at(66_500));
  await page.mouse.up();
  // The fifth edge above the lowest, up 10 kHz: each band is 2 kHz wider.
  expect(Math.abs((await state(page)).combWidth - 10_000)).toBeLessThanOrEqual(300);
});
