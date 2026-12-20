// SPDX-License-Identifier: GPL-3.0-or-later
// K-8.7 flow: batch rename with a conflict. A new name that a file in the folder already has is
// flagged in the preview and left out; the others are renamed. (A file in the batch that keeps
// its name is a different clash, `duplicate_in_batch`: so the batch here is a search, "IMG_".)
import { expect, files, goTo, openApp, test, toast } from "./support/app";
import { checkA11y } from "./support/axe";

test("batch rename with a conflict: the clash is shown and skipped, the rest renamed", async ({ page }) => {
  await openApp(page, "home");
  await goTo(page, "Browse");
  await page.getByRole("region", { name: "Locations" }).getByRole("button", { name: /Pictures/ }).click();
  await page.getByRole("searchbox", { name: "Search files" }).fill("IMG_");
  await expect(page.getByRole("listbox", { name: "Files" }).getByRole("option")).toHaveCount(3);
  await page.getByRole("button", { name: "Rename the 3 listed files…" }).click();

  await expect(page.getByRole("heading", { level: 1, name: "Rename" })).toBeVisible();
  const steps = page.getByRole("region", { name: "Rename steps" });
  await steps.getByRole("combobox", { name: "Add a step…" }).selectOption({ label: "Find and replace" });
  await steps.getByRole("textbox", { name: "Find" }).fill("IMG_000");
  await steps.getByRole("textbox", { name: "Replace with" }).fill("Holiday ");

  const table = page.getByRole("table", { name: "New names" });
  const clash = table.getByRole("row", { name: /^IMG_0001\.jpg/ });
  await expect(clash).toContainText("Holiday 1.jpg");
  await expect(clash).toContainText("A file with this name is already in the folder.");
  await expect(table.getByRole("row", { name: /^IMG_0002\.jpg/ })).toContainText("Holiday 2.jpg");
  await expect(page.getByText("Rename 2, skip 1")).toBeVisible();
  await checkA11y(page, "rename: preview with a conflict");

  await page.getByRole("toolbar", { name: "Rename actions" }).getByRole("button", { name: "Rename" }).click();
  await expect(toast(page)).toContainText("Renamed 2 files.");
  expect((await files(page)).filter((f) => f.startsWith("pictures/"))).toEqual([
    "pictures/Holiday 1.jpg",
    "pictures/Holiday 2.jpg",
    "pictures/Holiday 3.jpg",
    "pictures/IMG_0001.jpg",
  ]);
});
