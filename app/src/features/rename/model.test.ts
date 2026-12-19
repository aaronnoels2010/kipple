// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";

import { diffParts, move, newStep, STEP_TYPES } from "./model";

describe("move", () => {
  it("moves one item and leaves the input alone", () => {
    const list = ["a", "b", "c", "d"];
    expect(move(list, 0, 2)).toEqual(["b", "c", "a", "d"]);
    expect(move(list, 3, 0)).toEqual(["d", "a", "b", "c"]);
    expect(list).toEqual(["a", "b", "c", "d"]);
  });
  it("ignores impossible moves", () => {
    expect(move(["a", "b"], 0, 5)).toEqual(["a", "b"]);
    expect(move(["a", "b"], -1, 0)).toEqual(["a", "b"]);
  });
});

describe("diffParts", () => {
  it("keeps what both names share", () => {
    expect(diffParts("IMG_1.jpg", "Holiday_1.jpg")).toEqual({
      prefix: "",
      before: "IMG",
      after: "Holiday",
      suffix: "_1.jpg",
    });
    expect(diffParts("a.txt", "a.txt")).toEqual({ prefix: "a.txt", before: "", after: "", suffix: "" });
  });
  it("handles an insertion, a removal and astral characters", () => {
    expect(diffParts("ab", "a_b")).toMatchObject({ before: "", after: "_" });
    expect(diffParts("a_b", "ab")).toMatchObject({ before: "_", after: "" });
    expect(diffParts("\u{1F600}a", "\u{1F600}b")).toMatchObject({ prefix: "\u{1F600}", before: "a", after: "b" });
  });
});

describe("newStep", () => {
  it("makes a step of the asked type for every menu entry", () => {
    for (const type of STEP_TYPES) expect(newStep(type).type).toBe(type);
  });
});
