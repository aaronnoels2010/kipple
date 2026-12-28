// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";

import { treemap } from "./treemap";

describe("treemap", () => {
  const values = [600, 300, 200, 100, 60, 30, 10];
  const rects = treemap(values, 16 / 9);

  it("gives each value an area in proportion, and fills the map", () => {
    const total = values.reduce((a, b) => a + b);
    rects.forEach((r, i) => expect(r.width * r.height).toBeCloseTo((values[i]! / total) * 10_000, 5));
  });

  it("keeps blocks inside the map, without overlaps", () => {
    const e = 1e-6;
    for (const [i, a] of rects.entries()) {
      expect(a.x).toBeGreaterThanOrEqual(-e);
      expect(a.y).toBeGreaterThanOrEqual(-e);
      expect(a.x + a.width).toBeLessThanOrEqual(100 + e);
      expect(a.y + a.height).toBeLessThanOrEqual(100 + e);
      for (const b of rects.slice(i + 1)) {
        const apart = a.x + a.width <= b.x + e || b.x + b.width <= a.x + e || a.y + a.height <= b.y + e || b.y + b.height <= a.y + e;
        expect(apart).toBe(true);
      }
    }
  });

  it("makes squares of equal values in a square, not strips", () => {
    for (const r of treemap([1, 1, 1, 1], 1)) expect(r.width).toBeCloseTo(r.height);
  });

  it("is empty without anything to show", () => {
    expect(treemap([], 1)).toEqual([]);
    expect(treemap([0], 1)).toEqual([]);
  });
});
