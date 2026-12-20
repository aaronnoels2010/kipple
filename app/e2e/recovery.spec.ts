// SPDX-License-Identifier: GPL-3.0-or-later
// K-8.7 flow: recovery. A tidy a crash stopped halfway shows the banner on start; Roll back puts
// back what it did, Resume does the rest.
import { expect, files, goTo, openApp, test, toast } from "./support/app";
import { checkA11y } from "./support/axe";

test("an interrupted tidy: the banner says what happened, and Roll back puts it back", async ({ page }) => {
  await openApp(page, "interrupted");
  // 3 files (and 2 folders for them): the folder and 2 screenshots were done.
  await expect(page.getByText("Kipple was interrupted while tidying 3 files")).toBeVisible();
  await expect(page.getByText("2 are done, 1 is not.")).toBeVisible();
  await expect(page.getByText("Nothing was lost.")).toBeVisible();
  await checkA11y(page, "recovery banner");
  expect(await files(page)).toContain("desktop/Screenshots/Screenshot 2026-12-02 at 16.30.12.png");

  await page.getByRole("button", { name: "Roll back" }).click();
  await expect(toast(page)).toContainText("Put back 2 files.");
  await expect(page.getByText(/^Kipple was interrupted/)).toBeHidden();
  const desktop = (await files(page)).filter((f) => f.startsWith("desktop/"));
  expect(desktop).toEqual([
    "desktop/Screenshot 2026-12-01 at 10.00.00.png",
    "desktop/Screenshot 2026-12-02 at 16.30.12.png",
    "desktop/budget.xlsx",
    "desktop/notes.txt",
    "desktop/report.pdf",
  ]);

  // History keeps both: the batch, rolled back, and what put it back.
  await goTo(page, "History");
  await expect(page.getByRole("listitem").filter({ hasText: /^Put back 2 files/ })).toBeVisible();
});

test("an interrupted tidy: Resume does the rest", async ({ page }) => {
  await openApp(page, "interrupted");
  await page.getByRole("button", { name: "Resume" }).click();
  await expect(toast(page)).toContainText("Tidied 3 files.");
  await expect(page.getByText(/^Kipple was interrupted/)).toBeHidden();
  expect(await files(page)).toContain("desktop/Spreadsheets/budget.xlsx");
});
