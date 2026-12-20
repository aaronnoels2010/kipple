// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";

import type { HistoryBatch } from "../../bindings";
import { canUndo, groupByDay, leftOut, relativeDay } from "./model";

function batch(id: number, at: Date, more: Partial<HistoryBatch> = {}): HistoryBatch {
  return {
    id,
    source: "cleanup",
    status: "completed",
    created_at: at.getTime(),
    op_count: 2,
    bytes: 10,
    done: 2,
    failed: 0,
    skipped: 0,
    unknown: 0,
    pending: 0,
    undoes: null,
    ...more,
  };
}

describe("History model", () => {
  it("groups newest-first batches by local day and keeps their order", () => {
    const days = groupByDay([
      batch(4, new Date(2026, 2, 14, 23, 59)),
      batch(3, new Date(2026, 2, 14, 0, 1)),
      batch(2, new Date(2026, 2, 13, 12, 0)),
      batch(1, new Date(2026, 1, 1, 9, 0)),
    ]);
    expect(days.map((d) => d.key)).toEqual(["2026-03-14", "2026-03-13", "2026-02-01"]);
    expect(days[0]!.batches.map((b) => b.id)).toEqual([4, 3]);
    expect(days[0]!.start).toBe(new Date(2026, 2, 14).getTime());
  });

  it("names today and yesterday, and dates the rest", () => {
    const now = new Date(2026, 2, 14, 10, 0).getTime();
    expect(relativeDay(new Date(2026, 2, 14).getTime(), now)).toBe("today");
    expect(relativeDay(new Date(2026, 2, 13).getTime(), now)).toBe("yesterday");
    expect(relativeDay(new Date(2026, 2, 12).getTime(), now)).toBeNull();
    // Across a month boundary.
    expect(relativeDay(new Date(2026, 1, 28).getTime(), new Date(2026, 2, 1, 8).getTime())).toBe("yesterday");
  });

  it("offers Undo only for a finished batch that did something", () => {
    const at = new Date(2026, 0, 1);
    expect(canUndo(batch(1, at))).toBe(true);
    expect(canUndo(batch(1, at, { status: "partial", done: 1 }))).toBe(true);
    expect(canUndo(batch(1, at, { done: 0 }))).toBe(false);
    for (const status of ["running", "interrupted", "rolled_back"]) expect(canUndo(batch(1, at, { status }))).toBe(false);
    expect(leftOut(batch(1, at, { skipped: 1, failed: 2, unknown: 3 }))).toBe(6);
  });
});
