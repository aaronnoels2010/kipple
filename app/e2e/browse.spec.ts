// SPDX-License-Identifier: GPL-3.0-or-later
import { called, expect, goTo, openApp, test } from "./support/app";
import { checkA11y } from "./support/axe";

test("Browse: a folder opens in Kipple, and the path leads back", async ({ page }) => {
  await openApp(page, "history");
  await goTo(page, "Browse");
  const list = page.getByRole("listbox", { name: "Files" });
  await list.getByRole("option", { name: /^Screenshots/ }).dblclick();

  const path = page.getByRole("navigation", { name: "Folder path" });
  await expect(path).toContainText("Screenshots");
  await expect(list.getByRole("option")).toHaveCount(2);
  await expect(list.getByRole("option").first()).toContainText("Screenshot 2026");
  expect(await called(page, "items_open")).toEqual([]);
  await checkA11y(page, "browse: in a folder");
  if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT });

  await path.getByRole("button", { name: "Back to the folder above" }).click();
  await expect(path).toHaveCount(0);
  await expect(list).toBeFocused();
  await expect(list.getByRole("option", { name: /^Screenshots/ })).toHaveAttribute("aria-selected", "true");
});
