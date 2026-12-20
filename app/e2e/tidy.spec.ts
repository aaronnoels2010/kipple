// SPDX-License-Identifier: GPL-3.0-or-later
// K-8.7 flow: tidy a folder by type from the preview, then undo the whole batch from History.
import { expect, files, goTo, openApp, test, toast } from "./support/app";
import { checkA11y } from "./support/axe";

const DESKTOP = [
  "desktop/Screenshot 2026-12-01 at 10.00.00.png",
  "desktop/Screenshot 2026-12-02 at 16.30.12.png",
  "desktop/budget.xlsx",
  "desktop/notes.txt",
  "desktop/report.pdf",
];
const desktop = async (page: Parameters<typeof files>[0]) => (await files(page)).filter((f) => f.startsWith("desktop/"));

test("tidy the Desktop by type, then undo it from History", async ({ page }) => {
  await openApp(page, "home");
  await goTo(page, "Tidy");
  await page.getByRole("combobox", { name: "Folder" }).selectOption({ label: "Desktop" });
  await page.getByRole("radio", { name: /^Sort by type/ }).click();

  await expect(page.getByRole("status").filter({ hasText: "5 files move into 4 folders." })).toBeVisible();
  const tree = page.getByRole("tree", { name: "Result of the tidy" });
  await expect(tree.getByRole("treeitem", { name: /^Screenshots New 2 files/ })).toBeVisible();
  await expect(tree.getByRole("treeitem", { name: "budget.xlsx" })).toBeVisible();
  await checkA11y(page, "tidy: preview");
  expect(await desktop(page)).toEqual(DESKTOP);

  await page.getByRole("button", { name: "Move 5 files" }).click();
  // Counted by operation, like the backend's BatchReport: 5 moves and 4 new folders. (Reported
  // with K-8.7: the toast and History should count files.)
  await expect(toast(page)).toContainText("Tidied 9 files.");
  expect(await desktop(page)).toEqual([
    "desktop/Documents",
    "desktop/Documents/notes.txt",
    "desktop/PDFs",
    "desktop/PDFs/report.pdf",
    "desktop/Screenshots",
    "desktop/Screenshots/Screenshot 2026-12-01 at 10.00.00.png",
    "desktop/Screenshots/Screenshot 2026-12-02 at 16.30.12.png",
    "desktop/Spreadsheets",
    "desktop/Spreadsheets/budget.xlsx",
  ]);

  await goTo(page, "History");
  const batch = page.getByRole("listitem").filter({ hasText: "Tidied 9 files" });
  await expect(batch).toBeVisible();
  await checkA11y(page, "history");
  await batch.getByRole("button", { name: "Undo", exact: true }).click();
  await expect(toast(page)).toContainText("Put back 9 files.");
  expect(await desktop(page)).toEqual(DESKTOP);
});
