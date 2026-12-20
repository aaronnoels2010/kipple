// SPDX-License-Identifier: GPL-3.0-or-later
// An axe-core check of what the page shows now, in both themes (K-8.7, strict since K-8.5): any
// WCAG 2.2 A/AA violation fails the test. Violations are also attached to the report and listed
// as annotations, so a failing run says what and where.
import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";

import { expect, test } from "./app";

/** WCAG 2.2 A and AA, the level DESIGN.md promises. */
const TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa", "best-practice"];

type Theme = "light" | "dark";

/** Sets `<html data-theme>` as the appearance store does, with transitions off so axe reads the
 * final colours, and returns the theme that was there. */
async function setTheme(page: Page, theme: Theme | null): Promise<Theme> {
  return page.evaluate((next) => {
    const root = document.documentElement;
    const before = (root.dataset.theme ?? "light") as Theme;
    let style = document.getElementById("axe-no-transitions");
    if (next) {
      if (!style) {
        style = document.createElement("style");
        style.id = "axe-no-transitions";
        style.textContent = "*, *::before, *::after { transition: none !important; animation: none !important; }";
        document.head.append(style);
      }
      root.dataset.theme = next;
    } else {
      style?.remove();
    }
    return before;
  }, theme);
}

async function analyze(page: Page) {
  const { violations } = await new AxeBuilder({ page }).withTags(TAGS).analyze();
  return violations;
}

/** Runs axe on the page in the light and the dark theme, then puts the page's theme back. */
export async function checkA11y(page: Page, screen: string) {
  const info = test.info();
  const original = await setTheme(page, "light");
  const summary: string[] = [];
  try {
    for (const theme of ["light", "dark"] as const) {
      await setTheme(page, theme);
      const violations = await analyze(page);
      await info.attach(`axe ${screen} (${theme})`, { body: JSON.stringify(violations, null, 2), contentType: "application/json" });
      for (const v of violations) {
        const line = `${theme}: ${v.id} (${v.impact}, ${v.nodes.length}×): ${v.help} at ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`;
        summary.push(line);
        info.annotations.push({ type: "axe", description: `${screen}: ${line}` });
      }
    }
  } finally {
    await setTheme(page, original);
    await setTheme(page, null);
  }
  if (summary.length > 0) console.log(`[axe] ${info.project.name} ${screen}: ${summary.join(" | ")}`);
  expect(summary, `axe violations on ${screen}`).toEqual([]);
}
