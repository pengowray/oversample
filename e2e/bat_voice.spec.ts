import { test, expect, type Page } from "@playwright/test";

/**
 * "Synthetic recording": the bat voice synthesizer (js/bat-voice-worker.js)
 * makes a recording, which opens as a file.
 */

async function openDialog(page: Page) {
  await page.getByRole("button", { name: "Synthetic recording" }).click();
  const dialog = page.locator(".bat-voice-dialog");
  await expect(dialog).toBeVisible();
  // the species list comes from the worker
  await expect(dialog.locator("#bat-voice-species option")).not.toHaveCount(0, { timeout: 30_000 });
  return dialog;
}

test("bat voice: a synthetic recording opens as a file", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/");
  await expect(page.locator(".app").first()).toBeVisible({ timeout: 30_000 });

  let dialog = await openDialog(page);
  expect(await dialog.locator("#bat-voice-species option").count()).toBeGreaterThanOrEqual(30);
  await dialog.locator("#bat-voice-species").selectOption("myotis-daubentonii");
  await expect(dialog.locator("#bat-voice-phrase option")).toHaveText([
    "Search flight",
    "Approach and feeding buzz",
    "Growls",
  ]);
  // Under the sequence: what is measured, with the sources in its tooltip.
  const basis = dialog.locator(".bat-voice-basis");
  await expect(basis).toHaveText(
    /^Measured in this species: peak frequency, bandwidth, call length, call shape\. Estimated:/,
  );
  await expect(basis).toHaveAttribute("title", /Castro et al\. 2024/);
  await dialog.locator("#bat-voice-phrase").selectOption("Growls");
  await expect(basis).toContainText("Same growl for every species");
  await dialog.locator("#bat-voice-phrase").selectOption("Search flight");
  await expect(dialog.locator("label[for=bat-voice-flight]")).toHaveText("Movement");
  // The status line shows what will be made.
  await expect(dialog.locator(".bat-voice-plan")).toHaveText("0.41 s recording · 5 calls · 1 m from the microphone");

  // Closing the dialog while it renders ends the render: no file opens.
  await dialog.locator("#bat-voice-phrase").selectOption("Approach and feeding buzz");
  await dialog.getByRole("button", { name: "Make recording" }).click();
  await expect(dialog.getByRole("status")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await page.waitForTimeout(3000);
  await expect(page.locator(".file-item", { hasText: "_synthetic.wav" })).toHaveCount(0);

  // The dialog opens with the species and phrase chosen last.
  dialog = await openDialog(page);
  await expect(dialog.locator("#bat-voice-species")).toHaveValue("myotis-daubentonii");
  await expect(dialog.locator("#bat-voice-phrase")).toHaveValue("Approach and feeding buzz");
  await dialog.locator("#bat-voice-phrase").selectOption("Search flight");
  await dialog.getByRole("button", { name: "Make recording" }).click();
  await expect(dialog).toBeHidden({ timeout: 30_000 });
  await expect(
    page.locator(".file-item", { hasText: "myotis-daubentonii_search-flight_1m_synthetic.wav" }),
  ).toBeVisible({ timeout: 30_000 });

  // Making the same recording again selects the open one.
  dialog = await openDialog(page);
  await dialog.getByRole("button", { name: "Make recording" }).click();
  await expect(dialog).toBeHidden({ timeout: 30_000 });
  await expect(page.locator(".file-item", { hasText: "_synthetic.wav" })).toHaveCount(1);

  // A flight past the microphone, with echoes. The distance is the closest one, and it is kept in range.
  dialog = await openDialog(page);
  await dialog.locator("#bat-voice-flight").selectOption("pass");
  await expect(dialog.locator("label[for=bat-voice-distance]")).toHaveText("Closest distance");
  await dialog.locator("#bat-voice-distance").fill("5000");
  await dialog.locator("#bat-voice-distance").press("Enter");
  await expect(dialog.locator("#bat-voice-distance")).toHaveValue("50");
  await expect(dialog.locator(".bat-voice-plan")).toContainText("from the microphone");
  await dialog.locator("#bat-voice-distance").fill("3");
  await dialog.locator("#bat-voice-distance").press("Enter");
  await expect(dialog.locator(".bat-voice-plan")).toContainText("3 to ");
  await dialog.locator("#bat-voice-echo").selectOption("water");
  // A chase has its own distances.
  await dialog.locator("#bat-voice-flight").selectOption("chase");
  await expect(dialog.locator(".bat-voice-muted")).toHaveText("Changes during the chase");
  await dialog.locator("#bat-voice-flight").selectOption("pass");
  await dialog.getByRole("button", { name: "Make recording" }).click();
  await expect(dialog).toBeHidden({ timeout: 60_000 });
  await expect(
    page.locator(".file-item", { hasText: "myotis-daubentonii_search-flight_flies-past_3m_over-water_synthetic.wav" }),
  ).toBeVisible({ timeout: 30_000 });

  // Kitti's hog-nosed bat has no feeding buzz: its first phrase is chosen instead.
  dialog = await openDialog(page);
  await dialog.locator("#bat-voice-phrase").selectOption("Approach and feeding buzz");
  await dialog.locator("#bat-voice-species").selectOption("craseonycteris-thonglongyai");
  await expect(dialog.locator("#bat-voice-phrase")).toHaveValue("Search flight");
  // A hypothetical phrase says what it is based on.
  await expect(dialog.locator(".bat-voice-note")).toHaveCount(0);
  await dialog.locator("#bat-voice-species").selectOption("otomops-martiensseni");
  await dialog.locator("#bat-voice-phrase").selectOption("Hypothetical feeding buzz");
  await expect(dialog.locator(".bat-voice-note")).toContainText("Fenton et al. (2004)");
  await page.keyboard.press("Escape");

  expect(errors).toEqual([]);
});
