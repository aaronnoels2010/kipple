// SPDX-License-Identifier: GPL-3.0-or-later
// K-8.7 flow: History, filtered by source, and Undo of a single file from a batch's details.
import { expect, files, goTo, openApp, test, toast } from "./support/app";
import { checkA11y } from "./support/axe";

test("History: filter by source, then undo one file of a batch", async ({ page }) => {
  await openApp(page, "history");
  await goTo(page, "History");
  const tidied = page.getByRole("listitem").filter({ hasText: /^Tidied 3 files/ });
  const trashed = page.getByRole("listitem").filter({ hasText: /^Moved 1 file to the/ });
  await expect(tidied).toBeVisible();
  await expect(trashed).toBeVisible();
  await expect(page.getByRole("heading", { level: 2, name: "Today" })).toBeVisible();

  const show = page.getByRole("group", { name: "Show" });
  await show.getByRole("button", { name: "Tidy" }).click();
  await expect(show.getByRole("button", { name: "Tidy" })).toHaveAttribute("aria-pressed", "true");
  await expect(trashed).toBeHidden();
  await expect(tidied).toBeVisible();

  await tidied.getByRole("button", { name: "Details" }).click();
  const shot = "Screenshot 2026-12-01 at 10.00.00.png";
  await checkA11y(page, "history: details");
  await page.getByRole("button", { name: `Undo ${shot}` }).click();
  await expect(toast(page)).toContainText("Put back 1 file.");
  const now = await files(page);
  expect(now).toContain(`desktop/${shot}`);
  expect(now).toContain("desktop/Screenshots/Screenshot 2026-12-02 at 16.30.12.png");
});
