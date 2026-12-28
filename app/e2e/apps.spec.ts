// SPDX-License-Identifier: GPL-3.0-or-later
// The Apps screen: sizes, unused apps, and what starts with the computer.
import { expect, goTo, openApp, test } from "./support/app";
import { checkA11y } from "./support/axe";

test("apps: the biggest first, the unused ones, and the startup apps", async ({ page }) => {
  await openApp(page, "home");
  await goTo(page, "Apps");
  const installed = page.getByRole("region", { name: "Installed apps" });
  await expect(installed.getByRole("listitem").first()).toContainText("Video Studio");
  await expect(installed.getByRole("listitem").first()).toContainText("6.2 GB");
  const busy = page.getByRole("region", { name: "What makes your computer busy now" });
  await expect(busy.getByRole("row").nth(1)).toContainText("Browser");
  await expect(busy.getByText(/^The memory is almost full/)).toBeVisible();
  await busy.getByRole("button", { name: "Processor" }).click();
  await expect(busy.getByRole("row").nth(1)).toContainText("Video Studio");
  await checkA11y(page, "apps");
  // The system's own programs have no button; an app that stays open is closed by force, asked twice.
  await expect(busy.getByRole("row", { name: /Desktop/ }).getByRole("button")).toHaveCount(0);
  await busy.getByRole("button", { name: "Close Browser…" }).click();
  await page.getByRole("dialog", { name: "Close Browser?" }).getByRole("button", { name: "Close", exact: true }).click();
  await expect(busy.getByText("Browser is closed.")).toBeVisible();
  await expect(busy.getByRole("row", { name: /Browser/ })).toHaveCount(0);
  await busy.getByRole("button", { name: "Close Video Studio…" }).click();
  await page.getByRole("dialog", { name: "Close Video Studio?" }).getByRole("button", { name: "Close", exact: true }).click();
  const still = page.getByRole("dialog", { name: "Video Studio is still open" });
  await checkA11y(page, "apps: still open");
  await still.getByRole("button", { name: "Force close" }).click();
  await expect(busy.getByText("Video Studio is closed.")).toBeVisible();
  await installed.getByRole("button", { name: "Not used lately" }).click();
  await expect(installed.getByRole("listitem")).toHaveCount(1);
  await expect(installed.getByRole("listitem")).toContainText("Old Game");
  await expect(page.getByRole("region", { name: "Starts with your computer" }).getByRole("listitem")).toHaveCount(2);
});
