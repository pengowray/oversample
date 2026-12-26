import { type Page } from "@playwright/test";

// Closing a file with × in the file list (src/closing.rs).

/** Answers the question that × asks for a recording that is not saved. */
export const closeAndDelete = (page: Page) => page.getByRole("button", { name: "Close and delete" }).click();

/** The rows "Closed ..." with Undo. */
export const closed = (page: Page) => page.locator(".file-closed");

/** Undo in the row of a file with `name` in its name. */
export const undo = (page: Page, name = "") => closed(page).filter({ hasText: name }).getByRole("button");

/** Presses Undo, but not in the first 500 ms: that is the second click of a double-click on ×. */
export async function pressesUndo(page: Page, name = "") {
  await page.waitForTimeout(600);
  await undo(page, name).click();
}

/** How long Undo can bring back a file that is closed from now on. */
export const undoTime = (page: Page, ms: number) =>
  page.evaluate((ms) => (window as any).__oversample_set_undo_time(ms), ms);
