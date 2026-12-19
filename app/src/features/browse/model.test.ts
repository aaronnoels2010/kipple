// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";

import { buildFilter, INITIAL_STATE, isFiltered, iconFor, nextSort } from "./model";

const NOW = 1_700_000_000_000;
const DAY = 86_400_000;

describe("buildFilter", () => {
  it("sends nothing to filter by when nothing is chosen", () => {
    expect(buildFilter(INITIAL_STATE, NOW)).toEqual({
      locations: [],
      categories: [],
      min_size: null,
      max_size: null,
      modified_from: null,
      modified_to: null,
      statuses: [],
    });
    expect(isFiltered(INITIAL_STATE)).toBe(false);
  });

  it("turns the choices into IDs, codes, bytes and milliseconds", () => {
    const state = {
      ...INITIAL_STATE,
      location: 7,
      category: "images",
      size: "medium" as const,
      date: "week" as const,
      status: "offline" as const,
    };
    expect(buildFilter(state, NOW)).toEqual({
      locations: [7],
      categories: ["images"],
      min_size: 1_000_000,
      max_size: 100_000_000,
      modified_from: NOW - 7 * DAY,
      modified_to: null,
      statuses: ["offline"],
    });
    expect(isFiltered(state)).toBe(true);
  });

  it("counts older than a year back from now", () => {
    expect(buildFilter({ ...INITIAL_STATE, date: "older" }, NOW).modified_to).toBe(NOW - 365 * DAY);
  });
});

describe("nextSort", () => {
  it("flips the direction of the sorted field", () => {
    expect(nextSort({ field: "name", descending: false }, "name")).toEqual({ field: "name", descending: true });
  });

  it("starts a new field with the most useful direction: names A to Z, the rest biggest or newest first", () => {
    expect(nextSort({ field: "name", descending: false }, "size")).toEqual({ field: "size", descending: true });
    expect(nextSort({ field: "size", descending: true }, "name")).toEqual({ field: "name", descending: false });
  });
});

describe("iconFor", () => {
  it("tells folders from files, and files by category", () => {
    expect(iconFor({ kind: "dir", category: "other" }).color).toBe("text-yolk-ink");
    expect(iconFor({ kind: "file", category: "images" }).color).toBe("text-cat-image");
    expect(iconFor({ kind: "file", category: "unheard-of" }).color).toBe("text-muted");
  });
});
