// SPDX-License-Identifier: GPL-3.0-or-later
// The storage map: how full the disk is, into a Location and a folder and back, and from a big
// file to the Trash through the dry run.
import { expect, files, goTo, openApp, test } from "./support/app";
import { checkA11y } from "./support/axe";

test("storage: from all locations into a folder, and a big file to the Trash", async ({ page }) => {
  await openApp(page, "history");
  await goTo(page, "Storage");
  await page.getByRole("button", { name: "Map of your folders" }).click();
  await expect(page.getByText("120 GB free of 500 GB")).toBeVisible();
  await expect(page.getByText(/^In your folders: /)).toBeVisible();
  await expect(page.getByRole("button", { name: /^Open (Trash|Recycle Bin)$/ })).toBeVisible();
  const map = page.getByTestId("treemap");
  await expect(map.getByText("Pictures")).toBeVisible();
  await checkA11y(page, "storage: all locations");

  // Into the Desktop from the map, then into its folder from the list.
  const path = page.getByRole("navigation", { name: "Where you are" });
  await map.getByText("Desktop").click();
  await expect(path.getByRole("button", { name: "Desktop" })).toHaveAttribute("aria-current", "location");
  await page.getByRole("button", { name: /^Screenshots 4 MB$/ }).click();
  await expect(path.getByRole("listitem")).toHaveCount(3);
  await expect(page.getByText(/^Screenshot 2026-12-01/).first()).toBeVisible();
  await checkA11y(page, "storage: a folder");

  await path.getByRole("button", { name: "All locations" }).click();
  await page.getByRole("button", { name: /^Pictures 12 MB$/ }).click();
  // A file opens its preview, and the focus comes back to it.
  const image = page.getByRole("button", { name: /^IMG_0002\.jpg 3 MB$/ });
  await image.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("dialog", { name: "IMG_0002.jpg" })).toBeVisible();
  await checkA11y(page, "storage: a preview");
  await page.keyboard.press("Escape");
  await expect(image).toBeFocused();

  await page.getByRole("button", { name: /^Move IMG_0001\.jpg to the/ }).click();
  await page.getByRole("dialog").getByRole("button", { name: /^Move 1 file to the/ }).click();
  await expect.poll(() => files(page)).toContain("trash/IMG_0001.jpg");
  await expect(page.getByRole("button", { name: /^Move IMG_0001\.jpg to the/ })).toHaveCount(0);
});

test("storage: several big files deleted for good, after the typed count", async ({ page }) => {
  await openApp(page, "history");
  await goTo(page, "Storage");
  await page.getByRole("button", { name: "Map of your folders" }).click();
  const biggest = page.getByRole("region", { name: "Biggest files" });
  await biggest.getByRole("checkbox", { name: "Select IMG_0001.jpg" }).check();
  await biggest.getByRole("checkbox", { name: "Select IMG_0002.jpg" }).check();
  await checkA11y(page, "storage: biggest files");
  await biggest.getByRole("button", { name: "Delete…" }).click();
  await page.getByRole("button", { name: "Delete permanently…" }).click();
  const dialog = page.getByRole("alertdialog", { name: "Delete these 2 items permanently?" });
  await expect(dialog.getByRole("button", { name: "Go back" })).toBeFocused();
  await checkA11y(page, "storage: delete permanently");
  await dialog.getByRole("textbox").fill("delete 2");
  await dialog.getByRole("button", { name: /permanently$/ }).click();
  await expect(page.getByText("Deleted 2 items permanently.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Undo", exact: true })).toHaveCount(0);
  await expect.poll(() => files(page)).not.toContain("trash/IMG_0001.jpg");
  await expect(biggest.getByText("IMG_0001.jpg")).toHaveCount(0);
});

test("storage: why the disk is full, and a cache cleaned up through the dry run", async ({ page }) => {
  await openApp(page, "history");
  await goTo(page, "Storage");
  // First what fills the whole disk, hidden folders too, and what Kipple can't see.
  const disk = page.getByRole("region", { name: "What fills your whole disk: 440 GB of 500 GB used" });
  await expect(disk.getByRole("listitem").first()).toContainText("Colima");
  await expect(disk.getByText(/other 218 GB/)).toBeVisible();
  const caches = page.getByRole("region", { name: /^Caches you can clean up: / });
  await expect(caches.getByText("Close Google Chrome first")).toBeVisible();
  await expect(caches.getByRole("button", { name: "Clean up Google Chrome…" })).toBeDisabled();
  // What Kipple doesn't know, and what only the app can clean up, is shown without a button.
  await expect(page.getByRole("region", { name: "Kipple doesn't know these" }).getByRole("button")).toHaveCount(0);
  await expect(page.getByRole("region", { name: "Clean these up in the app itself" }).getByText("Docker", { exact: true })).toBeVisible();
  await expect(page.getByText("+11 GB")).toBeVisible();
  await checkA11y(page, "storage: why");

  // Containers have no Trash: what goes is confirmed first, and what can hold data isn't offered.
  const containers = page.getByRole("region", { name: "Containers in Colima" });
  await expect(containers.getByRole("checkbox", { name: "1 volume with build output" })).not.toBeChecked();
  await expect(containers.getByText(/leaves 50 other unused volumes/)).toBeVisible();
  await containers.getByRole("button", { name: "Clean up 43.2 GB…" }).click();
  const confirm = page.getByRole("dialog", { name: "Clean up 43.2 GB in Colima?" });
  await checkA11y(page, "storage: clean up containers");
  await confirm.getByRole("button", { name: "Remove for good" }).click();
  await expect(page.getByText(/^About 43.2 GB removed from Colima/)).toBeVisible();

  await caches.getByRole("button", { name: "Clean up npm…" }).click();
  const dialog = page.getByRole("dialog", { name: "Clean up npm?" });
  await expect(dialog.getByRole("button", { name: /^Move to the/ })).toBeEnabled();
  await checkA11y(page, "storage: clean up a cache");
  await dialog.getByRole("button", { name: /^Move to the/ }).click();
  await expect(caches.getByRole("button", { name: "Clean up npm…" })).toHaveCount(0);
  await expect(caches.getByRole("button", { name: "Clean up JetBrains IDEs…" })).toBeVisible();
});
