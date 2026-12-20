// SPDX-License-Identifier: GPL-3.0-or-later
// What every e2e test uses: open the app on a scenario of the fake, read what it was asked and
// what its world holds, and fail on a page error, a console error or a command the fake lacks.
import { expect, type Page, test as base } from "@playwright/test";

import type { FakeConfig } from "../fake/global";
import type { ScenarioName } from "../fake/scenarios";

export { expect };

export const test = base.extend<{ guard: void }>({
  guard: [
    async ({ page }, use) => {
      const errors: string[] = [];
      page.on("pageerror", (error) => errors.push(String(error)));
      page.on("console", (message) => {
        if (message.type() === "error") errors.push(message.text());
      });
      await use();
      expect(errors, "errors in the page").toEqual([]);
      const unhandled = await page.evaluate(() => window.__kippleFake?.unhandled ?? []).catch(() => []);
      expect(unhandled, "commands the e2e fake doesn't have").toEqual([]);
    },
    { auto: true },
  ],
});

/** Loads the app with the fake set to `scenario`. */
export async function openApp(page: Page, scenario: ScenarioName, config: Omit<FakeConfig, "scenario"> = {}) {
  await page.addInitScript((c: FakeConfig) => {
    window.__KIPPLE_E2E__ = c;
  }, { ...config, scenario });
  await page.goto("/");
}

/** The args of every call of an IPC command so far. */
export function called(page: Page, command: string): Promise<Record<string, unknown>[]> {
  return page.evaluate(
    (cmd) => window.__kippleFake!.calls.filter((c) => c.cmd === cmd).map((c) => c.args as Record<string, unknown>),
    command,
  );
}

/** Where each file is now, as "<location kind>/<folder>/<name>", sorted; the Trash as "trash/<name>". */
export function files(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const { world } = window.__kippleFake!;
    const kind = (id: number) => world.locations.find((l) => l.id === id)?.kind ?? "?";
    return [
      ...world.items.map((i) => [kind(i.locationId), i.dir, i.name].filter(Boolean).join("/")),
      ...world.trash.map((i) => `trash/${i.name}`),
    ].sort();
  });
}

/** Opens a section from the sidebar. */
export async function goTo(page: Page, section: string) {
  await page.getByRole("navigation", { name: "Sections" }).getByRole("button", { name: section, exact: true }).click();
  await expect(page.getByRole("heading", { level: 1, name: section })).toBeVisible();
}

/** The toast (an always-present polite live region at the bottom). */
export const toast = (page: Page) => page.locator("[role=status][aria-live=polite].fixed");
