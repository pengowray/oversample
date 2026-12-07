import { test, expect, type Page } from "@playwright/test";

/**
 * "Open in 3D window" from the selection menu: the dialog opens, Plotly draws the
 * surface, and dragging on it rotates the camera. Headless Chromium has no GPU,
 * so WebGL runs on SwiftShader.
 */
test.use({
  launchOptions: { args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] },
  viewport: { width: 1280, height: 860 },
});

type Eye = { x: number; y: number; z: number };
const webglWarnings: string[] = [];

/** Camera eye relative to the point it looks at. */
function eyeFromCenter(page: Page): Promise<Eye> {
  return page.evaluate(() => {
    const el = document.querySelector(".surface-3d-plot") as unknown as {
      _fullLayout: { scene: { _scene: { getCamera(): { eye: Eye; center: Eye } } } };
    };
    const { eye, center } = el._fullLayout.scene._scene.getCamera();
    return { x: eye.x - center.x, y: eye.y - center.y, z: eye.z - center.z };
  });
}

function cameraEye(page: Page): Promise<Eye> {
  return page.evaluate(() => {
    const el = document.querySelector(".surface-3d-plot") as unknown as {
      _fullLayout: { scene: { _scene: { getCamera(): { eye: Eye } } } };
    };
    return { ...el._fullLayout.scene._scene.getCamera().eye };
  });
}

async function openSurface(page: Page) {
  page.on("console", (m) => {
    if (/WebGL/i.test(m.text())) webglWarnings.push(m.text());
  });
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
  await page
    .locator('input[type="file"][accept*=".wav"]')
    .first()
    .setInputFiles("e2e/fixtures/fake-audio.wav");

  const canvas = page.locator(".main-view .chart-stage > canvas");
  await expect(canvas).toBeVisible({ timeout: 30_000 });
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();

  const box = (await canvas.boundingBox())!;
  await page.mouse.move(box.x + box.width * 0.05, box.y + box.height * 0.1);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.3, box.y + box.height * 0.9, { steps: 5 });
  await page.mouse.up();

  await page.locator(".canvas-overflow-btn").click();
  await page.locator(".canvas-overflow-item", { hasText: "Open in 3D window" }).click();
  await expect(page.locator(".surface-3d-dialog")).toBeVisible();
  // Plotly adds its own SVG layers once the surface is drawn.
  await expect(page.locator(".surface-3d-plot .main-svg").first()).toBeAttached({
    timeout: 30_000,
  });
  await expect(page.locator(".surface-3d-status")).toHaveCount(0);
}

