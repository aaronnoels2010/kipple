// SPDX-License-Identifier: GPL-3.0-or-later
import { type KeyboardEvent, useCallback } from "react";

/** The index a navigation key moves the selection to, or `undefined` for any other key.
 * `columns` is 1 in a list; in a grid Up and Down jump a whole row. */
export function moveSelection(
  key: string,
  current: number,
  count: number,
  columns: number,
  pageRows: number,
): number | undefined {
  if (count === 0) return undefined;
  const last = count - 1;
  const clamp = (n: number) => Math.min(last, Math.max(0, n));
  switch (key) {
    case "ArrowDown":
      return clamp(current < 0 ? 0 : current + columns);
    case "ArrowUp":
      return clamp(current < 0 ? 0 : current - columns);
    case "ArrowRight":
      return columns > 1 ? clamp(current + 1) : undefined;
    case "ArrowLeft":
      return columns > 1 ? clamp(current - 1) : undefined;
    case "PageDown":
      return clamp(current + pageRows * columns);
    case "PageUp":
      return clamp(current - pageRows * columns);
    case "Home":
      return 0;
    case "End":
      return last;
    default:
      return undefined;
  }
}

/** Arrow keys (and Home, End, Page Up/Down) move the selection, Enter opens the selected Item and
 * R reveals it (K-2.10), Space toggles Quick Look (K-3.4). */
export function useListNavigation({
  selected,
  count,
  columns,
  getPageRows,
  select,
  onOpen,
  onReveal,
  onQuickLook,
}: {
  selected: number;
  count: number;
  columns: number;
  /** Read when a key is pressed, so rendering never has to measure the list. */
  getPageRows: () => number;
  select: (index: number) => void;
  onOpen: (index: number) => void;
  onReveal: (index: number) => void;
  /** Space, for the selected Item. */
  onQuickLook?: (index: number) => void;
}) {
  return useCallback(
    (e: KeyboardEvent) => {
      if (e.altKey || e.ctrlKey || e.metaKey) return;
      if (e.key === " ") {
        e.preventDefault();
        if (!e.repeat && selected >= 0) onQuickLook?.(selected);
        return;
      }
      if (e.key === "Enter" || e.key.toLowerCase() === "r") {
        e.preventDefault();
        if (e.shiftKey || e.repeat || selected < 0) return;
        (e.key === "Enter" ? onOpen : onReveal)(selected);
        return;
      }
      const next = moveSelection(e.key, selected, count, columns, getPageRows());
      if (next === undefined) return;
      e.preventDefault();
      select(next);
    },
    [selected, count, columns, getPageRows, select, onOpen, onReveal, onQuickLook],
  );
}
