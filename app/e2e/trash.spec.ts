// SPDX-License-Identifier: GPL-3.0-or-later
// K-8.7 flow: Move to Trash from Browse (the dry run in the shared plan dialog), then Undo from
// the toast; and the typed consent on a drive without a Trash.
import { expect, files, goTo, openApp, test, toast } from "./support/app";
import { checkA11y } from "./support/axe";

const TRASH = /Trash|Recycle Bin/;

test("Move to Trash from Browse, then Undo in the toast", async ({ page }) => {
  await openApp(page, "home");
  await goTo(page, "Browse");
  const list = page.getByRole("listbox", { name: "Files" });
  await list.getByRole("option", { name: /^Zoom_6\.2\.1\.dmg/ }).click();
  await checkA11y(page, "browse");
  await page.getByRole("button", { name: /^Move to (Trash|Recycle Bin)/ }).click();

  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("heading")).toHaveText(/^Move 1 file to the (Trash|Recycle Bin)\?$/);
  await expect(dialog).toContainText("1 file, 120 MB. Nothing changes until you confirm.");
  await checkA11y(page, "trash: dry run");
  await dialog.getByRole("button", { name: /^Move 1 file to the/ }).click();

  await expect(dialog).toBeHidden();
  await expect(toast(page)).toContainText(/Moved 1 file to the (Trash|Recycle Bin)\./);
  await expect(list.getByRole("option", { name: /^Zoom/ })).toHaveCount(0);
  expect(await files(page)).toContain("trash/Zoom_6.2.1.dmg");
  await checkA11y(page, "trash: toast");

  await toast(page).getByRole("button", { name: "Undo" }).click();
  await expect(toast(page)).toContainText("Put back 1 file.");
  await expect(list.getByRole("option", { name: /^Zoom/ })).toBeVisible();
  expect(await files(page)).toContain("downloads/Zoom_6.2.1.dmg");
  expect(await files(page)).not.toContain("trash/Zoom_6.2.1.dmg");
});

test("a drive without a Trash: nothing is deleted until the user types the phrase", async ({ page }) => {
  await openApp(page, "no-trash");
  await goTo(page, "Browse");
  const list = page.getByRole("listbox", { name: "Files" });
  await list.getByRole("option", { name: /^invoice/ }).click();
  await list.press("Delete");

  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText(/1 file is on a drive without a (Trash|Recycle Bin) and stays/);
  await dialog.getByRole("button", { name: "Continue" }).click();

  const consent = page.getByRole("alertdialog");
  await expect(consent.getByRole("heading")).toHaveText(TRASH);
  await expect(consent.getByRole("button", { name: "Keep files" })).toBeFocused();
  await checkA11y(page, "trash: no-Trash consent");
  const remove = consent.getByRole("button", { name: "Delete 1 file permanently" });
  await expect(remove).toBeDisabled();
  await consent.getByRole("textbox").fill("delete 2");
  await expect(remove).toBeDisabled();
  await consent.getByRole("textbox").fill("Delete 1");
  await remove.click();

  await expect(toast(page)).toContainText("Undo");
  const now = await files(page);
  expect(now).not.toContain("downloads/invoice-2026-11.pdf");
  expect(now).not.toContain("trash/invoice-2026-11.pdf");
  // Deleted for good: Undo can't bring it back, and says so.
  await toast(page).getByRole("button", { name: "Undo" }).click();
  await expect(toast(page)).toContainText("Put back 0 files. 1 couldn't be put back.");
});
