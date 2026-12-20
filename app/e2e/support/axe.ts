// SPDX-License-Identifier: GPL-3.0-or-later
// An axe-core check of what the page shows now (K-8.7; K-8.5 builds on it). Violations are
// attached to the test and listed as annotations; they only fail the test with
// KIPPLE_AXE_STRICT=1 until the accessibility pass (K-8.5) has fixed them.
import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";

import { expect, test } from "./app";

/** WCAG 2.2 A and AA, the level DESIGN.md promises. */
const TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

export async function checkA11y(page: Page, screen: string) {
  const { violations } = await new AxeBuilder({ page }).withTags(TAGS).analyze();
  const info = test.info();
  const summary = violations.map(
    (v) => `${v.id} (${v.impact}, ${v.nodes.length}×): ${v.help} at ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`,
  );
  await info.attach(`axe ${screen}`, { body: JSON.stringify(violations, null, 2), contentType: "application/json" });
  for (const line of summary) info.annotations.push({ type: "axe", description: `${screen}: ${line}` });
  if (summary.length > 0) console.log(`[axe] ${info.project.name} ${screen}: ${summary.join(" | ")}`);
  if (process.env.KIPPLE_AXE_STRICT) expect(summary, `axe violations on ${screen}`).toEqual([]);
  return violations;
}
