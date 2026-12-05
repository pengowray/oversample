import { expect, type Page } from "@playwright/test";

/** Text of every saved annotation file. */
const savedTexts = (page: Page): Promise<string[]> =>
  page.evaluate(async () => {
    const out: string[] = [];
    let dir: FileSystemDirectoryHandle;
    try {
      dir = await (await navigator.storage.getDirectory()).getDirectoryHandle("oversample-annotations");
    } catch {
      return out;
    }
    const entries = (dir as unknown as { entries: () => AsyncIterable<[string, FileSystemFileHandle]> }).entries();
    for await (const [, handle] of entries) {
      try {
        out.push(await (await handle.getFile()).text());
      } catch {}
    }
    return out;
  });

/** The whole-file peak in the saved annotation file of `name`, if any. */
export async function savedFullPeak(page: Page, name: string): Promise<number | null> {
  const text = (await savedTexts(page)).find((t) => t.includes(name));
  const m = text?.match(/peak_db_full: ([0-9.eE+-]+)/);
  return m ? Number(m[1]) : null;
}

/** Replaces the whole-file peak in the saved annotation file of `name`. */
export const setSavedFullPeak = (page: Page, name: string, value: number) =>
  page.evaluate(
    async ([name, value]) => {
      const dir = await (await navigator.storage.getDirectory()).getDirectoryHandle("oversample-annotations");
      const entries = (dir as unknown as { entries: () => AsyncIterable<[string, FileSystemFileHandle]> }).entries();
      for await (const [, handle] of entries) {
        const text = await (await handle.getFile()).text();
        if (!text.includes(name as string)) continue;
        const w = await handle.createWritable();
        await w.write(text.replace(/peak_db_full: [0-9.eE+-]+/, `peak_db_full: ${value}`));
        await w.close();
      }
    },
    [name, value] as const,
  );

/** Annotations of the current file. */
export const annotationCount = (page: Page): Promise<number> =>
  page.evaluate(
    () => (window as unknown as { __oversample_test: () => { regions: unknown[] } }).__oversample_test().regions.length,
  );

/** Draws a selection near the start of the view and makes it an annotation. */
export async function annotate(page: Page) {
  await page.locator(".tool-combo-btn").click();
  await page.locator(".layer-panel button", { hasText: "Selection" }).click();
  const box = (await page.locator(".main-view .chart-stage > canvas").boundingBox())!;
  await page.mouse.move(box.x + box.width * 0.2, box.y + box.height * 0.3);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.4, box.y + box.height * 0.6, { steps: 5 });
  await page.mouse.up();
  await page.locator('.canvas-overflow-btn[title="Selection options"]').click();
  await page.locator(".canvas-overflow-item", { hasText: "Annotate Region" }).click();
  await expect(page.locator(".annotation-inline-label-editor")).toBeVisible();
  await page.keyboard.press("Enter");
  await expect.poll(() => annotationCount(page)).toBe(1);
}
