// SPDX-License-Identifier: GPL-3.0-or-later
// K-8.7 flow: scan → review → trash → undo. The scan is the first one, from onboarding; the review
// is Cleanup (K-5.7).
import type { Page } from "@playwright/test";

import { called, expect, files, goTo, openApp, test, toast } from "./support/app";
import { checkA11y } from "./support/axe";

/** Onboarding up to the end of the first scan, with Downloads, Desktop and Pictures. */
async function firstScan(page: Page) {
  await openApp(page, "fresh", { holdScans: true });
  await expect(page.getByRole("heading", { level: 1, name: "Fight the kipple." })).toBeVisible();
  await checkA11y(page, "onboarding: welcome");
  await page.getByRole("button", { name: "Get started" }).click();

  await expect(page.getByRole("heading", { level: 1, name: "Which folders should Kipple look after?" })).toBeVisible();
  for (const folder of ["Documents", "Music", "Videos"]) await page.getByRole("checkbox", { name: folder }).uncheck();
  await checkA11y(page, "onboarding: locations");
  await page.getByRole("button", { name: "Continue" }).click();

  await expect(page.getByRole("heading", { level: 1, name: "A word about permissions" })).toBeVisible();
  const added = await called(page, "locations_add_default");
  expect(added.map((a) => a.folder).sort()).toEqual(["desktop", "downloads", "pictures"]);
  await checkA11y(page, "onboarding: permissions");
  await page.getByRole("button", { name: "Continue" }).click();

  // The scans run (the fake holds them): Continue waits for them.
  const step = page.getByRole("region", { name: /look/i });
  await expect(page.getByRole("button", { name: "Continue" })).toBeDisabled();
  await checkA11y(page, "onboarding: scanning");
  await page.evaluate(() => window.__kippleFake!.world.releaseScans());
  await expect(page.getByRole("heading", { level: 1, name: "First look done" })).toBeVisible();
  await expect(step).toContainText("Kipple went through 13 items.");
  await page.getByRole("button", { name: "Continue" }).click();

  await expect(page.getByRole("heading", { level: 1, name: "Your first quick wins" })).toBeVisible();
  await expect(page.getByText("Kipple now knows 13 items in 3 folders.")).toBeVisible();
  await checkA11y(page, "onboarding: quick wins");
}

test("the first scan: pick folders, watch them being scanned, then browse what was found", async ({ page }) => {
  await firstScan(page);
  await page.getByRole("button", { name: "Go to Overview" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Overview" })).toBeVisible();
  await checkA11y(page, "overview");
  await goTo(page, "Browse");
  await expect(page.getByRole("listbox", { name: "Files" }).getByRole("option")).toHaveCount(13);
  // Onboarding is saved as done: a restart opens the app.
  expect((await called(page, "settings_set")).at(-1)).toMatchObject({ patch: { onboarding: "done" } });
});

test("scan → review in Cleanup → move to Trash → undo", async ({ page }) => {
  await firstScan(page);
  await page.getByRole("button", { name: "Review cleanup" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Cleanup" })).toBeVisible();

  const chips = page.getByRole("group", { name: "Kinds of clutter" });
  await expect(chips.getByRole("button", { name: /^All suggestions 5 · 127 MB/ })).toHaveAttribute("aria-pressed", "true");
  const list = page.getByRole("listbox", { name: "Suggestions" });
  // A row's name is what it shows, with hidden commas (browsers add a space before them).
  const zoom = list.getByRole("option", { name: /^Zoom_6\.2\.1\.dmg ?, Installer, 214 days old · the app appears to be installed ?, High confidence/ });
  await expect(zoom).toBeVisible();
  // Online only: shown, never selectable.
  await expect(list.getByRole("option", { name: /^Setup_Office\.exe ?, Online only ?,/ })).toHaveAttribute("aria-disabled", "true");
  await checkA11y(page, "cleanup");

  // A click makes a row current, Enter ticks it (K-5.7 keyboard).
  await zoom.click();
  await page.keyboard.press("Enter");
  await list.getByRole("option", { name: /^Screenshot 2026-12-01 at 10\.00\.00\.png ?,/ }).click();
  await page.keyboard.press("Enter");
  await expect(zoom).toHaveAttribute("aria-selected", "true");
  await expect(page.getByText("2 selected")).toBeVisible();
  await page.getByRole("button", { name: /^Move 2 to (Trash|Recycle Bin)$/ }).click();

  const dialog = page.getByRole("dialog", { name: /^Move to (Trash|Recycle Bin)$/ });
  await expect(dialog.getByRole("list", { name: "By kind of clutter" })).toContainText("Old installers");
  await expect(dialog.getByRole("list", { name: "By kind of clutter" })).toContainText("Old screenshots");
  await checkA11y(page, "cleanup: dry run");
  await dialog.getByRole("button", { name: /^Move 2 to (Trash|Recycle Bin)$/ }).click();

  await expect(page.getByText(/^2 files moved to the (Trash|Recycle Bin) \(122 MB\)$/)).toBeVisible();
  await expect(chips.getByRole("button", { name: /^All suggestions 3 · / })).toBeVisible();
  expect(await files(page)).toEqual(expect.arrayContaining(["trash/Zoom_6.2.1.dmg", "trash/Screenshot 2026-12-01 at 10.00.00.png"]));
  await checkA11y(page, "cleanup: Trash reminder");

  await toast(page).getByRole("button", { name: "Undo" }).click();
  await expect(toast(page)).toContainText("Put back 2 files.");
  await expect(chips.getByRole("button", { name: /^All suggestions 5 · 127 MB/ })).toBeVisible();
  await expect(list.getByRole("option", { name: /^Zoom_6\.2\.1\.dmg ?,/ })).toBeVisible();
  expect(await files(page)).toEqual(expect.arrayContaining(["downloads/Zoom_6.2.1.dmg", "desktop/Screenshot 2026-12-01 at 10.00.00.png"]));
});
