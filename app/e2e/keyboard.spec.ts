// SPDX-License-Identifier: GPL-3.0-or-later
// K-8.5: keyboard-only walkthroughs. After the app opens, every step is a key press: Tab order,
// a visible focus ring on every stop, Escape closes dialogs and the focus goes back to what
// opened them, and nothing traps or loses the focus.
import type { Page } from "@playwright/test";

import { expect, files, openApp, test, toast } from "./support/app";
import { expectRing, expectTrapped, focusState, mod, noTransitions, pressTab, tabTo } from "./support/keyboard";

// No transitions: the ring is read at its final colour.
test.beforeEach(({ page }) => noTransitions(page));

const TRASH = /^Move 1 file to the (Trash|Recycle Bin)$/;

/** Opens a section from the sidebar with Tab and Enter. */
async function section(page: Page, name: string) {
  await tabTo(page, page.getByRole("navigation", { name: "Sections" }).getByRole("button", { name, exact: true }));
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible();
}

test("shell: Skip to content is the first stop, ? opens the shortcuts and Escape gives the focus back", async ({ page }) => {
  await openApp(page, "home");
  await pressTab(page);
  const skip = page.getByRole("button", { name: "Skip to content" });
  await expect(skip).toBeFocused();
  await expect(skip).toBeInViewport();
  await expectRing(page);
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { level: 1, name: "Overview" })).toBeFocused();

  await page.keyboard.press("?");
  const sheet = page.getByRole("dialog", { name: "Keyboard shortcuts" });
  await expect(sheet).toBeVisible();
  await expectTrapped(page, sheet, 3);
  await page.keyboard.press("Escape");
  await expect(sheet).toBeHidden();
  await expect(page.getByRole("heading", { level: 1, name: "Overview" })).toBeFocused();

  // Ctrl+2 (Cmd+2 on macOS) is Browse (DESIGN.md §11); the title takes the focus to be announced.
  await page.keyboard.press(`${mod(page)}+Digit2`);
  await expect(page.getByRole("heading", { level: 1, name: "Browse" })).toBeFocused();
});

test("Browse: Delete opens Move to Trash, Escape closes it back to the list; confirm, then Undo from the toast", async ({ page }) => {
  await openApp(page, "home");
  await section(page, "Browse");
  const list = page.getByRole("listbox", { name: "Files" });
  await tabTo(page, list);
  await page.keyboard.press("ArrowDown");
  await expect(list.getByRole("option", { selected: true })).toHaveCount(1);

  await page.keyboard.press("Delete");
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("button", { name: TRASH })).toBeFocused();
  await expectTrapped(page, dialog, 3);
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(list).toBeFocused();

  // From the button this time: the focus comes back to the button.
  const trash = page.getByRole("button", { name: /^Move to (Trash|Recycle Bin)/ });
  await tabTo(page, trash);
  await page.keyboard.press("Enter");
  await expect(dialog.getByRole("button", { name: TRASH })).toBeFocused();
  await pressTab(page, true);
  await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(dialog).toBeHidden();
  await expect(trash).toBeFocused();

  await page.keyboard.press("Enter");
  await expect(dialog.getByRole("button", { name: TRASH })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(dialog).toBeHidden();
  await expect(toast(page)).toContainText(/Moved 1 file to the (Trash|Recycle Bin)\./);
  // The Trash button went with the file: the focus goes back to the files.
  await expect(list).toBeFocused();

  await tabTo(page, toast(page).getByRole("button", { name: "Undo" }));
  await page.keyboard.press("Enter");
  await expect(toast(page)).toContainText("Put back 1 file.");
});

test("Browse: the no-Trash consent opens on Keep files and Escape cancels it", async ({ page }) => {
  await openApp(page, "no-trash");
  await section(page, "Browse");
  const list = page.getByRole("listbox", { name: "Files" });
  await tabTo(page, list);
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Delete");
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("button", { name: "Continue" })).toBeFocused();
  await page.keyboard.press("Enter");
  const consent = page.getByRole("alertdialog");
  await expect(consent.getByRole("button", { name: "Keep files" })).toBeFocused();
  await expectTrapped(page, consent, 4);
  await page.keyboard.press("Escape");
  await expect(consent).toBeHidden();
  await expect(list).toBeFocused();
  expect(await called(page)).toEqual([]);
});

