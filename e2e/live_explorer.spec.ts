import { test, expect, type Page } from "@playwright/test";

/**
 * The Live explorer tab (live-explorer.js, src/components/live_explorer.rs):
 * its panels stay where they are while readings come in. The readings here
 * are made up and given straight to the chart code, so no model is needed.
 */

interface Reading {
  status: string;
  min: number;
  spectrum: { pts: number[][]; peaks: number[][]; rate: number } | null;
  top: [string, number][];
  map: { pts: unknown[][]; share: number[]; n: number } | null;
  times: number[];
  sim: number[][];
  dims: number[];
  emb: number[][];
}

const EMPTY: Reading = {
  status: "loading",
  min: 0.1,
  spectrum: null,
  top: [],
  map: null,
  times: [],
  sim: [],
  dims: [],
  emb: [],
};

/** A reading with `classes` rows, `n` readings into the session. */
function reading(classes: number, n: number): Reading {
  const times = Array.from({ length: n }, (_, i) => (i - n + 1) * 0.25);
  const dims = Array.from({ length: 48 }, (_, i) => i);
  return {
    status: "ready",
    min: 0.1,
    spectrum: {
      pts: Array.from({ length: 100 }, (_, i) => [i * 0.24, -60 + 20 * Math.sin(i / 9 + classes)]),
      peaks: [[3.4, -40]],
      rate: 48_000,
    },
    top: Array.from({ length: classes }, (_, i) => [`Species with a long name ${i}`, 0.9 / (i + 1)]),
    map: { pts: times.map((t, i) => [Math.sin(i), Math.cos(i), t, "Species", 0.5]), share: [0.4, 0.2], n: n * 37 },
    times,
    sim: times.flatMap((_, i) => times.map((_, j) => [i, j, i === j ? 1 : 0.6])),
    dims,
    emb: times.flatMap((_, i) => dims.map((d) => [i, d, Math.sin(i + d), 0.1])),
  };
}

/** Shows `r` and gives the top and height of every panel and chart. */
const show = (page: Page, r: Reading) =>
  page.evaluate(async (json) => {
    const el = document.querySelector<HTMLElement>(".live-exp-chart")!;
    const explorer = (window as any).oversampleLiveExplorer;
    await explorer.update(el, json);
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
    const top = el.getBoundingClientRect().top;
    return [...el.querySelectorAll(".live-exp-title, .live-exp-box, .live-exp-mapbar, canvas")]
      .filter((e) => e.tagName !== "CANVAS")
      .map((e) => {
        const b = e.getBoundingClientRect();
        return `${e.className}: ${(b.top - top).toFixed(1)} +${b.height.toFixed(1)}`;
      });
  }, JSON.stringify(r));

/** The bars of "Top classes now": how many, and how high one place is. */
const bars = (page: Page) =>
  page.evaluate(() => {
    const div = document.querySelector<HTMLElement>(".live-exp-box-top .live-exp-chart-area")!;
    const chart = (window as any).echarts.getInstanceByDom(div);
    const y = (i: number) => chart.convertToPixel({ yAxisIndex: 0 }, i);
    return { places: chart.getOption().yAxis[0].data.length, step: Math.round((y(1) - y(0)) * 10) / 10 };
  });

for (const size of [
  { width: 1280, height: 800 },
  { width: 375, height: 812 },
]) {
  test(`nothing moves when readings change, at ${size.width}x${size.height}`, async ({ page }, info) => {
    await page.setViewportSize(size);
    await page.goto("/");
    await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });
    await page.getByRole("button", { name: "Info" }).click();
    await page.locator(".right-sidebar .sidebar-tab-dropdown").click();
    await page.locator(".sidebar-tab-option", { hasText: /^Live explorer/ }).first().click();
    const chart = page.locator(".live-exp-chart");
    await expect(chart).toBeVisible();
    // The status row is above the charts, always as high as its longest text.
    const status = page.locator(".live-exp-status");
    await expect(page.getByRole("button", { name: /^Download BirdNET/ })).toBeInViewport({ ratio: 1 });
    expect((await status.boundingBox())!.height).toBe(40);
    const chartTop = async () => (await chart.boundingBox())!.y;
    const top = await chartTop();

    const empty = await show(page, EMPTY);
    expect(empty.length).toBe(11);
    await expect(page.locator(".live-exp-box-top .live-exp-empty")).toHaveText("Loading BirdNET…");
    for (const [classes, n] of [[1, 1], [2, 2], [10, 3], [4, 40], [0, 60], [7, 60]]) {
      expect(await show(page, reading(classes, n)), `${classes} classes, ${n} readings`).toEqual(empty);
      if (classes) expect(await bars(page)).toEqual({ places: 10, step: 17.6 });
    }
    expect(await show(page, EMPTY)).toEqual(empty);
    expect(await chartTop()).toBe(top);
    await show(page, reading(7, 60));
    // Last, because it scrolls the panel.
    await chart.screenshot({ path: info.outputPath("explorer.png") });
  });
}
