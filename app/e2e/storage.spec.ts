// SPDX-License-Identifier: GPL-3.0-or-later
// The storage map: how full the disk is, into a Location and a folder and back, and from a big
// file to the Trash through the dry run.
import { expect, files, goTo, openApp, test } from "./support/app";
import { checkA11y } from "./support/axe";

test("storage: from all locations into a folder, and a big file to the Trash", async ({ page }) => {
  await openApp(page, "history");
  await goTo(page, "Storage");
  await expect(page.getByText("120 GB free of 500 GB")).toBeVisible();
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
