// SPDX-License-Identifier: GPL-3.0-or-later
import { createIntl } from "react-intl";
import { describe, expect, it } from "vitest";

import type { PlanView } from "../../bindings";
import { perDetector, reasonValues, selectionBytes, trashable } from "./model";
import { candidate, item } from "./testFixtures";

const plan = (skipped: number[]): PlanView => ({
  id: "p",
  kind: "cleanup",
  expires_at: 0,
  operations: [],
  issues: [],
  skipped: skipped.map((item_id) => ({ item_id, code: "item_missing" })),
  bytes: 0,
});

describe("cleanup model", () => {
  const a = candidate(item(1, "a.dmg", 100), "installer_old");
  const b = candidate(item(2, "b.png", 20), "screenshot_old");
  const c = candidate(item(3, "c.dmg", 50), "installer_old");
  const cloud = candidate(item(4, "cloud.zip", 900, { is_placeholder: true }), "archive_extracted");
  const selection = new Map([a, b, c, cloud].map((x) => [x.item.id, x]));

  it("trashes no placeholder and counts what the rest frees", () => {
    expect(trashable(selection)).toEqual([1, 2, 3]);
    expect(selectionBytes(selection)).toBe(170);
  });

  it("sums the plan per detector, in chip order, without what the plan left out", () => {
    expect(perDetector(selection, plan([]))).toEqual([
      { detector: "installer_old", count: 2, bytes: 150 },
      { detector: "screenshot_old", count: 1, bytes: 20 },
    ]);
    expect(perDetector(selection, plan([3]))).toEqual([
      { detector: "installer_old", count: 1, bytes: 100 },
      { detector: "screenshot_old", count: 1, bytes: 20 },
    ]);
  });

  it("gives every reason value, with the size formatted and a default for what is missing", () => {
    const intl = createIntl({ locale: "nl", messages: {} });
    expect(reasonValues(intl, { age_days: 400, size: 1_500_000_000, target: "windows" })).toEqual({
      age_days: 400,
      idle_days: 0,
      copies: 0,
      size: "1,5 GB",
      target: "windows",
    });
    expect(reasonValues(intl, {}).target).toBe("other");
  });
});
