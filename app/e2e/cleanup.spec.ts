// SPDX-License-Identifier: GPL-3.0-or-later
// K-8.7: the duplicate resolver (K-5.8) on the Cleanup screen. Keep the other copy, trash the
// rest of the group, undo.
import { expect, files, goTo, openApp, test, toast } from "./support/app";
import { checkA11y } from "./support/axe";

test("duplicates: keep the other copy, move the rest to the Trash, then undo", async ({ page }) => {
  await openApp(page, "home");
  await goTo(page, "Cleanup");
  await page.getByRole("group", { name: "Kinds of clutter" }).getByRole("button", { name: /^Duplicates 1/ }).click();

  const groups = page.getByRole("grid", { name: "Groups of duplicates" });
  const group = groups.getByRole("row", { name: "2 identical copies · 3 MB each" });
  // The oldest copy is kept: the one in Pictures.
  await expect(group.getByRole("button", { name: "Keep this one: Holiday 1 (1).jpg" })).toBeVisible();
  await checkA11y(page, "cleanup: duplicate resolver");

  await group.getByRole("button", { name: "Keep this one: Holiday 1 (1).jpg" }).click();
  await expect(group.getByRole("button", { name: "Keep this one: Holiday 1.jpg" })).toBeVisible();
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

test("duplicates from the keyboard: one tab stop, arrows between copies, K keeps the focused copy", async ({ page }) => {
  await openApp(page, "home");
  await goTo(page, "Cleanup");
  await page.getByRole("group", { name: "Kinds of clutter" }).getByRole("button", { name: /^Duplicates 1/ }).click();
  const grid = page.getByRole("grid", { name: "Groups of duplicates" });
  const box = grid.getByRole("checkbox", { name: "Choose this group of 2 copies" });
  await expect(box).toHaveAttribute("tabindex", "0");
  await box.focus();
  await page.keyboard.press("End");
  await expect(grid.getByRole("gridcell", { name: /^Keep Holiday 1\.jpg/ })).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect(grid.getByRole("button", { name: "Keep this one: Holiday 1 (1).jpg" })).toBeFocused();
  await page.keyboard.press("k");
  await expect.poll(async () => (await page.evaluate(() => window.__kippleFake!.world.marks)).map((m) => m.kind)).toEqual(["pinned"]);
  // The focus stays on the same cell, now the kept copy.
  await expect(grid.getByRole("gridcell", { name: /^Keep Holiday 1 \(1\)\.jpg/ })).toBeFocused();
  await expect(grid.getByRole("button", { name: "Keep this one: Holiday 1.jpg" })).toBeVisible();
  await checkA11y(page, "cleanup: duplicate resolver from the keyboard");
});

test("Cleanup below 1100 px: the preview is an overlay that Space opens and Escape closes", async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 700 });
  await openApp(page, "home");
  await goTo(page, "Cleanup");
  const list = page.getByRole("listbox", { name: "Suggestions" });
  await list.focus();
  await page.keyboard.press("ArrowDown");
  await expect(page.getByRole("complementary", { name: "Suggestion details" })).toHaveCount(0);
  await page.keyboard.press("Space");
  const overlay = page.getByRole("dialog", { name: "Suggestion details" });
  await expect(overlay).toBeVisible();
  await expect(overlay.getByRole("button", { name: "Never suggest" })).toBeVisible();
  await checkA11y(page, "cleanup: preview overlay");
  await page.keyboard.press("Escape");
  await expect(overlay).toHaveCount(0);
  await expect(list).toBeFocused();
});
