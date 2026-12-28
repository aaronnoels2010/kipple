// SPDX-License-Identifier: GPL-3.0-or-later
// K-8.5: what a screen reader navigates by. One banner, sidebar (with the Sections navigation) and
// main on every screen, one h1 that names it, headings that don't skip a level, and the toast as
// a polite live region that is there before anything is announced in it.
import type { Page } from "@playwright/test";

import { expect, goTo, openApp, test, toast } from "./support/app";

const SECTIONS = ["Overview", "Browse", "Cleanup", "Storage", "Apps", "Rename", "Tidy", "History", "Settings"];

/** The heading levels in document order. */
const levels = (page: Page) =>
  page.evaluate(() => [...document.querySelectorAll<HTMLElement>("h1, h2, h3, h4, h5, h6, [role=heading]")].filter((h) => h.checkVisibility?.() ?? true).map((h) => Number(h.getAttribute("aria-level") ?? h.tagName.slice(1))));

test("every screen has one banner, sidebar, navigation and main, one h1, and no skipped heading level", async ({ page }) => {
  await openApp(page, "home");
  for (const name of SECTIONS) {
    if (name !== "Overview") await goTo(page, name);
    await expect(page.getByRole("banner")).toHaveCount(1);
    // The sidebar; a screen may add a named one of its own (Cleanup's preview).
    await expect(page.getByRole("complementary").filter({ has: page.getByRole("navigation", { name: "Sections" }) })).toHaveCount(1);
    await expect(page.getByRole("navigation", { name: "Sections" })).toHaveCount(1);
    await expect(page.getByRole("main")).toHaveCount(1);
    await expect(page.getByRole("heading", { level: 1 })).toHaveText([name]);
    const found = await levels(page);
    const skips = found.filter((level, i) => i > 0 && level > found[i - 1]! + 1);
    expect(skips, `${name}: heading levels ${found.join(" ")}`).toEqual([]);
  }
});

test("onboarding is one main with the step's title as its only h1", async ({ page }) => {
  await openApp(page, "fresh");
  await expect(page.getByRole("main")).toHaveCount(1);
  await expect(page.getByRole("heading", { level: 1 })).toHaveText(["Fight the kipple."]);
  await page.getByRole("button", { name: "Get started" }).click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText(["Which folders should Kipple look after?"]);
  await expect(page.getByRole("region", { name: "Which folders should Kipple look after?" })).toBeVisible();
});

test("the toast is a polite live region, present and empty before it announces anything", async ({ page }) => {
  await openApp(page, "home");
  // A live region added together with its text isn't announced: it must be there first.
  await expect(toast(page)).toHaveCount(1);
  await expect(toast(page)).toBeEmpty();
  await expect(toast(page)).toHaveAttribute("role", "status");
  await expect(toast(page)).toHaveAttribute("aria-live", "polite");

  await goTo(page, "Browse");
  const list = page.getByRole("listbox", { name: "Files" });
  await list.getByRole("option", { name: /^Zoom_6\.2\.1\.dmg/ }).click();
  await list.press("Delete");
  await page.getByRole("dialog").getByRole("button", { name: /^Move 1 file to the/ }).click();
  await expect(toast(page)).toContainText(/Moved 1 file to the (Trash|Recycle Bin)\./);
  // Its buttons have names (the close button is an icon).
  await expect(toast(page).getByRole("button", { name: "Undo" })).toBeVisible();
  await expect(toast(page).getByRole("button", { name: "Dismiss" })).toBeVisible();
});