test("Open in 3D window draws the selection; dragging rotates it and pinching zooms", async ({ page }, testInfo) => {
  // SwiftShader renders slowly: opening plus the redraws below take about a minute.
  test.setTimeout(150_000);
  await openSurface(page);
  await page.screenshot({ path: testInfo.outputPath("surface3d-open.png") });

  const before = await cameraEye(page);
  const plot = (await page.locator(".surface-3d-plot").boundingBox())!;
  const cx = plot.x + plot.width / 2;
  const cy = plot.y + plot.height / 2;
  await page.mouse.move(cx, cy);
  await page.mouse.down();
  // Release outside the dialog: the dialog must stay open.
  await page.mouse.move(cx + plot.width * 0.6, cy + 40, { steps: 10 });
  await page.mouse.up();
  await expect(page.locator(".surface-3d-dialog")).toBeVisible();

  const after = await cameraEye(page);
  const moved = Math.hypot(after.x - before.x, after.y - before.y, after.z - before.z);
  expect(moved).toBeGreaterThan(0.1);
  await page.screenshot({ path: testInfo.outputPath("surface3d-rotated.png") });

  // The floor slider redraws without resetting the rotation.
  await page.locator(".surface-3d-floor input").fill("-30");
  await expect(page.locator(".surface-3d-floor-value")).toHaveText("-30 dB");
  await page.waitForTimeout(300);
  const afterFloor = await cameraEye(page);
  expect(Math.hypot(afterFloor.x - after.x, afterFloor.y - after.y)).toBeLessThan(0.01);

  // Many redraws must not use up WebGL contexts (browsers drop the oldest).
  const slider = page.locator(".surface-3d-floor input");
  await slider.focus();
  for (let i = 0; i < 25; i++) await page.keyboard.press(i % 2 ? "ArrowRight" : "ArrowLeft");
  await page.waitForTimeout(500);
  expect(webglWarnings).toEqual([]);
  expect(await cameraEye(page)).toBeTruthy();

  // Reset appears once the floor is changed, and puts the starting value back.
  const reset = page.locator(".surface-3d-controls button", { hasText: "Reset" });
  await expect(reset).toBeVisible();
  await reset.click();
  await expect(reset).toHaveCount(0);

  // Hover reports the cell under the pointer: its time in the recording is the
  // selection start plus x, and its level matches the drawn height.
  const start = parseFloat((await page.locator(".surface-3d-range").textContent())!);
  const floor = parseFloat((await page.locator(".surface-3d-floor-value").textContent())!);
  const points = await page.evaluate(async () => {
    const plot = document.querySelector(".surface-3d-plot") as HTMLElement & {
      on(
        ev: string,
        f: (d: { points: { x: number; z: number; customdata: [number, string, string] }[] }) => void,
      ): void;
    };
    const got: { x: number; z: number; customdata: [number, string, string] }[] = [];
    plot.on("plotly_hover", (d) => got.push(d.points[0]));
    const r = plot.getBoundingClientRect();
    for (let k = 0; k < 30; k++) {
      const x = r.left + r.width * (0.3 + k * 0.015);
      const y = r.top + r.height * 0.6;
      const t = document.elementFromPoint(x, y)!;
      t.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, clientX: x, clientY: y, view: window }));
      await new Promise((res) => setTimeout(res, 120));
    }
    return got.map((p) => ({ x: p.x, z: p.z, customdata: p.customdata }));
  });
  expect(points.length).toBeGreaterThan(1);

  // The time axis starts at the selection start, as the header shows it, then
  // counts up from it ("+200 ms").
  const ticks = await page.evaluate(
    () =>
      (document.querySelector(".surface-3d-plot") as unknown as {
        layout: { scene: { xaxis: { ticktext: string[] } } };
      }).layout.scene.xaxis.ticktext,
  );
  expect(ticks[0]).toBe(`${start.toFixed(3)}s`);
  for (const t of ticks.slice(1)) expect(t).toMatch(/^\+\d+(\.\d+)? m?s$/);
  for (const p of points) {
    // The header rounds the start to 1 ms; a wrong cell is off by far more.
    expect(parseFloat(p.customdata[1])).toBeCloseTo(start + p.x, 2);
    expect(p.customdata[2]).toBe(
      p.x < 1 ? `+${(p.x * 1000).toFixed(1)} ms` : `+${Math.round(p.x * 1000) / 1000} s`,
    );
    expect(Math.max(p.customdata[0], floor)).toBeCloseTo(p.z, 3);
  }

  // A two-finger pinch zooms: spreading the fingers to 3 times their spacing
  // brings the camera to a third of its distance, looking the same way.
  // Real multi-touch through the DevTools protocol (Playwright has no API for
  // it). This is Chromium's touch handling, not the Android WebView's.
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Emulation.setTouchEmulationEnabled", { enabled: true, maxTouchPoints: 5 });
  const eye0 = await eyeFromCenter(page);
  const pinchAt = (half: number) => [
    { x: cx - half, y: cy, id: 1 },
    { x: cx + half, y: cy, id: 2 },
  ];
  await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: pinchAt(40) });
  for (let i = 1; i <= 10; i++) {
    await cdp.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: pinchAt(40 + i * 8) });
    await page.waitForTimeout(30);
  }
  await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await page.waitForTimeout(500);
  const eye1 = await eyeFromCenter(page);
  const len = (e: Eye) => Math.hypot(e.x, e.y, e.z);
  expect(len(eye1) / len(eye0)).toBeCloseTo(1 / 3, 1);
  const cos = (eye0.x * eye1.x + eye0.y * eye1.y + eye0.z * eye1.z) / (len(eye0) * len(eye1));
  expect(cos).toBeGreaterThan(0.999);
  await page.screenshot({ path: testInfo.outputPath("surface3d-pinched.png") });

  await page.keyboard.press("Escape");
  await expect(page.locator(".surface-3d-dialog")).toHaveCount(0);
});
