import type { Page } from "@playwright/test";

// Imitates what Safari does with the locks of a page that the user leaves and comes back
// to with Back.

/** The page acts as in Safari: when the user leaves it, its locks are released and
 * their promises rejected, and it goes on when they come back. */
export async function canBeLeft(page: Page) {
  await page.addInitScript(() => {
    const request = LockManager.prototype.request as any;
    const w = window as any;
    let releases: (() => void)[] = [];
    let away: Promise<void> | null = null;
    let back = () => {};
    w.__leave = () => {
      away = new Promise((is) => (back = is));
      releases.splice(0).forEach((release) => release());
    };
    w.__come_back = () => {
      away = null;
      back();
    };
    LockManager.prototype.request = async function (this: LockManager, name: string, how: any, does?: any) {
      if (typeof how === "function") [how, does] = [{}, how];
      while (away) await away;
      return request.call(this, name, how, (lock: Lock | null) => {
        const released = new Promise((_, reject) =>
          releases.push(() => reject(new DOMException("page left", "AbortError"))),
        );
        released.catch(() => {});
        return Promise.race([does(lock), released]);
      });
    } as any;
  });
}
export const leaves = (page: Page) => page.evaluate(() => (window as any).__leave());
export const comesBack = (page: Page) => page.evaluate(() => (window as any).__come_back());

/** The locks that this browser's pages have on folders of recordings. */
export const heldLocks = (page: Page) =>
  page.evaluate(async () =>
    (await navigator.locks.query()).held!.map((lock) => lock.name!).filter((name) => name.startsWith("oversample-audio-")),
  );
