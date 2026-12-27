import { expect, type Page } from "@playwright/test";

/** Kept sets, as they are in the saved annotations (src/kept/). */

export async function openTab(page: Page, name: string) {
  const tabs = page.locator(".sidebar-tab-dropdown").last();
  if (!(await tabs.isVisible())) await page.locator(".toolbar-sidebar-tab-right").click();
  if (!((await tabs.textContent()) ?? "").includes(name)) {
    await tabs.click();
    await page.locator(".sidebar-tab-option", { hasText: name }).dispatchEvent("mousedown");
  }
}

export const saved = (page: Page): Promise<string> =>
  page.evaluate(async () => {
    try {
      const dir = await (await navigator.storage.getDirectory()).getDirectoryHandle("oversample-annotations");
      const entries = (dir as unknown as { entries: () => AsyncIterable<[string, FileSystemFileHandle]> }).entries();
      for await (const [, h] of entries) return await (await h.getFile()).text();
    } catch {}
    return "";
  });

/** The saved annotations of the set `id`: label, times and band of each. */
export async function madeBy(page: Page, id: string): Promise<string[]> {
  return (await saved(page))
    .split("\ngenerated:")[0]
    .split(/\n- id: /)
    .slice(1)
    .filter((a) => a.includes(`auto=${id}`))
    .map((a) =>
      ["label", "time_start", "time_end", "freq_low", "freq_high"]
        .map((k) => a.match(new RegExp(`\\n {2}${k}: (.*)`))?.[1] ?? "")
        .join(" "),
    );
}

/** The saved record of the set `id`, without when it was made. */
export async function recordOf(page: Page, id: string): Promise<string> {
  const records = (await saved(page)).split("\ngenerated:")[1] ?? "";
  const mine = records.split(/\n- /).find((r) => r.includes(`id: ${id}\n`)) ?? "";
  return mine.replace(/.*(made_at|app_version):.*\n/g, "");
}

/** Presses Regenerate on the set `id`, and checks that it gives the same
 * annotations and record again. */
export async function regeneratesTheSame(page: Page, id: string) {
  const kept = await madeBy(page, id);
  const record = await recordOf(page, id);
  await openTab(page, "Annotations");
  const set = page.locator(`.kept-set[data-kept="${id}"]`);
  await set.locator(".kept-set-regenerate").click();
  await expect(page.getByText(/annotations? regenerated\./).first()).toBeVisible({ timeout: 60_000 });
  await expect(set.locator(".kept-set-progress")).toHaveCount(0);
  await page.waitForTimeout(700);
  expect(await madeBy(page, id)).toEqual(kept);
  expect(await recordOf(page, id)).toBe(record);
}
