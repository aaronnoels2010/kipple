// SPDX-License-Identifier: GPL-3.0-or-later
// K-8.7: the duplicate resolver (K-5.8) on the Cleanup screen. Keep the other copy, trash the
// rest of the group, undo.
import { expect, files, goTo, openApp, test, toast } from "./support/app";
import { checkA11y } from "./support/axe";

test("duplicates: keep the other copy, move the rest to the Trash, then undo", async ({ page }) => {
  await openApp(page, "home");
  await goTo(page, "Cleanup");
  await page.getByRole("group", { name: "Kinds of clutter" }).getByRole("button", { name: /^Duplicates 1/ }).click();

  const groups = page.getByRole("list", { name: "Groups of duplicates" });
  const group = groups.getByRole("listitem", { name: "2 identical copies · 3 MB each" });
  // The oldest copy is kept: the one in Pictures.
  await expect(group.getByRole("button", { name: "Keep Holiday 1 (1).jpg" })).toBeVisible();
  await checkA11y(page, "cleanup: duplicate resolver");

  await group.getByRole("button", { name: "Keep Holiday 1 (1).jpg" }).click();
  await expect(group.getByRole("button", { name: "Keep Holiday 1.jpg" })).toBeVisible();
  expect((await page.evaluate(() => window.__kippleFake!.world.marks)).map((m) => m.kind)).toEqual(["pinned"]);

  await page.getByRole("checkbox", { name: "Select all groups shown" }).check();
  await page.getByRole("button", { name: /^Move 1 to (Trash|Recycle Bin)$/ }).click();
  const dialog = page.getByRole("dialog", { name: /^Move to (Trash|Recycle Bin)$/ });
  await expect(dialog.getByRole("list", { name: "By kind of clutter" })).toContainText("Duplicates");
  await dialog.getByRole("button", { name: /^Move 1 to (Trash|Recycle Bin)$/ }).click();

  await expect(toast(page)).toContainText(/Moved 1 file to the (Trash|Recycle Bin)\./);
  expect(await files(page)).toEqual(expect.arrayContaining(["trash/Holiday 1.jpg", "downloads/Holiday 1 (1).jpg"]));
  await toast(page).getByRole("button", { name: "Undo" }).click();
  await expect(toast(page)).toContainText("Put back 1 file.");
  expect(await files(page)).toContain("pictures/Holiday 1.jpg");
});