/** Applied batches so far. */
const called = (page: Page) => page.evaluate(() => window.__kippleFake!.world.batches.map((b) => b.view.source));

test("Rename: from the search to the preview and Rename, by keyboard", async ({ page }) => {
  await openApp(page, "home");
  await section(page, "Browse");
  await tabTo(page, page.getByRole("region", { name: "Locations" }).getByRole("button", { name: /Pictures/ }));
  await page.keyboard.press("Enter");
  await page.keyboard.press(`${mod(page)}+KeyK`);
  await expect(page.getByRole("searchbox", { name: "Search files" })).toBeFocused();
  await page.keyboard.type("IMG_");
  await expect(page.getByRole("listbox", { name: "Files" }).getByRole("option")).toHaveCount(3);
  await tabTo(page, page.getByRole("button", { name: "Rename the 3 listed files…" }));
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { level: 1, name: "Rename" })).toBeFocused();

  const steps = page.getByRole("region", { name: "Rename steps" });
  const add = steps.getByRole("combobox", { name: "Add a step…" });
  await tabTo(page, add);
  // A native select: its list is the OS's; choosing from it is the same as selectOption.
  await add.selectOption({ label: "Find and replace" });
  await tabTo(page, steps.getByRole("textbox", { name: "Find" }));
  await page.keyboard.type("IMG_000");
  await pressTab(page);
  await expect(steps.getByRole("textbox", { name: "Replace with" })).toBeFocused();
  await page.keyboard.type("Holiday ");
  await expect(page.getByText("Rename 2, skip 1")).toBeVisible();

  await tabTo(page, page.getByRole("toolbar", { name: "Rename actions" }).getByRole("button", { name: "Rename" }));
  await page.keyboard.press("Enter");
  await expect(toast(page)).toContainText("Renamed 2 files.");
  expect((await focusState(page)).lost, "focus lost after the rename").toBe(false);
});

