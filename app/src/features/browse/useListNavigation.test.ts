// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";

import { moveSelection } from "./useListNavigation";

describe("moveSelection", () => {
  it("moves one row with Up and Down, and stops at the ends", () => {
    expect(moveSelection("ArrowDown", 2, 10, 1, 5)).toBe(3);
    expect(moveSelection("ArrowUp", 2, 10, 1, 5)).toBe(1);
    expect(moveSelection("ArrowUp", 0, 10, 1, 5)).toBe(0);
    expect(moveSelection("ArrowDown", 9, 10, 1, 5)).toBe(9);
  });

  it("selects the first Item when there is no selection yet", () => {
    expect(moveSelection("ArrowDown", -1, 10, 1, 5)).toBe(0);
    expect(moveSelection("ArrowUp", -1, 10, 1, 5)).toBe(0);
  });

  it("moves a whole row in a grid, and Left and Right move one tile", () => {
    expect(moveSelection("ArrowDown", 1, 20, 4, 5)).toBe(5);
    expect(moveSelection("ArrowUp", 5, 20, 4, 5)).toBe(1);
    expect(moveSelection("ArrowRight", 1, 20, 4, 5)).toBe(2);
    expect(moveSelection("ArrowLeft", 1, 20, 4, 5)).toBe(0);
  });

  it("leaves Left and Right alone in a list", () => {
    expect(moveSelection("ArrowRight", 1, 20, 1, 5)).toBeUndefined();
  });

  it("jumps with Page Up, Page Down, Home and End", () => {
    expect(moveSelection("PageDown", 2, 100, 1, 10)).toBe(12);
    expect(moveSelection("PageUp", 5, 100, 1, 10)).toBe(0);
    expect(moveSelection("Home", 40, 100, 1, 10)).toBe(0);
    expect(moveSelection("End", 40, 100, 1, 10)).toBe(99);
  });

  it("does nothing for Enter, Space or an empty list", () => {
    expect(moveSelection("Enter", 1, 10, 1, 5)).toBeUndefined();
    expect(moveSelection(" ", 1, 10, 1, 5)).toBeUndefined();
    expect(moveSelection("ArrowDown", -1, 0, 1, 5)).toBeUndefined();
  });
});
