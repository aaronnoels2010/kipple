// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";

import { applyChange, buildFilter, INITIAL_STATE, isFiltered, iconFor, nextSort, openFolder, shownFolder } from "./model";

const NOW = 1_700_000_000_000;
const DAY = 86_400_000;

describe("folders", () => {
  const films = { id: 5, name: "Films", location_id: 2 };

  it("go one deeper, and a new Location starts over", () => {
    let state = applyChange({ ...INITIAL_STATE, location: 2 }, openFolder({ ...INITIAL_STATE, location: 2 }, films));
    state = applyChange(state, openFolder(state, { ...films, id: 6, name: "Old" }));
    expect(state.folders.map((f) => f.id)).toEqual([5, 6]);
    expect(buildFilter(state, NOW)).toMatchObject({ locations: [2], folder: 6 });
    expect(applyChange(state, { location: 2 }).folders).toEqual([]);
  });

  it("a search looks past the folder, and one it finds is a new start in its own Location", () => {
    const state = { ...INITIAL_STATE, location: 1, folders: [{ id: 9, name: "Else" }], search: "fil" };
    expect(shownFolder(state)).toBeUndefined();
    expect(buildFilter(state, NOW).folder).toBeNull();
    expect(applyChange(state, openFolder(state, films))).toMatchObject({ search: "", location: 2, folders: [{ id: 5, name: "Films" }] });
  });
});

describe("buildFilter", () => {
  it("sends nothing to filter by when nothing is chosen", () => {
    expect(buildFilter(INITIAL_STATE, NOW)).toEqual({
      locations: [],
      folder: null,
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
      folder: null,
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