test("Tidy: the presets are one Tab stop with arrow keys, the tree has arrow keys, and Move keeps the focus", async ({ page }) => {
  await openApp(page, "home");
  await section(page, "Tidy");
  const folder = page.getByRole("combobox", { name: "Folder" });
  await tabTo(page, folder);
  await folder.selectOption({ label: "Desktop" });

  const presets = page.getByRole("radiogroup", { name: "Presets" });
  await tabTo(page, presets.getByRole("radio", { name: /^Sort by type/ }));
  await page.keyboard.press("ArrowRight");
  await expect(presets.getByRole("radio", { name: /^Archive by year and month/ })).toBeFocused();
  await expect(presets.getByRole("radio", { name: /^Archive by year and month/ })).toHaveAttribute("aria-checked", "true");
  await page.keyboard.press("ArrowLeft");
  const byType = presets.getByRole("radio", { name: /^Sort by type/ });
  await expect(byType).toHaveAttribute("aria-checked", "true");
  await expect(page.getByRole("status").filter({ hasText: "5 files move into 4 folders." })).toBeVisible();
  await expect(byType).toBeFocused();
  // One stop: Tab leaves the group.
  await pressTab(page);
  expect(await presets.evaluate((el) => el.contains(document.activeElement))).toBe(false);

  const tree = page.getByRole("tree", { name: "Result of the tidy" });
  await pressTab(page, true);
  await tabTo(page, tree.getByRole("treeitem").first());
  await page.keyboard.press("ArrowDown");
  await expectRing(page);
  expect(await tree.evaluate((el) => el.contains(document.activeElement))).toBe(true);

  await tabTo(page, page.getByRole("button", { name: "Move 5 files" }));
  await page.keyboard.press("Enter");
  await expect(toast(page)).toContainText("Tidied 5 files.");
  await expect(page.getByRole("button", { name: "Tidy again" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(byType).toBeFocused();
  expect((await files(page)).filter((f) => f.startsWith("desktop/Screenshots/"))).toHaveLength(2);
});

test("History: filters, Details and a per-file Undo, by keyboard", async ({ page }) => {
  await openApp(page, "history");
  await section(page, "History");
  const show = page.getByRole("group", { name: "Show" });
  await tabTo(page, show.getByRole("button", { name: "Tidy" }));
  await page.keyboard.press("Enter");
  await expect(show.getByRole("button", { name: "Tidy" })).toHaveAttribute("aria-pressed", "true");
  await expect(show.getByRole("button", { name: "Tidy" })).toBeFocused();

  const tidied = page.getByRole("listitem").filter({ hasText: /^Tidied 2 files/ });
  const details = tidied.getByRole("button", { name: "Details" });
  await tabTo(page, details);
  await page.keyboard.press("Enter");
  await expect(details).toHaveAttribute("aria-expanded", "true");
  const shot = page.getByRole("button", { name: "Undo Screenshot 2026-12-01 at 10.00.00.png" });
  await tabTo(page, shot);
  await page.keyboard.press("Enter");
  await expect(toast(page)).toContainText("Put back 1 file.");
  expect((await focusState(page)).lost, "focus lost after the Undo").toBe(false);
});

test("Settings: switches with Space, the theme with the arrows, and a dialog Escape closes back to its button", async ({ page }) => {
  await openApp(page, "home");
  await section(page, "Settings");
  const documents = page.getByRole("switch", { name: "Documents" });
  await tabTo(page, documents);
  await page.keyboard.press("Space");
  await expect(documents).toHaveAttribute("aria-checked", "true");

  const theme = page.getByRole("radiogroup", { name: "Theme" });
  await tabTo(page, theme.getByRole("radio", { name: "System" }));
  await page.keyboard.press("ArrowLeft");
  await expect(theme.getByRole("radio", { name: "Dark" })).toBeFocused();
  await expect(theme.getByRole("radio", { name: "Dark" })).toHaveAttribute("aria-checked", "true");
  await pressTab(page);
  expect(await theme.evaluate((el) => el.contains(document.activeElement)), "the theme is one Tab stop").toBe(false);

  const remove = page.getByRole("button", { name: "Remove all Kipple data…" });
  await tabTo(page, remove);
  await page.keyboard.press("Enter");
  const dialog = page.getByRole("dialog");
  await expect(dialog).toBeVisible();
  await expectTrapped(page, dialog, 3);
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(remove).toBeFocused();
});

test("Onboarding: each step's title takes the focus, and the whole setup works from the keyboard", async ({ page }) => {
  await openApp(page, "fresh");
  await expect(page.getByRole("heading", { level: 1, name: "Fight the kipple." })).toBeFocused();
  await tabTo(page, page.getByRole("button", { name: "Get started" }));
  await page.keyboard.press("Enter");

  await expect(page.getByRole("heading", { level: 1, name: "Which folders should Kipple look after?" })).toBeFocused();
  for (const name of ["Documents", "Music", "Videos"]) {
    await tabTo(page, page.getByRole("checkbox", { name }));
    await page.keyboard.press("Space");
    await expect(page.getByRole("checkbox", { name })).not.toBeChecked();
  }
  await tabTo(page, page.getByRole("button", { name: "Continue" }));
  await page.keyboard.press("Enter");

  await expect(page.getByRole("heading", { level: 1, name: "A word about permissions" })).toBeFocused();
  await tabTo(page, page.getByRole("button", { name: "Back" }));
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { level: 1, name: "Which folders should Kipple look after?" })).toBeFocused();
  await tabTo(page, page.getByRole("button", { name: "Continue" }));
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { level: 1, name: "A word about permissions" })).toBeFocused();
  await tabTo(page, page.getByRole("button", { name: "Continue" }));
  await page.keyboard.press("Enter");

  await expect(page.getByRole("heading", { level: 1, name: "First look done" })).toBeFocused({ timeout: 10_000 });
  await tabTo(page, page.getByRole("button", { name: "Continue" }));
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { level: 1, name: "Your first quick wins" })).toBeFocused();
});
