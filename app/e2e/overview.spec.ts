// SPDX-License-Identifier: GPL-3.0-or-later
// K-5.6 Overview with K-5.9 stats: what can go, what was saved, the Trash and the latest History,
// and the way from a detector card into Cleanup on its chip.
import { expect, openApp, test } from "./support/app";
import { checkA11y } from "./support/axe";

test("Overview: the kipple meter, space saved, the Trash reminder and recent History", async ({ page }) => {
  // A tidy moved 2 screenshots, then a cleanup trashed the 120 MB Zoom installer.
  await openApp(page, "history");
  await expect(page.getByRole("heading", { level: 1, name: "Overview" })).toBeVisible();
  await expect(page.getByText(/^Good (morning|afternoon|evening)\. Here's your kipple\.$/)).toBeVisible();
  await expect(page.getByRole("img", { name: /of kipple, of .* scanned$/ })).toBeVisible();

  await expect(page.getByRole("heading", { name: /^Space saved since / })).toBeVisible();
  await expect(page.getByText("120 MB", { exact: true })).toBeVisible();
  await expect(page.getByText("3 files tidied")).toBeVisible();
  await expect(page.getByTestId("sparkline")).toBeVisible();
  await expect(page.getByText(/^120 MB is now in your (Trash|Recycle Bin)$/)).toBeVisible();

  const history = page.getByRole("heading", { name: "History" }).locator("xpath=ancestor::section[1]");
  await expect(history.getByRole("listitem")).toHaveCount(2);
  await expect(history.getByRole("listitem").first()).toContainText(/Moved 1 file to the (Trash|Recycle Bin)/);
  await checkA11y(page, "overview: with stats");

  // The forecast, and the safe clean-up through the dry run; nothing left to free up after it.
  const outlook = page.getByRole("region", { name: "At this pace your disk is full in about 6 weeks" });
  await expect(outlook.getByText(/Docker grew most: \+11 GB since/)).toBeVisible();
  await outlook.getByRole("button", { name: "Free up about 24 GB…" }).click();
  await page.getByRole("dialog", { name: /^Clean up npm and JetBrains IDEs/ }).getByRole("button", { name: /^Move to the/ }).click();
  await expect(outlook.getByRole("button", { name: /^Free up/ })).toHaveCount(0);
  // One click keeps Kipple measuring with its window closed; then there is nothing left to offer.
  await outlook.getByRole("button", { name: /^Keep watching in the (menu bar|system tray)$/ }).click();
  await expect(outlook.getByRole("button")).toHaveCount(0);

  const cards = page.getByRole("region", { name: "What Kipple found" });
  const first = cards.getByRole("button").first();
  const name = (await first.locator("b").first().textContent())!;
  await first.click();
  await expect(page.getByRole("heading", { level: 1, name: "Cleanup" })).toBeVisible();
  await expect(
    page.getByRole("group", { name: "Kinds of clutter" }).getByRole("button", { name: new RegExp(`^${name}`) }),
  ).toHaveAttribute("aria-pressed", "true");
});
